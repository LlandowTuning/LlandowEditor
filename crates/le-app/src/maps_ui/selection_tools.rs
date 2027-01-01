//! Actions on the operator's selection of existing maps. Persistent groups
//! use stable pack/map IDs. Transient dialogs are tied to a pack generation.
use super::*;
use crate::app::document::DocumentStamp;
use crate::maps_ui::list::MapIndex;
pub(in crate::maps_ui) use labels::{LabelCommand, pack_menu};
use le_core::maps::batch::Preview;
use le_ui::dialog;
use std::collections::BTreeSet;
mod banks;
pub(super) use banks::Kept;
mod copied;
mod joins;
mod labels;
mod learned;
mod naming;
mod properties;
mod result;
mod run;
mod states;

type Packs<'a> = &'a [(&'a Pack, bool)];

fn map(packs: Packs<'_>, (pi, mi): MapIndex) -> MapDef {
    packs[pi].0.with_table(&packs[pi].0.maps[mi])
}

#[derive(Default)]
pub(super) struct Tools {
    groups: banks::Groups,
    /// Whether the project has saved joins, for the toolbar.
    joins: joins::Known,
    panel: Option<Panel>,
    generation: u64,
    notice: Option<String>,
    /// Properties copied from a map, kept until others are copied.
    copied: Option<copied::Copied>,
    /// The naming rules file, where it is not the one in the settings folder.
    label_file: Option<std::path::PathBuf>,
}

enum Panel {
    States(states::Editor),
    Sequence(Box<states::sequence::Editor>),
    Banks(banks::Editor),
    Properties(properties::Editor),
    CopyProperties(copied::Copier),
    PasteProperties(copied::Paster),
    Run(Box<run::Creator>),
    Result(result::View),
    Labels(Box<naming::Dialog>),
    Join(Box<joins::Maker>),
    Joined(joins::List),
}

impl Tools {
    pub fn open(&self) -> bool {
        self.panel.is_some()
    }

    pub fn toolbar(&mut self, ui: &mut Ui, project: &Project, grid: &HexGrid, selection: &BTreeSet<MapIndex>, packs: Packs<'_>) {
        self.groups.refresh(project, grid, packs);
        if self.panel.is_some() && self.generation != project.pack_generation() {
            self.panel = None;
            self.notice = Some("Definitions changed. Select the maps again.".into());
        }
        let joined = self.joins.any(project);
        if selection.is_empty() && !self.groups.has_groups() && !joined && self.notice.is_none() {
            return;
        }
        let keys = || selection.iter().copied().collect::<Vec<_>>();
        ui.horizontal_wrapped(|ui| {
            if !selection.is_empty() && project.is_writable() && ui.button("Edit properties…").clicked() {
                self.panel = Some(Panel::Properties(properties::Editor::new(keys())));
                self.generation = project.pack_generation();
            }
            if !selection.is_empty() && project.is_writable() {
                self.label_buttons(ui, project, keys());
            }
            if !selection.is_empty()
                && project.is_writable()
                && let Some(copied) = &self.copied
                && ui.button("Paste properties…").on_hover_text(copied.summary()).clicked()
            {
                self.panel = Some(Panel::PasteProperties(copied::Paster::new(copied.clone(), keys())));
                self.generation = project.pack_generation();
            }
            if !selection.is_empty() && ui.button("Named states…").clicked() {
                match states::Editor::new(keys(), project, grid) {
                    Ok(editor) => {
                        self.panel = Some(Panel::States(editor));
                        self.generation = project.pack_generation();
                    }
                    Err(e) => self.notice = Some(e),
                }
            }
            if !selection.is_empty() && ui.button("Edit sequences…").clicked() {
                match states::sequence::Editor::new(keys(), project, grid) {
                    Ok(editor) => {
                        self.panel = Some(Panel::Sequence(Box::new(editor)));
                        self.generation = project.pack_generation();
                    }
                    Err(e) => self.notice = Some(e),
                }
            }
            if selection.len() == 2 && ui.button("Base + trim…").on_hover_text("View a sum or product without writing the image").clicked()
            {
                self.panel = Some(Panel::Result(result::View::new(keys())));
                self.generation = project.pack_generation();
            }
            if selection.len() >= 2
                && ui.button("Join as one table…").on_hover_text("Show and edit the selected maps as one table").clicked()
            {
                self.panel = Some(Panel::Join(Box::new(joins::Maker::new(keys(), project, packs))));
                self.generation = project.pack_generation();
            }
            if joined && ui.button("Joined maps…").on_hover_text("Open, rename or forget the joins saved with this project").clicked() {
                self.panel = Some(Panel::Joined(joins::List::new(project)));
                self.generation = project.pack_generation();
            }
            if selection.len() >= 2 || self.groups.has_groups() {
                let label = if self.groups.alerts == 0 {
                    "Bank groups…".to_owned()
                } else {
                    format!("Bank groups · {} warning{}…", self.groups.alerts, if self.groups.alerts == 1 { "" } else { "s" })
                };
                if ui.button(label).on_hover_text("Save approved members and review differences").clicked() {
                    self.panel = Some(Panel::Banks(banks::Editor::new(keys())));
                    self.generation = project.pack_generation();
                }
            }
            if let Some(msg) = &self.notice {
                ui.label(msg);
                if ui.small_button("Dismiss").clicked() {
                    self.notice = None;
                }
            }
        });
    }

    /// Copy one map's properties, or paste the copied ones onto it (or onto
    /// the whole selection when it is part of one).
    pub fn menu(&mut self, ui: &mut Ui, key: MapIndex, selection: &BTreeSet<MapIndex>, project: &Project, writable: bool) {
        self.label_map_menu(ui, key, project);
        if ui.button("Copy properties…").on_hover_text("Pick properties of this map to paste onto other maps").clicked() {
            let Some((pack, _)) = project.pack_list().nth(key.0) else { return };
            self.panel = Some(Panel::CopyProperties(copied::Copier::new(pack, &pack.maps[key.1], self.copied.as_ref())));
            self.generation = project.pack_generation();
        }
        if writable
            && let Some(copied) = &self.copied
            && ui.button("Paste properties…").on_hover_text(copied.summary()).clicked()
        {
            let keys = if selection.contains(&key) { selection.iter().copied().collect() } else { vec![key] };
            self.panel = Some(Panel::PasteProperties(copied::Paster::new(copied.clone(), keys)));
            self.generation = project.pack_generation();
        }
    }
}

impl Tools {
    /// Read the bank groups for the open map windows, which need them also
    /// while the map list is hidden.
    pub fn reload_groups(&mut self, project: &Project) {
        self.groups.reload(project);
    }

    /// Changes whenever the bank groups do.
    pub fn groups_revision(&self) -> u64 {
        self.groups.revision()
    }

    /// The groups kept in step that hold this map.
    pub fn kept_in_step(&self, pack_id: &str, map_id: &str) -> Vec<Kept> {
        self.groups.kept(pack_id, map_id)
    }

    /// The first bank group that holds this map: its name and every member
    /// as a pack ID and a map ID, the source first.
    pub fn group_of(&self, pack_id: &str, map_id: &str) -> Option<(&str, Vec<(String, String)>)> {
        self.groups.holding(pack_id, map_id)
    }

    /// Whether a bank group holds this map.
    pub fn in_group(&self, pack_id: &str, map_id: &str) -> bool {
        self.groups.holds(pack_id, map_id)
    }
}

impl Tools {
    /// Open "Create several maps…" on a map that can be copied in its own pack.
    pub fn create_run(&mut self, project: &Project, pack_id: &str, map_id: &str) {
        let Some(map) = project.pack(pack_id).filter(|p| !p.is_source()).and_then(|p| p.map(map_id)) else { return };
        if map.element_id != element_of(project) {
            self.notice = Some(format!("{} belongs to another memory. Show that memory first.", map.name));
            return;
        }
        self.panel = Some(Panel::Run(Box::new(run::Creator::new(pack_id, map))));
        self.generation = project.pack_generation();
    }
}

#[cfg(test)]
impl MapsUi {
    pub(super) fn set_run_count(&mut self, count: usize) {
        let Some(Panel::Run(creator)) = &mut self.selection_tools.panel else { panic!("no run is open") };
        creator.set_count(count);
    }
}

impl MapsUi {
    pub(crate) fn saved_sequences(p: &Project, g: &HexGrid) -> Result<Vec<crate::maps_ui::SavedSequence>, String> {
        states::sequence::Editor::options(p, g)
    }

    pub(crate) fn review_sequence(&mut self, digest: &str, p: &Project, g: &HexGrid) -> Result<(), String> {
        if self.has_pending_map_operation() {
            return Err("Finish the active map review first.".into());
        }
        let editor = states::sequence::Editor::pinned(digest, p, g, &self.checksum_registry)?;
        self.selection_tools.panel = Some(Panel::Sequence(Box::new(editor)));
        self.selection_tools.generation = p.pack_generation();
        Ok(())
    }

    pub(super) fn selection_windows(&mut self, ctx: &egui::Context, project: &mut Project, grid: &mut HexGrid) {
        let tools = &mut self.selection_tools;
        let Some(mut panel) = tools.panel.take() else { return };
        let store = tools.label_file();
        if tools.generation != project.pack_generation() {
            tools.notice = Some("Definitions changed. Select the maps again.".into());
            return;
        }
        let packs: Vec<_> = project.pack_list().collect();
        let mut open = true;
        match &mut panel {
            Panel::Sequence(editor) => editor.show(ctx, &mut open, project, grid, &self.checksum_registry),
            Panel::States(editor) => editor.show(ctx, &mut open, project, grid, &self.checksum_registry),
            Panel::Properties(editor) => {
                if let Some(changes) = editor.show(ctx, &mut open, &packs, project, grid) {
                    let success = self.change_packs(project, "Edit selected map properties", changes);
                    if !success {
                        self.selection_tools.panel = Some(panel);
                    }
                    return;
                }
            }
            Panel::CopyProperties(copier) => {
                if let Some(copied) = copier.show(ctx, &mut open) {
                    tools.notice = Some(format!("Copied {}. Select maps and choose Paste properties…", copied.summary()));
                    tools.copied = Some(copied);
                    return;
                }
            }
            Panel::PasteProperties(paster) => {
                if let Some((label, changes)) = paster.show(ctx, &mut open, &packs, project, grid) {
                    if !self.change_packs(project, &label, changes) {
                        self.selection_tools.panel = Some(panel);
                    }
                    return;
                }
            }
            Panel::Run(creator) => {
                if let Some(run::Created { label, pack, cells, first }) = creator.show(ctx, &mut open, &packs, grid) {
                    let id = pack.pack_id.clone();
                    if self.change_packs(project, &label, vec![(id.clone(), Some(pack))]) {
                        grid.select_ranges(cells);
                        self.pick(project, &id, &first);
                    } else {
                        self.selection_tools.panel = Some(panel);
                    }
                    return;
                }
            }
            Panel::Result(view) => view.show(ctx, &mut open, &packs, grid),
            Panel::Labels(window) => match window.show(ctx, &mut open, &store, &packs, project, grid) {
                naming::Outcome::Stay => {}
                naming::Outcome::Show(next) => **window = *next,
                naming::Outcome::Apply(label, changes) => {
                    if !self.change_packs(project, &label, changes) {
                        self.selection_tools.panel = Some(panel);
                    }
                    return;
                }
                naming::Outcome::Done(message) => {
                    tools.notice = Some(message);
                    return;
                }
            },
            Panel::Join(maker) => {
                if let Some(record) = maker.show(ctx, &mut open, &packs, project, grid) {
                    // It may have been saved: the toolbar looks again.
                    tools.joins.forget();
                    self.open_joined(record);
                    return;
                }
            }
            Panel::Joined(list) => {
                let record = list.show(ctx, &mut open, &packs, project, grid);
                if std::mem::take(&mut list.changed) {
                    tools.joins.forget();
                }
                if let Some(record) = record {
                    self.open_joined(record);
                    return;
                }
            }
            Panel::Banks(editor) => {
                tools.groups.refresh(project, grid, &packs);
                if let Some((source, members)) = editor.show(ctx, &mut open, &mut tools.groups, &packs, project, grid) {
                    self.batch.sync_group(source, members, project, grid);
                    return;
                }
            }
        }
        if open {
            tools.panel = Some(panel);
        }
    }
}
