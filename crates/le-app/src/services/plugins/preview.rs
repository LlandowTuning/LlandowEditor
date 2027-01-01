//! Shared presentation and acceptance for manual and opening-time proposals.
use super::*;

use le_ext::proposals::Update;
use le_ui::dialog;

impl PluginDocument {
    pub(super) fn results_ui(
        &mut self,
        manager: &PluginManager,
        ui: &mut egui::Ui,
        grid: &mut HexGrid,
        project: Option<&Project>,
    ) -> Option<Definitions> {
        let decision = self.preview.as_mut()?.review_ui(manager, ui, grid, project, false)?;
        self.accept(decision, manager, grid, project)
    }

    /// Check the target again at the mutation boundary. A preview can contain
    /// both an edit and maps, which are reviewed independently.
    pub(super) fn accept(
        &mut self,
        decision: Decision,
        manager: &PluginManager,
        grid: &mut HexGrid,
        project: Option<&Project>,
    ) -> Option<Definitions> {
        let mut preview = self.preview.take()?;
        if matches!(decision, Decision::Reject) {
            return None;
        }
        if let Err(reason) = preview.source.check(manager, grid, project) {
            self.note = Some((false, reason.into()));
            return None;
        }
        if project.is_some_and(|p| !p.is_writable()) {
            self.note = Some((false, "This project is read-only.".into()));
            return None;
        }
        let definitions = match decision {
            Decision::Reject => unreachable!(),
            Decision::ApplyEdit => {
                if let Some(Ok(edit)) = preview.edit.take() {
                    let summary = edit.summary();
                    self.log(format!("  applied: {summary}"));
                    grid.note = Some(summary);
                    grid.commit(edit);
                }
                None
            }
            Decision::AddMaps(pack) => {
                let (before, after, summary) = *pack;
                preview.maps.clear();
                self.log(format!("  {}: {summary}", after.name));
                Some(preview.definitions(before, after, summary))
            }
        };
        if preview.edit.is_some() || !preview.maps.is_empty() {
            self.preview = Some(preview);
        }
        definitions
    }

    pub(super) fn console_ui(&self, ui: &mut egui::Ui) {
        if !self.console.is_empty() {
            ui.separator();
            ui.label("Console");
            egui::ScrollArea::vertical().max_height(120.0).stick_to_bottom(true).show(ui, |ui| {
                for line in &self.console {
                    ui.label(RichText::new(line).monospace().small());
                }
            });
        }
    }
}

impl Preview {
    pub(super) fn review_ui(
        &mut self,
        manager: &PluginManager,
        ui: &mut egui::Ui,
        grid: &HexGrid,
        project: Option<&Project>,
        automatic: bool,
    ) -> Option<Decision> {
        dialog::heading(ui, &format!("Proposed by {}", self.label));
        ui.horizontal_wrapped(|ui| {
            if automatic {
                ui.weak(format!("{} / {}", self.plugin_id, self.command.id));
            }
            ui.weak(format!("{} ({})", self.command.kind.label(), self.stats));
        });

        if let Err(reason) = self.source.check(manager, grid, project) {
            ui.colored_label(ui.visuals().warn_fg_color, reason);
            if !self.maps.is_empty() {
                ui.weak("Detect maps again before adding them.");
            }
            return review_actions(ui, |_| {});
        }
        let writable = project.is_none_or(Project::is_writable);
        if !writable {
            ui.label("This project is read-only.");
        }
        let decision = self.edit_ui(ui, writable);
        if !self.maps.is_empty() || !self.bad.is_empty() {
            if automatic {
                crate::kit::section(ui, "", |ui| self.map_summary(ui));
            } else {
                self.map_summary(ui);
            }
            match project {
                None => {
                    ui.label("Open a project to keep proposed maps.");
                }
                Some(p) if writable && !self.maps.is_empty() => {
                    return self.pack_ui(ui, p, grid.image.len(), automatic).or(decision);
                }
                _ => {}
            }
        }
        review_actions(ui, |_| {}).or(decision)
    }

    fn edit_ui(&self, ui: &mut egui::Ui, writable: bool) -> Option<Decision> {
        let mut decision = None;
        match &self.edit {
            None => {}
            Some(Err(e)) => {
                ui.colored_label(ui.visuals().error_fg_color, format!("The edit cannot be applied: {e}"));
            }
            Some(Ok(edit)) => {
                ui.label(edit.summary());
                for patch in edit.patches.iter().take(PREVIEW_ROWS) {
                    ui.label(
                        RichText::new(format!("{:08X}  {}  →  {}", patch.offset, hex(&patch.before), hex(&patch.after)))
                            .monospace()
                            .small(),
                    );
                }
                if edit.patches.len() > PREVIEW_ROWS {
                    ui.label(format!("… and {} more runs of bytes", edit.patches.len() - PREVIEW_ROWS));
                }
                if dialog::primary(ui, "Apply edit", writable && !edit.is_empty())
                    .on_hover_text("Undo takes back the entire edit")
                    .clicked()
                {
                    decision = Some(Decision::ApplyEdit);
                }
            }
        }

        decision
    }

    fn map_summary(&self, ui: &mut egui::Ui) {
        dialog::heading(ui, &format!("{} map{} proposed", self.maps.len(), if self.maps.len() == 1 { "" } else { "s" }));
        for m in self.maps.iter().take(PREVIEW_ROWS) {
            ui.horizontal_wrapped(|ui| {
                ui.monospace(format!("{:08X}  {}", m.address, m.size_text()));
                ui.label(&m.name);
                if m.rows_reversed {
                    ui.colored_label(crate::theme::pal().accent, "reversed stored rows");
                }
            });
        }
        if self.maps.len() > PREVIEW_ROWS {
            ui.label(format!("… and {} more", self.maps.len() - PREVIEW_ROWS));
        }
        for b in &self.bad {
            ui.colored_label(ui.visuals().warn_fg_color, format!("Left out: {b}"));
        }
    }

    fn pack_ui(&mut self, ui: &mut egui::Ui, project: &Project, len: usize, automatic: bool) -> Option<Decision> {
        // Keep an offer but never carry a checkbox choice across a map edit.
        if self.review_generation.replace(project.pack_generation()).is_some_and(|g| g != project.pack_generation()) {
            self.row_choices.clear();
        }
        let owned = le_ext::proposals::owned_pack(&self.plugin_id, &self.plugin_name, &self.command, project.pack_list().map(|(pk, _)| pk));
        let existed = project.pack(&owned.pack_id).cloned();
        let can_remove = !automatic && self.bad.is_empty();
        let gone = if can_remove { Gone::Remove } else { Gone::Keep };
        let mut update = le_ext::proposals::update(&owned, &self.maps, &self.element, gone);

        if existed.is_some() {
            pack_summary(ui, &owned, &update, can_remove);
        }
        self.row_order_ui(ui, &update);
        let chosen = match update.apply_row_orders(&self.row_choices, len) {
            Ok(n) => n,
            Err(e) => {
                ui.colored_label(ui.visuals().error_fg_color, e);
                return review_actions(ui, |_| {});
            }
        };
        let mut accept = false;
        let removals = can_remove && !update.gone.is_empty();
        let additions = update.added > 0 || chosen > 0;
        if !removals && !additions && update.row_conflicts.is_empty() {
            ui.label(format!("Nothing new for \"{}\".", owned.name));
        }
        let reject = review_actions(ui, |ui| {
            if removals {
                accept = dialog::danger(ui, &format!("Update pack \"{}\"", owned.name), true)
                    .on_hover_text("Apply the selected changes and remove potential maps no longer found")
                    .clicked();
                let label = if chosen == 0 { "Add new only" } else { "Update without removals" };
                if dialog::secondary(ui, label, additions).clicked() {
                    update = le_ext::proposals::update(&owned, &self.maps, &self.element, Gone::Keep);
                    accept = update.apply_row_orders(&self.row_choices, len).is_ok();
                }
            } else if additions {
                let verb = if chosen > 0 { "Update pack" } else { "Add to pack" };
                accept = dialog::primary(ui, &format!("{verb} \"{}\"", owned.name), true)
                    .on_hover_text("Undo takes back the entire change")
                    .clicked();
            }
        });
        if accept {
            let mut summary = update.summary();
            if chosen > 0 {
                summary.push_str(&format!(", {chosen} layouts updated"));
            }

            return Some(Decision::AddMaps(Box::new((existed, update.after, summary))));
        }
        reject
    }

    fn row_order_ui(&mut self, ui: &mut egui::Ui, update: &Update) {
        if !update.row_conflicts.is_empty() {
            ui.colored_label(ui.visuals().warn_fg_color, "Stored row order differs. Tick a map to change how its existing bytes are read and edited. Unticked maps keep their saved layout.");
            egui::ScrollArea::vertical().id_salt("row-conflicts").max_height(140.0).show(ui, |ui| {
                for c in &update.row_conflicts {
                    let mut selected = self.row_choices.contains(&c.map_id);
                    let order = if c.proposed_reversed { "reversed" } else { "normal" };
                    let text = format!("{} at 0x{:X} — use {order} stored rows", c.name, c.address);
                    if ui.checkbox(&mut selected, text).changed() {
                        if selected {
                            self.row_choices.insert(c.map_id.clone());
                        } else {
                            self.row_choices.remove(&c.map_id);
                        }
                    }
                }
            });
        }
    }
}

fn review_actions(ui: &mut egui::Ui, add: impl FnOnce(&mut egui::Ui)) -> Option<Decision> {
    dialog::actions(ui, |ui| {
        let reject = dialog::secondary(ui, "Reject", true).on_hover_text("Discard what the plugin proposed").clicked();
        add(ui);
        reject.then_some(Decision::Reject)
    })
    .inner
}

fn pack_summary(ui: &mut egui::Ui, owned: &Pack, update: &Update, can_remove: bool) {
    ui.label(format!("Against \"{}\": {}.", owned.name, update.summary()));
    if can_remove {
        for g in update.gone.iter().take(PREVIEW_ROWS) {
            ui.label(RichText::new(format!("no longer found: {g}")).monospace().small());
        }
        if update.gone.len() > PREVIEW_ROWS {
            ui.label(format!("… and {} more no longer found", update.gone.len() - PREVIEW_ROWS));
        }
    } else if !update.gone.is_empty() {
        ui.weak("Maps missing from this scan will be kept.");
    }
}

pub(super) enum Decision {
    Reject,
    ApplyEdit,
    /// The pack before (if it existed) and after, and what changed.
    AddMaps(Box<(Option<Pack>, Pack, String)>),
}

fn hex(bytes: &[u8]) -> String {
    let mut s: String = bytes.iter().take(8).map(|b| format!("{b:02X} ")).collect();
    s.pop();
    if bytes.len() > 8 {
        s.push_str(" …");
    }
    s
}
