//! Keep version forms independent of the list selection and of edits in sibling windows.
use super::*;

pub(super) struct SaveVersion {
    pub(super) name: String,
    pub(super) notes: String,
    problem: Option<String>,
}

impl SaveVersion {
    pub(super) fn new(number: usize) -> Self {
        Self { name: format!("Version {number}"), notes: String::new(), problem: None }
    }
}

pub(super) struct VersionEdit {
    id: String,
    opened_props: VersionProps,
    opened_extras: VersionExtras,
    pub(super) props: VersionProps,
    pub(super) extras: VersionExtras,
    problem: Option<String>,
}

fn props_of(v: &Version) -> VersionProps {
    VersionProps { name: v.name.clone(), notes: v.notes.clone(), state: v.state.clone() }
}

impl VersionEdit {
    pub(super) fn new(v: &Version, extras: VersionExtras) -> Self {
        let props = props_of(v);
        Self { id: v.version_id.clone(), opened_props: props.clone(), opened_extras: extras.clone(), props, extras, problem: None }
    }

    // Keep independent edits from either window and reject a conflict before
    // writing either file. Retain the form so the user can copy or revise it.
    fn apply(&self, project: &mut Project) -> Result<(), String> {
        fn merge(field: &str, opened: &str, typed: &str, live: &mut String) -> Result<(), String> {
            if typed == opened || typed == live {
                return Ok(());
            }
            if opened != live {
                return Err(format!("{field} changed in another window. Reopen Version properties to review the latest values."));
            }
            *live = typed.into();
            Ok(())
        }

        let version = project.version(&self.id).ok_or("That version was deleted. No changes were saved.")?;
        let mut props = props_of(version);
        let opened = &self.opened_props;
        merge("Name", &opened.name, self.props.name.trim(), &mut props.name)?;
        merge("State", &opened.state, &self.props.state, &mut props.state)?;
        merge("Notes", &opened.notes, &self.props.notes, &mut props.notes)?;

        let mut update_extras = None;
        if self.opened_extras != self.extras {
            let opened = &self.opened_extras;
            let mut details = project.version_details().map_err(|e| e.to_string())?;
            let mut extras = details.versions.remove(&self.id).unwrap_or_default();
            merge("Output (PS)", &opened.output_ps, self.extras.output_ps.trim(), &mut extras.output_ps)?;
            merge("Output (kW)", &opened.output_kw, self.extras.output_kw.trim(), &mut extras.output_kw)?;
            merge("Max torque", &opened.torque_nm, self.extras.torque_nm.trim(), &mut extras.torque_nm)?;
            update_extras = Some(extras);
        }
        project.edit_version_properties(&self.id, props, update_extras).map_err(|e| e.to_string())
    }
}

impl VersionsUi {
    pub(super) fn edit_forms(&mut self, ctx: &egui::Context, project: &mut Project) -> Option<Effect> {
        let mut effect = None;
        let blocked = self.save_blocker();
        if let Some(save) = &mut self.saving {
            let SaveVersion { name, notes, problem } = save;
            let mut answer = None;
            dialog::window(ctx, "Save version").collapsible(false).resizable(false).default_width(410.0).show(ctx, |ui| {
                if let Some(parent) = project.version(&project.versions().working_base_version_id) {
                    ui.add(
                        egui::Label::new(format!("Save a new version based on “{}”. The saved parent stays unchanged.", parent.name))
                            .wrap(),
                    );
                }
                let l = ui.label("Name");
                let r = ui.add(egui::TextEdit::singleline(name).desired_width(f32::INFINITY)).labelled_by(l.id);
                if !r.has_focus() && !r.lost_focus() && ui.memory(|m| m.focused().is_none()) {
                    r.request_focus();
                }
                ui.add_space(4.0);
                let l = ui.label("Notes");
                ui.add(egui::TextEdit::multiline(notes).desired_rows(3).desired_width(f32::INFINITY)).labelled_by(l.id);
                if let Some(form) = blocked {
                    let message = format!("Finish or cancel {form} before saving a version.");
                    crate::kit::notice(ui, icon::WARNING, pal().warning(), &message);
                } else if let Some(message) = problem {
                    crate::kit::notice(ui, icon::WARNING, ui.visuals().error_fg_color, message);
                }
                dialog::actions(ui, |ui| {
                    let cancel = dialog::secondary(ui, "Cancel", true).clicked() || ui.input(|i| i.key_pressed(Key::Escape));
                    if dialog::primary(ui, "Save", blocked.is_none()).clicked()
                        || (blocked.is_none() && r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)))
                    {
                        answer = Some(true);
                    }
                    if cancel {
                        answer = Some(false);
                    }
                });
            });
            match answer {
                Some(true) => {
                    let props = VersionProps { name: name.trim().to_string(), notes: notes.trim().to_string(), state: String::new() };
                    match project.save_version(props) {
                        Ok(id) => {
                            self.select(&id);
                            self.saving = None;
                            self.problem = None;
                            effect = Some(Effect::Reload);
                        }
                        Err(e) => *problem = Some(e.to_string()),
                    }
                }
                Some(false) => self.saving = None,
                None => {}
            }
        }
        if let Some(edit) = &mut self.editing {
            let VersionEdit { props, extras, problem, opened_props, .. } = edit;
            // The State of a locked version is the lock: only Unlock changes it.
            let locked = le_core::project::versions::is_locked_state(&opened_props.state);
            let mut answer = None;
            dialog::window(ctx, "Version properties").collapsible(false).resizable(false).default_width(490.0).show(ctx, |ui| {
                let height = (ctx.content_rect().height() - 160.0).max(100.0);
                egui::ScrollArea::vertical().id_salt("version-fields").max_height(height).auto_shrink([false, true]).show(ui, |ui| {
                    let l = ui.label("Name");
                    ui.add(egui::TextEdit::singleline(&mut props.name).desired_width(f32::INFINITY)).labelled_by(l.id);
                    let l = ui.label("State");
                    ui.add_enabled(
                        !locked,
                        egui::TextEdit::singleline(&mut props.state).desired_width(f32::INFINITY).hint_text("Tested, sent to customer…"),
                    )
                    .on_disabled_hover_text("This version is finished and locked. Unlock it from its menu to change the state")
                    .labelled_by(l.id);
                    ui.add_space(5.0);
                    ui.columns(3, |cols| {
                        let fields = [
                            ("Output (PS)", &mut extras.output_ps),
                            ("Output (kW)", &mut extras.output_kw),
                            ("Max torque (Nm)", &mut extras.torque_nm),
                        ];
                        for (col, (label, value)) in cols.iter_mut().zip(fields) {
                            let l = col.label(label);
                            col.add(egui::TextEdit::singleline(value).desired_width(f32::INFINITY)).labelled_by(l.id);
                        }
                    });
                    ui.add_space(5.0);
                    let l = ui.label("Notes");
                    ui.add(egui::TextEdit::multiline(&mut props.notes).desired_rows(4).desired_width(f32::INFINITY)).labelled_by(l.id);
                    if let Some(message) = problem {
                        crate::kit::notice(ui, icon::WARNING, ui.visuals().error_fg_color, message);
                    }
                });
                dialog::actions(ui, |ui| {
                    let cancel = dialog::secondary(ui, "Cancel", true).clicked() || ui.input(|i| i.key_pressed(Key::Escape));
                    if dialog::primary(ui, "OK", true).clicked() {
                        answer = Some(true);
                    }
                    if cancel {
                        answer = Some(false);
                    }
                });
            });
            match answer {
                Some(true) => {
                    match edit.apply(project) {
                        Ok(()) => self.editing = None,
                        Err(message) => edit.problem = Some(message),
                    }
                    self.side = None;
                }
                Some(false) => self.editing = None,
                None => {}
            }
        }
        effect
    }
}
