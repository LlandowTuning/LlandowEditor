//! The Patches window: the definition patches of the switched-on packs for the
//! open file, each with where it stands (applied, not applied, partly, bytes
//! differ) and Apply / Remove; and making a new patch from what has changed
//! from the original, in the selection or the whole file; or importing
//! BinToolz `.btp` patch files.
//!
//! Applying or removing is an edit of the file (one step in the hex view's
//! undo history); making or deleting a patch is a change to its pack (one step
//! in the definitions' history), as every other pack change.

use eframe::egui::{self, RichText};
use le_core::maps::{Origin, Pack};
use le_core::patches::{PatchDef, PatchState};
use le_core::project::Project;

use super::{MapsUi, NEW_PACK_NAME, element_of};
use crate::{
    app::document::DocumentStamp,
    compare::protection::{self, Location},
    grid::HexGrid,
};
use le_core::{checksum::Registry, edit::Proposal};

/// "1 run", "2 runs".
fn counted(n: usize, what: &str) -> String {
    format!("{n} {what}{}", if n == 1 { "" } else { "s" })
}

struct Override {
    pack: String,
    patch: PatchDef,
    apply: bool,
    stamp: DocumentStamp,
    generation: u64,
}
impl Override {
    fn capture(p: &Project, g: &HexGrid, pack: &str, patch: &PatchDef, apply: bool) -> Self {
        Self { pack: pack.into(), patch: patch.clone(), apply, stamp: DocumentStamp::capture(g, Some(p)), generation: p.pack_generation() }
    }
    fn valid(&self, p: &Project, g: &HexGrid, pack: &str, patch: &PatchDef, apply: bool) -> bool {
        self.apply == apply
            && self.pack == pack
            && &self.patch == patch
            && self.generation == p.pack_generation()
            && self.stamp.matches(g, Some(p))
    }
}

fn propose(p: &Project, g: &HexGrid, registry: &Registry, patch: &PatchDef, apply: bool, forced: bool) -> Result<Proposal, String> {
    if !p.is_writable() || g.element_index != p.active_index() || p.active_element().element_id != patch.element_id {
        return Err("Choose the patch’s writable memory and review again.".into());
    }
    patch.validate(g.image.data().len())?;
    let storage = Location::new(p, g.element_index).read(registry)?;
    if patch.entries.iter().any(|e| protection::hit(&storage, e.range())) {
        return Err("Patch blocked. A run overlaps checksum storage.".into());
    }
    if apply { patch.propose_apply(&g.image, forced) } else { patch.propose_remove(&g.image, forced) }
}

use le_ui::dialog;

#[derive(Default)]
pub struct PatchesState {
    /// The name for a patch made from the changes.
    pub(super) name: String,
    /// The pack it goes into; the first of the user's when unset.
    pub(super) into: Option<String>,
    /// Only the changes inside the hex selection.
    pub(super) in_selection: bool,
    /// A patch whose bytes differ, waiting for "Apply anyway" or "Remove anyway".
    force: Option<Override>,
    /// What the last action said.
    pub(super) note: Option<(String, bool)>,
}

enum Act {
    Apply(String, String, bool),
    Select(String, String),
    Delete(String, String),
    Make,
    ImportBtp,
}

impl MapsUi {
    pub(super) fn patches_window(&mut self, ctx: &egui::Context, project: &mut Project, grid: &mut HexGrid) {
        if !self.patches_open {
            return;
        }
        let element = element_of(project);
        let list: Vec<(String, String, PatchDef)> = project
            .pack_list()
            .filter(|(_, on)| *on)
            .flat_map(|(p, _)| {
                p.patches.iter().filter(|x| x.element_id == element).map(move |x| (p.pack_id.clone(), p.name.clone(), x.clone()))
            })
            .collect();
        let packs: Vec<(String, String)> = project
            .pack_list()
            .filter(|(p, on)| *on && p.origin == Origin::User)
            .map(|(p, _)| (p.pack_id.clone(), p.name.clone()))
            .collect();
        let st = &mut self.patches;
        if st.into.as_ref().is_some_and(|id| !packs.iter().any(|(p, _)| p == id)) {
            st.into = None;
        }
        if st.force.as_ref().is_some_and(|f| !list.iter().any(|(pack, _, patch)| f.valid(project, grid, pack, patch, f.apply))) {
            st.force = None;
            st.note = Some(("The patch or working file changed. Review the conflict again.".into(), true));
        }
        let has_selection = grid.has_selection();
        let mut act = None;
        let mut open = true;
        dialog::window(ctx, format!("Patches  ·  {}", list.len())).id(egui::Id::unique("patches-window")).open(&mut open).default_size([560.0, 300.0]).show(ctx, |ui| {
            if list.is_empty() {
                ui.label(RichText::new("No patches for this file in the switched-on packs. Make one from your changes below, or import a pack that has some.").weak());
            }
            let height = (ctx.content_rect().height() - 302.).clamp(96., 320.);
            egui::ScrollArea::both().max_height(height).auto_shrink([false, true]).show(ui, |ui| {
                egui::Grid::new("patches").num_columns(4).striped(true).spacing([12.0, 4.0]).show(ui, |ui| {
                    for (pack_id, pack_name, patch) in &list {
                        let state = patch.state(&grid.image);
                        let mut tip = format!("In pack {pack_name}. {} in {}.", counted(patch.size(), "byte"), counted(patch.entries.len(), "run"));
                        if !patch.description.is_empty() {
                            tip = format!("{}\n\n{tip}", patch.description);
                        }
                        ui.label(&patch.name).on_hover_text(tip);
                        let colour = match state {
                            PatchState::Applied => crate::theme::pal().success(),
                            PatchState::Off => ui.visuals().weak_text_color(),
                            _ => ui.visuals().warn_fg_color,
                        };
                        ui.colored_label(colour, state.label());
                        ui.horizontal(|ui| {
                            let forcing = st.force.as_ref().is_some_and(|f| f.valid(project,grid,pack_id,patch,f.apply));
                            let differ = state == PatchState::Other;
                            if forcing {
                                let apply = st.force.as_ref().unwrap().apply;
                                if let Ok(change) = propose(project,grid,&self.checksum_registry,patch,apply,true) {
                                    ui.label(counted(change.patches.len(), "run")).on_hover_ui(|ui| {
                                        for run in change.patches.iter().take(12) {
                                            let n=run.after.len().min(8);
                                            ui.monospace(format!("{:X}  {:02X?} → {:02X?}",run.offset,&run.before[..n],&run.after[..n]));
                                        }
                                    });
                                }
                                if dialog::danger(ui, if apply { "Apply anyway" } else { "Remove anyway" }, true)
                                    .on_hover_text("Write over bytes the patch was not made for")
                                    .clicked()
                                {
                                    act = Some(Act::Apply(pack_id.clone(), patch.patch_id.clone(), apply));
                                }
                                if dialog::secondary(ui, "Cancel", true).clicked() {
                                    st.force = None;
                                }
                            } else {
                                let can_apply = matches!(state, PatchState::Off | PatchState::Partial | PatchState::Other);
                                let can_remove = matches!(state, PatchState::Applied | PatchState::Partial | PatchState::Other);
                                if ui.add_enabled(can_apply, egui::Button::new("Apply")).on_hover_text("Write the patch's bytes (Ctrl+Z undoes it)").clicked() {
                                    if differ {
                                        st.force = Some(Override::capture(project,grid,pack_id,patch,true));
                                    } else {
                                        act = Some(Act::Apply(pack_id.clone(), patch.patch_id.clone(), true));
                                    }
                                }
                                if ui.add_enabled(can_remove, egui::Button::new("Remove")).on_hover_text("Put back the bytes from before the patch").clicked() {
                                    if differ {
                                        st.force = Some(Override::capture(project,grid,pack_id,patch,false));
                                    } else {
                                        act = Some(Act::Apply(pack_id.clone(), patch.patch_id.clone(), false));
                                    }
                                }
                            }
                        });
                        ui.horizontal(|ui| {
                            if ui.small_button("Select").on_hover_text("Select the patch's bytes in the hex view").clicked() {
                                act = Some(Act::Select(pack_id.clone(), patch.patch_id.clone()));
                            }
                            if ui.small_button("Delete").on_hover_text("Take the patch out of its pack (the file is not changed; undo puts it back)").clicked() {
                                act = Some(Act::Delete(pack_id.clone(), patch.patch_id.clone()));
                            }
                        });
                        ui.end_row();
                    }
                });
            });
            ui.separator();
            ui.horizontal_wrapped(|ui| {
                dialog::heading(ui, "New patch from changes");
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.button("Import .btp…").on_hover_text("Choose a converter to review a BinToolz patch").clicked() {
                        act = Some(Act::ImportBtp);
                    }
                });
            });
            ui.horizontal_wrapped(|ui| {
                let label = ui.label("Name");
                let r = ui.add(egui::TextEdit::singleline(&mut st.name).hint_text("Patch name").desired_width(180.0)).labelled_by(label.id);
                if r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                    act = Some(Act::Make);
                }
                ui.label("Pack");
                let shown = st.into.as_ref().and_then(|id| packs.iter().find(|(p, _)| p == id)).or(packs.first()).map_or(format!("a new pack \"{NEW_PACK_NAME}\""), |(_, n)| n.clone());
                let combo = egui::ComboBox::from_id_salt("patch-pack").selected_text(shown).show_ui(ui, |ui| {
                    for (id, name) in &packs {
                        ui.selectable_value(&mut st.into, Some(id.clone()), name);
                    }
                });
                combo.response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::ComboBox, true, "Pack for the patch"));
            });
            ui.horizontal_wrapped(|ui| {
                ui.add_enabled(has_selection, egui::Checkbox::new(&mut st.in_selection, "Only inside the selection"));
                let ready = !st.name.trim().is_empty();
                if dialog::primary(ui, "Make patch", ready).on_hover_text("Every stretch of bytes that differs from the original becomes one run of the patch, with the original bytes kept to check against").clicked() {
                    act = Some(Act::Make);
                }
            });
            if let Some((text, bad)) = &st.note {
                if *bad {
                    crate::kit::notice(ui, crate::chrome::icon::WARNING, ui.visuals().error_fg_color, text);
                } else {
                    ui.label(RichText::new(text).weak());
                }
            }
        });
        self.patches_open = open;
        if !open {
            self.patches.force = None;
        }
        let Some(act) = act else { return };
        let find =
            |project: &Project, pack: &str, id: &str| project.pack(pack).and_then(|p| p.patches.iter().find(|x| x.patch_id == id)).cloned();
        match act {
            Act::Apply(pack, id, apply) => {
                let Some(patch) = find(project, &pack, &id) else { return };
                let forced = self.patches.force.take().is_some_and(|f| f.valid(project, grid, &pack, &patch, apply));
                let p = propose(project, grid, &self.checksum_registry, &patch, apply, forced);
                self.patches.note = Some(match p {
                    Ok(p) if p.is_empty() => ("nothing to change".into(), false),
                    Ok(p) => {
                        let written = p.patches.iter().map(|x| x.after.len()).sum();
                        let text = format!("{}: {} written", p.label, counted(written, "byte"));
                        let before = grid.image.revision();
                        grid.commit(p);
                        if grid.image.revision() == before {
                            (grid.note.clone().unwrap_or_else(|| "No patch bytes written.".into()), true)
                        } else {
                            (text, false)
                        }
                    }
                    Err(e) => (e, true),
                });
            }
            Act::Select(pack, id) => {
                let Some(patch) = find(project, &pack, &id) else { return };
                let ranges: Vec<_> = patch.entries.iter().map(|e| e.range()).collect();
                if let Some(first) = ranges.first() {
                    grid.jump(first.start);
                }
                grid.select_ranges(ranges);
            }
            Act::Delete(pack, id) => {
                let Some(p) = project.pack(&pack) else { return };
                let mut after = p.clone();
                let name = after.patches.iter().find(|x| x.patch_id == id).map(|x| x.name.clone()).unwrap_or_default();
                after.patches.retain(|x| x.patch_id != id);
                self.change_packs(project, &format!("delete patch {name}"), vec![(pack, Some(after))]);
            }
            Act::ImportBtp => {
                if let Some(path) =
                    rfd::FileDialog::new().set_title("Import a BinToolz patch").add_filter("BinToolz patch", &["btp"]).pick_file()
                {
                    self.import_file(&path, Some(project), self.hosted.is_some());
                }
            }
            Act::Make => {
                let st = &mut self.patches;
                let name = st.name.trim().to_string();
                if name.is_empty() {
                    st.note = Some(("give the patch a name".into(), true));
                    return;
                }
                let within = if st.in_selection && has_selection { grid.target_ranges() } else { Vec::new() };
                let patch = match PatchDef::from_changes(&name, &element, &grid.image, &within, 1) {
                    Ok(p) => p,
                    Err(e) => {
                        st.note = Some((e, true));
                        return;
                    }
                };
                let target = st.into.clone().or_else(|| packs.first().map(|(p, _)| p.clone()));
                let mut pack = target.and_then(|id| project.pack(&id).cloned()).unwrap_or_else(|| Pack::new(NEW_PACK_NAME, Origin::User));
                let note = format!(
                    "made patch {name}: {} in {}, in {}",
                    counted(patch.size(), "byte"),
                    counted(patch.entries.len(), "run"),
                    pack.name
                );
                pack.patches.push(patch);
                let id = pack.pack_id.clone();
                if self.change_packs(project, &format!("make patch {name}"), vec![(id, Some(pack))]) {
                    self.patches.note = Some((note, false));
                    self.patches.name.clear();
                }
            }
        }
    }
}

#[cfg(test)]
mod tests;
