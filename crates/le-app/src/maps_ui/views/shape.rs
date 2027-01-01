//! Physical selection preview. The image is untouched until explicit approval.
use super::*;
use crate::{app::document::DocumentStamp, grid::HexGrid};
use eframe::egui;
use le_core::{
    edit::Proposal,
    maps::{
        self, Corners,
        selection_fill::{self, Fill, Preview},
    },
    project::Project,
};

pub(super) struct Draft {
    target: DocumentStamp,
    generation: u64,
    map: MapDef,
    pub(super) area: Corners,
    values: [f64; 5],
    sensitivity: f64,
    review: Result<Review, String>,
}

pub(super) struct Review {
    area: Corners,
    preview: Preview,
    slopes: [Option<(f64, f64)>; 2],
}

impl Review {
    pub(super) fn height(&self, r: usize, c: usize) -> Option<f64> {
        let maps::Edges { top: r0, left: c0, bottom: r1, right: c1 } = self.area.edges();
        if !(r0..=r1).contains(&r) || !(c0..=c1).contains(&c) {
            return None;
        }
        Some(self.preview.cells[(r - r0) * (c1 - c0 + 1) + c - c0].stored)
    }

    pub(super) fn bounds(&self, range: (f64, f64)) -> (f64, f64) {
        self.preview.cells.iter().fold(range, |(lo, hi), c| (lo.min(c.stored), hi.max(c.stored)))
    }

    /// Largest absolute slope across each join with the unedited neighbours.
    fn slopes(&self, map: &MapDef, image: &Image, dir: AxisDir) -> Option<(f64, f64)> {
        let maps::Edges { top: r0, left: c0, bottom: r1, right: c1 } = self.area.edges();
        let (rows, start, end) = match dir {
            AxisDir::X => (r0..=r1, c0, c1),
            AxisDir::Y => (c0..=c1, r0, r1),
        };
        let axis = map.axis_values(dir, image);
        let mut max = None;
        for line in rows {
            for (i, j) in [(start, start.checked_sub(1)), (end, (end + 1 < axis.len()).then_some(end + 1))] {
                let Some(j) = j else { continue };
                let cell = |i| if dir == AxisDir::X { (line, i) } else { (i, line) };
                let ((r, c), (a, b)) = (cell(i), cell(j));
                let adjacent = map.value_at(image, a, b)?;
                let dx = (axis[i] - axis[j]).abs();
                let before = (map.value_at(image, r, c)? - adjacent).abs() / dx;
                let after = (self.height(r, c)? - adjacent).abs() / dx;
                if !before.is_finite() || !after.is_finite() {
                    return None;
                }
                let (lo, hi) = max.unwrap_or((0_f64, 0_f64));
                max = Some((lo.max(before), hi.max(after)));
            }
        }
        max
    }

    fn prepare(map: &MapDef, image: &Image, area: Corners, values: [f64; 5]) -> Result<Self, String> {
        if !map.value_texts.is_empty() || map.value_table.is_some() {
            return Err("Shaping requires continuous numeric values.".into());
        }
        let [lift, a, b, c, d] = values;
        let fill = Fill::Weighted { adjustments: [a, b, c, d].map(|x| x + lift), percent: false, from_original: false };
        let mut preview = selection_fill::preview(map, image, area, fill)?;
        if preview.proposal.clamped > 0 {
            return Err("Selection exceeds storage limits. Reduce the adjustment.".into());
        }
        preview.proposal.label = "Shape 3D selection".into();
        let mut review = Self { area, preview, slopes: [None, None] };
        review.slopes = [AxisDir::X, AxisDir::Y].map(|dir| review.slopes(map, image, dir));
        Ok(review)
    }
}

/// Refuse touching another definition’s cells or breakpoints. A common
/// read-only axis outside these writes is fine, as are disjoint packed bits.
fn check_sharing(map: &MapDef, pack_id: &str, p: &Project, proposal: &Proposal) -> Result<(), String> {
    if proposal.is_empty() {
        return Ok(());
    }
    let overlaps = |range: std::ops::Range<usize>| {
        let idx = proposal.patches.partition_point(|patch| patch.offset + patch.after.len() <= range.start);
        proposal.patches.get(idx).is_some_and(|patch| patch.offset < range.end)
    };
    for (pack, _) in p.pack_list() {
        for other in pack.maps.iter().filter(|o| o.element_id == map.element_id) {
            if [AxisDir::X, AxisDir::Y].into_iter().any(|d| other.axis_ranges(d).into_iter().any(overlaps)) {
                return Err(format!("Shared storage with a breakpoint of {}. Review the definition first.", other.name));
            }
            if pack.pack_id == pack_id && other.map_id == map.map_id {
                continue;
            }
            if overlaps(other.extent()) && maps::overlap(map, other).is_some() && other.cell_ranges().into_iter().any(overlaps) {
                return Err(format!("Shared storage with {}. Review that map before shaping.", other.name));
            }
        }
    }
    Ok(())
}

impl Draft {
    pub(super) fn new(map: &MapDef, area: Corners, generation: u64, grid: &HexGrid, project: Option<&Project>) -> Self {
        let sensitivity = map.step.unwrap_or(map.factor.abs()).abs().max(1.0e-9);
        Self {
            target: DocumentStamp::capture(grid, project),
            generation,
            map: map.clone(),
            area,
            values: [0.; 5],
            sensitivity,
            review: Review::prepare(map, &grid.image, area, [0.; 5]),
        }
    }

    pub(super) fn current(&self, map: &MapDef, area: Corners, generation: u64, grid: &HexGrid, project: Option<&Project>) -> bool {
        self.area == area && self.generation == generation && self.map == *map && self.target.matches(grid, project)
    }

    pub(super) fn preview(&self) -> Option<&Review> {
        self.review.as_ref().ok()
    }

    pub(super) fn panel(&mut self, ui: &mut Ui, grid: &HexGrid, project: Option<&Project>, pack_id: &str) -> (bool, Option<Proposal>) {
        let mut cancel = false;
        let mut apply = false;
        let maps::Edges { top: r0, left: c0, bottom: r1, right: c1 } = self.area.edges();
        let before = self.values;
        ui.horizontal_wrapped(|ui| {
            ui.strong(format!("{} × {} · {}", c1 - c0 + 1, r1 - r0 + 1, self.map.unit));
            ui.label("Sensitivity");
            ui.add(egui::DragValue::new(&mut self.sensitivity).range(1.0e-9..=1.0e9).speed(self.map.factor.abs() * 0.05))
                .on_hover_text("Adjustment per pixel dragged. Click a value to enter an exact number.");
            for (i, name) in ["Lift", "Top left", "Top right", "Bottom left", "Bottom right"].iter().enumerate() {
                if (i > 2 && r1 == r0) || ((i == 2 || i == 4) && c0 == c1) {
                    continue;
                }
                let label = ui.label(*name);
                ui.add(egui::DragValue::new(&mut self.values[i]).speed(self.sensitivity)).labelled_by(label.id);
            }
        });
        if before != self.values {
            self.review = Review::prepare(&self.map, &grid.image, self.area, self.values).and_then(|r| {
                if let Some(p) = project {
                    check_sharing(&self.map, pack_id, p, &r.preview.proposal)?;
                }
                Ok(r)
            });
        }
        ui.horizontal_wrapped(|ui| {
            match &self.review {
                Err(e) => {
                    ui.colored_label(ui.visuals().warn_fg_color, e);
                }
                Ok(r) => {
                    ui.label(format!("{} cells · max edge slope", r.preview.proposal.cells));
                    for (name, slope) in ["X", "Y"].into_iter().zip(r.slopes) {
                        ui.label(match slope {
                            Some((a, b)) => format!("{name} {a:.4} → {b:.4}"),
                            None => format!("{name} n/a"),
                        })
                        .on_hover_text(
                            "Largest absolute change per axis unit across the selection boundary. Requires an adjoining finite value.",
                        );
                    }
                    apply = ui.add_enabled(!r.preview.proposal.is_empty(), egui::Button::new("Apply shape")).clicked();
                }
            }
            cancel = ui.button("Cancel shape").clicked();
        });
        if apply && let Ok(r) = &self.review {
            return (true, Some(r.preview.proposal.clone()));
        }
        (cancel, None)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use le_core::{DataMode, edit::History};
    #[test]
    fn shape_previews_stored_heights_and_boundary_slopes_then_undo_as_one_edit() {
        let mut map = MapDef::new("shape", "e", 0, 5, 3, DataMode::U8);
        map.x_axis.source = maps::AxisSource::Fixed { values: vec![0., 1., 2., 5., 7.] };
        let mut image = Image::new(vec![10; 15]);
        let area = Corners::new(maps::CellPos::new(0, 1), maps::CellPos::new(2, 3));
        let r = Review::prepare(&map, &image, area, [1., 0., 8., 0., 8.]).unwrap();
        assert_eq!(r.height(1, 2), Some(13.));
        assert_eq!(r.height(1, 0), None);
        assert_eq!(r.slopes, [Some((0., 4.5)), None]);
        assert_eq!(image.changed_bytes(), 0);
        let mut h = History::default();
        h.apply(&mut image, r.preview.proposal);
        assert_eq!(h.len(), 1);
        assert_eq!(image.changed_bytes(), 9);
        h.undo(&mut image).unwrap();
        assert_eq!(image.data(), [10; 15]);
        assert!(Review::prepare(&map, &image, area, [500.; 5]).is_err());
        map.bounds.max = Some(15.);
        assert!(Review::prepare(&map, &image, area, [1., 0., 8., 0., 8.]).is_err());
    }
}
