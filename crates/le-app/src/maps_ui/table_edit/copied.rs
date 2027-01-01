//! Spreadsheet copy with gaps. Ctrl-click marks only affect the clipboard.
use super::*;
use le_core::Image;
use maps::{AxisDir, Corners};
use std::fmt::Write;

#[derive(Clone, Copy)]
enum Data {
    Stored,
    Measured,
    Error,
    Count,
}

impl Data {
    fn label(self) -> &'static str {
        match self {
            Self::Stored => "Stored values",
            Self::Measured => "Measured mean",
            Self::Error => "Mean error",
            Self::Count => "Sample count",
        }
    }

    fn unit(self, map: &MapDef) -> &str {
        match self {
            Self::Count => "samples",
            Self::Error => le_telemetry::difference_unit(&map.unit),
            _ => &map.unit,
        }
    }
}

/// The cells to copy when they are not a block: the Ctrl-click marks, or
/// else the cells a selection tool picked one by one.
pub(super) fn marked(win: &MapWindow) -> Option<&select::Cells> {
    if win.copy_marks.is_empty() { win.picked() } else { Some(&win.copy_marks) }
}

pub(super) fn bounds(win: &MapWindow) -> Corners {
    let mut marks = marked(win).into_iter().flatten();
    let Some(&first) = marks.next() else { return win.corners() };
    let (r, c) = first;
    let start = maps::Edges { top: r, left: c, bottom: r, right: c };
    let edges = marks.fold(start, |e, &(r, c)| maps::Edges {
        top: e.top.min(r),
        left: e.left.min(c),
        bottom: e.bottom.max(r),
        right: e.right.max(c),
    });
    edges.corners()
}

/// Plain sparse output uses the existing selection marker and X masks. A
/// labelled evidence table deliberately has a non-numeric corner to prevent
/// a log count or an error from being pasted into a calibration as a height.
fn render(
    map: &MapDef,
    win: &MapWindow,
    image: &Image,
    data: Data,
    headed: bool,
    report: bool,
    evidence: impl Fn(usize) -> Option<(usize, f64, Option<f64>)>,
) -> Result<String, String> {
    let maps::Edges { top: r0, left: c0, bottom: r1, right: c1 } = bounds(win).edges();
    if r1 >= map.rows as usize || c1 >= map.columns as usize {
        return Err("The marked selection has changed. Select the cells again.".into());
    }
    let mut out = String::new();
    let xs = map.axis_values(AxisDir::X, image);
    let ys = map.axis_values(AxisDir::Y, image);
    if report {
        let name = |v: &str| if v.trim().is_empty() { "unlabelled".to_string() } else { v.replace(['\t', '\n', '\r'], " ") };
        let _ =
            write!(out, "{} [{}] · X [{}] · Y [{}]", data.label(), name(data.unit(map)), name(&map.x_axis.unit), name(&map.y_axis.unit));
    } else {
        out.push_str(if headed { "[Table3D]\n" } else { "[Selection3D]\n" });
    }
    if headed {
        for x in &xs[c0..=c1] {
            let _ = write!(out, "\t{x}");
        }
        out.push('\n');
    }
    let mut any = false;
    for (r, y) in ys.iter().enumerate().take(r1 + 1).skip(r0) {
        if headed {
            let _ = write!(out, "{y}\t");
        }
        for c in c0..=c1 {
            if c != c0 {
                out.push('\t');
            }
            let selected = marked(win).is_none_or(|marks| marks.contains(&(r, c)));
            let value = if !selected {
                None
            } else {
                match data {
                    Data::Stored => map.value_at(image, r, c),
                    _ => evidence(r * map.columns as usize + c).and_then(|(n, error, measured)| match data {
                        Data::Measured => measured,
                        Data::Error => Some(error),
                        Data::Count => Some(n as f64),
                        Data::Stored => None,
                    }),
                }
            };
            if let Some(v) = value.filter(|v| v.is_finite()) {
                let _ = write!(out, "{v}");
                any = true;
            } else if !report {
                out.push('x');
            }
        }
        out.push('\n');
    }
    if !any {
        return Err("No values available. For measured data, send a current worksheet from the analyser.".into());
    }
    Ok(out)
}

pub(super) fn sparse(map: &MapDef, win: &MapWindow, image: &Image, headed: bool) -> Result<String, String> {
    render(map, win, image, Data::Stored, headed, false, |_| None)
}

pub(in crate::maps_ui) fn copy_menu(ui: &mut Ui, map: &MapDef, win: &mut MapWindow, grid: &HexGrid) -> bool {
    let mut took = false;
    ui.menu_button("Copy data…", |ui| {
        ui.weak("Ctrl-click individual cells to mark them for copy. Editing still uses the normal selection.");
        if !win.copy_marks.is_empty() && ui.button(format!("Clear {} copy marks", win.copy_marks.len())).clicked() {
            win.copy_marks.clear();
            win.note = None;
            took = true;
        }
        ui.separator();
        ui.weak("Spreadsheet report with axes and units. Blank cells have no selected evidence.");
        for data in [Data::Stored, Data::Measured, Data::Error, Data::Count] {
            if ui.button(data.label()).clicked() {
                win.note = Some(match render(map, win, &grid.image, data, true, true, |i| win.analysis.cell_evidence(i)) {
                    Ok(text) => {
                        ui.ctx().copy_text(text);
                        format!("Copied {} [{}] with coordinates. Use Ctrl+C for editable values.", data.label(), data.unit(map))
                    }
                    Err(e) => e,
                });
                ui.close();
                took = true;
            }
        }
    });
    took
}

#[cfg(test)]
mod tests {
    use super::*;
    use le_core::DataMode;
    #[test]
    fn sparse_and_labelled_copies_keep_holes_and_never_paste_missing_evidence() {
        let mut map = MapDef::new("Curve", "e", 0, 3, 2, DataMode::U8);
        map.unit = "kPa".into();
        map.x_axis.unit = "rpm".into();
        let mut win = MapWindow::new("p", &map.map_id);
        win.copy_marks.extend([(0, 0), (1, 2)]);
        let image = Image::new(vec![1, 2, 3, 4, 5, 6]);
        let target = Image::new(vec![9; 6]);
        for headed in [false, true] {
            let text = sparse(&map, &win, &image, headed).unwrap();
            let p = maps::paste::prepare(&map, &target, bounds(&win), &text).unwrap().unwrap();
            assert_eq!((p.masked, p.values_only.cells), (4, 2));
            assert_eq!(p.values[0], maps::paste::PastedCell { row: 0, col: 0, old: 9., stored: 1. });
            assert_eq!(p.values[1], maps::paste::PastedCell { row: 1, col: 2, old: 9., stored: 6. });
        }
        let report = render(&map, &win, &image, Data::Measured, true, true, |i| (i == 5).then_some((4, 2., Some(82.)))).unwrap();
        assert!(report.starts_with("Measured mean [kPa] · X [rpm]"));
        assert!(report.ends_with("1\t\t\t82\n"));
        assert!(maps::paste::prepare(&map, &target, bounds(&win), &report).is_err());
        assert!(render(&map, &win, &image, Data::Count, true, true, |_| None).is_err());
    }
}
