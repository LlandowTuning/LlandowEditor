use super::*;

impl Library {
    fn selected_projects(&self) -> Vec<PathBuf> {
        let mut paths = self.hits.iter().filter(|h| h.selected).map(|h| h.path.clone()).collect::<Vec<_>>();
        paths.sort();
        paths.dedup();
        paths
    }

    pub(super) fn project_tools(&mut self, ui: &mut egui::Ui) {
        let paths = self.selected_projects();
        let n = paths.len();
        ui.separator();
        self.edit_fields(ui, &paths);
        self.client_tools(ui, &paths);
        ui.horizontal_wrapped(|ui| {
            ui.strong(format!("{n} selected projects"));
            if dialog::secondary(ui, "Review consolidation…", n >= 2)
                .on_hover_text("Compare every memory of each Original and list all distinct saved revisions.")
                .clicked()
            {
                self.start(ui.ctx(), "Checking Originals and saved versions", n, move |progress| {
                    Consolidation::preview(&paths, |i| progress.step(i)).map(Outcome::Consolidation)
                });
            }
            if dialog::secondary(ui, "Update projects…", n >= 1)
                .on_hover_text("Check and update the selected projects in one pass, after a preview.")
                .clicked()
            {
                self.update_ticked(ui.ctx());
            }
        });
    }

    pub(super) fn consolidation_ui(&mut self, ui: &mut egui::Ui) {
        let Some(plan) = self.consolidation.as_ref() else { return };
        let duplicates = plan.revisions().iter().map(|r| r.origins.len() - 1).sum::<usize>();
        ui.heading(format!("{} distinct saved versions · {duplicates} duplicates", plan.revisions().len()));
        ui.label("Original bytes, memory regions and address layouts match in every project.");
        for (i, s) in plan.sources().iter().enumerate() {
            ui.label(format!("{} · {} · {}", i + 1, s.name, s.path.display())).on_hover_text(&s.project_id);
        }
        ui.weak("Creates an independent project with one Original and each distinct revision as a child. Version notes record provenance. Source projects keep their drafts, map packs, checksum settings, attachments, receipts and client fields.");
        egui::ScrollArea::vertical().id_salt("consolidate-preview").max_height(350.).show(ui, |ui| {
            for r in plan.revisions() {
                ui.separator();
                ui.strong(&r.name);
                for (i, origin) in r.origins.iter().enumerate() {
                    let state = if i > 0 {
                        "Duplicate"
                    } else if origin.name != r.name {
                        "Renamed"
                    } else {
                        "Keep"
                    };
                    ui.label(format!(
                        "{state} · project {} · {} · {} · {}",
                        origin.source + 1,
                        origin.name,
                        origin.created,
                        origin.version
                    ));
                }
                for (name, sha) in plan.memories().iter().zip(&r.hashes) {
                    ui.weak(format!("{name} · SHA-256 {sha}"));
                }
            }
        });
        ui.horizontal_wrapped(|ui| {
            if dialog::secondary(ui, "Back", true).clicked() {
                self.consolidation = None;
            }
            if dialog::primary(ui, "Create consolidated project…", self.consolidation.is_some()).clicked()
                && let Some(mut path) = rfd::FileDialog::new()
                    .set_title("Choose a new project folder name")
                    .add_filter("Project folder", &["ltproj"])
                    .set_file_name("Consolidated.ltproj")
                    .save_file()
                && let Some(plan) = self.consolidation.take()
            {
                if path.extension().is_none() {
                    path.set_extension("ltproj");
                }
                let total = plan.revisions().len();
                self.start(ui.ctx(), "Creating and verifying saved versions", total, move |progress| {
                    plan.create(&path, |i| progress.step(i))?;
                    Ok(Outcome::Updated(vec![format!("Created and verified {total} saved versions · {}", path.display())]))
                });
            }
        });
    }
}
