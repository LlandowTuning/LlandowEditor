//! Selected WebAssembly plugin. The command and permission forms share the
//! same state whether opened from the manager, gallery or a plugin ribbon.
use super::*;
use crate::{chrome::icon, kit};

impl PluginsWindow {
    pub(super) fn module_ui(&mut self, ui: &mut egui::Ui, grid: Option<&HexGrid>, project: Option<&Project>) {
        let Some(f) = self.manager.found.get(self.picked).cloned() else { return };
        let manifest = match &f.manifest {
            Ok(m) => m.clone(),
            Err(e) => {
                ui.colored_label(ui.visuals().error_fg_color, format!("Cannot be used: {e}"));
                return;
            }
        };
        if !manifest.description.is_empty() {
            ui.label(&manifest.description);
        }
        if le_ext::package::is_package(&f.folder) && ui.link("Remove package…").clicked() {
            self.package = Some(packages::Action::Remove(Box::new(f.clone())));
        }
        if manifest.connection.is_some() {
            let message = if self.manager.connections.matches(&f) {
                "Restart the editor to activate this connection and review its permissions."
            } else {
                "This editor does not recognise this connection package. It cannot start or access an account."
            };
            kit::notice(ui, icon::INFO, crate::theme::pal().accent, message);
            return;
        }
        if self.manager.checking.contains(&f.hash) {
            // A label, not a spinner: the result asks for a repaint when it is ready.
            ui.label("Checking this plugin… You can enable it once the check is done.");
            return;
        }
        if let Some(Err(e)) = self.manager.loaded.get(&f.hash) {
            ui.colored_label(ui.visuals().error_fg_color, format!("Refused: {e}"));
            return;
        }
        for note in [le_ext::compat::plugin(&manifest).message().map(str::to_string), le_ext::compat::editor_note(&manifest, crate::BUILD)]
            .into_iter()
            .flatten()
        {
            ui.label(RichText::new(note).small().weak());
        }
        let status = self.manager.grants.status_for(&manifest, &f.hash);
        let enabled = matches!(status, Status::Granted(_));
        if !enabled {
            if status == Status::Changed {
                kit::notice(
                    ui,
                    icon::WARNING,
                    crate::theme::pal().warning(),
                    "The plugin changed or its previous approval was incomplete. Review all permissions before enabling it again.",
                );
            }
            kit::detail_section(ui, Some(icon::CHECK), "Required permissions", |ui| {
                self.permissions_ui(ui, &manifest);
                if kit::command(ui, icon::CHECK, "Enable", true, true).clicked() {
                    self.manager.grants.grant(&manifest, &f.hash, &manifest.requested());
                    self.save_grants(format!("Enabled {}.", manifest.name));
                    self.manager.rebuild_services();
                }
            });
            self.service_summary(ui, &manifest);
            return;
        }
        let mut disable = false;
        ui.horizontal_wrapped(|ui| {
            disable = kit::command(ui, icon::CLOSE, "Disable", false, true).clicked();
            ui.collapsing("Permissions", |ui| self.permissions_ui(ui, &manifest));
        });
        if disable {
            self.manager.grants.revoke(&manifest.id);
            self.stop_account_jobs(&manifest.id);
            self.document.discard_manual(Some(&manifest.id));
            self.save_grants(format!("Disabled {}.", manifest.name));
            self.manager.rebuild_services();
            return;
        }
        self.state_ui(ui, &manifest, &f.hash);
        if manifest.account.is_some() {
            kit::detail_section(ui, Some(icon::PERSON), "Account", |ui| self.account_ui(ui, &manifest, &f.hash));
        }
        if self.state_of(&manifest, &f.hash).is_ready()
            && let Some(grid) = grid.filter(|_| !manifest.commands.is_empty())
        {
            kit::detail_section(ui, Some(icon::GOTO), "Commands", |ui| {
                self.commands_ui(ui, grid, project, &manifest);
            });
        }
        if !manifest.settings.is_empty() {
            kit::detail_section(ui, Some(icon::SETTINGS), "Settings", |ui| self.settings_ui(ui, &manifest));
        }
        self.service_summary(ui, &manifest);
        ui.weak(format!("id {}  ·  interface {}  ·  SHA-256 {}", manifest.id, manifest.interface, &f.hash[..16.min(f.hash.len())]));
    }

    fn service_summary(&self, ui: &mut egui::Ui, manifest: &le_ext::Manifest) {
        let lines = self.providers().plugin_lines(&manifest.id, &self.manager.services_left_out);
        if !lines.is_empty() {
            kit::detail_section(ui, Some(icon::LIST), "Services this plugin provides", |ui| {
                for text in lines {
                    ui.label(text);
                }
            });
        }
    }

    fn permissions_ui(&self, ui: &mut egui::Ui, manifest: &le_ext::Manifest) {
        let requested = manifest.requested();
        if requested.is_empty() {
            ui.weak("No additional permissions required.");
        }
        for capability in requested {
            ui.add(egui::Label::new(capability.describe()).wrap()).on_hover_text(capability.key());
        }
        self.acceptance_ui(ui, manifest);
    }

    fn commands_ui(&mut self, ui: &mut egui::Ui, grid: &HexGrid, project: Option<&Project>, manifest: &le_ext::Manifest) {
        ui.horizontal_wrapped(|ui| {
            ui.label("Command:");
            for c in &manifest.commands {
                if ui
                    .selectable_label(self.command == c.id, &c.title)
                    .on_hover_text(format!("{} ({})", c.description, c.kind.label()))
                    .clicked()
                {
                    self.select_command(c.id.clone());
                }
            }
        });
        if manifest.command(&self.command).is_some_and(|c| c.kind == Kind::Detector) {
            // Run refuses a detector, so its fields would take values that are never used.
            let options = if manifest.settings.is_empty() { "" } else { " Its options are under Settings." };
            ui.add(egui::Label::new(format!("Runs from Maps > Find maps.{options}")).wrap());
            ui.horizontal_wrapped(|ui| self.detector_ui(ui, grid, project));
            return;
        }
        if let Some(c) = manifest.command(&self.command) {
            for p in &c.params {
                ui.horizontal_wrapped(|ui| {
                    let l = ui.label(&p.label);
                    let text = self.params.entry(p.id.clone()).or_default();
                    ui.add(egui::TextEdit::singleline(text).desired_width(120.0)).labelled_by(l.id);
                });
            }
        }
        ui.horizontal_wrapped(|ui| {
            ui.radio_value(&mut self.document.on_selection, false, "Whole file");
            ui.add_enabled_ui(grid.has_selection(), |ui| ui.radio_value(&mut self.document.on_selection, true, "Selection"));
            if self.document.running.as_ref().is_some_and(|r| !r.is_native()) {
                // A label, not a spinner: the result asks for a repaint when it is ready.
                ui.label("Running…");
                if ui.button("Stop").clicked() {
                    self.document.stop();
                }
            } else if self.is_running() {
                ui.add_enabled(false, egui::Button::new("Run")).on_disabled_hover_text("The map detector is running");
            } else if kit::command(ui, icon::GOTO, "Run", true, true).clicked() {
                self.start(ui.ctx(), grid, project);
            }
        });
    }
}
