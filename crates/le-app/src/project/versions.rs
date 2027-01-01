//! The Versions window (SPEC3 VER-1…VER-9, UX-20): the
//! project's versions as a tree or sorted list with a search box, with
//! saving, working from another version, comparing, As Original,
//! properties (with output and torque), duplicate, delete, importing a file
//! as a version after a preview (VER-8), the maps that differ from the
//! Original, linked files, comments and the export receipts (CHK-5). The
//! storage is `le_core::project`; this is only the window.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use crate::chrome::{icon, semibold};
use crate::kit::{TabItem, command, glyph, icon_button, tabs};
use crate::theme::pal;
use crate::workspace::OpenEditor;
use eframe::egui::{self, Key};
use le_core::project::attachments::Attachment;
use le_core::project::receipts::Receipt;
use le_core::project::versions::{MapDifferent, VersionDetailsFile, VersionExtras};
use le_core::project::{Project, Version, VersionProps};
use le_ui::dialog;

mod browser;
mod details;
pub(super) use details::{is_log, log_bundle};
mod evidence;
mod forms;
mod history;
mod lock;
mod merge;
mod parts;
use forms::{SaveVersion, VersionEdit};
use history::History;

/// The Open projects page follows the same branch order as the Versions window.
pub(crate) fn version_tree(project: &Project) -> impl Iterator<Item = (usize, &Version)> {
    let versions = &project.versions().versions;
    history::tree(versions).into_iter().map(|row| (row.depth, &versions[row.index]))
}

/// The Versions window and Current project ribbon share the same picker.
pub(crate) fn pick_import_file(registry: &le_services::ServiceRegistry) -> Option<PathBuf> {
    let mut extensions = registry.ready_converter_extensions(le_services::ServiceKind::FileConvert);
    extensions.extend(crate::project::formats_io::EXTENSIONS.map(str::to_owned));
    extensions.push("zip".into());
    extensions.sort();
    extensions.dedup();
    rfd::FileDialog::new()
        .set_title("Import a file as a version")
        .add_filter("ECU files", &extensions)
        .add_filter("All files", &["*"])
        .pick_file()
}

/// What the app must do after a change here.
pub enum Effect {
    /// Keep the current working copy and open or focus the requested version.
    OpenWindow(String),
    /// The working copy or the Original moved: load the image again.
    Reload,
    /// A save succeeded, but opening the requested version failed afterwards.
    ReloadWithProblem(String),
    /// Show differences against this version instead of the Original: it
    /// becomes compare side B (`compare_side`).
    CompareWith(crate::compare::side::CompareSide),
}

/// The same command appears in the project browser and the Versions window.
pub(crate) fn editor_action(open: bool) -> (&'static str, &'static str) {
    if open {
        ("Go to window", "Bring the hex editor for this version to the front")
    } else {
        ("Open in new hex window", "Edit this version in its own window. Map definitions are shared. Edits and undo stay separate.")
    }
}

/// At large type sizes reserve one row for opening and one for Compare and
/// Work from this. Constrain the font locally so the full labels remain usable.
pub(crate) fn fit_editor_commands(ui: &mut egui::Ui, label: &str, with_actions: bool) {
    let mut font = egui::TextStyle::Button.resolve(ui.style());
    let measure = |s: &str| ui.painter().layout_no_wrap(s.to_owned(), font.clone(), pal().ink).size().x;
    let width = ui.available_width() - 4.;
    let mut scale = (width - 40.) / measure(label);
    if with_actions {
        scale = scale.min((width - 80. - ui.spacing().item_spacing.x) / (measure("Compare") + measure("Work from this")));
    }
    if scale < 1. {
        font.size = (font.size * scale).max(11.);
        ui.style_mut().text_styles.insert(egui::TextStyle::Button, font);
    }
}

/// How the version list is ordered.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Sort {
    /// Parents above their children.
    #[default]
    Tree,
    Name,
    Date,
    Changed,
    State,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Filter {
    #[default]
    All,
    Imported,
    Notes,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Pane {
    #[default]
    Details,
    Files,
    Comments,
}

/// Which comments the comments pane shows.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CommentScope {
    #[default]
    ThisVersion,
    All,
    Project,
}

impl CommentScope {
    const ALL: [CommentScope; 3] = [CommentScope::ThisVersion, CommentScope::All, CommentScope::Project];

    fn label(self) -> &'static str {
        match self {
            CommentScope::ThisVersion => "This version",
            CommentScope::All => "All versions",
            CommentScope::Project => "Project",
        }
    }
}

/// The project's side files, read when the window opens and after each
/// change made here.
#[derive(Default)]
struct Side {
    fingerprints: Vec<Option<String>>,
    details: VersionDetailsFile,
    attachments: Vec<Attachment>,
    receipts: Vec<Receipt>,
    identities: BTreeMap<String, crate::services::ident::VersionIdentity>,
    history: History,
    parts: parts::States,
    problem: Option<String>,
}

impl Side {
    fn read(p: &Project) -> Self {
        let mut problems = Vec::new();
        let details = p.version_details().unwrap_or_else(|e| {
            problems.push(e.to_string());
            VersionDetailsFile::default()
        });
        let attachments = p.attachments().unwrap_or_else(|e| {
            problems.push(e.to_string());
            Vec::new()
        });
        let receipts = p.receipts().unwrap_or_else(|e| {
            problems.push(e.to_string());
            Vec::new()
        });
        let mut identities = crate::services::ident::version_identities(p).unwrap_or_else(|e| {
            problems.push(e);
            BTreeMap::new()
        });
        if let Some(outcome) = p.identity().and_then(|v| le_services::identify::Outcome::from_saved(&v)) {
            identities.insert(p.root_version_id().to_owned(), crate::services::ident::VersionIdentity { outcome, different_ecu: None });
        }
        Self {
            fingerprints: p.version_side_fingerprints().map(|digest| digest.map(str::to_owned)).collect(),
            details,
            attachments,
            receipts,
            identities,
            history: History::default(),
            parts: parts::States::default(),
            problem: (!problems.is_empty()).then(|| problems.join("; ")),
        }
    }

    fn extras(&self, version_id: &str) -> VersionExtras {
        self.details.versions.get(version_id).cloned().unwrap_or_default()
    }
}

/// Map names and how many differ, for one version, cached until the
/// version, active element, Original or packs change.
struct MapsCache {
    element: String,
    version: String,
    original: String,
    packs: u64,
    result: Result<Vec<MapDifferent>, String>,
    sum: Result<le_core::project::versions::Sum8, String>,
}

#[derive(Default)]
pub struct VersionsUi {
    pub open: bool,
    pub(crate) open_editors: Vec<OpenEditor>,
    /// Forms outside the Versions window that a reload would discard.
    pub(crate) pending_document_form: Option<&'static str>,
    /// A version imported this frame, for identification (ONL-1).
    pub imported: Option<String>,
    pub(crate) pending_details: Vec<super::drop_in::PendingDetails>,
    selected: Option<String>,
    /// Bring the selected row into view once after a save, import or reorder.
    reveal_selection: bool,
    /// The "Save version" form: name and notes.
    saving: Option<SaveVersion>,
    /// The properties form: version, name/notes/state, output and torque.
    editing: Option<VersionEdit>,
    combining: Option<merge::Combine>,
    /// Choosing the parts of a new version, or building one again.
    building: Option<parts::FromParts>,
    confirm_detach: Option<String>,
    confirm_delete: Option<String>,
    /// The locked version the user asked to unlock.
    confirm_unlock: Option<String>,
    confirm_discard: bool,
    /// Opening at a version while the working copy has unsaved edits.
    confirm_switch: Option<String>,
    confirm_remove_file: Option<Attachment>,
    /// Ask the editor for a picker with the current converters when clicked.
    pub(crate) pick_import: bool,
    /// A file chosen with "Import file as version…", for the import wizard.
    pub import_requested: Option<PathBuf>,
    /// Paths already resolved through the project's checked attachment store.
    pub(crate) analyse: Option<(PathBuf, Vec<PathBuf>)>,
    pub(crate) recording: Option<crate::project::logs::Request>,
    pub(crate) attachments_changed: bool,
    pub problem: Option<String>,
    /// The version differences are shown against, when it is not the Original.
    pub comparing: Option<String>,
    pub sort: Sort,
    pub descending: bool,
    pub search: String,
    filter: Filter,
    folder_filter: Option<String>,
    new_folder: String,
    pane: Pane,
    pub scope: CommentScope,
    new_comment: String,
    side: Option<Side>,
    maps: Option<MapsCache>,
    evidence: evidence::Evidence,
}

fn short_time(at: &str) -> String {
    at.get(..16).unwrap_or(at).replace('T', " ")
}

pub(crate) fn full_time(at: &str) -> String {
    match at.strip_suffix('Z') {
        Some(utc) => format!("{} UTC", utc.replace('T', " ")),
        None => at.to_owned(),
    }
}

fn short_hash(h: &str) -> &str {
    h.get(..16).unwrap_or(h)
}

/// The file types a linked file is opened in the system's program for: documents,
/// pictures, data and the map list files the editor itself imports. Opening a
/// file through the system hands it to whatever program its type belongs to, and
/// for a program, a script, a shortcut or an installer that means running it, so
/// a file received in a project (a linked file can be anything) is never opened
/// unless its type is on this list. Any other type is shown in its folder
/// instead ([`reveal_in_system`]). The type is the last extension: `a.pdf.exe`
/// is an `exe`.
pub const OPENABLE_EXTENSIONS: &[&str] = &[
    "txt", "log", "csv", "tsv", "json", "md", "pdf", "png", "jpg", "jpeg", "gif", "bmp", "tif", "tiff", "webp", "xlsx", "xls", "ods",
    "docx", "doc", "odt", "rtf", "a2l", "kp", "xdf", "ltdef",
];

/// Whether a file of this name may be opened in the system's program (see
/// [`OPENABLE_EXTENSIONS`]).
pub fn is_openable(file_name: &str) -> bool {
    Path::new(file_name)
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| OPENABLE_EXTENSIONS.iter().any(|ok| ok.eq_ignore_ascii_case(e)))
}

/// Open a file in the program the system gives its type, but only a file of a
/// type that is safe to open ([`is_openable`]) and that is a plain file. No shell
/// is involved: the path is one argument to the system's opener.
pub fn open_in_system(path: &Path) -> Result<(), String> {
    let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
    if !is_openable(name) {
        return Err(format!(
            "{name} is not opened from here, because a file of its type could run a program. Show it in its folder instead."
        ));
    }
    if !std::fs::symlink_metadata(path).is_ok_and(|m| m.is_file()) {
        return Err(format!("{} is not a plain file", path.display()));
    }
    #[cfg(target_os = "windows")]
    let mut cmd = {
        let mut c = std::process::Command::new("rundll32.exe");
        c.arg("url.dll,FileProtocolHandler").arg(path);
        c
    };
    #[cfg(target_os = "macos")]
    let mut cmd = {
        let mut c = std::process::Command::new("open");
        c.arg(path);
        c
    };
    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    let mut cmd = {
        let mut c = std::process::Command::new("xdg-open");
        c.arg(path);
        c
    };
    cmd.spawn().map(|_| ()).map_err(|e| format!("could not open {}: {e}", path.display()))
}

/// Show a file in the system's file manager, selected: it is not run or opened.
pub fn reveal_in_system(path: &Path) -> Result<(), String> {
    #[cfg(target_os = "windows")]
    let mut cmd = {
        use std::os::windows::process::CommandExt;
        let mut c = std::process::Command::new("explorer.exe");
        c.raw_arg(format!("/select,\"{}\"", path.display()));
        c
    };
    #[cfg(target_os = "macos")]
    let mut cmd = {
        let mut c = std::process::Command::new("open");
        c.arg("-R").arg(path);
        c
    };
    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    let mut cmd = {
        let mut c = std::process::Command::new("xdg-open");
        c.arg(path.parent().unwrap_or(path));
        c
    };
    cmd.spawn().map(|_| ()).map_err(|e| format!("could not show {}: {e}", path.display()))
}

impl VersionsUi {
    /// The button that opens a linked file: Open for a type that is safe to
    /// open, else Show in folder. The path is built by the project, which
    /// refuses an entry that is not a plain file inside it.
    fn open_button(&mut self, ui: &mut egui::Ui, project: &Project, a: &Attachment) {
        let openable = is_openable(&a.file_name);
        let (label, hint) = if openable {
            ("Open", "Open the project's copy in the program your system gives its type")
        } else {
            ("Show in folder", "A file of this type could run a program, so it is not opened from here. It is shown in its folder.")
        };
        if ui.small_button(label).on_hover_text(hint).clicked() {
            let shown = project
                .attachment_path(a)
                .map_err(|e| e.to_string())
                .and_then(|p| if openable { open_in_system(&p) } else { reveal_in_system(&p) });
            if let Err(e) = shown {
                self.problem = Some(e);
            }
        }
    }
}

impl VersionsUi {
    /// Open the window with the "Save version" form showing.
    pub fn start_save(&mut self, project: Option<&Project>) {
        self.open = true;
        let n = project.map_or(0, |p| p.versions().versions.len());
        self.saving.get_or_insert_with(|| SaveVersion::new(n + 1));
    }

    /// Read the project's comments, linked files and receipts again, for
    /// example after an export.
    pub fn refresh(&mut self) {
        self.side = None;
        // An explicit overwrite may change the bytes without changing the ID.
        self.maps = None;
    }

    pub(crate) fn has_pending_form(&self) -> bool {
        !self.pending_details.is_empty()
            || self.saving.is_some()
            || self.editing.is_some()
            || self.combining.is_some()
            || self.building.is_some()
            || !self.new_comment.trim().is_empty()
    }

    fn save_blocker(&self) -> Option<&'static str> {
        self.pending_document_form
            .or_else(|| self.combining.is_some().then_some("the version combination"))
            .or_else(|| self.building.is_some().then_some("the version built from parts"))
            .or_else(|| self.editing.is_some().then_some("the version properties"))
            .or_else(|| (!self.new_comment.trim().is_empty()).then_some("the comment in Versions"))
    }

    fn allow_reload(&mut self) -> bool {
        let Some(form) = self.save_blocker().or_else(|| self.saving.is_some().then_some("the version save")) else {
            return true;
        };
        self.show_problem(format!("Finish or cancel {form} before changing versions."));
        false
    }

    pub(crate) fn awaiting_switch(&self) -> bool {
        self.confirm_switch.is_some()
    }

    fn editor(&self, project: &Project, id: &str) -> Option<&OpenEditor> {
        self.open_editors.iter().find(|editor| editor.root == project.root() && editor.version_id == id)
    }

    fn has_working_copy(&self, project: &Project, id: &str) -> bool {
        project.versions().working_base_version_id == id || self.editor(project, id).is_some() || project.other_draft(id)
    }

    /// Move the working copy to `version_id` (opening a project at a
    /// version). With unsaved edits it asks first, and the
    /// switch happens when the user answers.
    pub fn open_at(&mut self, project: &mut Project, version_id: &str) -> Option<Effect> {
        self.confirm_switch = None;
        if project.version(version_id).is_none() {
            self.problem = Some(format!("there is no version {version_id}"));
            return None;
        }
        if project.versions().working_base_version_id == version_id {
            return None;
        }
        if self.has_working_copy(project, version_id) {
            return Some(Effect::OpenWindow(version_id.to_owned()));
        }
        if !self.allow_reload() {
            return None;
        }
        self.selected = Some(version_id.to_string());
        if project.has_working_changes() {
            self.confirm_switch = Some(version_id.to_string());
            return None;
        }
        match project.switch_working_copy(version_id) {
            Ok(()) => Some(Effect::Reload),
            Err(e) => {
                self.problem = Some(e.to_string());
                None
            }
        }
    }

    /// Pick a version in the list (after an import, for example).
    pub fn select(&mut self, version_id: &str) {
        self.selected = Some(version_id.to_string());
        self.reveal_selection = true;
        self.search.clear();
        self.filter = Filter::All;
        self.folder_filter = None;
        self.pane = Pane::Details;
    }

    /// Compare side by side with a version of this project.
    fn compare(&mut self, project: &Project, id: &str) -> Option<Effect> {
        match crate::compare::side::CompareSide::this_version(project, id) {
            Ok(side) => Some(Effect::CompareWith(side)),
            Err(e) => {
                self.problem = Some(e.to_string());
                None
            }
        }
    }

    /// Move the working copy to a version.
    fn work_from(&mut self, project: &mut Project, id: &str) -> Option<Effect> {
        self.open_at(project, id)
    }

    /// The actions on one version, for its right-click menu and "More".
    /// `all` adds the ones the toolbar already has.
    fn version_menu(
        &mut self,
        ui: &mut egui::Ui,
        project: &mut Project,
        side: &Side,
        id: &str,
        writable: bool,
        all: bool,
    ) -> Option<Effect> {
        let mut effect = None;
        if all {
            let (label, tip) = editor_action(project.versions().working_base_version_id == id || self.editor(project, id).is_some());
            if ui.button(label).on_hover_text(tip).clicked() {
                effect = Some(Effect::OpenWindow(id.to_owned()));
                ui.close();
            }
            if ui.button("Compare side by side").clicked() {
                effect = self.compare(project, id);
                ui.close();
            }
            if ui.add_enabled(writable && !self.has_working_copy(project, id), egui::Button::new("Work from this")).clicked() {
                effect = self.work_from(project, id);
                ui.close();
            }
            ui.separator();
        }
        if ui
            .add_enabled(writable, egui::Button::new("Set as Original"))
            .on_hover_text("Measure differences from this version from now on")
            .clicked()
        {
            if !self.allow_reload() {
                ui.close();
                return None;
            }
            match project.set_original(id) {
                Ok(()) => {
                    self.comparing = None;
                    effect = Some(Effect::Reload);
                }
                Err(e) => self.problem = Some(e.to_string()),
            }
            ui.close();
        }
        if ui.add_enabled(writable, egui::Button::new("Properties…")).clicked() {
            if let Some(v) = project.version(id) {
                self.editing.get_or_insert_with(|| VersionEdit::new(v, side.extras(id)));
            }
            ui.close();
        }
        self.lock_command(ui, project, id, writable);
        if ui
            .add_enabled(writable && project.versions().versions.len() > 1, egui::Button::new("Combine versions…"))
            .on_hover_text("Create a union, subtraction or intersection of two saved versions")
            .on_disabled_hover_text("Requires write access and two saved versions")
            .clicked()
        {
            self.combining = Some(merge::Combine::new(project, id));
            ui.close();
        }
        if ui
            .add_enabled(writable && project.versions().versions.len() > 2, egui::Button::new("New version from parts…"))
            .on_hover_text("Build a version from a base and versions made from it, and rebuild it when one of them changes")
            .on_disabled_hover_text("Requires write access, a base and two versions made from it")
            .clicked()
        {
            self.building = Some(parts::FromParts::new(project, id));
            ui.close();
        }
        if ui.add_enabled(writable, egui::Button::new("Duplicate")).clicked() {
            match project.duplicate_version(id) {
                Ok(new) => self.select(&new),
                Err(e) => self.problem = Some(e.to_string()),
            }
            ui.close();
        }
        ui.separator();
        let locked = project.version(id).is_some_and(Version::is_locked);
        let delete = ui.add_enabled(writable && !locked && !self.has_working_copy(project, id), egui::Button::new("Delete…"));
        let delete = if locked { delete.on_disabled_hover_text("This version is finished and locked. Unlock it first") } else { delete };
        if delete.clicked() {
            self.confirm_delete = Some(id.to_string());
            ui.close();
        }
        effect
    }

    /// Show a problem in the window (from an import started elsewhere).
    pub fn show_problem(&mut self, text: String) {
        self.problem = Some(text);
        self.open = true;
    }

    fn side_for(&mut self, project: &Project) -> Side {
        let mut side = self
            .side
            .take()
            .filter(|s| s.fingerprints.iter().map(Option::as_deref).eq(project.version_side_fingerprints()))
            .unwrap_or_else(|| Side::read(project));
        side.history.update(project);
        side.parts.update(project);
        side
    }

    /// The names shown in the list, in order (tests).
    #[cfg(test)]
    fn shown_names(&mut self, project: &Project) -> Vec<String> {
        let mut side = self.side_for(project);
        side.history.filter(project, &side.details, self);
        let names = side.history.visible.iter().map(|row| project.versions().versions[row.index].name.clone()).collect();
        self.side = Some(side);
        names
    }

    fn comparison(&mut self, project: &Project, version: &str) -> &MapsCache {
        let original = project.versions().original_version_id.clone();
        let packs = project.pack_generation();
        let element = &project.active_element().element_id;
        let fresh =
            self.maps.as_ref().is_some_and(|c| &c.element == element && c.version == version && c.original == original && c.packs == packs);
        if !fresh {
            let index = project.active_index();
            let result = project.maps_different(version, index).map_err(|e| e.to_string());
            let sum = project.version_sum8(version, index).map_err(|e| e.to_string());
            self.maps = Some(MapsCache { element: element.clone(), version: version.to_string(), original, packs, result, sum });
        }
        self.maps.as_ref().unwrap()
    }

    pub fn show(&mut self, ctx: &egui::Context, project: Option<&mut Project>) -> Option<Effect> {
        let Some(project) = project else {
            self.open = false;
            return None;
        };
        let mut effect = None;
        if self.open {
            effect = self.window(ctx, project);
        } else {
            // Read again next time it opens: something else may have changed them.
            self.side = None;
        }
        if let Some(e) = self.forms(ctx, project) {
            effect = Some(e);
        }
        if effect.is_some() {
            self.problem = None;
        }
        if let Some(Effect::CompareWith(side)) = &effect {
            self.comparing = side.version_id.clone();
        }
        if let Some(Effect::OpenWindow(id)) = &effect
            && id == &project.versions().working_base_version_id
        {
            self.open = false;
        }
        effect
    }

    fn window(&mut self, ctx: &egui::Context, project: &mut Project) -> Option<Effect> {
        let mut side = self.side_for(project);
        let mut effect = None;
        let mut reread = false;
        let size = ctx.content_rect().size() - egui::vec2(32.0, 32.0);
        egui::Window::new("Versions")
            .title_bar(false)
            .frame(egui::Frame::window(&ctx.global_style()).fill(pal().surface).inner_margin(0))
            .default_size(size.min(egui::vec2(1080.0, 680.0)))
            .min_size([604.0, 350.0])
            .resizable(true)
            .show(ctx, |ui| {
                self.header(ui, project, &side.history);
                self.pending_details.retain_mut(|details| {
                    let keep = details.show(ui, project);
                    reread |= !keep;
                    keep
                });
                if !side.details.folders.is_empty() {
                    ui.horizontal_wrapped(|ui| {
                        ui.label("Folder");
                        egui::ComboBox::from_id_salt("version-folder-filter")
                            .selected_text(self.folder_filter.as_deref().unwrap_or("All versions"))
                            .show_ui(ui, |ui| {
                                ui.selectable_value(&mut self.folder_filter, None, "All versions");
                                for name in side.details.folders.keys() {
                                    ui.selectable_value(&mut self.folder_filter, Some(name.clone()), name);
                                }
                            });
                        if let Some(name) = &self.folder_filter
                            && project.is_writable()
                            && ui.small_button("Remove empty folder").clicked()
                        {
                            match project.remove_version_folder(name) {
                                Ok(()) => {
                                    self.folder_filter = None;
                                    reread = true;
                                }
                                Err(e) => self.problem = Some(e.to_string()),
                            }
                        }
                    });
                } else {
                    self.folder_filter = None;
                }
                for problem in [&side.problem, &self.problem].into_iter().flatten() {
                    crate::kit::notice(ui, icon::WARNING, ui.visuals().error_fg_color, problem);
                }
                side.history.filter(project, &side.details, self);
                let versions = project.versions();
                let id = |row: &history::Row| &versions.versions[row.index].version_id;
                let rows = &side.history.visible;
                // Keep actions and details tied to a visible row when filtering.
                if !rows.iter().any(|r| self.selected.as_ref() == Some(id(r))) {
                    self.selected =
                        rows.iter().find(|r| id(r) == &versions.working_base_version_id).or_else(|| rows.first()).map(|r| id(r).clone());
                    self.reveal_selection = true;
                }
                let p = pal();
                let width = (ui.available_width() * 0.39).clamp(296.0, 460.0);
                ui.spacing_mut().item_spacing = egui::Vec2::ZERO;
                ui.horizontal_top(|ui| {
                    let height = ui.available_height();
                    let list_width = ui.available_width() - width;
                    ui.allocate_ui_with_layout(egui::vec2(list_width, height), egui::Layout::top_down(egui::Align::Min), |ui| {
                        ui.spacing_mut().item_spacing = egui::vec2(6.0, 3.0);
                        effect = self.table(ui, project, &side, rows);
                    });
                    let area = egui::Rect::from_min_size(ui.cursor().min, egui::vec2(width, height));
                    ui.painter().rect_filled(area, egui::CornerRadius { se: 6, ..Default::default() }, p.face);
                    ui.painter().vline(area.left(), area.y_range(), egui::Stroke::new(1.0, p.line));
                    ui.scope_builder(
                        egui::UiBuilder::new()
                            .max_rect(area.shrink2(egui::vec2(12.0, 10.0)))
                            .layout(egui::Layout::top_down(egui::Align::Min)),
                        |ui| {
                            ui.spacing_mut().item_spacing = egui::vec2(6.0, 8.0);
                            if let Some(id) = self.selected.clone() {
                                let (action, changed) = self.details(ui, project, &side, &id);
                                if action.is_some() {
                                    effect = action;
                                }
                                reread |= changed;
                            } else {
                                ui.weak("Select a version to see details.");
                            }
                        },
                    );
                });
            });
        if !reread {
            self.side = Some(side);
        }
        effect
    }

    fn confirm(ctx: &egui::Context, title: &str, prompt: &str, detail: &str, action: &str) -> Option<bool> {
        let mut answer = None;
        dialog::window(ctx, title).collapsible(false).resizable(false).default_width(430.0).show(ctx, |ui| {
            crate::kit::notice(ui, icon::WARNING, pal().warning(), prompt);
            ui.add_space(4.0);
            ui.label(detail);
            dialog::actions(ui, |ui| {
                let cancel = dialog::secondary(ui, "Cancel", true).clicked() || ui.input(|i| i.key_pressed(Key::Escape));
                if dialog::danger(ui, action, true).clicked() {
                    answer = Some(true);
                }
                if cancel {
                    answer = Some(false);
                }
            });
        });
        answer
    }

    /// The small forms: save, properties, delete, discard, switch, remove a
    /// linked file and the import preview.
    fn forms(&mut self, ctx: &egui::Context, project: &mut Project) -> Option<Effect> {
        if let Some(mut form) = self.combining.take() {
            if !form.show(ctx, project, self) {
                self.combining = Some(form);
            }
            return None;
        }
        if let Some(mut form) = self.building.take() {
            let (close, effect) = form.show(ctx, project, self);
            if !close {
                self.building = Some(form);
            }
            return effect;
        }
        self.detach_form(ctx, project);
        let mut effect = self.edit_forms(ctx, project);
        if let Some(id) = self.confirm_delete.clone() {
            let name = project.version(&id).map(|v| v.name.clone()).unwrap_or_default();
            let mut detail = "Versions made from it stay under its parent. You can’t undo this deletion.".to_owned();
            let built = parts::built_from(project, &id);
            if !built.is_empty() {
                detail = format!("{} is built from it and can then no longer be rebuilt. {detail}", built.join(", "));
            }
            let answer = Self::confirm(ctx, "Delete version", &format!("Delete \"{name}\"?"), &detail, "Delete");
            match answer {
                Some(true) if self.comparing.as_deref() == Some(&id) && !self.allow_reload() => self.confirm_delete = None,
                Some(true) => {
                    match project.delete_version(&id) {
                        Ok(()) => {
                            self.selected = None;
                            if self.comparing.as_deref() == Some(&id) {
                                self.comparing = None;
                                effect = Some(Effect::Reload);
                            }
                        }
                        Err(e) => self.problem = Some(e.to_string()),
                    }
                    self.confirm_delete = None;
                }
                Some(false) => self.confirm_delete = None,
                None => {}
            }
        }
        self.unlock_form(ctx, project);
        if self.confirm_discard {
            let answer = Self::confirm(
                ctx,
                "Discard edits",
                "Return the working copy to its saved version?",
                "You’ll lose any edits you haven’t saved as a version.",
                "Discard",
            );
            match answer {
                Some(true) if !self.allow_reload() => self.confirm_discard = false,
                Some(true) => {
                    match project.discard_unsaved_edits() {
                        Ok(()) => effect = Some(Effect::Reload),
                        Err(e) => self.problem = Some(e.to_string()),
                    }
                    self.confirm_discard = false;
                }
                Some(false) => self.confirm_discard = false,
                None => {}
            }
        }
        if let Some(e) = self.switch_form(ctx, project) {
            effect = Some(e);
        }
        if let Some(a) = self.confirm_remove_file.clone() {
            let answer = Self::confirm(
                ctx,
                "Remove linked file",
                &format!("Remove \"{}\" from the project?", a.file_name),
                "This deletes the project’s copy. The original file stays in its folder.",
                "Remove",
            );
            if let Some(yes) = answer {
                if yes {
                    match project.remove_attachment(&a.attachment_id) {
                        Ok(()) => self.attachments_changed = true,
                        Err(e) => self.problem = Some(e.to_string()),
                    }
                    self.side = None;
                }
                self.confirm_remove_file = None;
            }
        }
        effect
    }

    /// Opening at a version with unsaved edits: save them first, discard
    /// them, or stay.
    fn switch_form(&mut self, ctx: &egui::Context, project: &mut Project) -> Option<Effect> {
        let id = self.confirm_switch.clone()?;
        // A sibling may have removed or opened the target while the prompt was up.
        let Some(version) = project.version(&id) else {
            self.confirm_switch = None;
            self.problem = Some("That version was deleted. Your working copy is unchanged.".into());
            return None;
        };
        if self.has_working_copy(project, &id) {
            self.confirm_switch = None;
            return Some(Effect::OpenWindow(id));
        }
        let name = &version.name;
        let mut answer = None;
        dialog::window(ctx, "Open at a version").collapsible(false).resizable(false).default_width(560.0).show(ctx, |ui| {
            crate::kit::notice(ui, icon::WARNING, pal().warning(), "The working copy has unsaved edits.");
            ui.add_space(4.0);
            ui.label(format!("What should happen to these edits before you switch to \"{name}\"?"));
            dialog::actions(ui, |ui| {
                let stay = dialog::secondary(ui, "Stay on the working copy", true).clicked() || ui.input(|i| i.key_pressed(Key::Escape));
                if dialog::danger(ui, "Discard them", true).clicked() {
                    answer = Some(2);
                }
                if dialog::primary(ui, "Save them as a version", true).clicked() {
                    answer = Some(1);
                }
                if stay {
                    answer = Some(0);
                }
            });
        });
        let answer = answer?;
        self.confirm_switch = None;
        if answer == 0 || !self.allow_reload() {
            return None;
        }
        let saved = answer == 1;
        let result = if saved {
            let n = project.versions().versions.len();
            if let Err(e) = project.save_version(VersionProps::named(&format!("Version {}", n + 1))) {
                self.show_problem(e.to_string());
                return None;
            }
            project.switch_working_copy(&id)
        } else {
            project.discard_and_switch_working_copy(&id)
        };
        match result {
            Ok(()) => {
                self.selected = Some(id);
                Some(Effect::Reload)
            }
            Err(e) => {
                let base = &project.versions().working_base_version_id;
                let current = project.version(base).map_or(base.as_str(), |v| v.name.as_str());
                self.selected = Some(base.clone());
                if saved {
                    Some(Effect::ReloadWithProblem(format!("Edits saved as “{current}”. Could not switch versions. {e}")))
                } else {
                    self.show_problem(format!("Could not switch versions. Your edits remain open on “{current}”. {e}"));
                    None
                }
            }
        }
    }
}

/// The exports recorded for the project (CHK-5), newest first.
fn receipts(ui: &mut egui::Ui, project: &Project, side: &Side) {
    let title = format!("Exports ({})", side.receipts.len());
    egui::CollapsingHeader::new(title).id_salt("export-receipts").show(ui, |ui| {
        if side.receipts.is_empty() {
            ui.weak("Nothing exported yet.");
        }
        for r in side.receipts.iter().rev() {
            let file = Path::new(&r.file).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| r.file.clone());
            let name = project.version(&r.version_id).map_or(r.version_name.as_str(), |v| v.name.as_str());
            let memory = if project.element_count() > 1 {
                let name = project
                    .manifest()
                    .elements
                    .iter()
                    .find(|e| e.element_id == r.element_id)
                    .map_or(r.element_id.as_str(), |e| e.name.as_str());
                format!(" · {name}")
            } else {
                String::new()
            };
            let edits = if r.unsaved_edits { " with unsaved edits" } else { "" };
            let at = if r.format == "Binary" { String::new() } else { format!(" at {:#X}", r.base_address) };
            ui.label(format!(
                "{} · {file}{memory} · {}{at} · from \"{name}\"{edits} · checksums {}",
                short_time(&r.at),
                r.format,
                r.checksums
            ))
            .on_hover_text(format!(
                "{}\nVersion SHA-256 {}\nExported bytes SHA-256 {}\nFile SHA-256 {}{}",
                r.file,
                r.version_sha256,
                r.image_sha256,
                r.file_sha256,
                if r.user.is_empty() { String::new() } else { format!("\nBy {}", r.user) }
            ));
        }
    });
}

#[cfg(test)]
mod tests;
