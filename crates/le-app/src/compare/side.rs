//! Compare sides: what the hex view is
//! compared with, and the "Compare with…" window that chooses it.
//!
//! A comparison has two sides. Side A is this project's working copy. Side B
//! is a version of this project, or a version of another project found under
//! the projects folder. Each side has its own reference (none, a version of its
//! project, or the other side).
//!
//! Choosing side B opens the compare window (`link_window`), which shows the
//! two sides lined up at an offset, each against its own reference.

use std::cell::OnceCell;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use crate::browser::{IndexUpdate, Refresh};

use eframe::egui::{self, RichText};
use le_core::index::Index;
use le_core::project::{Error, Project};
use le_ui::dialog;

use crate::chrome::{icon, semibold};
use crate::kit::{TabItem, chip, command, glyph, notice, side_badge, tabs, version_row};
use crate::theme::pal;
use crate::workspace::OpenEditor;

/// What a side is compared against.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Reference {
    /// Nothing: the side is shown on its own.
    None,
    /// The version marked Original in the side's project (it follows the marker).
    #[default]
    Original,
    /// A version of the side's project.
    Version(String),
    /// The other side's bytes.
    OtherSide,
}

/// Where a side's bytes come from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Source {
    /// The project open in the editor.
    ThisProject,
    /// Another project, by its folder.
    Other(PathBuf),
}

/// One side of a comparison.
pub struct CompareSide {
    pub source: Source,
    /// The other project, open for reading. `None` for this project, which the
    /// editor holds.
    pub project: Option<Project>,
    /// The version shown; `None` is this project's working copy.
    pub version_id: Option<String>,
    pub reference: Reference,
    /// The active element of the version, read when the side was chosen. For this
    /// project's working copy it is a snapshot: read `Project::working` for
    /// the current bytes.
    pub bytes: Vec<u8>,
    /// The project's name and the version's, for titles and the status bar.
    pub project_name: String,
    pub version_name: String,
    /// Edits to this side are refused: another project is opened for reading.
    pub read_only: bool,
}

/// Open another project for a compare side. It must not take the writer lock
/// from whoever is editing it.
pub fn open_side(root: &Path) -> Result<Project, Error> {
    Project::open_read_only(root)
}

impl CompareSide {
    /// This project's working copy: side A.
    #[cfg(test)]
    pub fn working_copy(this: &Project) -> Self {
        CompareSide {
            source: Source::ThisProject,
            project: None,
            version_id: None,
            reference: Reference::Original,
            bytes: this.working(this.active_index()).map(<[u8]>::to_vec).unwrap_or_default(),
            project_name: this.manifest().name.clone(),
            version_name: "working copy".into(),
            read_only: !this.is_writable(),
        }
    }

    /// A version of the project open in the editor.
    pub fn this_version(this: &Project, version_id: &str) -> Result<Self, Error> {
        let bytes = this.version_bytes(version_id, this.active_index())?.to_vec();
        Ok(CompareSide {
            source: Source::ThisProject,
            project: None,
            version_id: Some(version_id.to_string()),
            reference: Reference::Original,
            bytes,
            project_name: this.manifest().name.clone(),
            version_name: this.version(version_id).map(|v| v.name.clone()).unwrap_or_default(),
            // A saved version never changes.
            read_only: true,
        })
    }

    /// A version of another project, opened with [`open_side`].
    #[cfg(test)]
    pub fn other_version(root: &Path, version_id: &str) -> Result<Self, Error> {
        Self::other_memory(root, version_id, None)
    }

    pub fn other_memory(root: &Path, version_id: &str, element: Option<&str>) -> Result<Self, Error> {
        let mut project = open_side(root)?;
        if let Some(element) = element {
            let Some(index) = project.manifest().elements.iter().position(|e| e.element_id == element) else {
                return Err(Error::Invalid { path: root.to_owned(), reason: "The selected memory is unavailable.".into() });
            };
            if !project.set_active_index(index) {
                return Err(Error::UnknownElement(index));
            }
        }
        let bytes = project.version_bytes(version_id, project.active_index())?.to_vec();
        Ok(CompareSide {
            source: Source::Other(root.to_path_buf()),
            project_name: project.manifest().name.clone(),
            version_name: project.version(version_id).map(|v| v.name.clone()).unwrap_or_default(),
            project: Some(project),
            version_id: Some(version_id.to_string()),
            reference: Reference::Original,
            bytes,
            read_only: true,
        })
    }

    /// The side's project: its own, or `this` for this project.
    pub fn project<'a>(&'a self, this: &'a Project) -> &'a Project {
        self.project.as_ref().unwrap_or(this)
    }

    /// The bytes this side is compared against, or `None` for no reference.
    #[cfg(test)]
    pub fn reference_bytes(&self, this: &Project, other: &CompareSide) -> Result<Option<Vec<u8>>, Error> {
        let p = self.project(this);
        Ok(match &self.reference {
            Reference::None => None,
            Reference::Original => Some(p.original(p.active_index()).map(<[u8]>::to_vec).unwrap_or_default()),
            Reference::Version(id) => Some(p.version_bytes(id, p.active_index())?.to_vec()),
            Reference::OtherSide => Some(other.bytes.clone()),
        })
    }

    /// "project · version", for the status bar and titles.
    pub fn title(&self) -> String {
        match self.source {
            Source::ThisProject => self.version_name.clone(),
            Source::Other(_) => format!("{} · {}", self.project_name, self.version_name),
        }
    }

    /// A short name for the reference, e.g. "Original" or "none".
    #[cfg(test)]
    pub fn reference_name(&self, this: &Project) -> String {
        reference_label(&self.reference, self.project(this))
    }
}

/// A short name for a reference of a side of `p`.
pub fn reference_label(r: &Reference, p: &Project) -> String {
    match r {
        Reference::None => "none".into(),
        Reference::Original => "Original".into(),
        Reference::Version(id) => p.version(id).map_or_else(|| "a deleted version".into(), |v| v.name.clone()),
        Reference::OtherSide => "the other side".into(),
    }
}

/// What the editor must do after a choice in the window.
#[derive(Debug, PartialEq)]
pub enum Effect {
    /// Side B was chosen: show the compare window.
    Open,
    /// Stop comparing: back to the single view, against the Original.
    Stop,
}

/// The tabs of the "Compare with…" window.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PickerTab {
    #[default]
    ThisProject,
    OpenProjects,
    OtherProjects,
}

/// Express open folders in the spelling used by this index. The index walks
/// directories without following links, so resolve only the root and aliases
/// of open folders, never each indexed entry (or each version).
#[derive(Default)]
struct ProjectFolders {
    canonical_root: OnceCell<Option<PathBuf>>,
    indexed: HashMap<PathBuf, PathBuf>,
}

impl ProjectFolders {
    fn lookup(&mut self, root: &Path, index: &Index, path: &Path) -> PathBuf {
        if let Some(known) = self.indexed.get(path) {
            return known.clone();
        }
        let exact = path.strip_prefix(root).is_ok_and(|rel| index.entries.iter().any(|e| rel == Path::new(&e.rel_path)));
        let mut indexed = path.to_path_buf();
        if !exact
            && let Some(base) = self.canonical_root.get_or_init(|| canonical_folder(root))
            && let Some(target) = canonical_folder(path)
            && let Ok(rel) = target.strip_prefix(base)
        {
            indexed = root.join(rel);
        }
        self.indexed.insert(path.to_path_buf(), indexed.clone());
        indexed
    }
}

fn canonical_folder(path: &Path) -> Option<PathBuf> {
    #[cfg(test)]
    tests::FOLDER_LOOKUPS.with(|count| count.set(count.get() + 1));
    path.canonicalize().ok()
}

/// One refresh per opening of the picker, only if the folder list is used.
#[derive(Default)]
enum ProjectRefresh {
    #[default]
    Idle,
    Deferred {
        index_file: Option<PathBuf>,
    },
    Running(Refresh),
}

/// The "Compare with…" window, and the sides it chose.
#[derive(Default)]
pub struct ComparePicker {
    pub open: bool,
    /// Side A's reference: this project's working copy against what.
    pub a_reference: Reference,
    /// Side B, once chosen.
    pub side_b: Option<CompareSide>,
    /// Why the last choice did not load.
    pub problem: Option<String>,
    /// Shown when side B differs in length: the workspace lines them up.
    pub note: Option<String>,
    /// "Compare maps" was pressed: the editor opens the maps view of the comparison.
    pub maps_requested: bool,
    /// The projects open in the app's other windows: folder, name, and whether
    /// this window is compared with it now.
    pub open_projects: Vec<(PathBuf, String, bool)>,
    /// The same windows in the same order, distinguished by editor ID even if they share a project.
    pub(crate) open_editors: Vec<OpenEditor>,
    pub(crate) link_editor: Option<u64>,
    /// A project to compare with in a window of its own (opened if it is not).
    pub link_requested: Option<PathBuf>,
    /// A command for the linked windows: stop, or show the other window.
    pub link_cmd: Option<crate::compare::link::Cmd>,
    /// "Open another project in a new window" was pressed.
    pub new_window_requested: bool,
    /// The tab showing.
    pub tab: PickerTab,
    root: Option<PathBuf>,
    index: Option<Arc<Index>>,
    folders: ProjectFolders,
    external_memory: HashMap<PathBuf, String>,
    refresh: ProjectRefresh,
}

impl ComparePicker {
    /// Retain the last snapshot for this folder. The other two tabs need
    /// neither the saved index nor a scan of the projects folder.
    pub fn open(&mut self, root: Option<PathBuf>, index_file: Option<PathBuf>) {
        self.open = true;
        self.problem = None;
        // Linked with another window: start where that comparison is shown.
        if self.open_projects.iter().any(|(_, _, linked)| *linked) {
            self.tab = PickerTab::OpenProjects;
        }
        self.folders = ProjectFolders::default();
        if self.root != root {
            self.index = root.as_deref().map(|r| Arc::new(Index::empty(r)));
        }
        self.root = root;
        self.refresh = if self.root.is_some() { ProjectRefresh::Deferred { index_file } } else { ProjectRefresh::Idle };
    }

    fn start_refresh(&mut self) {
        let ProjectRefresh::Deferred { index_file } = &mut self.refresh else { return };
        let (Some(root), Some(index)) = (&self.root, &self.index) else { return };
        self.refresh = match Refresh::compare(root.clone(), index_file.take(), index.clone()) {
            Ok(job) => ProjectRefresh::Running(job),
            Err(e) => {
                self.problem = Some(format!("Could not start the project list update. {e}"));
                ProjectRefresh::Idle
            }
        };
    }

    fn poll_refresh(&mut self, ctx: &egui::Context) {
        self.start_refresh();
        let ProjectRefresh::Running(job) = &self.refresh else { return };
        match job.poll(ctx) {
            Some(IndexUpdate::Cached(index)) => self.index = Some(index),
            Some(IndexUpdate::Done(result)) => {
                self.refresh = ProjectRefresh::Idle;
                if let Some(done) = result {
                    self.index = Some(done.index);
                    if done.problem.is_some() {
                        self.problem = done.problem;
                    }
                } else {
                    self.problem = Some("The project list update stopped.".into());
                }
            }
            None => {}
        }
    }

    /// Wait for the project list to be refreshed (tests).
    #[cfg(test)]
    pub fn wait_for_projects(&mut self) {
        self.start_refresh();
        if let ProjectRefresh::Running(job) = std::mem::take(&mut self.refresh)
            && let Some(result) = job.wait()
        {
            self.index = Some(result.index);
        }
    }

    /// Stop comparing: side B goes, the baseline goes back to the Original.
    pub fn stop(&mut self) {
        self.side_b = None;
        self.note = None;
        self.problem = None;
    }

    /// The project closed or another opened: forget both sides.
    pub fn forget(&mut self) {
        // Keep the other windows, but never take a pending link or a version
        // chosen for the previous document into its replacement.
        *self = Self {
            open_projects: std::mem::take(&mut self.open_projects),
            open_editors: std::mem::take(&mut self.open_editors),
            ..Self::default()
        };
    }

    /// What the hex view is compared with, for the status bar.
    pub fn baseline_label(&self) -> String {
        match &self.side_b {
            Some(b) => format!("comparing with {}", b.title()),
            None => "compared with Original".into(),
        }
    }

    /// The same while two open windows are compared and this one is measured
    /// against something other than its Original.
    pub fn live_baseline_label(&self, project: &Project) -> Option<String> {
        (self.side_b.is_none() && self.a_reference != Reference::Original)
            .then(|| format!("compared with {}", reference_label(&self.a_reference, project)))
    }

    /// Make `side` side B and ask for the compare workspace. When its length
    /// differs from `len` a note says the workspace lines the files up.
    /// Side B's reference is kept when it still makes sense for the new side.
    pub fn set_side_b(&mut self, mut side: CompareSide, len: usize) -> Option<Effect> {
        if let Some(old) = &self.side_b {
            side.reference = match &old.reference {
                Reference::Version(_) if old.source != side.source => Reference::Original,
                Reference::Version(id) if side.project.as_ref().is_some_and(|p| p.version(id).is_none()) => Reference::Original,
                r => r.clone(),
            };
        }
        self.problem = None;
        self.note = (side.bytes.len() != len).then(|| {
            format!(
                "{} is {} bytes and this file is {} bytes. The compare window lines them up at an offset: Find looks for it around the cursor.",
                side.title(),
                side.bytes.len(),
                len
            )
        });
        self.side_b = Some(side);
        Some(Effect::Open)
    }

    /// The version of this project side B shows, if it is one.
    pub fn this_project_version(&self) -> Option<&str> {
        self.side_b.as_ref().filter(|b| b.source == Source::ThisProject).and_then(|b| b.version_id.as_deref())
    }

    pub fn show(&mut self, ctx: &egui::Context, this: Option<&Project>) -> Option<Effect> {
        if !self.open {
            return None;
        }
        let Some(this) = this else {
            self.open = false;
            return None;
        };
        let len = this.working(this.active_index()).map_or(0, <[u8]>::len);
        let mut chosen: Option<Result<CompareSide, Error>> = None;
        let mut effect = None;
        let mut open = self.open;
        let p = pal();
        dialog::window(ctx, "Compare with").open(&mut open).default_width(600.).collapsible(false).show(ctx, |ui| {
            ui.spacing_mut().item_spacing.y = 6.0;
            let name_font = semibold(egui::TextStyle::Body.resolve(ui.style()).size);
            // The two sides now: A is the working copy and the version it sits on, B what it is compared with.
            let file = this.versions();
            let base = this.version(&file.working_base_version_id).map_or_else(String::new, |v| v.name.clone());
            let linked = self
                .open_projects
                .iter()
                .enumerate()
                .find(|(_, (_, _, linked))| *linked)
                .map(|(i, (_, name, _))| self.open_editors.get(i).map_or_else(|| name.clone(), editor_title));
            egui::Frame::new()
                .fill(p.surface)
                .stroke(egui::Stroke::new(1.0, p.line))
                .corner_radius(6.0)
                .inner_margin(egui::Margin::symmetric(10, 8))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.horizontal(|ui| {
                        side_badge(ui, "A", true);
                        ui.add(egui::Label::new(RichText::new(&this.manifest().name).font(name_font.clone()).color(p.ink)).truncate());
                    });
                    ui.horizontal(|ui| {
                        ui.add_space(26.0);
                        let working = format!("Working copy on {base}");
                        ui.add(egui::Label::new(RichText::new(&working).color(p.muted)).truncate()).on_hover_text(working);
                        if this.has_working_changes() {
                            chip(ui, icon::EDIT, "edits not saved as a version", crate::theme::pal().warning());
                        }
                    });
                    ui.add_space(2.0);
                    ui.horizontal(|ui| {
                        let b = self
                            .side_b
                            .as_ref()
                            .map(CompareSide::title)
                            .or_else(|| linked.as_ref().map(|name| format!("{name}, in its own window")));
                        side_badge(ui, "B", b.is_some());
                        match b {
                            Some(title) => ui
                                .add(egui::Label::new(RichText::new(&title).font(name_font.clone()).color(p.ink)).truncate())
                                .on_hover_text(title),
                            None => {
                                ui.add(egui::Label::new(RichText::new("Nothing yet: choose what to compare with below").color(p.muted)))
                            }
                        };
                    });
                });
            let items = [
                TabItem::new(PickerTab::ThisProject, "This project").icon(icon::VERSIONS),
                TabItem {
                    count: (!self.open_projects.is_empty()).then_some(self.open_projects.len()),
                    ..TabItem::new(PickerTab::OpenProjects, "Open editors").icon(icon::WINDOWS)
                },
                TabItem::new(PickerTab::OtherProjects, "Other projects").icon(icon::PROJECT),
            ];
            if let Some(t) = tabs(ui, self.tab, &items) {
                self.tab = t;
            }
            let hint = |ui: &mut egui::Ui, text: &str| {
                ui.add(egui::Label::new(RichText::new(text).small().color(p.muted)).wrap());
            };
            match self.tab {
                PickerTab::ThisProject => {
                    hint(ui, "Compare with a saved, read-only version. Choose Open editors to include unsaved edits in another window.");
                    egui::ScrollArea::vertical().id_salt("compare-this").max_height(240.0).auto_shrink([false, true]).show(ui, |ui| {
                        ui.spacing_mut().item_spacing.y = 2.0;
                        for v in file.versions.iter().rev() {
                            let picked = self.this_project_version() == Some(v.version_id.as_str());
                            let original = v.version_id == file.original_version_id;
                            let mut tags = Vec::new();
                            if original && v.name != "Original" {
                                tags.push("original");
                            }
                            if v.version_id == file.working_base_version_id {
                                tags.push("the working copy is on it");
                            }
                            if version_row(ui, &v.name, &tags, &v.created_at, original, picked)
                                .on_hover_text("Compare with this version, side by side")
                                .clicked()
                            {
                                chosen = Some(CompareSide::this_version(this, &v.version_id));
                            }
                        }
                    });
                }
                PickerTab::OpenProjects => {
                    if self.open_projects.is_empty() {
                        hint(ui, "Open another version from Versions, or open a different project to compare the two windows.");
                    } else {
                        hint(ui, "Compare the two working copies, including unsaved edits. Each editor keeps its own undo history.");
                        egui::ScrollArea::vertical().id_salt("compare-open").max_height(240.).auto_shrink([false, true]).show(ui, |ui| {
                            for (i, (root, name, linked)) in self.open_projects.iter().enumerate() {
                                let editor = self.open_editors.get(i);
                                let title = editor.map_or_else(|| name.clone(), editor_title);
                                egui::Frame::new()
                                    .fill(p.surface)
                                    .stroke(egui::Stroke::new(1.0, if *linked { p.accent.gamma_multiply(0.5) } else { p.line }))
                                    .corner_radius(6.0)
                                    .inner_margin(egui::Margin::symmetric(8, 6))
                                    .show(ui, |ui| {
                                        ui.set_width(ui.available_width());
                                        ui.horizontal(|ui| {
                                            let (r, _) = ui.allocate_exact_size(egui::vec2(20.0, 20.0), egui::Sense::hover());
                                            glyph(ui, r.center(), icon::NEW_WINDOW, 13.0, p.accent);
                                            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                                if !*linked
                                                    && command(ui, icon::DIFF, "Compare", true, true)
                                                        .on_hover_text("Compare with this editor, including unsaved edits")
                                                        .clicked()
                                                {
                                                    self.link_editor = editor.map(|e| e.id);
                                                    self.link_requested = editor.is_none().then(|| root.clone());
                                                }
                                                if *linked {
                                                    chip(ui, icon::CHECK, "compared with now", p.accent);
                                                }
                                                ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                                                    ui.add(
                                                        egui::Label::new(RichText::new(&title).font(name_font.clone()).color(p.ink))
                                                            .truncate(),
                                                    )
                                                    .on_hover_text(format!("{title}\n{}", root.display()));
                                                });
                                            });
                                        });
                                        if *linked {
                                            ui.horizontal_wrapped(|ui| {
                                                ui.add_space(26.0);
                                                if command(ui, icon::NEW_WINDOW, "Show window", false, true)
                                                    .on_hover_text("Bring that editor to the front")
                                                    .clicked()
                                                {
                                                    self.link_cmd = Some(crate::compare::link::Cmd::ShowOther);
                                                }
                                                if command(ui, icon::TABLE, "Compare window", false, true)
                                                    .on_hover_text("Show both files together and send each edit to its own window")
                                                    .clicked()
                                                {
                                                    self.link_cmd = Some(crate::compare::link::Cmd::CompareWindow);
                                                }
                                                if command(ui, icon::CLOSE, "Stop comparing", false, true)
                                                    .on_hover_text("Stop lining the two windows up; both stay open")
                                                    .clicked()
                                                {
                                                    self.link_cmd = Some(crate::compare::link::Cmd::Unlink);
                                                }
                                            });
                                        }
                                    });
                            }
                        });
                    }
                    if command(ui, icon::ADD, "Open another project in a new window", false, true).clicked() {
                        self.new_window_requested = true;
                    }
                }
                PickerTab::OtherProjects => {
                    hint(ui, "Compare with a working copy in another window, or select a saved version for read-only comparison.");
                    let mut link = None;
                    self.other_projects(ui, this, len, &mut chosen, &mut link);
                    if link.is_some() {
                        self.link_requested = link;
                    }
                }
            }
            ui.separator();
            self.references(ui, this);
            if let Some(n) = &self.note {
                notice(ui, icon::INFO, crate::theme::pal().warning(), n);
            }
            if let Some(problem) = &self.problem {
                notice(ui, icon::WARNING, ui.visuals().error_fg_color, problem);
            }
            dialog::actions(ui, |ui| {
                let enabled = self.side_b.is_some();
                if command(ui, icon::CLOSE, "Stop comparing", false, enabled).on_hover_text("Compare with the Original again").clicked() {
                    self.stop();
                    effect = Some(Effect::Stop);
                }
                if command(ui, icon::LIST, "Compare maps", true, enabled)
                    .on_hover_text("List this project's maps: which changed, where each is in side B, and how they differ")
                    .clicked()
                {
                    self.maps_requested = true;
                }
            });
        });
        self.open = open;
        match chosen {
            Some(Ok(side)) => effect = self.set_side_b(side, len),
            Some(Err(e)) => self.problem = Some(format!("Could not load that version: {e}")),
            None => {}
        }
        effect
    }

    /// Every other project under the projects folder, with its versions.
    fn other_projects(
        &mut self,
        ui: &mut egui::Ui,
        this: &Project,
        len: usize,
        chosen: &mut Option<Result<CompareSide, Error>>,
        link: &mut Option<PathBuf>,
    ) {
        // While another tab is visible the job can finish without waking
        // that tab for polling. Its result stays available here.
        self.poll_refresh(ui.ctx());
        let refreshing = matches!(self.refresh, ProjectRefresh::Running(_));
        let (Some(root), Some(index)) = (&self.root, &self.index) else {
            ui.weak("No projects folder has been chosen.");
            return;
        };
        if index.entries.is_empty() && refreshing {
            ui.weak("Looking for projects…");
            return;
        }
        let mut indexed = |path: &Path| self.folders.lookup(root, index, path);
        let here = indexed(this.root());
        let mut others = index
            .entries
            .iter()
            .filter_map(|e| {
                let summary = e.summary.as_ref()?;
                let path = index.path_of(root, e);
                (path != here).then_some((e, summary, path))
            })
            .peekable();
        if others.peek().is_none() {
            ui.weak(if refreshing { "Looking for projects…" } else { "No other projects." });
            return;
        }
        let mut open = HashMap::new();
        for (i, (path, _, linked)) in self.open_projects.iter().enumerate() {
            open.entry(indexed(path)).or_insert_with(Vec::new).push((self.open_editors.get(i), *linked));
        }
        let selected = self.side_b.as_ref().and_then(|b| match &b.source {
            Source::Other(path) => Some((indexed(path), b.version_id.as_deref()?)),
            Source::ThisProject => None,
        });
        egui::ScrollArea::vertical().id_salt("compare-others").max_height(220.0).auto_shrink([false, true]).show(ui, |ui| {
            for (e, s, path) in others {
                let selected_memory =
                    self.external_memory.get(&path).and_then(|id| s.elements.iter().find(|e| &e.element_id == id)).or(s.elements.first());
                let length = selected_memory.map_or(0, |x| x.length as usize);
                let mut header = e.name().to_string();
                if length != len {
                    header.push_str(&format!("  ({length} bytes)"));
                }
                let open_in = open.get(&path);
                if open_in.is_some() {
                    header.push_str("  — open in another window");
                }
                egui::CollapsingHeader::new(header).id_salt(("compare-project", &e.rel_path)).show(ui, |ui| {
                    if let Some(editors) = open_in {
                        for &(editor, linked) in editors {
                            ui.horizontal(|ui| {
                                let label = if linked { "Comparing" } else { "Compare" };
                                if command(ui, icon::NEW_WINDOW, label, false, !linked)
                                    .on_hover_text("Compare with this working copy")
                                    .clicked()
                                {
                                    if let Some(editor) = editor {
                                        self.link_editor = Some(editor.id);
                                    } else {
                                        *link = Some(path.clone());
                                    }
                                }
                                let title = editor.map_or_else(|| "Open window".to_owned(), editor_title);
                                ui.add(egui::Label::new(&title).truncate()).on_hover_text(title);
                            });
                        }
                    } else if command(ui, icon::NEW_WINDOW, "Open in a window and compare", false, true)
                        .on_hover_text("Open this project in a new editor and compare the two windows")
                        .clicked()
                    {
                        *link = Some(path.clone());
                    }
                    ui.spacing_mut().item_spacing.y = 2.0;
                    let mut memory = selected_memory.map(|e| e.element_id.clone());
                    if s.elements.len() > 1 {
                        for e in &s.elements {
                            if ui
                                .selectable_value(&mut memory, Some(e.element_id.clone()), format!("{} · {} B", e.name, e.length))
                                .clicked()
                            {
                                self.external_memory.insert(path.clone(), e.element_id.clone());
                            }
                        }
                    }
                    let selected_version = selected.as_ref().filter(|(p, _)| *p == path).map(|(_, id)| *id);
                    for v in &s.versions {
                        let picked = selected_version == Some(v.version_id.as_str());
                        let original = v.version_id == s.original_version_id;
                        let tags: &[&str] = if original && v.name != "Original" { &["original"] } else { &[] };
                        if version_row(ui, &v.name, tags, &v.created_at, original, picked)
                            .on_hover_text("Compare with this version, read-only, in this window")
                            .clicked()
                        {
                            *chosen = Some(CompareSide::other_memory(&path, &v.version_id, memory.as_deref()));
                        }
                    }
                });
            }
        });
    }

    /// A reference picker for each side.
    fn references(&mut self, ui: &mut egui::Ui, this: &Project) {
        dialog::heading(ui, "Reference versions");
        egui::Grid::new("compare-references").num_columns(3).spacing([8.0, 6.0]).show(ui, |ui| {
            side_badge(ui, "A", true);
            ui.label("This project against");
            reference_combo(ui, "compare-ref-a", "Side A reference", &mut self.a_reference, this, true);
            ui.end_row();
            side_badge(ui, "B", self.side_b.is_some());
            match &mut self.side_b {
                Some(b) => {
                    let ro = if b.read_only { " (read-only)" } else { "" };
                    ui.label(format!("{}{ro} against", b.title()));
                    let p = b.project.as_ref().unwrap_or(this);
                    reference_combo(ui, "compare-ref-b", "Side B reference", &mut b.reference, p, true);
                }
                None => {
                    ui.label("Side B against");
                    ui.weak("choose a version first");
                }
            }
            ui.end_row();
        });
    }
}

fn editor_title(editor: &OpenEditor) -> String {
    let mut title = format!("{} · {}", editor.project, editor.version);
    if editor.dirty {
        title.push_str(" · modified");
    }
    if !editor.writable {
        title.push_str(" · read-only");
    }
    title
}

/// Original, none, every version of `project` and, if `other` is offered, the other side.
pub fn reference_options(project: &Project, other: bool) -> Vec<Reference> {
    let mut options = vec![Reference::Original, Reference::None];
    options.extend(project.versions().versions.iter().map(|v| Reference::Version(v.version_id.clone())));
    if other {
        options.push(Reference::OtherSide);
    }
    options
}

/// [`reference_options`] as a combo box. Returns true when the choice changed.
pub fn reference_combo(ui: &mut egui::Ui, id: &str, name: &str, r: &mut Reference, project: &Project, other: bool) -> bool {
    let options = reference_options(project, other);
    let mut changed = false;
    let combo = egui::ComboBox::from_id_salt(id).selected_text(reference_label(r, project)).width(220.0).show_ui(ui, |ui| {
        for o in options {
            let text = reference_label(&o, project);
            if ui.selectable_label(*r == o, text).clicked() && *r != o {
                *r = o;
                changed = true;
            }
        }
    });
    let name = name.to_string();
    combo.response.widget_info(move || egui::WidgetInfo::labeled(egui::Role::ComboBox, true, &name));
    changed
}

#[cfg(test)]
mod tests;
