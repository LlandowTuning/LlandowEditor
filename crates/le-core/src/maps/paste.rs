//! Review a spreadsheet block without writing it. A blank corner is the
//! convention used by to_text with axes. Selections may mask cells with x.
use super::*;
use crate::edit::{Proposal, join};

mod mode;
pub use mode::Mode;

/// One pasted cell: where it is (counted from zero), what it holds now and
/// what it would hold, both as physical values. `old` is not a number for a
/// cell that shows none, which only a replacing paste accepts.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PastedCell {
    pub row: usize,
    pub col: usize,
    pub old: f64,
    pub stored: f64,
}

/// One changed breakpoint: its axis, its index along that axis, what it is
/// now and what the clipboard holds.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Heading {
    pub dir: AxisDir,
    pub index: usize,
    pub old: f64,
    pub new: f64,
}

pub struct Preview {
    pub width: usize,
    pub height: usize,
    pub masked: usize,
    pub headers: bool,
    /// Physical values as they would be stored. Indices are zero-based.
    pub values: Vec<PastedCell>,
    pub headings: Vec<Heading>,
    /// Encoded physical headings in the same order as headings.
    pub stored_headings: Vec<f64>,
    pub values_only: Proposal,
    /// Independent of the values. An unwritable axis still permits a
    /// deliberate paste of just the cells.
    pub axes: Result<Proposal, String>,
}

impl Preview {
    pub fn changed_axis_offsets(&self) -> Vec<usize> {
        let Ok(axes) = &self.axes else { return vec![] };
        axes.patches
            .iter()
            .flat_map(|p| p.before.iter().zip(&p.after).enumerate().filter_map(|(i, (a, b))| (a != b).then_some(p.offset + i)))
            .collect()
    }

    pub fn proposal(self, include_axes: bool) -> Result<Proposal, String> {
        if include_axes { join("paste values and breakpoints", vec![self.values_only, self.axes?]) } else { Ok(self.values_only) }
    }
}

fn axes(map: &MapDef, image: &Image, headings: &[Heading], stored: &mut Vec<f64>) -> Result<Proposal, String> {
    let mut parts = Vec::new();
    for dir in [AxisDir::X, AxisDir::Y] {
        let mut changes = headings.iter().filter(|h| h.dir == dir).peekable();
        if changes.peek().is_none() {
            continue;
        }
        let name = dir.label();
        let changes: Vec<_> = changes.map(|h| (h.index, h.new)).collect();
        let plan = map.plan_axis(dir, image, &changes, name)?;
        if !plan.ordered() {
            return Err(format!("The stored {name} breakpoints must rise or fall throughout."));
        }
        stored.extend(changes.iter().map(|&(i, _)| plan.values[i]));
        parts.push(plan.proposal);
    }
    join("paste breakpoints", parts)
}

fn fields(line: &str) -> Vec<&str> {
    if line.contains('\t') {
        line.split('\t').collect()
    } else if line.contains(';') {
        line.split(';').collect()
    } else {
        line.split_whitespace().collect()
    }
}

fn number(s: &str) -> Result<f64, String> {
    s.trim()
        .replace(',', ".")
        .parse::<f64>()
        .ok()
        .filter(|v| v.is_finite())
        .ok_or_else(|| format!("\"{}\" is not a finite number", s.trim()))
}

fn masked(s: &str) -> bool {
    s.trim().is_empty() || s.trim().eq_ignore_ascii_case("x")
}

/// Plain numeric blocks retain the editor's direct paste and clip review.
/// A structured table always gets a preview, even when its axes match.
pub fn prepare(map: &MapDef, image: &Image, corners: Corners, text: &str) -> Result<Option<Preview>, String> {
    build(map, image, corners, text, None)
}

/// Paste special: always a preview, for a plain block too, with the pasted
/// values combined as `mode` says. Only [`Mode::Replace`] can touch the axes.
pub fn prepare_special(map: &MapDef, image: &Image, corners: Corners, text: &str, mode: Mode) -> Result<Preview, String> {
    build(map, image, corners, text, Some(mode))?.ok_or_else(|| "The clipboard holds no values.".into())
}

fn build(map: &MapDef, image: &Image, corners: Corners, text: &str, special: Option<Mode>) -> Result<Option<Preview>, String> {
    let mode = special.unwrap_or_default();
    let text = text.trim_start_matches('\u{feff}').trim_matches(['\n', '\r']);
    // RomRaider places its table marker on a separate line or directly
    // before the X values. Its X row can omit the empty spreadsheet corner.
    let (tag, rest) = text.split_once(['\t', '\r', '\n']).unwrap_or((text, ""));
    let tag = tag.trim();
    let selection = tag.eq_ignore_ascii_case("[Selection3D]") || tag.eq_ignore_ascii_case("[Selection2D]");
    let curve = tag.eq_ignore_ascii_case("[Table2D]");
    let table = curve || tag.eq_ignore_ascii_case("[Table3D]");
    let content = if selection || table { rest.trim_start_matches(['\n', '\r']) } else { text };
    let mut rows = Vec::new();
    let mut has_mask = false;
    for line in content.lines() {
        let row = fields(line);
        // A direct paste of a plain block skips blank lines too.
        if special.is_some() && row.is_empty() {
            continue;
        }
        let limit = if curve { map.columns.max(map.rows) } else { map.columns };
        if row.len() > limit as usize + 1 || rows.len() > map.rows as usize {
            return Err("The clipboard values run past the map's edge.".into());
        }
        has_mask |= row.iter().any(|s| masked(s));
        rows.push(row);
    }
    if special.is_none() && !has_mask && !selection && !table {
        return Ok(None);
    }
    map.check_writable()?;
    if mode == Mode::Percent {
        map.check_percentage()?;
    }
    let vertical = curve && map.columns == 1 && map.rows > 1;
    if curve {
        if rows.len() != 2 || (map.columns != 1 && map.rows != 1) || rows[0].len() != rows[1].len() {
            return Err("A curve needs one row of breakpoints, one row of values and a one-dimensional destination.".into());
        }
        if vertical {
            let data = rows.pop().unwrap();
            let labels = rows.pop().unwrap();
            rows.push(vec!["", ""]);
            rows.extend(labels.into_iter().zip(data).map(|(y, v)| vec![y, v]));
        } else {
            for row in &mut rows {
                row.insert(0, "");
            }
        }
    } else if table && rows.len() > 1 && rows[0].len() + 1 == rows[1].len() {
        rows[0].insert(0, "");
    }
    let first = rows.first().ok_or("The clipboard holds no values.")?;
    let corner = first.first().is_some_and(|s| s.trim().is_empty());
    // An explicitly selected rectangle disambiguates a masked first
    // cell from the blank corner of a table with headings.
    let Corners { from, to } = corners;
    let (rows_spanned, cols_spanned) = (from.row.abs_diff(to.row) + 1, from.col.abs_diff(to.col) + 1);
    let selected = from != to && (rows_spanned, cols_spanned) == (rows.len(), first.len());
    let headers = table
        || (!selection
            && !selected
            && corner
            && first.len() > 1
            && rows.len() > 1
            && !first[1..].iter().any(|s| masked(s))
            && rows[1..].iter().all(|r| r.first().is_some_and(|s| !masked(s))));
    let skip = usize::from(headers);
    if rows.len() <= skip || first.len() <= skip || rows.iter().any(|r| r.len() != first.len()) || table && !corner {
        return Err("Expected a rectangular table with a blank corner above the Y labels.".into());
    }
    let (height, width) = (rows.len() - skip, first.len() - skip);
    let (r0, c0) = (from.row.min(to.row), from.col.min(to.col));
    if from != to && (rows_spanned, cols_spanned) != (height, width) {
        return Err(format!("The selection does not fit {width} × {height} values."));
    }
    if r0 + height > map.rows as usize || c0 + width > map.columns as usize {
        return Err(format!("{width} × {height} values run past the edge of the map."));
    }
    let mut headings = Vec::new();
    if headers {
        for (dir, start, len) in [(AxisDir::X, c0, width), (AxisDir::Y, r0, height)] {
            if curve && (dir == AxisDir::X) == vertical {
                continue;
            }
            let current = map.axis_values(dir, image);
            for j in 0..len {
                let label = if dir == AxisDir::X { first[j + 1] } else { rows[j + 1][0] };
                let v = number(label)?;
                let old = current[start + j];
                // Even an integer heading can be exact. Show every difference
                // and leave keeping legacy rounded headings to values-only paste.
                if v != old {
                    headings.push(Heading { dir, index: start + j, old, new: v });
                }
            }
        }
    }
    let mut values = Vec::new();
    let mut cells = Vec::new();
    let mut holes = 0;
    for (i, row) in rows[skip..].iter().enumerate() {
        for (j, field) in row[skip..].iter().enumerate() {
            if masked(field) {
                holes += 1;
                continue;
            }
            let (r, c) = (r0 + i, c0 + j);
            let pasted = number(field)?;
            let old = match map.value_at(image, r, c) {
                Some(old) => old,
                // A cell that shows no number (a float that is not one, a pole of the
                // formula) is repaired by a pasted value, as a direct paste repairs it.
                None if mode == Mode::Replace => f64::NAN,
                None => return Err("A selected value cannot be read.".into()),
            };
            let original = match mode {
                // The marked Original, whatever reference the map is compared with.
                Mode::AddToOriginal => image
                    .read_original(map.cell_offset(r, c), map.storage)
                    .map(|word| map.value_of(map.field(word)))
                    .filter(|v| v.is_finite())
                    .ok_or("A selected value cannot be read in the Original.")?,
                _ => old,
            };
            let Some(v) = mode.result(pasted, old, original) else { continue };
            let stored = if old == v { old } else { map.value_of(map.try_raw_for(v)?.0) };
            cells.push((map.cell_offset(r, c), v));
            values.push(PastedCell { row: r, col: c, old, stored });
        }
    }
    if holes == width * height {
        return Err("All values are masked.".into());
    }
    let values_only = map.propose_values(image, &cells, mode.step_label())?;
    let mut stored_headings = Vec::new();
    let axes = match mode {
        Mode::Replace => axes(map, image, &headings, &mut stored_headings),
        _ => join("paste breakpoints", Vec::new()),
    };
    Ok(Some(Preview { width, height, headers, stored_headings, masked: holes, values, headings, values_only, axes }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::edit::History;

    const SELECTION: Corners = Corners::new(CellPos::new(0, 0), CellPos::new(1, 1));

    fn example() -> (MapDef, Image) {
        let mut map = MapDef::new("Table", "e", 4, 2, 2, DataMode::U8);
        map.x_axis.source = AxisSource::Memory { address: 0, storage: DataMode::U8, signed: false, factor: 1., offset: 0., formula: None };
        map.y_axis.source = AxisSource::Fixed { values: vec![2., 1.] };
        (map, Image::new(vec![10, 20, 0, 0, 11, 12, 13, 14]))
    }

    #[test]
    fn clipboard_precision_is_independent_of_display_precision() {
        let (mut map, _) = example();
        map.factor = 0.1;
        map.precision = Some(0);
        map.x_axis.precision = Some(0);
        if let AxisSource::Memory { factor, .. } = &mut map.x_axis.source {
            *factor = 0.1;
        }
        let image = Image::new(vec![123, 137, 0, 0, 123, 137, 9, 10]);
        let plain = to_text(&map, &image, SELECTION, false);
        let table = parse_table(&plain).unwrap();
        assert_eq!(table[0], [123. * 0.1, 137. * 0.1]);
        let cells = paste_cells(&map, SELECTION, &table).unwrap();
        assert!(map.propose_values(&image, &cells, "paste").unwrap().is_empty());
        let headed = to_text(&map, &image, SELECTION, true);
        assert!(headed.starts_with("\t12.3\t"));
        let p = prepare(&map, &image, SELECTION, &headed).unwrap().unwrap();
        assert!(p.headings.is_empty() && p.proposal(true).unwrap().is_empty());
    }

    #[test]
    fn an_exact_integer_heading_is_not_a_rounded_copy_of_the_destination() {
        let (mut map, _) = example();
        map.x_axis.precision = Some(0);
        if let AxisSource::Memory { factor, .. } = &mut map.x_axis.source {
            *factor = 0.1;
        }
        let from = Image::new(vec![100, 120, 0, 0, 11, 12, 13, 14]);
        let mut to = Image::new(vec![100, 123, 0, 0, 11, 12, 13, 14]);
        let text = to_text(&map, &from, SELECTION, true);
        let preview = prepare(&map, &to, SELECTION, &text).unwrap().unwrap();
        assert_eq!(preview.headings, [Heading { dir: AxisDir::X, index: 1, old: 12.3, new: 12. }]);
        assert!(preview.values_only.is_empty());
        assert_eq!(preview.changed_axis_offsets(), [1]);
        History::default().apply(&mut to, preview.proposal(true).unwrap());
        assert_eq!(to.data(), from.data());
    }

    #[test]
    fn copy_with_axes_round_trips_and_masked_paste_preserves_both_holes() {
        let (map, mut image) = example();
        let copied = to_text(&map, &image, SELECTION, true);
        let preview = prepare(&map, &image, SELECTION, &copied).unwrap().unwrap();
        assert!(preview.headers && preview.headings.is_empty());
        assert!(preview.proposal(true).unwrap().is_empty());
        let before = image.data().to_vec();
        let text = "\t10\t25\r\n2\tX\t30\r\n1\t40\t\r\n";
        let preview = prepare(&map, &image, SELECTION, text).unwrap().unwrap();
        assert_eq!(preview.masked, 2);
        assert_eq!(preview.changed_axis_offsets(), vec![1]);
        assert_eq!(image.data(), before);
        let mut history = History::default();
        history.apply(&mut image, preview.proposal(true).unwrap());
        assert_eq!(image.data(), &[10, 25, 0, 0, 11, 30, 40, 14]);
        assert_eq!(history.len(), 1);
        history.undo(&mut image).unwrap();
        assert_eq!(image.data(), before);
    }

    #[test]
    fn reversed_strided_breakpoints_ignore_padding_and_only_write_displayed_values() {
        let (mut map, _) = example();
        map.x_axis.stride = 1;
        map.x_axis.backwards = true;
        let mut image = Image::new(vec![10, 91, 20, 92, 11, 12, 13, 14]);
        let baseline = image.data().to_vec();
        image.set_byte(1, 99);
        assert!(!map.is_changed_from(&image, &baseline));
        let p = prepare(&map, &image, SELECTION, "\t24\t10\n2\t11\t12\n1\t13\t14").unwrap().unwrap();
        assert_eq!(p.changed_axis_offsets(), vec![2]);
        let mut history = History::default();
        history.apply(&mut image, p.proposal(true).unwrap());
        assert_eq!(image.data(), &[10, 99, 24, 92, 11, 12, 13, 14]);
        assert!(map.is_changed_from(&image, &baseline));
        history.undo(&mut image).unwrap();
        assert!(!map.is_changed_from(&image, &baseline));
    }

    #[test]
    fn fixed_axis_and_collapsed_breakpoints_leave_a_values_only_option() {
        let (map, mut image) = example();
        let mut history = History::default();
        for text in ["\t10\t20\n3\t3\t4\n1\tX\t6", "\t10\t10.1\n2\t3\t4\n1\tX\t6"] {
            let p = prepare(&map, &image, SELECTION, text).unwrap().unwrap();
            assert!(p.axes.is_err());
            history.apply(&mut image, p.proposal(false).unwrap());
            assert_eq!(image.data(), &[10, 20, 0, 0, 3, 4, 13, 6]);
            history.undo(&mut image).unwrap();
        }
    }

    #[test]
    fn table_markers_accept_separate_and_inline_headers_as_well_as_curves() {
        let (mut map, image) = example();
        for text in ["[Table3D]\n10\t20\n2\t5\t6\n1\t7\t8", "[Table3D]\t10\t20\n2\t5\t6\n1\t7\t8"] {
            let preview = prepare(&map, &image, SELECTION, text).unwrap().unwrap();
            assert!(preview.headers && preview.headings.is_empty());
            assert_eq!(preview.values_only.cells, 4);
        }
        map.rows = 1;
        let p = prepare(&map, &image, corners((0, 0), (0, 0)), "[Table2D]\n10\t25\n6\tx").unwrap().unwrap();
        assert_eq!(p.changed_axis_offsets(), [1]);
        assert_eq!(p.values, [PastedCell { row: 0, col: 0, old: 11., stored: 6. }]);
        map.rows = 2;
        map.columns = 1;
        map.y_axis = std::mem::take(&mut map.x_axis);
        let p = prepare(&map, &image, corners((0, 0), (0, 0)), "[Table2D]\n10\t25\nx\t6").unwrap().unwrap();
        assert_eq!(p.changed_axis_offsets(), [1]);
        assert_eq!(p.values, [PastedCell { row: 1, col: 0, old: 12., stored: 6. }]);
    }

    #[test]
    fn masked_selection_preserves_geometry_and_rejects_bad_shapes() {
        let (map, image) = example();
        let p = prepare(&map, &image, SELECTION, "[Selection3D]\n\t8\nX\t9").unwrap().unwrap();
        assert!(!p.headers);
        assert_eq!(p.values, [PastedCell { row: 0, col: 1, old: 12., stored: 8. }, PastedCell { row: 1, col: 1, old: 14., stored: 9. }]);
        assert!(prepare(&map, &image, SELECTION, "1 2\n3 4").unwrap().is_none());
        for text in ["X\t1\n2", "x 1", "X X\nX X", "x 1\n2 NaN"] {
            assert!(prepare(&map, &image, SELECTION, text).is_err());
        }
    }
}
