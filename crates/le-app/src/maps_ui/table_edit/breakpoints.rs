use super::*;
use maps::AxisDir;

/// Move an interior point to a new coordinate without resizing the map.
/// The resampler will validate the actual quantized sequence as well.
fn moved(mut positions: Vec<f64>, index: usize, text: &str) -> Result<String, String> {
    let v = text.trim().replace(',', ".").parse::<f64>().ok().filter(|x| x.is_finite()).ok_or("Enter a finite breakpoint.")?;
    if index == 0 || index + 1 >= positions.len() {
        return Err("Choose an interior breakpoint.".into());
    }
    if positions.contains(&v) {
        return Err("Choose a new, distinct breakpoint.".into());
    }
    let descending = positions[0] > positions[1];
    positions[index] = v;
    positions.sort_by(f64::total_cmp);
    if descending {
        positions.reverse();
    }
    Ok(positions.iter().map(f64::to_string).collect::<Vec<_>>().join(" "))
}

/// The ranked breakpoint to drop and the value typed for the one that takes
/// its slot.
pub(in crate::maps_ui) struct ReplaceForm {
    dir: AxisDir,
    index: usize,
    /// The breakpoint when it was chosen. An undo or another window can change
    /// the axis meanwhile, and the index alone would then drop a different one.
    position: f64,
    pub(in crate::maps_ui) text: String,
    worked: Option<Worked>,
    /// How often the replacement was worked out.
    #[cfg(test)]
    pub(in crate::maps_ui) builds: usize,
}

/// A replacement and everything it was worked out from. The axis, the index
/// and the position are fixed for the life of the form.
struct Worked {
    text: String,
    map: MapDef,
    revision: u64,
    /// Every byte the map reads, its axes and then its cells. The revision
    /// alone would not tell another file at the same revision apart.
    bytes: Vec<u8>,
    result: Result<maps::ReplacedBreakpoint, String>,
}

/// The bytes of a map's axes and cells, in a fixed order. A range that runs
/// past the end of the file adds what is there.
fn bytes_read(map: &MapDef, image: &le_core::Image) -> Vec<u8> {
    let data = image.data();
    let ranges = [map.axis_ranges(AxisDir::X), map.axis_ranges(AxisDir::Y), map.cell_ranges()];
    ranges.iter().flatten().flat_map(|r| &data[r.start.min(data.len())..r.end.min(data.len())]).copied().collect()
}

impl ReplaceForm {
    fn new(map: &MapDef, grid: &HexGrid, dir: AxisDir, score: &maps::BreakpointError) -> Self {
        let text = maps::default_breakpoint(map, &grid.image, dir, score.index).map_or_else(String::new, |v| v.to_string());
        Self {
            dir,
            index: score.index,
            position: score.position,
            text,
            worked: None,
            #[cfg(test)]
            builds: 0,
        }
    }

    /// The replacement as typed, kept from frame to frame until the text, the
    /// map's definition or the file changes.
    pub(super) fn preview(&mut self, map: &MapDef, image: &le_core::Image) -> &Result<maps::ReplacedBreakpoint, String> {
        let bytes = bytes_read(map, image);
        let fresh =
            self.worked.take().filter(|w| w.revision == image.revision() && w.text == self.text && w.bytes == bytes && w.map == *map);
        let worked = fresh.unwrap_or_else(|| {
            #[cfg(test)]
            {
                self.builds += 1;
            }
            let result = self.work_out(map, image);
            Worked { text: self.text.clone(), map: map.clone(), revision: image.revision(), bytes, result }
        });
        &self.worked.insert(worked).result
    }

    fn work_out(&self, map: &MapDef, image: &le_core::Image) -> Result<maps::ReplacedBreakpoint, String> {
        if map.axis_values(self.dir, image).get(self.index) != Some(&self.position) {
            return Err("The axis changed. Choose the breakpoint to replace again.".into());
        }
        let value = self.text.trim().replace(',', ".").parse::<f64>().map_err(|_| "Enter the new breakpoint.")?;
        maps::replace_breakpoint(map, image, self.dir, self.index, value)
    }

    pub(super) fn step_label(&self, map: &MapDef) -> String {
        format!("replace {} breakpoint {} of {}", self.dir.label(), self.position, map.name)
    }
}

/// The breakpoint being replaced and the field for its successor.
pub(super) fn replacement(ui: &mut Ui, form: &mut ResampleForm) -> bool {
    let Some(replace) = &mut form.replace else { return false };
    let mut took = false;
    let mut cancel = false;
    ui.horizontal_wrapped(|ui| {
        let l = ui.label(format!("Replace {} {} ({}) with", replace.dir.label(), replace.index + 1, replace.position));
        let edit = ui.add(egui::TextEdit::singleline(&mut replace.text).desired_width(98.)).labelled_by(l.id);
        took |= edit.has_focus();
        if edit.changed() {
            form.note = None;
        }
        cancel = ui.button("Keep this breakpoint").on_hover_text("Go back to resampling onto typed breakpoints").clicked();
    });
    if cancel {
        form.replace = None;
        form.note = None;
    }
    took || cancel
}

pub(super) fn replacement_error(ui: &mut Ui, map: &MapDef, r: &maps::ReplacedBreakpoint) {
    ui.label(format!(
        "New breakpoint stored as {}   ·   Largest error {:.5}   ·   Mean error {:.5}  {}",
        r.value, r.maximum, r.mean, map.unit
    ))
    .on_hover_text("The old values against the new surface read at the old breakpoints, over every cell of the map.");
}

pub(super) fn ranking(ui: &mut Ui, map: &MapDef, grid: &HexGrid, form: &mut ResampleForm) -> bool {
    if map.columns < 3 && map.rows < 3 {
        return false;
    }
    let mut took = false;
    let response = ui.collapsing("Rank breakpoints by reconstruction error", |ui| {
        ui.weak("Removing a point and interpolating between its neighbours. Lowest maximum error first, then lowest mean.");
        for dir in [AxisDir::X, AxisDir::Y] {
            let scores = match maps::rank_breakpoints(map, &grid.image, dir) {
                Ok(scores) if scores.is_empty() => continue,
                Ok(scores) => scores,
                Err(e) => {
                    ui.colored_label(ui.visuals().warn_fg_color, e);
                    continue;
                }
            };
            let editable = map.axis(dir).is_stored() && map.axis(dir).check_writable().is_ok();
            let name = dir.label();
            ui.strong(format!("{name} {}   ·   Maximum / mean error  {}", if dir == AxisDir::X { "columns" } else { "rows" }, map.unit));
            egui::ScrollArea::vertical().id_salt(("errors", name)).max_height(74.).show_rows(
                ui,
                ui.spacing().interact_size.y,
                scores.len(),
                |ui, range| {
                    for i in range {
                        let score = &scores[i];
                        ui.horizontal(|ui| {
                            let label = format!("Move {name} {}", score.index + 1);
                            if ui
                                .add_enabled(editable, egui::Button::new(label))
                                .on_disabled_hover_text("This axis cannot be written.")
                                .clicked()
                            {
                                form.move_point = Some((dir, score.index, score.position.to_string()));
                                form.replace = None;
                                form.note = None;
                                took = true;
                            }
                            if ui
                                .add_enabled(editable, egui::Button::new("Replace breakpoint…"))
                                .on_hover_text("Drop this breakpoint and put a new one somewhere more useful")
                                .on_disabled_hover_text("This axis cannot be written.")
                                .clicked()
                            {
                                form.replace = Some(ReplaceForm::new(map, grid, dir, score));
                                form.move_point = None;
                                form.note = None;
                                took = true;
                            }
                            ui.monospace(format!("{}    {:.5} / {:.5}", score.position, score.maximum, score.mean));
                        });
                    }
                },
            );
        }
        if let Some((dir, index, text)) = &mut form.move_point {
            ui.horizontal_wrapped(|ui| {
                let label = ui.label(format!("New position for {} {}", dir.label(), *index + 1));
                let edit = ui.add(egui::TextEdit::singleline(text).desired_width(98.)).labelled_by(label.id);
                took |= edit.has_focus();
                if ui
                    .button("Preview move")
                    .on_hover_text("Replace the selected point of the original axis and sort the new positions.")
                    .clicked()
                {
                    match moved(map.axis_values(*dir, &grid.image), *index, text) {
                        Ok(axis) => {
                            match dir {
                                AxisDir::X => form.x = axis,
                                AxisDir::Y => form.y = axis,
                            }
                            form.note = None;
                        }
                        Err(e) => form.note = Some(e),
                    }
                    took = true;
                }
            });
        }
    });
    took || response.header_response.clicked()
}

/// Keep both surfaces aligned even for descending axes. Each row of cells
/// follows its own X and Y breakpoints. Show only the visible rows.
pub(super) fn surfaces(ui: &mut Ui, map: &MapDef, grid: &HexGrid, r: &maps::Resampled) {
    let x = map.axis_values(AxisDir::X, &grid.image);
    let y = map.axis_values(AxisDir::Y, &grid.image);
    let d = map.digits();
    let xd = map.x_axis.digits();
    let yd = map.y_axis.digits();
    let n = r.values.len();
    let line = ui.text_style_height(&egui::TextStyle::Monospace);
    egui::ScrollArea::both().id_salt("resample_surfaces").max_height(148.).show_rows(ui, line, (n + 1) * 2, |ui, rows| {
        for row in rows {
            let new = row % 2 == 1;
            let name = if new { "New" } else { "Old" };
            let (label, cells) = if row < 2 {
                let axis = if new { &r.x } else { &x };
                ("Y / X".to_owned(), axis.iter().map(|v| format!("{v:>10.xd$}")).collect::<Vec<_>>())
            } else {
                let i = row / 2 - 1;
                let label = if new { r.y[i] } else { y[i] };
                let cells = (0..x.len())
                    .map(|j| {
                        let v = if new {
                            map.try_raw_for(r.values[i][j]).ok().map(|(raw, _)| map.value_of(raw))
                        } else {
                            map.value_at(&grid.image, i, j)
                        };
                        v.map_or_else(|| "         ?".into(), |v| format!("{v:>10.d$}"))
                    })
                    .collect::<Vec<_>>();
                (format!("{label:.yd$}"), cells)
            };
            let text = format!("{name} {label:>9}   {}", cells.join(" "));
            ui.add(egui::Label::new(egui::RichText::new(text).monospace()).extend());
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn editing_one_position_preserves_other_breakpoints_hidden_by_rounding() {
        let old = [1.24, 2.24, 3.24];
        assert_eq!(typed_axis("1.2 2.2 3.2", &old, 1).unwrap(), None);
        assert_eq!(typed_axis("1.2 2.9 3.2", &old, 1).unwrap(), Some(vec![1.24, 2.9, 3.24]));
    }

    /// The window closes the form when a definition is saved, but the kept
    /// replacement must not rely on that.
    #[test]
    fn a_kept_replacement_follows_the_map_definition() {
        let mut map = MapDef::new("Curve", "e", 5, 5, 1, le_core::DataMode::U8);
        let memory = |address| maps::AxisSource::Memory {
            address,
            storage: le_core::DataMode::U8,
            signed: false,
            factor: 1.,
            offset: 0.,
            formula: None,
        };
        map.x_axis.source = memory(0);
        let image = le_core::Image::new(vec![0, 10, 20, 30, 100, 0, 10, 20, 50, 120, 0, 10, 20, 30, 90]);
        let mut form = ReplaceForm { dir: AxisDir::X, index: 3, position: 30., text: "70".into(), worked: None, builds: 0 };
        let mut worked = |map: &MapDef| {
            let mut shown = None;
            for _ in 0..3 {
                shown = Some(form.preview(map, &image).as_ref().map(|r| (r.value, r.maximum)).map_err(String::clone));
            }
            (form.builds, shown.unwrap())
        };
        let (count, first) = worked(&map);
        assert_eq!((count, first.clone().unwrap().0), (1, 70.));
        // The same bytes, read with another factor.
        map.factor = 2.;
        let (count, doubled) = worked(&map);
        assert_eq!((count, doubled.unwrap().1), (2, first.unwrap().1 * 2.));
        // An axis elsewhere no longer has the chosen breakpoint.
        map.x_axis.source = memory(10);
        map.x_axis.backwards = true;
        let (count, moved) = worked(&map);
        assert_eq!(count, 3);
        assert!(moved.unwrap_err().contains("The axis changed"));
    }

    #[test]
    fn moving_a_point_preserves_direction_and_count() {
        assert_eq!(moved(vec![10., 8., 5., 2.], 1, "3").unwrap(), "10 5 3 2");
        assert_eq!(moved(vec![2., 5., 8., 10.], 1, "9").unwrap(), "2 8 9 10");
        assert!(moved(vec![2., 5., 8.], 1, "8").is_err());
        assert!(moved(vec![2., 5., 8.], 1, "NaN").is_err());
    }
}
