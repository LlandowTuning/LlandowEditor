//! A project as one file (`.ltpack`, `spec/ltpack/LTPACK.md`): saving one and
//! opening one.
//!
//! Saving never changes the project. `le_core::project::ltpack::stage` copies
//! it into a temporary folder and takes out of the copy what the form left
//! unticked; the copy is zipped ([`zip_write`]) to a temporary file beside the
//! chosen name, which is renamed into place when it is whole.
//!
//! Opening unpacks the file into a temporary folder with the reader a ZIP the
//! user opens goes through, checks the manifest and every file's SHA-256, and
//! only then copies the project into the projects folder under a free name, as
//! a zipped project is. A pack that fails a check leaves nothing there.
//!
//! Both run away from the screen, behind a window that can stop them.

mod zip_write;

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use eframe::egui;
use le_core::project::ltpack::{self, Choice, Contents, EXTENSION, Kept, LeftOut};
use le_ui::dialog;

use crate::app::background::Background;
use crate::project::zip_open::archive;
use crate::{EditorWindow, ProjectTarget};

const LOGS_KEEP: &str = "A data log was recorded against this version. Leave out the linked files to leave it out too.";

pub(crate) fn is_pack(path: &Path) -> bool {
    path.extension().is_some_and(|e| e.eq_ignore_ascii_case(EXTENSION)) && !path.is_dir()
}

/// Cancelling ends the work.
struct StopOnDrop(Arc<AtomicBool>);

impl Drop for StopOnDrop {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Release);
    }
}

/// A size as people say it.
fn size(bytes: u64) -> String {
    match bytes {
        b if b >= 1 << 20 => format!("{:.1} MB", b as f64 / f64::from(1u32 << 20)),
        b if b >= 1 << 10 => format!("{:.0} KB", b as f64 / 1024.0),
        b => format!("{b} bytes"),
    }
}

/// The form: what goes into the file.
struct Form {
    contents: Contents,
    linked_files: bool,
    /// For each version of `contents`, whether its box is ticked.
    ticked: Vec<bool>,
    /// Why the last attempt wrote nothing.
    problem: Option<String>,
}

impl Form {
    fn new(contents: Contents) -> Self {
        let ticked = vec![true; contents.versions.len()];
        Self { contents, linked_files: true, ticked, problem: None }
    }

    /// Why version `i` goes in whatever its box says, if it does.
    fn forced(&self, i: usize) -> Option<&'static str> {
        let v = &self.contents.versions[i];
        v.kept.map(Kept::reason).or((v.has_logs && self.linked_files).then_some(LOGS_KEEP))
    }

    fn choice(&self) -> Choice {
        let leave_out = (0..self.ticked.len())
            .filter(|&i| !self.ticked[i] && self.forced(i).is_none())
            .map(|i| self.contents.versions[i].id.clone())
            .collect();
        Choice { linked_files: self.linked_files, leave_out }
    }

    fn show(&mut self, ui: &mut egui::Ui, list_height: f32) {
        ui.label(egui::RichText::new(&self.contents.name).strong());
        ui.add_space(4.0);
        ui.label(
            "The file holds the whole project: every binary and saved version, the map definitions, the comments and notes, \
             and the client and vehicle details. Whoever gets the file can read all of it.",
        );
        if self.contents.unsaved_edits {
            ui.label("The working copy has edits that are not saved as a version. They go in as they are.");
        }
        ui.add_space(6.0);
        dialog::heading(ui, "What goes in");
        if self.contents.linked_files == 0 {
            ui.add_enabled(false, egui::Checkbox::new(&mut false, "Linked files (this project has none)"));
        } else {
            let label = format!("Linked files ({}, {})", self.contents.linked_files, size(self.contents.linked_bytes));
            ui.checkbox(&mut self.linked_files, label).on_hover_text("Source files kept with the project, documents and data logs.");
        }
        ui.add_space(4.0);
        ui.label("Saved versions");
        egui::ScrollArea::vertical().max_height(list_height).auto_shrink([false, true]).show(ui, |ui| {
            for i in 0..self.ticked.len() {
                let forced = self.forced(i);
                let v = &self.contents.versions[i];
                // The day is enough to tell two versions of one name apart.
                let label = format!("{}  ·  {}", v.name, v.created_at.get(..10).unwrap_or(&v.created_at));
                match forced {
                    Some(why) => {
                        ui.add_enabled(false, egui::Checkbox::new(&mut true, label)).on_disabled_hover_text(why);
                    }
                    None => {
                        ui.checkbox(&mut self.ticked[i], label);
                    }
                }
            }
        });
        ui.add_space(4.0);
        ui.weak(format!(
            "About {} before it is compressed. What you leave out is not in the file. The project on this computer is not changed.",
            size(self.contents.bytes)
        ));
        if let Some(problem) = &self.problem {
            ui.add_space(4.0);
            ui.colored_label(ui.visuals().error_fg_color, problem);
        }
    }
}

/// A pack that was written.
#[derive(Debug)]
struct Written {
    to: PathBuf,
    files: usize,
    bytes: u64,
    left_out: LeftOut,
}

enum SaveState {
    Reading(Background<Result<Contents, String>>),
    Form(Form),
    /// The form is kept to go back to when the file could not be written.
    Writing {
        form: Form,
        job: Background<Result<Written, String>>,
        _stop: StopOnDrop,
    },
    Done(Written),
}

struct Save {
    /// The project's folder.
    source: PathBuf,
    /// This window is the project's writer, so its lock on it is expected.
    writer_here: bool,
    state: SaveState,
}

/// A pack on its way into the projects folder.
struct Opened {
    project: PathBuf,
    left_out: LeftOut,
}

enum OpenState {
    Working {
        job: Background<Result<Opened, String>>,
        _stop: StopOnDrop,
    },
    /// Imported, with something to tell before the project opens.
    Imported {
        project: PathBuf,
        note: String,
    },
}

struct Opening {
    /// The pack's file name.
    name: String,
    state: OpenState,
}

/// A window's project packs: the one being saved and the one being opened.
#[derive(Default)]
pub(crate) struct PackUi {
    save: Option<Save>,
    open: Option<Opening>,
}

/// Copy the project, take out what was not chosen, and write the pack.
fn write(source: &Path, writer_here: bool, choice: &Choice, to: &Path, stop: &AtomicBool) -> Result<Written, String> {
    let work = tempfile::Builder::new().prefix("llandow-pack-").tempdir().map_err(|e| format!("No temporary folder: {e}"))?;
    let staged = ltpack::stage(source, writer_here, choice, work.path())?;
    if stop.load(Ordering::Acquire) {
        return Err(zip_write::STOPPED.into());
    }
    let bytes = zip_write::write_pack(&staged, to, stop)?;
    Ok(Written { to: to.to_path_buf(), files: staged.manifest.files.len(), bytes, left_out: staged.manifest.left_out })
}

/// Unpack the pack, check it, and copy its project into the projects folder.
/// The temporary folder goes whatever happens; the projects folder is only
/// touched once every check has passed.
fn import(pack: &Path, projects_root: &Path, stop: &AtomicBool) -> Result<Opened, String> {
    let temp = tempfile::Builder::new().prefix("llandow-pack-").tempdir().map_err(|e| format!("No temporary folder: {e}"))?;
    archive::unpack(pack, temp.path(), stop)?;
    let checked = ltpack::check(temp.path())?;
    if stop.load(Ordering::Acquire) {
        return Err(zip_write::STOPPED.into());
    }
    let project =
        le_core::project::import_project(&checked.project, projects_root).map_err(|e| format!("The project was not imported: {e}"))?;
    // A projects folder that holds the temporary folder gets no copy at all.
    if project.starts_with(temp.path()) {
        return Err("The project was not imported: choose a projects folder that is not inside the temporary folder.".into());
    }
    if stop.load(Ordering::Acquire) {
        // Cancelled while the copy was made: the copy is this import's own.
        let _ = std::fs::remove_dir_all(&project);
        return Err(zip_write::STOPPED.into());
    }
    Ok(Opened { project, left_out: checked.manifest.left_out })
}

/// The chosen name, ending `.ltpack`. The system's window asks before an
/// existing file is replaced, but only about the name as it was typed: a name
/// given the ending here must not land on a file it did not ask about.
fn with_extension(chosen: PathBuf) -> Result<PathBuf, String> {
    if chosen.extension().is_some_and(|e| e.eq_ignore_ascii_case(EXTENSION)) {
        return Ok(chosen);
    }
    let mut name = chosen.file_name().unwrap_or_default().to_os_string();
    name.push(format!(".{EXTENSION}"));
    let to = chosen.with_file_name(name);
    if to.exists() { Err(format!("{} is already there. Choose that name to replace it.", to.display())) } else { Ok(to) }
}

impl EditorWindow {
    /// Project > Save as one file: the project open in this window.
    pub(crate) fn save_open_project_as_one_file(&mut self) {
        if let Some(root) = self.project.as_ref().map(|p| p.root().to_path_buf()) {
            self.save_as_one_file(root);
        }
    }

    /// Put every edit of this window on disk, where the copy is made from.
    fn settle_for_pack(&mut self) -> bool {
        if !self.pass_edits_to_project() {
            return false;
        }
        match self.project.as_ref().map(|p| p.flush()) {
            Some(Err(e)) => {
                self.report_drop(format!("The project was not saved as one file: {e}"));
                false
            }
            _ => true,
        }
    }

    /// Read what the project at `source` holds, to ask what goes into the file.
    pub(crate) fn save_as_one_file(&mut self, source: PathBuf) {
        if self.pack.save.is_some() {
            return;
        }
        let writer_here = self.project.as_ref().is_some_and(|p| p.is_writable() && crate::app::session::same_path(p.root(), &source));
        if writer_here && !self.settle_for_pack() {
            return;
        }
        let from = source.clone();
        let job = Background::spawn(&self.ctx, "pack-contents", move || ltpack::contents(&from, writer_here));
        self.pack.save = Some(Save { source, writer_here, state: SaveState::Reading(job) });
    }

    /// Start writing the pack the form describes to `to`.
    fn start_pack(&mut self, mut save: Save, to: PathBuf) {
        let SaveState::Form(mut form) = save.state else { return };
        form.problem = None;
        if le_core::project::fsio::is_inside(&save.source, &to) {
            form.problem = Some("Choose a folder outside the project itself.".into());
        } else if save.writer_here && !self.settle_for_pack() {
            return;
        }
        if form.problem.is_some() {
            save.state = SaveState::Form(form);
            self.pack.save = Some(save);
            return;
        }
        let stop = Arc::new(AtomicBool::new(false));
        let (source, writer_here, choice, flag) = (save.source.clone(), save.writer_here, form.choice(), stop.clone());
        let job = Background::spawn(&self.ctx, "save-pack", move || write(&source, writer_here, &choice, &to, &flag));
        save.state = SaveState::Writing { form, job, _stop: StopOnDrop(stop) };
        self.pack.save = Some(save);
    }

    /// The windows of a pack being saved and of one being opened.
    pub(crate) fn show_pack(&mut self, ctx: &egui::Context) {
        self.show_pack_save(ctx);
        self.show_pack_open(ctx);
    }

    fn show_pack_save(&mut self, ctx: &egui::Context) {
        let Some(mut save) = self.pack.save.take() else { return };
        let waiting = || ctx.request_repaint_after(Duration::from_millis(40));
        save.state = match save.state {
            SaveState::Reading(job) => match job.answer("The project could not be read.") {
                Some(Ok(contents)) => SaveState::Form(Form::new(contents)),
                Some(Err(why)) => return self.report_drop(format!("The project was not saved as one file: {why}")),
                None => {
                    waiting();
                    SaveState::Reading(job)
                }
            },
            SaveState::Writing { mut form, job, _stop } => match job.answer("The file was not written.") {
                Some(Ok(written)) => SaveState::Done(written),
                Some(Err(why)) => {
                    form.problem = Some(why);
                    SaveState::Form(form)
                }
                None => {
                    waiting();
                    SaveState::Writing { form, job, _stop }
                }
            },
            state => state,
        };
        let (mut close, mut choose) = (false, false);
        let modal = dialog::modal(ctx, egui::Id::unique(("pack-save", ctx.viewport_id()))).show(ctx, |ui| {
            ui.set_width((ctx.content_rect().width() - 56.0).clamp(240.0, 520.0));
            ui.heading("Save project as one file");
            ui.add_space(4.0);
            match &mut save.state {
                SaveState::Reading(_) => {
                    ui.spinner();
                    ui.label("Reading the project…");
                }
                SaveState::Form(form) => form.show(ui, (ctx.content_rect().height() - 420.0).clamp(72.0, 260.0)),
                SaveState::Writing { .. } => {
                    ui.spinner();
                    ui.label("Copying the project, checking the copy and writing the file…");
                }
                SaveState::Done(written) => {
                    ui.label("The project was saved as one file.");
                    ui.add(egui::Label::new(written.to.display().to_string()).wrap());
                    ui.weak(format!("{} files, {}.", written.files, size(written.bytes)));
                    if let Some(what) = written.left_out.summary() {
                        ui.label(format!("Not in the file: {what}."));
                    }
                }
            }
            dialog::actions(ui, |ui| match &save.state {
                SaveState::Done(_) => close = dialog::primary(ui, "Close", true).clicked(),
                state => {
                    close = dialog::secondary(ui, "Cancel", true).clicked();
                    if matches!(state, SaveState::Form(_)) {
                        choose = dialog::primary(ui, "Save as…", true).clicked();
                    }
                }
            });
        });
        // A click beside the window must not throw away a file half written.
        let dismissed = modal.should_close() && !matches!(save.state, SaveState::Writing { .. });
        if close || dismissed {
            return;
        }
        if choose {
            let name = save.source.file_stem().unwrap_or_default().to_string_lossy().into_owned();
            let chosen = rfd::FileDialog::new()
                .set_title("Save project as one file")
                .add_filter("LlandowEditor project file", &[EXTENSION])
                .set_file_name(format!("{name}.{EXTENSION}"))
                .save_file();
            match chosen.map(with_extension) {
                Some(Ok(to)) => return self.start_pack(save, to),
                Some(Err(why)) => {
                    if let SaveState::Form(form) = &mut save.state {
                        form.problem = Some(why);
                    }
                }
                None => {}
            }
        }
        self.pack.save = Some(save);
    }

    /// Library > Import project > Project file: choose a pack and open it.
    pub(crate) fn choose_pack(&mut self) {
        let chosen =
            rfd::FileDialog::new().set_title("Import a project file").add_filter("LlandowEditor project file", &[EXTENSION]).pick_file();
        if let Some(path) = chosen {
            self.open_pack(path);
        }
    }

    /// Check a pack and copy its project into the projects folder, away from
    /// the screen, then open it.
    pub(crate) fn open_pack(&mut self, path: PathBuf) {
        if self.import_busy() || self.pack.open.is_some() {
            self.report_drop("Finish the current import first.".into());
            return;
        }
        let Some(root) = self.projects_root() else { return };
        let name = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
        let stop = Arc::new(AtomicBool::new(false));
        let flag = stop.clone();
        let job = Background::spawn(&self.ctx, "open-pack", move || import(&path, &root, &flag));
        self.pack.open = Some(Opening { name, state: OpenState::Working { job, _stop: StopOnDrop(stop) } });
    }

    /// Open a project that came out of a pack, and show it in the library.
    fn open_imported(&mut self, project: PathBuf) {
        if let Some(b) = &mut self.browser {
            b.refresh();
        }
        self.load_project(ProjectTarget::Open(project));
    }

    fn show_pack_open(&mut self, ctx: &egui::Context) {
        let Some(mut opening) = self.pack.open.take() else { return };
        if let OpenState::Working { job, .. } = &opening.state {
            match job.answer("The file could not be read.") {
                Some(Ok(opened)) => match opened.left_out.summary() {
                    Some(what) => {
                        opening.state = OpenState::Imported { project: opened.project, note: format!("The sender left out {what}.") };
                    }
                    None => return self.open_imported(opened.project),
                },
                Some(Err(why)) => return self.report_drop(format!("{}: {why}", opening.name)),
                None => ctx.request_repaint_after(Duration::from_millis(40)),
            }
        }
        let (mut close, mut open) = (false, false);
        let modal = dialog::modal(ctx, egui::Id::unique(("pack-open", ctx.viewport_id()))).show(ctx, |ui| {
            ui.set_width((ctx.content_rect().width() - 56.0).clamp(240.0, 460.0));
            ui.heading("Open a project file");
            ui.label(&opening.name);
            ui.add_space(6.0);
            match &opening.state {
                OpenState::Working { .. } => {
                    ui.spinner();
                    ui.label("Checking every file, then copying the project into your projects folder…");
                    dialog::actions(ui, |ui| close = dialog::secondary(ui, "Cancel", true).clicked());
                }
                OpenState::Imported { note, .. } => {
                    ui.label("The project is in your projects folder. It is not the whole project:");
                    ui.label(note);
                    dialog::actions(ui, |ui| open = dialog::primary(ui, "Open project", true).clicked());
                }
            }
        });
        match opening.state {
            // The project is already imported: closing the note any way opens it.
            OpenState::Imported { project, .. } if open || modal.should_close() => self.open_imported(project),
            OpenState::Working { .. } if close => {}
            state => self.pack.open = Some(Opening { name: opening.name, state }),
        }
    }
}

#[cfg(test)]
mod tests;
