//! Project properties window: the name and the vehicle, engine, ECU, client
//! and notes fields the project browser lists (UX-10), on the same tabs as
//! the new-project dialog. Saved to `project.json` and `summary.json`.
//! Below them, read-only: the ECU identification state (pending,
//! unavailable, unknown or matched, ONL-43), the CPU profile (ADR-4), what
//! identification said about imported versions, and queued work for this
//! project, which can be cancelled (ONL-41).

use eframe::egui;
use le_core::index::keys;
use le_core::project::Project;
use le_services::queue::{Queue, Target};
use le_ui::dialog;

use crate::chrome::icon;
use crate::kit::notice;
use crate::project::details::{Details, field_row};

#[derive(Default)]
pub struct PropertiesForm {
    pub open: bool,
    name: String,
    opened_name: String,
    opened_values: std::collections::BTreeMap<&'static str, String>,
    details: Details,
    problem: Option<String>,
    identities: Option<Result<std::collections::BTreeMap<String, crate::services::ident::VersionIdentity>, String>>,
}

pub enum Outcome {
    Nothing,
    /// Saved; the project's summary changed.
    Saved,
}

impl PropertiesForm {
    pub(crate) fn has_pending_changes(&self) -> bool {
        self.open && (self.name != self.opened_name || self.details.values != self.opened_values)
    }

    pub(crate) fn refresh_identities(&mut self) {
        self.identities = None;
    }

    /// Open the window filled from `project`.
    pub fn start(&mut self, project: &Project) {
        self.name = project.manifest().name.clone();
        self.details = Details::from_properties(&project.manifest().properties);
        self.opened_name.clone_from(&self.name);
        self.opened_values.clone_from(&self.details.values);
        self.refresh_identities();
        self.problem = None;
        self.open = true;
    }

    pub fn show(
        &mut self,
        ctx: &egui::Context,
        project: &mut Project,
        queue: &mut Queue,
        gate_open: bool,
        means: &crate::services::ident::Means,
    ) -> Outcome {
        if !self.open {
            return Outcome::Nothing;
        }
        let writable = project.is_writable();
        let mut open = true;
        let mut save = false;
        let mut cancel = false;
        let size = egui::vec2(640.0, 560.0).min(ctx.content_rect().size() - egui::vec2(24.0, 24.0));
        dialog::window(ctx, "Project properties").open(&mut open).collapsible(false).resizable(false).fixed_size(size).show(ctx, |ui| {
            if !writable {
                notice(ui, icon::INFO, crate::theme::pal().warning(), "This project is open read-only.");
            }
            let reserve = if self.problem.is_some() { 132.0 } else { 62.0 };
            let height = (ui.available_height() - reserve).max(80.0);
            egui::ScrollArea::vertical()
                .id_salt("project-properties")
                .min_scrolled_height(height)
                .max_height(height)
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    ui.add_enabled_ui(writable, |ui| {
                        field_row(ui, "Project name", |ui, id| {
                            ui.add(egui::TextEdit::singleline(&mut self.name).desired_width(f32::INFINITY)).labelled_by(id);
                        });
                    });
                    ui.add_space(8.0);
                    self.details.show(ui, "properties", writable);
                    ui.add_space(8.0);
                    let answers = self.identities.get_or_insert_with(|| crate::services::ident::version_identities(project));
                    identification(ui, project, queue, gate_open, means, answers.as_ref());
                });
            if let Some(p) = &self.problem {
                notice(ui, icon::WARNING, ui.visuals().error_fg_color, p);
            }
            dialog::actions(ui, |ui| {
                cancel = dialog::secondary(ui, "Cancel", true).clicked();
                // A value an own field does not take is named under the fields.
                save = dialog::primary(ui, "Save", writable && self.details.problem().is_none()).clicked();
            });
        });
        if !open || cancel {
            self.open = false;
            return Outcome::Nothing;
        }
        if !save {
            return Outcome::Nothing;
        }
        match self.apply(project) {
            Ok(changed) => {
                self.open = false;
                if changed { Outcome::Saved } else { Outcome::Nothing }
            }
            Err(e) => {
                self.problem = Some(format!("Not saved: {e}"));
                Outcome::Nothing
            }
        }
    }

    /// Write what changed. Returns whether anything did.
    fn apply(&self, project: &mut Project) -> Result<bool, String> {
        // Another open version may have saved while this form was being edited.
        // Merge disjoint changes and flag conflicts before writing anything.
        let current = project.manifest();
        let conflict = "These properties changed in another window. Reopen Project properties to review the latest values.";
        let rename = !self.name.trim().is_empty() && self.name != self.opened_name && self.name.trim() != current.name;
        if rename && self.opened_name != current.name {
            return Err(conflict.into());
        }
        let mut changes = std::collections::BTreeMap::new();
        let live = Details::from_properties(&current.properties);
        for (&key, value) in &self.details.values {
            if self.opened_values.get(key) == Some(value) || live.values.get(key) == Some(value) {
                continue;
            }
            if live.values.get(key) != self.opened_values.get(key) {
                return Err(conflict.into());
            }
            changes.insert(key.to_owned(), value.clone());
        }
        if rename {
            project.set_name(self.name.trim()).map_err(|e| e.to_string())?;
        }
        if !changes.is_empty() {
            project.set_properties(&changes).map_err(|e| e.to_string())?;
        }
        Ok(rename || !changes.is_empty())
    }
}

/// The identification state, CPU profile, version answers and queued work.
fn identification(
    ui: &mut egui::Ui,
    project: &Project,
    queue: &mut Queue,
    gate_open: bool,
    means: &crate::services::ident::Means,
    answers: Result<&std::collections::BTreeMap<String, crate::services::ident::VersionIdentity>, &String>,
) {
    let amber = crate::theme::pal().warning();
    ui.separator();
    let status = crate::services::ident::Status::of_with(project, queue, gate_open, means);
    field_row(ui, "ECU identification", |ui, _| {
        let ink = if status.is_waiting() { amber } else { crate::theme::pal().ink };
        ui.add(egui::Label::new(egui::RichText::new(status.label()).color(ink)).wrap());
    });
    field_row(ui, "CPU profile", |ui, _| {
        let text = match &project.manifest().cpu_profile {
            Some(cpu) => crate::services::ident::describe_cpu(cpu),
            None => match project.manifest().properties.get(keys::PROCESSOR) {
                Some(p) => format!("not set; processor {p} has no known byte order"),
                None => "not set".to_string(),
            },
        };
        ui.add(egui::Label::new(text).wrap());
    });
    match answers {
        Err(why) => field_row(ui, "Version identification", |ui, _| {
            ui.add(egui::Label::new(egui::RichText::new(why).color(amber)).wrap());
        }),
        Ok(saved) => {
            for v in &project.versions().versions {
                let Some(vi) = saved.get(&v.version_id) else { continue };
                field_row(ui, &format!("Version \u{201c}{}\u{201d}", v.name), |ui, _| {
                    let text = match &vi.different_ecu {
                        Some(m) => egui::RichText::new(m).color(amber),
                        None => egui::RichText::new(crate::services::ident::describe(&vi.outcome)),
                    };
                    ui.add(egui::Label::new(text).wrap());
                });
            }
        }
    }
    let mut cancel = None;
    for e in queue.for_project(&project.manifest().project_id).filter(|e| e.project_root == project.root()) {
        ui.horizontal_wrapped(|ui| {
            let what: Vec<String> = e
                .targets
                .iter()
                .map(|t| match t {
                    Target::Project => "the project's ECU".to_string(),
                    Target::Version { version_id } => {
                        let name = project.versions().version(version_id).map_or(version_id.as_str(), |v| v.name.as_str());
                        format!("version \u{201c}{name}\u{201d}")
                    }
                })
                .collect();
            let state = if queue.is_sending(&e.key()) {
                "sending now".to_string()
            } else {
                match &e.last_error {
                    Some(why) => format!("{} attempt(s), last: {why}", e.attempts),
                    None => "waiting for the service".to_string(),
                }
            };
            ui.label(format!("Queued: identify {} ({state})", what.join(", ")));
            if ui.small_button("Cancel").on_hover_text("Remove from the queue; nothing more is sent for it").clicked() {
                cancel = Some(e.key());
            }
        });
    }
    if let Some(key) = cancel {
        queue.cancel(&key);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use le_core::index::keys;

    #[test]
    fn render_project_fields_with_independent_scrolling() {
        use egui_kittest::kittest::Queryable;

        let dir = tempfile::tempdir().unwrap();
        let mut project = Project::create(&dir.path().join("golf.ltproj"), "Golf GTD", vec![0; 16]).unwrap();
        project.set_property(keys::ECU_MAKER, "Bosch").unwrap();
        project.set_property(keys::ECU_MODEL, "EDC17C64").unwrap();
        project.set_property(keys::ECU_SOFTWARE, "1037359462").unwrap();
        let mut form = PropertiesForm::default();
        form.start(&project);
        let mut h = egui_kittest::Harness::builder().with_size([680., 460.]).with_context_setup(crate::theme::apply).build_ui_state(
            |ui, (form, p, queue): &mut (PropertiesForm, Project, Queue)| {
                form.show(ui.ctx(), p, queue, false, &crate::services::ident::Means::Nothing);
            },
            (form, project, Queue::in_memory()),
        );
        h.run();
        h.get_by_label("ECU").click();
        h.run();
        let save = h.get_by_label("Save").rect();
        assert!(save.bottom() < 460.0);
        h.get_by_label("Processor").scroll_to_me();
        h.run();
        assert_eq!(h.get_by_label("Save").rect(), save);
        #[cfg(feature = "render-tests")]
        if let Some(dir) = std::env::var_os("LT_RENDER_DIR") {
            h.set_size(egui::vec2(780., 640.));
            h.run();
            h.get_by_label("Project name").scroll_to_me();
            h.run();
            h.run();
            h.render().unwrap().save(std::path::PathBuf::from(dir).join("project-properties.png")).unwrap();
        }
        h.get_by_label("Cancel").click();
        h.run();
        assert!(!h.state().0.open);
    }

    #[test]
    fn a_stale_form_does_not_overwrite_another_editors_fields() {
        let dir = tempfile::tempdir().unwrap();
        let mut p = Project::create(&dir.path().join("P.ltproj"), "Car", vec![0; 16]).unwrap();
        let mut form = PropertiesForm::default();
        form.start(&p);
        *form.details.values.get_mut(keys::MAKE).unwrap() = "VW".into();
        p.set_property(keys::ENGINE_CODE, "Test").unwrap();
        assert!(form.apply(&mut p).unwrap());
        assert_eq!(p.manifest().properties[keys::ENGINE_CODE], "Test");
        form.start(&p);
        *form.details.values.get_mut(keys::MAKE).unwrap() = "Volkswagen".into();
        p.set_property(keys::MAKE, "Other").unwrap();
        assert!(form.apply(&mut p).is_err());
        assert_eq!(p.manifest().properties[keys::MAKE], "Other");
    }

    #[test]
    fn an_own_field_this_computer_does_not_know_is_shown_and_kept() {
        use egui_kittest::kittest::Queryable;
        use le_core::index::own::{Kind, OwnFields};

        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("P.ltproj");
        let mut project = Project::create(&path, "Car", vec![0; 16]).unwrap();
        // Filled in on another computer: this one has no field called "Dyno date".
        project.set_property("own.Dyno date", "2026-03-09").unwrap();
        project.set_property("own.Paid", "Yes").unwrap();
        let mut form = PropertiesForm::default();
        form.start(&project);
        assert_eq!(form.details.get("own.Dyno date"), "2026-03-09");
        let mut h = egui_kittest::Harness::builder().with_size([680., 460.]).with_context_setup(crate::theme::apply).build_ui_state(
            |ui, (form, p, queue): &mut (PropertiesForm, Project, Queue)| {
                form.show(ui.ctx(), p, queue, false, &crate::services::ident::Means::Nothing);
            },
            (form, project, Queue::in_memory()),
        );
        let mut defined = OwnFields::default();
        defined.add("Paid", Kind::YesNo).unwrap();
        defined.add("Power run", Kind::Number).unwrap();
        crate::project::own_fields::install(&h.ctx, defined);
        h.run();
        h.get_by_label("Own fields").click();
        h.run();
        // The user's fields first, then the one the project brought, as text.
        for label in ["Paid", "Power run", "Dyno date"] {
            h.get_by_label(label);
        }
        assert!(!h.state().0.has_pending_changes(), "showing the fields changes nothing");
        h.get_by_label("No").click();
        h.run();
        h.get_by_label("Save").click();
        h.run();
        assert!(!h.state().0.open);
        let reopened = Project::open_read_only(&path).unwrap();
        let stored = &reopened.manifest().properties;
        assert_eq!(stored["own.Paid"], "No");
        assert_eq!(stored["own.Dyno date"], "2026-03-09");
        assert!(!stored.contains_key("own.Power run"), "an empty field is not stored");
    }

    #[test]
    fn saves_only_what_changed() {
        let n = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
        let dir = std::env::temp_dir().join(format!("lt-props-test-{}-{n}", std::process::id()));
        let mut p = Project::create(&dir.join("P.ltproj"), "Old", vec![0; 16]).unwrap();
        let mut form = PropertiesForm::default();
        form.start(&p);
        assert!(!form.apply(&mut p).unwrap(), "nothing changed, nothing written");
        form.name = "  New name ".into();
        *form.details.values.get_mut(keys::ENGINE_CODE).unwrap() = " CUNA ".into();
        assert!(form.apply(&mut p).unwrap());
        assert_eq!(p.manifest().name, "New name");
        assert_eq!(p.manifest().properties[keys::ENGINE_CODE], "CUNA");
        assert_eq!(p.manifest().properties.len(), 1, "empty fields are not stored");
        drop(p);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
