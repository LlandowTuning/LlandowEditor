//! Opening a ZIP: it is unpacked into a temporary folder ([`archive`]), what it
//! holds is listed, and the chosen entry goes where the same file or folder
//! would go if it were loose. A zipped project is copied into the projects
//! folder and opened; a ZIP inside the ZIP is not followed.

pub(crate) mod archive;

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use eframe::egui;
use le_core::project::MANIFEST;
use le_services::ServiceRegistry;
use le_ui::dialog;
use tempfile::TempDir;

use crate::app::background::Background;
use crate::project::drop_in::{Kind, classify, is_ols};
use crate::{EditorWindow, ProjectTarget};

/// The most files the New project screen takes at once.
const MAX_TOGETHER: usize = 12;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum What {
    /// A project folder.
    Project,
    /// A file, as [`classify`] sees it.
    File(Kind),
}

#[derive(Debug, Clone)]
pub(crate) struct Item {
    /// Where it was unpacked to.
    pub path: PathBuf,
    /// Its path inside the ZIP, for the list.
    pub name: String,
    pub what: What,
}

/// The temporary folder and what is in it.
pub(crate) struct Unpacked {
    pub folder: TempDir,
    pub items: Vec<Item>,
}

enum State {
    Reading(Background<Result<Unpacked, String>>),
    Listing(Unpacked),
}

struct Open {
    /// The ZIP's file name.
    zip: String,
    state: State,
    _stop: StopOnDrop,
}

/// Cancelling ends the unpacking.
struct StopOnDrop(Arc<AtomicBool>);

impl Drop for StopOnDrop {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Release);
    }
}

/// A window's ZIP: the one being looked at, and the folders whose files are in use.
#[derive(Default)]
pub(crate) struct ZipOpen {
    open: Option<Open>,
    /// An import may read its file long after the choice, so a folder something
    /// was chosen from stays until the window closes.
    kept: Vec<TempDir>,
}

pub(crate) fn is_zip(path: &Path) -> bool {
    path.extension().is_some_and(|e| e.eq_ignore_ascii_case("zip")) && !path.is_dir()
}

/// What the archivers of macOS and Windows add beside the user's files.
fn is_clutter(name: &str) -> bool {
    let file = name.rsplit('/').next().unwrap_or(name);
    name.split('/').any(|part| part == "__MACOSX")
        || file.starts_with("._")
        || [".DS_Store", "Thumbs.db", "desktop.ini"].iter().any(|c| file.eq_ignore_ascii_case(c))
}

/// The folders of `files` that are projects, as paths inside the ZIP (`""` for
/// the ZIP's own top): a manifest, in a folder named as a project or beside an
/// `elements` folder.
fn projects(files: &[String]) -> Vec<String> {
    let mut found: Vec<String> = files
        .iter()
        .filter_map(|f| f.strip_suffix(MANIFEST).filter(|p| p.is_empty() || p.ends_with('/')))
        .filter(|prefix| {
            let named = prefix.to_ascii_lowercase().ends_with(".ltproj/");
            named || files.iter().any(|f| f.strip_prefix(prefix).is_some_and(|rest| rest.starts_with("elements/")))
        })
        .filter(|prefix| !is_clutter(prefix))
        .map(str::to_owned)
        .collect();
    found.sort();
    // A project's own files are never a second project.
    let mut outer: Vec<String> = Vec::new();
    for prefix in found {
        if !outer.iter().any(|o| prefix.starts_with(o.as_str())) {
            outer.push(prefix);
        }
    }
    outer
}

/// Unpack `zip` and say what it holds.
fn look(zip: &Path, stop: &AtomicBool) -> Result<Unpacked, String> {
    let folder = tempfile::Builder::new().prefix("llandow-zip-").tempdir().map_err(|e| format!("No temporary folder: {e}"))?;
    // Named after the ZIP: a project zipped without its folder takes this name,
    // and a path recorded with an import shows which ZIP it came from.
    let root = folder.path().join(zip.file_name().unwrap_or_default());
    std::fs::create_dir(&root).map_err(|e| format!("No temporary folder: {e}"))?;
    let files = archive::unpack(zip, &root, stop)?;
    let projects = projects(&files);
    let place = |name: &str| name.split('/').filter(|p| !p.is_empty()).fold(root.clone(), |path, part| path.join(part));
    let mut items: Vec<Item> = projects
        .iter()
        .map(|prefix| {
            let name = prefix.trim_end_matches('/');
            let name = if name.is_empty() { "The project in this ZIP".into() } else { name.to_owned() };
            Item { path: place(prefix), name, what: What::Project }
        })
        .collect();
    for name in files {
        if is_clutter(&name) || projects.iter().any(|p| name.starts_with(p.as_str())) {
            continue;
        }
        if stop.load(Ordering::Acquire) {
            break;
        }
        let path = place(&name);
        let what = What::File(if is_zip(&path) { Kind::Unknown("A ZIP inside a ZIP is not opened".into()) } else { classify(&path) });
        items.push(Item { path, name, what });
    }
    Ok(Unpacked { folder, items })
}

/// What one button for several files would take.
#[derive(Debug, Clone, PartialEq)]
enum Together {
    /// Two or more WinOLS projects, each its own project.
    Ols(Vec<PathBuf>),
    /// Binaries, and the one definition beside them, for one new project.
    New(Vec<PathBuf>),
}

impl Together {
    fn of(items: &[Item]) -> Option<Self> {
        let files = || items.iter().filter(|i| matches!(i.what, What::File(_)));
        let ols: Vec<PathBuf> = files().filter(|i| is_ols(&i.path)).map(|i| i.path.clone()).collect();
        if ols.len() > 1 {
            return Some(Self::Ols(ols));
        }
        let mut images: Vec<PathBuf> =
            files().filter(|i| !is_ols(&i.path) && matches!(i.what, What::File(Kind::Image(_)))).map(|i| i.path.clone()).collect();
        if images.len() < 2 {
            return None;
        }
        let mut definitions = files().filter(|i| i.path.extension().is_some_and(|e| e.eq_ignore_ascii_case("ltdef")));
        if let (Some(one), None) = (definitions.next(), definitions.next()) {
            images.push(one.path.clone());
        }
        Some(Self::New(images))
    }

    fn label(&self) -> String {
        match self {
            Self::Ols(paths) => format!("Import all {} WinOLS projects", paths.len()),
            Self::New(paths) => format!("New project from all {} files", paths.len()),
        }
    }

    fn too_many(&self) -> bool {
        matches!(self, Self::New(paths) if paths.len() > MAX_TOGETHER)
    }
}

/// What choosing the item does, and whether it can be chosen. A file the editor
/// does not know may still be for a converter, as a loose one would be.
fn offer(item: &Item, project_open: bool, registry: &ServiceRegistry) -> (String, bool) {
    let What::File(kind) = &item.what else { return (Kind::Project.describe(project_open), true) };
    if is_ols(&item.path) {
        return ("WinOLS project: import it as a new project".into(), true);
    }
    let ext = item.path.extension().map(|e| e.to_string_lossy().into_owned()).unwrap_or_default();
    let converted = || {
        ext.eq_ignore_ascii_case("hexdump")
            || !registry.file_converters().is_empty()
            || registry.ready_converter_extensions(le_services::ServiceKind::MapConvert).iter().any(|e| e.eq_ignore_ascii_case(&ext))
    };
    let usable = match kind {
        Kind::Unknown(_) => !is_zip(&item.path) && converted(),
        _ => true,
    };
    (kind.describe(project_open), usable)
}

enum Choice {
    One(usize),
    All,
}

impl EditorWindow {
    /// Unpack a ZIP into a temporary folder, away from the screen, to list it.
    pub(crate) fn open_zip(&mut self, path: PathBuf) {
        if self.import_busy() {
            self.report_drop("Finish the current import first.".into());
            return;
        }
        let zip = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
        let stop = Arc::new(AtomicBool::new(false));
        let flag = stop.clone();
        let job = Background::spawn(&self.ctx, "open-zip", move || look(&path, &flag));
        self.zip.open = Some(Open { zip, state: State::Reading(job), _stop: StopOnDrop(stop) });
    }

    /// The list of what the ZIP holds, or the wait for it.
    pub(crate) fn show_zip(&mut self, ctx: &egui::Context) {
        let Some(mut open) = self.zip.open.take() else { return };
        if let State::Reading(job) = &open.state {
            match job.answer("The ZIP could not be read.") {
                Some(Ok(unpacked)) => open.state = State::Listing(unpacked),
                Some(Err(why)) => {
                    self.report_drop(format!("{}: {why}", open.zip));
                    return;
                }
                None => ctx.request_repaint_after(std::time::Duration::from_millis(40)),
            }
        }
        let project_open = self.project.is_some();
        let registry = self.plugins.services();
        let mut choice = None;
        let mut close = false;
        let modal = dialog::modal(ctx, egui::Id::unique(("zip-open", ctx.viewport_id()))).show(ctx, |ui| {
            ui.set_width((ctx.content_rect().width() - 56.0).clamp(240.0, 560.0));
            ui.heading("Open a ZIP");
            ui.label(&open.zip);
            ui.add_space(6.0);
            let together = match &open.state {
                State::Reading(_) => {
                    ui.spinner();
                    ui.label("Unpacking into a temporary folder…");
                    None
                }
                State::Listing(unpacked) => {
                    if unpacked.items.is_empty() {
                        ui.label("Nothing in this ZIP can be opened.");
                    }
                    let row = ui.spacing().interact_size.y * 2.0;
                    let height = (ctx.content_rect().height() - 230.0).clamp(96.0, 420.0);
                    egui::ScrollArea::vertical().max_height(height).show_rows(ui, row, unpacked.items.len(), |ui, rows| {
                        for n in rows {
                            let item = &unpacked.items[n];
                            let (what, usable) = offer(item, project_open, registry);
                            ui.allocate_ui_with_layout(
                                egui::vec2(ui.available_width(), row),
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    if ui.add_enabled(usable, egui::Button::new("Open")).clicked() {
                                        choice = Some(Choice::One(n));
                                    }
                                    ui.with_layout(egui::Layout::top_down(egui::Align::Min), |ui| {
                                        ui.add(egui::Label::new(&item.name).truncate());
                                        ui.add(egui::Label::new(egui::RichText::new(what).weak()).truncate());
                                    });
                                },
                            );
                        }
                    });
                    Together::of(&unpacked.items)
                }
            };
            dialog::actions(ui, |ui| {
                close = dialog::secondary(ui, "Cancel", true).clicked();
                if let Some(together) = together {
                    let button = dialog::primary(ui, &together.label(), !together.too_many());
                    if button.clicked() {
                        choice = Some(Choice::All);
                    }
                    button.on_disabled_hover_text(format!("At most {MAX_TOGETHER} files at once. Open them one at a time."));
                }
            });
        });
        match choice {
            Some(Choice::One(n)) => self.choose_from_zip(open, n),
            Some(Choice::All) => self.choose_all_from_zip(open),
            None if close || modal.should_close() => {}
            None => self.zip.open = Some(open),
        }
    }

    /// Send one entry where the same thing would go if it were not zipped.
    fn choose_from_zip(&mut self, open: Open, n: usize) {
        let State::Listing(unpacked) = open.state else { return };
        let Some(item) = unpacked.items.get(n).cloned() else { return };
        match item.what {
            What::Project => self.open_zipped_project(&item.path),
            What::File(_) => {
                self.zip.kept.push(unpacked.folder);
                self.drop_file(item.path);
            }
        }
    }

    /// Copy the unpacked project into the projects folder, under a free name,
    /// and open the copy. The temporary folder is not needed afterwards.
    fn open_zipped_project(&mut self, source: &Path) {
        let Some(root) = self.projects_root() else { return };
        match le_core::project::import_project(source, &root) {
            Ok(copy) => {
                self.load_project(ProjectTarget::Open(copy));
            }
            Err(e) => self.report_problem(format!("The project was not imported: {e}")),
        }
    }

    fn choose_all_from_zip(&mut self, open: Open) {
        let State::Listing(unpacked) = open.state else { return };
        let Some(together) = Together::of(&unpacked.items).filter(|t| !t.too_many()) else { return };
        match together {
            Together::Ols(paths) => {
                self.zip.kept.push(unpacked.folder);
                self.import_ols_projects(paths);
            }
            Together::New(paths) => {
                let Some(root) = self.projects_root() else { return };
                self.zip.kept.push(unpacked.folder);
                self.begin_incoming(paths, crate::services::converting::Purpose::New { root, destination: None, chips: None });
            }
        }
    }
}

#[cfg(test)]
mod tests;
