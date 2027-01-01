//! Import a folder of binaries. The files of a chosen folder are sorted into
//! projects by `le_core::folder_sort`, the plan is shown as a tree that the
//! user can change, and Start hands it to the job runner. Until Start nothing
//! is written. The chosen folder is only ever read, and nothing is sent.
//! WinOLS files belong to another command: here they are counted and ignored.
use crate::app::background::Background;
use crate::browser::{Browser, details::round_size};
use crate::chrome::icon;
use crate::project::file_hints;
use crate::theme::pal;
use eframe::egui;
use le_core::folder_sort::{LITTLE_IN_COMMON, Proposal};
use le_core::project::{EXTENSION, fsio};
use le_ui::dialog;
use scan::Folder;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

mod create;
mod scan;
#[cfg(test)]
mod tests;

/// What the project list keeps of this command: the window while a plan is
/// made, and the run after Start until the list has taken its projects.
#[derive(Default)]
pub(in crate::browser) struct Binaries {
    window: Option<Window>,
    running: Option<create::Running>,
}

impl Binaries {
    pub(in crate::browser) fn is_open(&self) -> bool {
        self.window.is_some()
    }
}

/// The folder as it was read, how its files are sorted, and where a run
/// started now would put its projects.
type Answer = Result<(Arc<Folder>, Proposal, PathBuf), String>;

enum Stage {
    Reading(Background<Answer>),
    Ready(Box<Ready>),
    Failed(String),
}

struct Window {
    /// The projects folder.
    root: PathBuf,
    source: PathBuf,
    stop: Arc<AtomicBool>,
    progress: Arc<scan::Progress>,
    /// Files in the same subfolder belong together.
    subfolders: bool,
    /// Fill in what the names say about the vehicle and the ECU.
    details: bool,
    stage: Stage,
    problem: Option<String>,
}

impl Drop for Window {
    /// Closing the window ends the reading.
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
    }
}

struct Ready {
    folder: Arc<Folder>,
    proposal: Proposal,
    /// What Start would make, one for each proposed project.
    plan: Vec<create::Planned>,
    /// The list as shown. Made again only when the proposal changes.
    rows: Vec<Row>,
    destination: PathBuf,
}

#[derive(Clone, Copy, PartialEq)]
enum Role {
    Original,
    Version,
    /// Nobody has said yet which file of the project is the Original.
    Open,
    /// The same bytes as a file listed before it.
    Copy,
}

enum Row {
    Project {
        title: String,
        about: String,
        details: String,
        /// Why Start will skip it, if it will.
        warning: String,
    },
    File {
        file: usize,
        group: usize,
        role: Role,
        name: String,
        note: String,
        odd: bool,
    },
    Heading(String),
    /// A file the user took out.
    Out {
        file: usize,
        name: String,
    },
    /// A file that is not taken for a binary, with the reason.
    Other {
        name: String,
        why: String,
    },
}

/// A change to the proposal, chosen in the list.
enum Edit {
    Original(usize),
    Own(usize),
    Beside(usize, usize),
    Out(usize),
}

#[derive(PartialEq)]
enum Wanted {
    Nothing,
    Close,
    Start,
    SortAgain,
}

/// Add to a line that is a name and what there is to say about it, shown as
/// one label that is cut off at the end. Spaces part the two, so that a
/// screen reader does too.
fn say(line: &mut egui::text::LayoutJob, words: &str, font: &egui::FontId, color: egui::Color32) {
    let gap = if line.text.is_empty() { "" } else { "   " };
    line.append(&format!("{gap}{words}"), 0., egui::TextFormat { font_id: font.clone(), color, ..Default::default() });
}

fn count(n: usize, one: &str, many: &str) -> String {
    format!("{n} {}", if n == 1 { one } else { many })
}

impl Browser {
    /// Ask for the folder, then read it in the background.
    pub(in crate::browser) fn import_binaries(&mut self, ctx: &egui::Context) {
        let Some(root) = self.root.clone() else { return };
        let Some(source) = rfd::FileDialog::new().set_title("Choose a folder of binaries").pick_folder() else { return };
        self.binaries.window = Some(Window::open(ctx, root, source));
    }

    pub(in crate::browser) fn show_binaries(&mut self, ctx: &egui::Context) {
        self.take_binaries();
        let Some(window) = &mut self.binaries.window else { return };
        // The plan was made for another projects folder.
        if self.root.as_deref() != Some(window.root.as_path()) {
            self.binaries.window = None;
            return;
        }
        window.poll();
        let mut open = true;
        let mut wanted = Wanted::Nothing;
        let size = ctx.content_rect().size();
        dialog::window(ctx, create::TITLE)
            .id(egui::Id::unique("browser-import-binaries"))
            .open(&mut open)
            .collapsible(false)
            .resizable(true)
            .default_width((size.x - 60.).clamp(320., 780.))
            .show(ctx, |ui| wanted = window.contents(ui, (size.y - 420.).clamp(100., 420.)));
        match wanted {
            Wanted::Nothing => {}
            Wanted::Close => open = false,
            Wanted::SortAgain => window.sort_again(ctx),
            Wanted::Start => match window.start(ctx) {
                Ok(running) => {
                    self.binaries.running = Some(running);
                    open = false;
                }
                Err(why) => window.problem = Some(why),
            },
        }
        if !open {
            self.binaries.window = None;
        }
    }

    /// Show the projects of a run that has ended in the list.
    fn take_binaries(&mut self) {
        if !self.binaries.running.as_ref().is_some_and(|running| running.made.ended.load(Ordering::Acquire)) {
            return;
        }
        let Some(running) = self.binaries.running.take() else { return };
        let made = std::mem::take(&mut *running.made.projects.lock().unwrap_or_else(std::sync::PoisonError::into_inner));
        // A run that made nothing says why in the job window.
        if !made.is_empty() {
            self.import_finished(&made, None);
            self.import_went_to(&running.run, made.len());
        }
    }
}

impl Window {
    fn open(ctx: &egui::Context, root: PathBuf, source: PathBuf) -> Self {
        let inside_project = source.ancestors().any(|folder| folder.extension().is_some_and(|e| e.eq_ignore_ascii_case(EXTENSION)));
        let mut window = Self {
            root,
            source,
            stop: Arc::default(),
            progress: Arc::default(),
            subfolders: true,
            details: true,
            stage: Stage::Failed("This folder is a project, or is inside one. Choose a folder that holds binary files.".into()),
            problem: None,
        };
        if !inside_project {
            window.read(ctx, None);
        }
        window
    }

    /// Read the folder and sort its files, or sort the files of a `folder`
    /// that was read before, off the frame.
    fn read(&mut self, ctx: &egui::Context, folder: Option<Arc<Folder>>) {
        let (root, source, subfolders) = (self.root.clone(), self.source.clone(), self.subfolders);
        let (stop, progress) = (self.stop.clone(), self.progress.clone());
        progress.compared.store(0, Ordering::Relaxed);
        self.problem = None;
        self.stage = Stage::Reading(Background::spawn(ctx, "lt-binaries-folder", move || {
            let folder = match folder {
                Some(folder) => folder,
                None => Arc::new(scan::read(&source, &stop, &progress)?),
            };
            let proposal = scan::sort(&folder, subfolders, &stop, &progress)?;
            Ok((folder, proposal, create::destination(&root, &source)))
        }));
    }

    /// Rule 1 was switched: sort the same files again.
    fn sort_again(&mut self, ctx: &egui::Context) {
        if let Stage::Ready(ready) = &self.stage {
            let folder = ready.folder.clone();
            self.read(ctx, Some(folder));
        }
    }

    fn poll(&mut self) {
        let Stage::Reading(job) = &self.stage else { return };
        let Some(answer) = job.answer("The folder could not be read.") else { return };
        self.stage = match answer {
            Ok((folder, proposal, destination)) => {
                let mut ready = Ready { folder, proposal, plan: Vec::new(), rows: Vec::new(), destination };
                ready.rebuild(self.details);
                Stage::Ready(Box::new(ready))
            }
            Err(why) => Stage::Failed(why),
        };
    }

    fn start(&self, ctx: &egui::Context) -> Result<create::Running, String> {
        let Stage::Ready(ready) = &self.stage else { return Err("The folder is still being read.".into()) };
        // A copy, so that the plan is still here if the job cannot start.
        create::start(ctx, &self.root, &self.source, ready.plan.clone())
    }

    fn contents(&mut self, ui: &mut egui::Ui, height: f32) -> Wanted {
        let Self { source, progress, subfolders, details, stage, problem, .. } = self;
        let mut wanted = Wanted::Nothing;
        match stage {
            Stage::Reading(_) => {
                let load = |n: &std::sync::atomic::AtomicUsize| n.load(Ordering::Relaxed);
                let (found, checked) = (load(&progress.found), load(&progress.checked));
                let text = if checked < found || found == 0 {
                    let read = round_size(progress.bytes.load(Ordering::Relaxed));
                    format!("Reading {}: {checked} of {} · {read}", source.display(), count(found, "file", "files"))
                } else {
                    format!("Comparing the files: {} measured", count(load(&progress.compared), "pair", "pairs"))
                };
                ui.horizontal(|ui| {
                    ui.add(egui::Spinner::new().size(14.));
                    ui.add(egui::Label::new(text).wrap());
                });
                ui.weak("Nothing is written while the folder is read, and nothing is sent.");
                ui.ctx().request_repaint_after(Duration::from_millis(200));
                dialog::actions(ui, |ui| {
                    if dialog::secondary(ui, "Cancel", true).clicked() {
                        wanted = Wanted::Close;
                    }
                });
            }
            Stage::Failed(why) => {
                ui.add(egui::Label::new(egui::RichText::new(why.as_str()).color(ui.visuals().error_fg_color)).wrap());
                dialog::actions(ui, |ui| {
                    if dialog::secondary(ui, "Close", true).clicked() {
                        wanted = Wanted::Close;
                    }
                });
            }
            Stage::Ready(ready) => {
                ready.summary(ui, &source.display().to_string());
                if ready.folder.files.iter().any(|file| !file.folder().is_empty())
                    && ui
                        .checkbox(subfolders, "Files in the same subfolder belong together")
                        .on_hover_text("Off: the files of a subfolder are sorted by name and content only. Sorting again undoes your changes to the list.")
                        .changed()
                {
                    wanted = Wanted::SortAgain;
                }
                if ui
                    .checkbox(details, "Fill in vehicle and ECU details from file and folder names")
                    .on_hover_text("A VIN, a make, a licence plate or an ECU type in a name goes into the project's details.")
                    .changed()
                {
                    ready.rebuild(*details);
                }
                ui.separator();
                if let Some(edit) = ready.list(ui, height) {
                    *problem = ready.apply(edit, *details).err();
                    // The menu belonged to a row that has moved.
                    egui::Popup::close_all(ui.ctx());
                }
                ui.separator();
                let (with, without) = ready.counts();
                if without > 0 {
                    let text = format!(
                        "{} no Original yet. Choose one with Change, or {} skipped.",
                        if without == 1 { "1 project has".to_owned() } else { format!("{without} projects have") },
                        if without == 1 { "it is" } else { "they are" }
                    );
                    crate::kit::notice(ui, icon::WARNING, pal().warning(), &text);
                }
                if let Some(why) = problem.as_deref() {
                    ui.add(egui::Label::new(egui::RichText::new(why).color(ui.visuals().error_fg_color)).wrap());
                }
                ui.weak("Nothing is written until you press Start. The files in the chosen folder are only read, and nothing is sent.");
                dialog::actions(ui, |ui| {
                    if dialog::secondary(ui, "Cancel", true).clicked() {
                        wanted = Wanted::Close;
                    }
                    let label = format!("Start: create {}", count(with, "project", "projects"));
                    if dialog::primary(ui, &label, with > 0)
                        .on_hover_text("Progress, Stop and a result for each project follow in the job window.")
                        .clicked()
                    {
                        wanted = Wanted::Start;
                    }
                });
            }
        }
        wanted
    }
}

impl Ready {
    fn rebuild(&mut self, details: bool) {
        self.plan = create::plan(&self.folder, &self.proposal, details);
        for planned in &mut self.plan {
            planned.skip = create::too_long(&self.destination, planned);
        }
        self.rows = rows(&self.folder, &self.proposal, &self.plan);
    }

    /// Projects that have an Original, and projects that still need one.
    fn counts(&self) -> (usize, usize) {
        let with = self.plan.iter().filter(|planned| planned.original.is_some() && planned.skip.is_none()).count();
        (with, self.plan.iter().filter(|planned| planned.original.is_none()).count())
    }

    fn apply(&mut self, edit: Edit, details: bool) -> Result<(), String> {
        let files = &self.folder.files;
        match edit {
            Edit::Original(file) => self.proposal.make_original(file),
            Edit::Own(file) => self.proposal.own_project(files, file),
            Edit::Beside(file, beside) => self.proposal.move_beside(files, file, beside)?,
            Edit::Out(file) => self.proposal.leave_out(files, file),
        }
        self.rebuild(details);
        Ok(())
    }

    /// From where, to where, and what was found.
    fn summary(&self, ui: &mut egui::Ui, source: &str) {
        let folder = &self.folder;
        let taken = folder.files.len() - self.proposal.left_out.len();
        ui.add(egui::Label::new(format!("From {source}")).wrap());
        ui.add(egui::Label::new(format!("Into a new folder: {}", self.destination.display())).wrap());
        if self.plan.is_empty() {
            ui.label("No binary files to import were found in this folder.");
        } else {
            ui.label(format!("{} from {}", count(self.plan.len(), "project", "projects"), count(taken, "file", "files")));
        }
        if folder.ols > 0 {
            let files = count(folder.ols, "WinOLS file is", "WinOLS files are");
            ui.weak(format!("{files} ignored here. Import project ▸ WinOLS folder brings those in."));
        }
        let mut unread = Vec::new();
        if folder.unread_folders > 0 {
            unread.push(format!("{} could not be read.", count(folder.unread_folders, "folder", "folders")));
        }
        if folder.deeper_folders > 0 {
            let (deep, was) =
                (count(folder.deeper_folders, "folder lies", "folders lie"), if folder.deeper_folders == 1 { "was" } else { "were" });
            unread.push(format!("{deep} more than {} folders deep and {was} not opened.", scan::DEPTH));
        }
        if !unread.is_empty() {
            crate::kit::notice(ui, icon::WARNING, pal().warning(), &unread.join(" "));
        }
    }

    /// The projects with their files, then what is left out. Only the rows in
    /// view are drawn.
    fn list(&self, ui: &mut egui::Ui, height: f32) -> Option<Edit> {
        let mut edit = None;
        let row = ui.spacing().interact_size.y;
        egui::ScrollArea::vertical().id_salt("binaries-rows").max_height(height).auto_shrink([false, true]).show_rows(
            ui,
            row,
            self.rows.len(),
            |ui, range| {
                for at in range {
                    let size = egui::vec2(ui.available_width(), row);
                    let layout = egui::Layout::left_to_right(egui::Align::Center);
                    ui.push_id(at, |ui| ui.allocate_ui_with_layout(size, layout, |ui| edit = self.row(ui, &self.rows[at]).or(edit.take())));
                }
            },
        );
        edit
    }

    fn row(&self, ui: &mut egui::Ui, row: &Row) -> Option<Edit> {
        let p = pal();
        let body = egui::TextStyle::Body.resolve(ui.style());
        let small = egui::TextStyle::Small.resolve(ui.style());
        let mut job = egui::text::LayoutJob::default();
        let mut edit = None;
        match row {
            Row::Project { title, about, details, warning } => {
                say(&mut job, title, &dialog::emphasis(ui.ctx(), body.size), p.ink);
                say(&mut job, about, &small, p.muted);
                if !details.is_empty() {
                    say(&mut job, details, &small, p.muted);
                }
                if !warning.is_empty() {
                    say(&mut job, warning, &small, p.warning());
                }
                ui.add(egui::Label::new(job).truncate());
            }
            Row::File { file, group, role, name, note, odd } => {
                ui.add_space(18.);
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    edit = self.change(ui, *file, *group);
                    ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                        let (badge, ink) = match role {
                            Role::Original => ("Original", p.success()),
                            Role::Version => ("Version", p.muted),
                            Role::Open => ("Original?", p.warning()),
                            Role::Copy => ("Copy", p.muted),
                        };
                        ui.add_sized([64., ui.available_height()], egui::Label::new(egui::RichText::new(badge).small().color(ink)));
                        say(&mut job, name, &body, p.ink);
                        say(&mut job, note, &small, if *odd { p.warning() } else { p.muted });
                        let found = &self.folder.files[*file];
                        let changed = found.modified.map_or_else(|| "unknown".into(), |at| crate::kit::plain_time(&fsio::format_utc(at)));
                        let tip = format!("{}\n{} bytes · last changed {changed} (UTC)\n{note}", found.name, found.size);
                        ui.add(egui::Label::new(job).truncate()).on_hover_text(tip);
                    });
                });
            }
            Row::Heading(title) => {
                dialog::heading(ui, title);
            }
            Row::Out { file, name } => {
                ui.add_space(18.);
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.button("Put back").on_hover_text("Bring it back as a project of its own").clicked() {
                        edit = Some(Edit::Own(*file));
                    }
                    ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| ui.add(egui::Label::new(name).truncate()));
                });
            }
            Row::Other { name, why } => {
                ui.add_space(18.);
                say(&mut job, name, &body, p.ink);
                say(&mut job, why, &small, p.muted);
                ui.add(egui::Label::new(job).truncate()).on_hover_text(format!("{name}\n{why}"));
            }
        }
        edit
    }

    /// What the user can do with one file of a project.
    fn change(&self, ui: &mut egui::Ui, file: usize, at: usize) -> Option<Edit> {
        let group = &self.proposal.groups[at];
        let several = group.members.len() > 1;
        let mut edit = None;
        ui.menu_button("Change", |ui| {
            if ui.add_enabled(several && group.original != Some(file), egui::Button::new("Make this the Original")).clicked() {
                edit = Some(Edit::Original(file));
            }
            if ui.add_enabled(several, egui::Button::new("Make a project of its own")).clicked() {
                edit = Some(Edit::Own(file));
            }
            ui.menu_button("Move to", |ui| {
                // A version is as long as its Original, so only those projects can take it.
                let size = self.folder.files[file].size;
                let fits = |other: &usize| *other != at && self.folder.files[self.proposal.groups[*other].members[0]].size == size;
                let targets: Vec<usize> = (0..self.proposal.groups.len()).filter(fits).collect();
                if targets.is_empty() {
                    ui.weak("No other project has files of this length.");
                }
                ui.set_min_width(240.);
                let row = ui.spacing().interact_size.y;
                egui::ScrollArea::vertical().max_height(260.).show_rows(ui, row, targets.len(), |ui, range| {
                    for &other in &targets[range] {
                        if ui.add(egui::Button::new(self.plan[other].label()).truncate()).clicked() {
                            edit = Some(Edit::Beside(file, self.proposal.groups[other].members[0]));
                        }
                    }
                });
            });
            if ui.button("Leave out").on_hover_text("The file is not imported. Put back undoes it").clicked() {
                edit = Some(Edit::Out(file));
            }
        });
        edit
    }
}

/// The list: each project with its Original first, then the files the user
/// took out, then the files that are not binaries.
fn rows(folder: &Folder, proposal: &Proposal, plan: &[create::Planned]) -> Vec<Row> {
    let files = &folder.files;
    let mut rows = Vec::new();
    for (at, (group, planned)) in proposal.groups.iter().zip(plan).enumerate() {
        let size = round_size(files[group.members[0]].size);
        let about = if group.members.len() == 1 { size } else { format!("{} files of {size}", group.members.len()) };
        rows.push(Row::Project {
            title: planned.label(),
            about,
            details: file_hints::describe(&planned.details),
            warning: match &planned.skip {
                Some(why) => format!("Will be skipped. {why}"),
                None if group.original.is_none() => "Choose the Original".to_owned(),
                None => String::new(),
            },
        });
        let home = files[group.original.unwrap_or(group.members[0])].folder();
        // The content of the files listed so far, to mark copies.
        let mut held: HashMap<&str, usize> = HashMap::new();
        for file in group.original.into_iter().chain(group.versions()) {
            let mut role = if group.original.is_none() { Role::Open } else { Role::Version };
            let mut note = proposal.why[file].text(files);
            let mut odd = false;
            let first = *held.entry(folder.sources[file].sha256.as_str()).or_insert(file);
            if group.original == Some(file) {
                role = Role::Original;
                if group.members.len() > 1 {
                    // Why it is the Original, then why it is in this project.
                    note = format!("{} · {note}", group.chosen.text());
                }
            } else if first != file {
                role = Role::Copy;
                note = format!("the same content as {}: it is not stored twice", files[first].file());
            } else if let Some(original) = group.original {
                let alike = folder.alike(file, original);
                odd = alike < LITTLE_IN_COMMON;
                // Never 100: the files are known to differ.
                note.push_str(&format!(" · about {:.0}% equal to the Original", (alike * 100.).floor().min(99.)));
            }
            let name = if files[file].folder() == home { files[file].file() } else { files[file].name.as_str() };
            rows.push(Row::File { file, group: at, role, name: name.to_owned(), note, odd });
        }
    }
    if !proposal.left_out.is_empty() {
        rows.push(Row::Heading(format!("Left out by you ({})", proposal.left_out.len())));
        rows.extend(proposal.left_out.iter().map(|&file| Row::Out { file, name: files[file].name.clone() }));
    }
    if !folder.left_out.is_empty() {
        rows.push(Row::Heading(format!("Not taken for binaries ({})", folder.left_out.len())));
        rows.extend(folder.left_out.iter().map(|(name, why)| Row::Other { name: name.clone(), why: why.clone() }));
    }
    rows
}
