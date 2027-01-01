//! "Create several maps…": a run of maps with one map's layout, previewed
//! before they are saved as one undo step.
use super::*;
use le_core::maps::properties::Overlaps;
use le_core::maps::run::{MAX_RUN, NUMBER, Run};

/// The new maps, each with what is wrong with it and what to look at.
struct Line {
    map: MapDef,
    error: Option<String>,
    overlap: Option<String>,
}

pub(super) struct Creator {
    pack_id: String,
    from: MapDef,
    run: Run,
    /// The spacing as typed, in hex.
    spacing: String,
    lines: Option<Result<Vec<Line>, String>>,
}

/// The pack with the run in it, and what to select once it is saved.
pub(super) struct Created {
    pub label: String,
    pub pack: Pack,
    pub cells: Vec<std::ops::Range<usize>>,
    pub first: String,
}

impl Creator {
    pub fn new(pack_id: &str, map: &MapDef) -> Self {
        let run = Run::after(map);
        Creator { pack_id: pack_id.into(), from: map.clone(), spacing: format!("{:X}", run.spacing), run, lines: None }
    }

    #[cfg(test)]
    pub fn set_count(&mut self, count: usize) {
        (self.run.count, self.lines) = (count, None);
    }

    fn plan(&self, packs: Packs<'_>, len: usize) -> Result<Vec<Line>, String> {
        let spacing = crate::maps_ui::props::parse_hex(&self.spacing).map_err(|e| format!("Spacing: {e}"))?;
        let made = Run { spacing, ..self.run.clone() }.build(&self.from)?;
        // Maps that do not fit are left out here: they are refused anyway.
        let errors: Vec<_> = made.iter().map(|m| m.validate(len).err()).collect();
        let overlaps: Vec<_> = {
            let fitting = made.iter().zip(&errors).filter(|(_, e)| e.is_none()).map(|(m, _)| m);
            let all = Overlaps::new(packs.iter().filter(|(_, on)| *on).flat_map(|(p, _)| p.maps.iter()).chain(fitting));
            made.iter()
                .zip(&errors)
                .map(|(m, error)| {
                    if error.is_some() {
                        return None;
                    }
                    let found = all.with(m);
                    let (other, range) = found.first()?;
                    let more = if found.len() > 1 { format!(" and {} more", found.len() - 1) } else { String::new() };
                    Some(format!("overlaps {} at {:X}–{:X}{more}", other.name, range.start, range.end - 1))
                })
                .collect()
        };
        Ok(made.into_iter().zip(errors).zip(overlaps).map(|((map, error), overlap)| Line { map, error, overlap }).collect())
    }

    pub fn show(&mut self, ctx: &egui::Context, open: &mut bool, packs: Packs<'_>, grid: &HexGrid) -> Option<Created> {
        let lines = self.lines.take().unwrap_or_else(|| self.plan(packs, grid.image.len()));
        let (mut changed, mut cancel, mut create) = (false, false, false);
        dialog::window(ctx, "Create several maps").open(open).default_width(560.).show(ctx, |ui| {
            ui.label(format!("Like {} at {:X}, {}", self.from.name, self.from.address, self.from.size_text()));
            egui::Grid::new("create-run").num_columns(2).spacing([12., 5.]).show(ui, |ui| {
                let l = ui.label("New maps");
                changed |= ui.add(crate::spin::Spin::new(&mut self.run.count).range(1..=MAX_RUN)).labelled_by(l.id).changed();
                ui.end_row();
                let l = ui.label("Spacing (hex)");
                ui.horizontal(|ui| {
                    changed |= ui
                        .add(egui::TextEdit::singleline(&mut self.spacing).desired_width(90.).font(egui::TextStyle::Monospace))
                        .labelled_by(l.id)
                        .on_hover_text("Bytes from the start of one map to the start of the next")
                        .changed();
                    let next = format!("{:X}", self.from.next_address() - self.from.address);
                    if self.spacing.trim() != next && ui.small_button("One after the other").clicked() {
                        self.spacing = next;
                        changed = true;
                    }
                });
                ui.end_row();
                let l = ui.label("Name");
                changed |= ui
                    .add(egui::TextEdit::singleline(&mut self.run.pattern).desired_width(260.))
                    .labelled_by(l.id)
                    .on_hover_text(format!("{NUMBER} stands for the number"))
                    .changed();
                ui.end_row();
                let l = ui.label("First number");
                changed |= ui
                    .add(egui::TextEdit::singleline(&mut self.run.start).desired_width(60.))
                    .labelled_by(l.id)
                    .on_hover_text("Leading zeros are kept: 01 gives 01, 02, 03")
                    .changed();
                ui.end_row();
                let l = ui.label("Folder");
                changed |= ui.add(egui::TextEdit::singleline(&mut self.run.folder).desired_width(260.)).labelled_by(l.id).changed();
                ui.end_row();
            });
            ui.weak("Axes read from the file stay where they are, shared by all the maps.");
            ui.separator();
            let warning = crate::theme::pal().warning();
            match &lines {
                Err(e) => {
                    ui.colored_label(warning, e);
                }
                Ok(lines) => {
                    egui::ScrollArea::vertical().max_height(280.).auto_shrink([false, true]).show(ui, |ui| {
                        egui::Grid::new("create-run-preview").num_columns(3).striped(true).spacing([12., 4.]).show(ui, |ui| {
                            for line in lines {
                                ui.monospace(format!("{:X}", line.map.address));
                                ui.label(&line.map.name);
                                if let Some(e) = &line.error {
                                    ui.colored_label(ui.visuals().error_fg_color, e);
                                } else if let Some(o) = &line.overlap {
                                    ui.colored_label(warning, o);
                                } else {
                                    ui.label("");
                                }
                                ui.end_row();
                            }
                        });
                    });
                    let bad = lines.iter().filter(|l| l.error.is_some()).count();
                    if bad > 0 {
                        ui.colored_label(
                            warning,
                            format!("{bad} of {} cannot be created. Make fewer maps or change the spacing.", lines.len()),
                        );
                    }
                }
            }
            dialog::actions(ui, |ui| {
                cancel = dialog::secondary(ui, "Cancel", true).clicked();
                let ready = !changed && lines.as_ref().is_ok_and(|l| l.iter().all(|l| l.error.is_none()));
                let count = self.run.count;
                create = dialog::primary(ui, &format!("Create {count} {}", if count == 1 { "map" } else { "maps" }), ready).clicked();
            });
        });
        *open &= !cancel;
        let created = create.then(|| self.created(packs, lines.as_deref().unwrap_or_default())).flatten();
        if !changed {
            self.lines = Some(lines);
        }
        created
    }

    fn created(&self, packs: Packs<'_>, lines: &[Line]) -> Option<Created> {
        let mut pack = packs.iter().find(|(p, _)| p.pack_id == self.pack_id && !p.is_source())?.0.clone();
        let at = pack.maps.iter().position(|m| m.map_id == self.from.map_id)? + 1;
        pack.maps.splice(at..at, lines.iter().map(|l| l.map.clone()));
        Some(Created {
            label: format!("create {} maps like {}", lines.len(), self.from.name),
            pack,
            cells: lines.iter().flat_map(|l| l.map.cell_ranges()).collect(),
            first: lines.first()?.map.map_id.clone(),
        })
    }
}
