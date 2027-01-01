//! A close request is separate from permission to retire a viewport. Hold
//! every member of a project open until its last editor has been checked.
use super::*;
use crate::app::document::DocumentStamp;
use crate::workspace::Page;
use le_core::project::VersionProps;
use le_ui::dialog;

#[derive(Default)]
pub(super) struct Batch {
    project: Option<PathBuf>,
    ids: Vec<u64>,
    prompt: Option<Pending>,
    // A loose file has no journal. Keep its bytes until the entire close
    // succeeds, and ask again if the file changes after the user answers.
    approved_files: HashMap<u64, (DocumentStamp, Option<PathBuf>)>,
    // Permission to leave a failed journal behind expires with this batch.
    pub(super) abandoned: HashMap<u64, DocumentStamp>,
    // No save, overwrite or discard until every member has agreed to close.
    decisions: Vec<(Prompt, Answer)>,
}

enum Pending {
    Version(Prompt),
    File { id: u64, stamp: DocumentStamp, path: PathBuf },
}

impl Batch {
    pub(super) fn project(root: PathBuf) -> Self {
        Self { project: Some(root), ..Self::default() }
    }
}

struct Prompt {
    id: u64,
    stamp: DocumentStamp,
    root: PathBuf,
    project: String,
    version: String,
    protected: Option<String>,
    new_version: VersionProps,
    step: Step,
}

#[derive(Clone, Copy)]
enum Step {
    Decide,
    Name,
    Replace,
}

#[derive(Clone, Copy, PartialEq)]
enum Answer {
    Cancel,
    New,
    Replace,
    Discard,
}

impl Prompt {
    fn for_editor(id: u64, app: &EditorWindow, decisions: &[(Prompt, Answer)]) -> Option<Self> {
        let p = app.project.as_ref()?;
        // A read-only view may include another writer's recovery data.
        if !p.is_writable() || !p.has_working_changes() {
            return None;
        }
        let v = p.version(&p.versions().working_base_version_id)?;
        // A batch collects every answer before writing the first version.
        // Reserve suggested and manually entered names only in this project.
        let mut n = p.versions().versions.len() + 1;
        let name = loop {
            let name = format!("Version {n}");
            let taken = p.versions().versions.iter().any(|v| v.name.trim().eq_ignore_ascii_case(&name))
                || decisions.iter().any(|(prompt, answer)| {
                    *answer == Answer::New && prompt.root == p.root() && prompt.new_version.name.trim().eq_ignore_ascii_case(&name)
                });
            if !taken {
                break name;
            }
            n += 1;
        };
        Some(Self {
            root: p.root().to_owned(),
            id,
            stamp: DocumentStamp::capture(&app.grid, Some(p)),
            project: p.manifest().name.clone(),
            version: v.name.clone(),
            protected: p.overwrite_unavailable(),
            new_version: VersionProps::named(&name),
            step: Step::Decide,
        })
    }

    fn show(&mut self, ctx: &egui::Context) -> Option<Answer> {
        let mut answer = None;
        let modal = dialog::modal(ctx, egui::Id::unique(("close-version", self.id))).show(ctx, |ui| {
            ui.set_width((ctx.content_rect().width() - 56.).clamp(220., 520.));
            ui.spacing_mut().item_spacing.y = 8.;
            ui.heading(match self.step {
                Step::Decide => "Save changes before closing?",
                Step::Name => "Save as new version",
                Step::Replace => "Replace the saved version?",
            });
            ui.add(egui::Label::new(egui::RichText::new(format!("{}  ·  {}", self.project, self.version)).strong()).wrap());
            ui.weak("Map definitions already saved to the project will be kept. Version decisions take effect after all close prompts.");
            match self.step {
                Step::Decide => {
                    ui.label("Saving a new version keeps the current version unchanged.");
                    if let Some(reason) = &self.protected {
                        ui.weak(reason);
                    }
                    dialog::actions(ui, |ui| {
                        if dialog::secondary(ui, "Cancel", true).clicked() {
                            answer = Some(Answer::Cancel);
                        }
                        if dialog::primary(ui, "Save as new version…", true).clicked() {
                            self.step = Step::Name;
                        }
                        if dialog::secondary(ui, "Save over version…", self.protected.is_none()).clicked() {
                            self.step = Step::Replace;
                        }
                        if dialog::danger(ui, "Discard", true).clicked() {
                            answer = Some(Answer::Discard);
                        }
                    });
                }
                Step::Name => {
                    let label = ui.label("Name");
                    let field =
                        ui.add(egui::TextEdit::singleline(&mut self.new_version.name).desired_width(f32::INFINITY)).labelled_by(label.id);
                    let label = ui.label("Notes");
                    ui.add(egui::TextEdit::multiline(&mut self.new_version.notes).desired_rows(3).desired_width(f32::INFINITY))
                        .labelled_by(label.id);
                    dialog::actions(ui, |ui| {
                        if dialog::secondary(ui, "Cancel", true).clicked() {
                            answer = Some(Answer::Cancel);
                        }
                        let named = !self.new_version.name.trim().is_empty();
                        if dialog::primary(ui, "Save and close", named).clicked()
                            || (named && field.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)))
                        {
                            answer = Some(Answer::New);
                        }
                    });
                }
                Step::Replace => {
                    ui.label("The previous bytes in this version will be lost. Other versions will keep their existing bytes.");
                    dialog::actions(ui, |ui| {
                        if dialog::secondary(ui, "Cancel", true).clicked() {
                            answer = Some(Answer::Cancel);
                        }
                        if dialog::danger(ui, "Overwrite and close", true).clicked() {
                            answer = Some(Answer::Replace);
                        }
                    });
                }
            }
        });
        if modal.should_close() { Some(Answer::Cancel) } else { answer }
    }

    fn apply(&mut self, app: &mut EditorWindow, answer: Answer) -> Result<(), String> {
        if !self.stamp.matches(&app.grid, app.project.as_ref()) {
            return Err("This editor changed while the question was open. Review the edits before closing it.".into());
        }
        let p = app.project.as_mut().ok_or("The project is no longer open.")?;
        match answer {
            Answer::New => p.save_version(std::mem::take(&mut self.new_version)).map(|_| ()),
            Answer::Replace => p.overwrite_working_version(),
            Answer::Discard => p.discard_unsaved_edits(),
            Answer::Cancel => return Ok(()),
        }
        .map_err(|e| format!("Could not close {} · {}. {e}", self.project, self.version))?;
        app.reload_image();
        Ok(())
    }
}

impl EditorWindow {
    // Journal flushes only cover committed edits. Do not lose text that is
    // still being entered in a dialog when closing from a different window.
    fn ready_to_close(&mut self) -> bool {
        if !self.flush_document() {
            return false;
        }
        let Some(form) = self.pending_document_form().or_else(|| self.versions.has_pending_form().then_some("the version details")) else {
            return true;
        };
        if self.tools.checksums.has_pending_changes() {
            self.tools.checksums.open = true;
        }
        self.report_problem(format!("Finish or cancel {form} before closing this editor."));
        false
    }
}

impl Windows {
    fn review_file(&mut self, ctx: &egui::Context, id: u64, stamp: &DocumentStamp, path: &Path) -> Option<Result<Option<PathBuf>, ()>> {
        let mut answer = None;
        let mut save = false;
        let modal = dialog::modal(ctx, egui::Id::unique(("close-file", id))).show(ctx, |ui| {
            ui.set_width((ctx.content_rect().width() - 56.).clamp(220., 460.));
            ui.heading("Save a copy before closing?");
            ui.add(egui::Label::new(egui::RichText::new(path.display().to_string()).strong()).wrap());
            ui.label("This file is outside a project. Its edits exist only in this window. Saving a copy leaves the original unchanged.");
            dialog::actions(ui, |ui| {
                if dialog::secondary(ui, "Cancel", true).clicked() {
                    answer = Some(false);
                }
                save = dialog::primary(ui, "Save a copy…", true).clicked();
                if dialog::danger(ui, "Discard", true).clicked() {
                    answer = Some(true);
                }
            });
        });
        if modal.should_close() || answer == Some(false) {
            return Some(Err(()));
        }
        if !save && answer != Some(true) {
            return None;
        }
        let app = self.app(id)?;
        if !stamp.matches(&app.grid, app.project.as_ref()) {
            self.first.report_problem("This file changed while the question was open. Review the edits before closing it.".into());
            return Some(Err(()));
        }
        if save {
            let name = path.file_stem().unwrap_or_default().to_string_lossy();
            let destination = rfd::FileDialog::new()
                .set_title("Save a new binary file")
                .set_file_name(format!("{name} - edited.bin"))
                .add_filter("Binary", &["bin"])
                .save_file()?;
            return Some(Ok(Some(destination)));
        }
        Some(Ok(None))
    }

    fn review_project(&self, ctx: &egui::Context, root: &Path, ids: &[u64]) -> Option<bool> {
        let project = self.projects.get(root)?;
        let mut answer = None;
        let modal = dialog::modal(ctx, egui::Id::unique("close-open-project")).show(ctx, |ui| {
            ui.set_width((ctx.content_rect().width() - 56.).clamp(220., 440.));
            ui.spacing_mut().item_spacing.y = 8.;
            ui.heading("Close project?");
            ui.strong(&project.manifest().name);
            ui.label("These hex windows will close. You’ll be asked about any unsaved changes.");
            egui::ScrollArea::vertical().max_height((ctx.content_rect().height() - 320.).max(65.)).show(ui, |ui| {
                for o in self.others.iter().filter(|o| ids.contains(&o.id)) {
                    if let Some(d) = &o.app.session.document {
                        ui.horizontal_wrapped(|ui| {
                            ui.label(&d.version);
                            let maps = o.app.maps.open_window_count();
                            if maps > 0 {
                                ui.weak(if maps == 1 { "1 map window".into() } else { format!("{maps} map windows") });
                            }
                            if d.dirty {
                                ui.colored_label(theme::pal().warning(), "Modified");
                            }
                        });
                    }
                }
                if self.link.as_ref().is_some_and(|l| l.windows.iter().any(|id| ids.contains(id))) || self.compares_saved_project(root) {
                    ui.label("The linked comparison will also close.");
                }
                // Drafts recovered from previous sessions can exist without a
                // live editor. Never discard these as part of a project close.
                for row in self.first.workspace.trees.get(root).into_iter().flatten().filter(|v| v.draft) {
                    if !self
                        .others
                        .iter()
                        .any(|o| ids.contains(&o.id) && o.app.session.document.as_ref().is_some_and(|d| d.version_id == row.id))
                    {
                        ui.label(format!("{} has a closed draft. It will be kept.", row.name));
                    }
                }
            });
            dialog::actions(ui, |ui| {
                if dialog::secondary(ui, "Cancel", true).clicked() {
                    answer = Some(false);
                }
                if dialog::primary(ui, "Close windows", true).clicked() {
                    answer = Some(true);
                }
            });
        });
        if modal.should_close() { Some(false) } else { answer }
    }

    /// A project may also be held by a saved comparison in a different editor.
    pub(super) fn compares_saved_project(&self, root: &Path) -> bool {
        self.shadow
            .as_ref()
            .is_some_and(|s| matches!(&s.key.0, crate::compare::side::Source::Other(path) if crate::app::session::same_path(root, path)))
    }

    pub(super) fn close_workspace_editors(&mut self, ctx: &egui::Context) {
        let root_close = ctx.input(|i| i.viewport().close_requested());
        self.remember_active(self.exit_requested || root_close);
        if self.closing.is_some() || self.exit_requested || self.others.iter().any(|o| o.closing) {
            self.advance_close(ctx, root_close);
        }
        // eframe sends a second close event for an accepted Exit. Let it
        // through only after all prompts and the final flush have succeeded.
        if self.exit_requested && self.closing.is_none() {
            for editor in &mut self.others {
                editor.app.maps.close_editor_maps(ctx);
            }
        } else if root_close && (!self.others.is_empty() || !self.first.flush_document()) {
            ctx.send_viewport_cmd(ViewportCommand::CancelClose);
            if self.closing.is_none() && !self.others.is_empty() {
                ctx.send_viewport_cmd(ViewportCommand::Minimized(true));
            }
        }
    }

    fn advance_close(&mut self, ctx: &egui::Context, root_close: bool) {
        let mut batch = self.closing.take().unwrap_or_default();
        // Do not let a native close request destroy a viewport before a
        // journal flush and any required user decision have both succeeded.
        for o in &mut self.others {
            if std::mem::take(&mut o.closing) {
                ctx.send_viewport_cmd_to(viewport_of(o.id), ViewportCommand::CancelClose);
                if batch.project.is_none() && !batch.ids.contains(&o.id) {
                    batch.ids.push(o.id);
                }
            }
        }
        if self.exit_requested {
            batch.project = None;
            batch.ids = self.others.iter().map(|o| o.id).collect();
        }
        if let Some(root) = &batch.project {
            // Re-enumerate actual editors, including any opened from another
            // viewport since confirmation. A changed list needs a new review.
            let ids: Vec<_> = self.others.iter().filter(|o| same_project(&o.app, root)).map(|o| o.id).collect();
            if ids.is_empty() || !self.projects.contains_key(root) {
                return;
            }
            if ids != batch.ids {
                match self.review_project(ctx, root, &ids) {
                    None => {
                        self.closing = Some(batch);
                        return;
                    }
                    Some(false) => return,
                    Some(true) => batch.ids = ids,
                }
            }
        }

        if let Some(mut pending) = batch.prompt.take() {
            match &mut pending {
                Pending::Version(prompt) => match prompt.show(ctx) {
                    None => {
                        batch.prompt = Some(pending);
                        self.closing = Some(batch);
                        return;
                    }
                    Some(Answer::Cancel) => {
                        self.exit_requested = false;
                        return;
                    }
                    Some(answer) => {
                        let Pending::Version(prompt) = pending else { unreachable!() };
                        batch.decisions.push((prompt, answer));
                    }
                },
                Pending::File { id, stamp, path } => match self.review_file(ctx, *id, stamp, path) {
                    None => {
                        batch.prompt = Some(pending);
                        self.closing = Some(batch);
                        return;
                    }
                    Some(Err(())) => {
                        self.exit_requested = false;
                        return;
                    }
                    Some(Ok(destination)) => {
                        batch.approved_files.insert(*id, (stamp.clone(), destination));
                    }
                },
            }
            ctx.request_repaint();
        }
        if self.exit_requested && !self.first.flush_document() {
            self.exit_requested = false;
            return;
        }

        // Recheck every selected draft, including ones already answered.
        // Another viewport or the comparison may have edited one in between.
        for &id in &batch.ids {
            if !self.acquire(id) {
                self.exit_requested = false;
                return;
            }
            let app = self.app(id).unwrap();
            if let Some(stamp) = batch.abandoned.get(&id) {
                // Keep project open revokes the decision even if no bytes changed.
                let confirmed = app.session.recovery.is_some() && stamp.matches(&app.grid, app.project.as_ref());
                self.park(id);
                if !confirmed {
                    self.exit_requested = false;
                    self.focus_editor(ctx, id);
                    return;
                }
                continue;
            }
            let mut ok = app.ready_to_close();
            if batch.approved_files.get(&id).is_some_and(|(s, _)| !s.matches(&app.grid, app.project.as_ref())) {
                app.report_problem("A file changed during close. All pending close decisions were cancelled.".into());
                ok = false;
            }
            let approved = batch.decisions.iter().find(|(p, _)| p.id == id);
            if let Some((p, answer)) = approved {
                ok &= p.stamp.matches(&app.grid, app.project.as_ref())
                    && app.project.as_ref().is_some_and(|project| {
                        project.is_writable()
                            && project.has_working_changes()
                            && (*answer != Answer::Replace || project.overwrite_unavailable().is_none())
                    });
                if !ok {
                    app.report_problem("An editor changed during close. All pending close decisions were cancelled.".into());
                }
            }
            let prompt = if !ok || approved.is_some() {
                None
            } else if app.project.is_some() {
                Prompt::for_editor(id, app, &batch.decisions).map(Pending::Version)
            } else if app.grid.image.changed_bytes() != 0 && !batch.approved_files.get(&id).is_some_and(|(s, _)| s.matches(&app.grid, None))
            {
                Some(Pending::File { id, stamp: DocumentStamp::capture(&app.grid, None), path: PathBuf::from(&app.source) })
            } else {
                None
            };
            self.park(id);
            if !ok {
                self.exit_requested = false;
                self.focus_editor(ctx, id);
                return;
            }
            if let Some(prompt) = prompt {
                batch.prompt = Some(prompt);
                self.closing = Some(batch);
                self.show_workspace(ctx, Page::OpenProjects);
                return;
            }
        }

        if self.exit_requested && !root_close {
            // The native event is a second chance for a document to change.
            self.remember_active(true);
            self.closing = Some(batch);
            ctx.send_viewport_cmd(ViewportCommand::Close);
            return;
        }
        // Finish non-destructive writes first. A failed save must not cost
        // another editor its draft. No UI runs between validation and writes.
        for (id, (_, destination)) in batch.approved_files {
            if let Some(path) = destination
                && batch.ids.contains(&id)
                && let Some(app) = self.app(id)
                && let Err(error) = crate::app::session::save_recovery(&path, app.grid.image.data())
            {
                self.first.report_problem(format!("Could not save the copy. {error}"));
                self.exit_requested = false;
                return;
            }
        }
        batch.decisions.sort_by_key(|(_, answer)| match answer {
            Answer::New => 0,
            Answer::Replace => 1,
            _ => 2,
        });
        for (mut prompt, answer) in batch.decisions {
            if batch.ids.contains(&prompt.id) && !self.resolve_close(ctx, &mut prompt, answer) {
                self.exit_requested = false;
                return;
            }
        }
        if self.exit_requested {
            self.remember_active(true);
        } else {
            for o in &mut self.others {
                o.closing = batch.ids.contains(&o.id);
            }
        }
    }

    fn resolve_close(&mut self, ctx: &egui::Context, prompt: &mut Prompt, answer: Answer) -> bool {
        let id = prompt.id;
        if !self.acquire(id) {
            return false;
        }
        let app = self.app(id).unwrap();
        let ok = app.ready_to_close();
        let replaced = (answer == Answer::Replace).then(|| app.session.document.clone()).flatten();
        let result = if ok { prompt.apply(app, answer) } else { Ok(()) };
        self.park(id);
        if !ok {
            self.focus_editor(ctx, id);
            return false;
        }
        if let Err(problem) = result {
            self.first.report_problem(problem);
            return false;
        }
        if let Some(doc) = replaced {
            self.invalidate_comparisons(&doc.root, &doc.version_id);
        }
        true
    }

    // A saved comparison owns a snapshot. Its version ID alone no longer
    // proves the bytes are current after an explicit overwrite.
    fn invalidate_comparisons(&mut self, root: &Path, version: &str) {
        use crate::compare::side::{Reference, Source};
        let references = |r: &Reference| matches!(r, Reference::Version(id) if id == version);
        let mut end_link = false;
        for o in &mut self.others {
            let app = &mut o.app;
            let local = app.session.document.as_ref().is_some_and(|d| d.root == root);
            if local && references(&app.compare.a_reference) {
                app.compare.a_reference = Reference::Original;
            }
            if let Some(side) = app.compare.side_b.as_ref() {
                let same = match &side.source {
                    Source::ThisProject => local,
                    Source::Other(path) => crate::app::session::same_path(path, root),
                };
                if same && (side.version_id.as_deref() == Some(version) || references(&side.reference)) {
                    end_link |= self.shadow.as_ref().is_some_and(|shadow| shadow.owner == o.id);
                }
            }
        }
        if end_link {
            self.unlink();
        }
    }
}
