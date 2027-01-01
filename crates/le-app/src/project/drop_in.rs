//! Files dropped on the window, and importing an ECU file as a version.
//!
//! [`classify`] says what a dropped file is (an ECU file, a map list, a
//! definition the service converts, a project folder) so the caller can send
//! it to the right place. [`ImportWizard`] is the WinOLS-style import of an
//! ECU file into an open project: Information (what the file is, and whether
//! the project already holds it), Size (only when the file's length differs
//! from the project's), then Properties (name, the version it is made from,
//! output and torque, description) before anything is written.

use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use eframe::egui::{self, Key};
use le_core::formats::{self, FileFormat};
use le_core::project::versions::{MapDifferent, VersionExtras};
use le_core::project::{Project, Resize, ResizeReport, VersionProps};
use le_services::capabilities::Format;
use le_ui::dialog;

use crate::chrome::icon;
use crate::kit;
use crate::theme::pal;

pub(crate) const LOG_EXTENSIONS: &[&str] =
    &["csv", "txt", "tsv", "log", "msl", "mlg", "maxxlog", "maxxecu-log", "ltcapture", "ltlog", "mdf", "mf4"];

/// What a dropped path is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Kind {
    /// An ECU file: binary, Intel HEX or S-record.
    Image(FileFormat),
    /// A native definition or a map list for a converter.
    Maps,
    /// A CSV that could be a log or a definition. Ask before conversion.
    Csv,
    /// Measurements handled by the local analyser, never an ECU image.
    Log,
    /// A definition the online service converts (KP, A2L, XDF, CSV).
    Hosted(Format),
    /// A local plugin package. Always review separately from file converters.
    PluginPackage,
    /// A project folder.
    Project,
    /// Something else; the text says what.
    Unknown(String),
}

impl Kind {
    /// What the drop does, for the hover message.
    pub fn describe(&self, project_open: bool) -> String {
        match self {
            Kind::Image(f) if project_open => format!("{} file: import it as a version of this project", f.label()),
            Kind::Image(f) => format!("{} file: make a new project from it", f.label()),
            Kind::Maps => "Map definition or list: import its maps".into(),
            Kind::Csv => "CSV · choose a local log or a map list".into(),
            Kind::Log => "Open locally in Llandow Analyser".into(),
            Kind::Hosted(f) => format!("{}: convert its maps online", f.label()),
            Kind::PluginPackage => "Plugin package: review installation".into(),
            Kind::Project => "Project: open it".into(),
            Kind::Unknown(why) => why.clone(),
        }
    }
}

/// The first bytes read to tell file kinds apart.
const HEAD: usize = 64 * 1024;

/// Use the same bounded sample when classifying a drop and reading the import snapshot.
pub(crate) fn detect_image(bytes: &[u8]) -> FileFormat {
    formats::detect(&bytes[..bytes.len().min(HEAD)])
}

pub(super) fn read_head(path: &Path) -> Option<Vec<u8>> {
    use std::io::Read;
    let mut f = std::fs::File::open(path).ok()?;
    let mut buf = Vec::with_capacity(HEAD);
    f.by_ref().take(HEAD as u64).read_to_end(&mut buf).ok()?;
    Some(buf)
}

/// Text: no NUL bytes, almost no control bytes, and UTF-8 (a character
/// cut at the end of the read is allowed).
fn looks_like_text(bytes: &[u8]) -> bool {
    if bytes.contains(&0) {
        return false;
    }
    let odd = bytes.iter().filter(|&&b| b < 0x20 && !matches!(b, b'\t' | b'\r' | b'\n' | 0x0C)).count();
    if odd * 100 > bytes.len() {
        return false;
    }
    match std::str::from_utf8(bytes) {
        Ok(_) => true,
        Err(e) => e.error_len().is_none() && e.valid_up_to() + 4 >= bytes.len(),
    }
}

/// A file without an ECU extension is taken for a binary only from this size.
const MIN_UNNAMED_IMAGE: u64 = 4096;

/// Files that are clearly something else, by extension or signature.
fn not_ecu(ext: &str, head: &[u8]) -> Option<&'static str> {
    let by_ext = match ext {
        "pdf" => Some("a PDF document"),
        "zip" | "rar" | "7z" | "gz" => Some("a compressed archive (unpack it first)"),
        "png" | "jpg" | "jpeg" | "gif" | "bmp" | "webp" => Some("a picture"),
        "exe" | "dll" | "msi" => Some("a program"),
        "doc" | "docx" | "xls" | "xlsx" | "odt" => Some("an office document"),
        "ini" | "cafd" | "txt" | "log" => Some("a text or coding file"),
        _ => None,
    };
    by_ext.or_else(|| {
        if head.starts_with(b"%PDF") {
            Some("a PDF document")
        } else if head.starts_with(b"PK\x03\x04") || head.starts_with(b"Rar!") || head.starts_with(b"7z\xBC\xAF") {
            Some("a compressed archive (unpack it first)")
        } else if head.starts_with(b"\x89PNG") {
            Some("a picture")
        } else {
            None
        }
    })
}

/// Say what `path` is from its name and first bytes.
pub fn classify(path: &Path) -> Kind {
    let ext = path.extension().map(|e| e.to_string_lossy().to_ascii_lowercase()).unwrap_or_default();
    if path.is_dir() {
        return if ext == "ltproj" || path.join("project.json").is_file() {
            Kind::Project
        } else {
            Kind::Unknown("A folder that is not a project".into())
        };
    }
    if le_ext::package::is_package(path) {
        return Kind::PluginPackage;
    }
    let Some(head) = read_head(path) else {
        return Kind::Unknown("The file cannot be read".into());
    };
    if head.is_empty() {
        return Kind::Unknown("The file is empty".into());
    }
    // Some MDF and MegaLogViewer exports use .dat or an arbitrary suffix.
    if head.starts_with(b"MDF     ") || head.starts_with(b"MLVLG\0") {
        return Kind::Log;
    }
    if crate::services::hosted_import::is_native(path, &head) || matches!(ext.as_str(), "btp" | "xml") {
        return Kind::Maps;
    }
    if ext == "csv" {
        return Kind::Csv;
    }
    if ext != "txt" && LOG_EXTENSIONS.contains(&ext.as_str()) {
        return Kind::Log;
    }
    if let Some(f) = Format::from_extension(&ext) {
        return Kind::Hosted(f);
    }
    match detect_image(&head) {
        FileFormat::Binary => {}
        f => return Kind::Image(f),
    }
    if ext == "txt" && head.iter().any(|b| matches!(*b, b'\t' | b',' | b';')) && looks_like_text(&head) {
        return Kind::Log;
    }
    let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    if let Some(what) = not_ecu(&ext, &head) {
        return Kind::Unknown(format!("{name} is {what}, not an ECU file"));
    }
    if crate::project::formats_io::EXTENSIONS.contains(&ext.as_str()) {
        return Kind::Image(FileFormat::Binary);
    }
    if !looks_like_text(&head) {
        let len = std::fs::metadata(path).map_or(0, |m| m.len());
        if len >= MIN_UNNAMED_IMAGE {
            return Kind::Image(FileFormat::Binary);
        }
        return Kind::Unknown(format!("{name} holds only {len} bytes, too few for an ECU file"));
    }
    Kind::Unknown(format!(
        "{}: a text file this editor does not read",
        path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
    ))
}

pub(crate) fn is_ols(path: &Path) -> bool {
    path.extension().is_some_and(|ext| ext.eq_ignore_ascii_case("ols"))
}

pub(crate) fn all_ols(paths: &[PathBuf]) -> bool {
    !paths.is_empty() && paths.iter().all(|path| is_ols(path))
}

/// The hover message for files dragged over the window, from their names only.
pub fn hover_text(paths: &[PathBuf], project_open: bool) -> String {
    if all_ols(paths) {
        return match paths.len() {
            1 => "Drop to import a WinOLS project".into(),
            n => format!("Drop to import {n} WinOLS projects"),
        };
    }
    let [path] = paths else {
        return "Drop one file at a time".into();
    };
    let ext = path.extension().map(|e| e.to_string_lossy().to_ascii_lowercase()).unwrap_or_default();
    if ext == "zip" {
        return "Drop to see what is inside the ZIP".into();
    }
    if ext == "ltpack" {
        return "Drop to import the project in this file".into();
    }
    if ext == "ltproj" {
        return Kind::Project.describe(project_open);
    }
    if ext == "csv" {
        return Kind::Csv.describe(project_open);
    }
    if ext != "txt" && LOG_EXTENSIONS.contains(&ext.as_str()) {
        return Kind::Log.describe(project_open);
    }
    if Format::from_extension(&ext).is_some() || matches!(ext.as_str(), "ltdef" | "btp" | "xml") {
        return Kind::Maps.describe(project_open);
    }
    if project_open {
        "Drop an ECU file to import it as a version, or a map list to import its maps".into()
    } else {
        "Drop an ECU file to make a project from it, or a project folder to open it".into()
    }
}

/// Where the file goes in the project: project address = file address + offset.
/// Project bytes the file does not cover come from `base` (when it is the
/// project's length) or are `fill`.
pub fn fit(file: &[u8], len: usize, offset: i64, base: Option<&[u8]>, fill: u8) -> Vec<u8> {
    let mut out = match base {
        Some(b) if b.len() == len => b.to_vec(),
        _ => vec![fill; len],
    };
    let p = placement(file.len(), len, offset);
    if !p.project.is_empty() {
        out[p.project.clone()].copy_from_slice(&file[p.file]);
    }
    out
}

/// How a file of `file_len` bytes lands in a project of `len` bytes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Placement {
    /// The file's bytes that are kept.
    pub file: Range<usize>,
    /// Where they go in the project.
    pub project: Range<usize>,
}

impl Placement {
    pub fn cut_front(&self) -> usize {
        self.file.start
    }
    pub fn cut_back(&self, file_len: usize) -> usize {
        file_len - self.file.end
    }
    /// Project bytes the file does not cover.
    pub fn uncovered(&self, len: usize) -> usize {
        len - self.project.len()
    }
}

pub fn placement(file_len: usize, len: usize, offset: i64) -> Placement {
    let start = offset.clamp(0, len as i64) as usize;
    let end = (offset.saturating_add(file_len as i64)).clamp(start as i64, len as i64) as usize;
    let f0 = (start as i64 - offset) as usize;
    let f0 = f0.min(file_len);
    let f1 = (f0 + (end - start)).min(file_len);
    Placement { file: f0..f1, project: start..start + (f1 - f0) }
}

/// A place the file could go, with why.
#[derive(Debug, Clone, PartialEq)]
pub struct Suggestion {
    pub offset: i64,
    pub why: String,
}

/// What project bytes the file does not cover are filled with.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Fill {
    /// The bytes of the version the import is made from.
    Parent,
    Byte(u8),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Step {
    Information,
    Size,
    Properties,
}

/// Once the version index is written, only the optional details may be retried.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Imported {
    pub id: String,
    pub resized: bool,
    pub pending: Option<PendingDetails>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PendingDetails {
    id: String,
    extras: VersionExtras,
    problem: String,
}

impl PendingDetails {
    fn retry(&mut self, project: &mut Project) -> bool {
        match project.try_version_extras(&self.id) {
            Ok(held) if held.is_empty() => {}
            Ok(_) => {
                self.problem = "Details have since been entered. Review them in version properties.".into();
                return false;
            }
            Err(e) => {
                self.problem = e.to_string();
                return false;
            }
        }
        match project.set_version_extras(&self.id, self.extras.clone()) {
            Ok(()) => true,
            Err(e) => {
                self.problem = e.to_string();
                false
            }
        }
    }

    /// Keep the retry independent of the selected row and the import wizard.
    pub(super) fn show(&mut self, ui: &mut egui::Ui, project: &mut Project) -> bool {
        let Some(version) = project.version(&self.id) else { return false };
        let text = format!("Imported “{}” but could not save {}. {}", version.name, self.extras.text(), self.problem);
        kit::notice(ui, icon::WARNING, pal().warning(), &text);
        ui.horizontal(|ui| {
            let retry = ui.add_enabled(project.is_writable(), egui::Button::new("Retry details")).clicked();
            !(ui.button("Dismiss").clicked() || (retry && self.retry(project)))
        })
        .inner
    }
}

/// What the wizard asks the caller to do.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    Cancelled,
    /// The file was imported as this version.
    Imported(Imported),
    /// The project already holds the file: open that version.
    OpenExisting(String),
    /// The project was made larger but the import then failed (the text
    /// says why). Reopen the project.
    Resized(String),
}

pub struct ImportWizard {
    pub path: PathBuf,
    layout: formats::Layout,
    /// The file's bytes as read (any length).
    file: Vec<u8>,
    project_len: usize,
    step: Step,
    pub parent: String,
    parent_bytes: Option<Arc<Vec<u8>>>,
    pub offset: i64,
    offset_text: String,
    pub fill: Fill,
    suggestions: Vec<Suggestion>,
    /// The bytes that would become the version.
    pub bytes: Vec<u8>,
    /// A version already holding exactly these bytes.
    pub duplicate: Option<(String, String)>,
    pub name: String,
    pub state: String,
    pub description: String,
    pub extras: VersionExtras,
    ranges: Vec<Range<u64>>,
    maps: MapReview,
    evidence: Vec<(String, bool)>,
    sum8_file: u64,
    sum8_original: u64,
    pub problem: Option<String>,
    /// Make the project larger to hold the whole file, instead of cutting it.
    pub grow: bool,
    /// The user ticked that every version changes.
    pub grow_confirmed: bool,
    grow_preview: Option<(Resize, Result<ResizeReport, String>)>,
    /// The project was made larger during this import.
    resized: bool,
    /// Set when a file converter made the binary: who, and what it said. The
    /// file is kept with the version once it is imported.
    pub conversion: Option<le_core::provenance::Conversion>,
    pub original_input: Option<Arc<Vec<u8>>>,
    pub(crate) source_dates: Option<(u32, u32)>,
    pub(crate) registered: Option<crate::services::converting::Registered>,
    element: usize,
    element_id: String,
    /// Signs that the file was not read properly.
    read_check: crate::project::read_check::ReadCheck,
}

impl ImportWizard {
    /// A file a converter turned into `bytes`, for import into `project`. The
    /// version says who converted it.
    pub fn open_converted(
        project: &Project,
        path: &Path,
        image: le_services::project_import::Image,
        conversion: le_core::provenance::Conversion,
        original: Arc<Vec<u8>>,
    ) -> Result<Self, String> {
        let suggestions = image
            .placements
            .into_iter()
            .map(|s| Suggestion { offset: s.offset, why: format!("The service matched {} of {} overlapping bytes.", s.same, s.compared) })
            .collect();
        let layout = image.layout.unwrap_or_else(|| formats::Layout::new(FileFormat::Binary, 0, image.bytes.len() as u32));
        let mut w = Self::build(project, path, layout, image.bytes, suggestions)?;
        w.original_input = Some(original);
        w.description = format!("{}\nConverted by {}.", w.description, conversion.provider.label());
        w.conversion = Some(conversion);
        Ok(w)
    }

    fn build(project: &Project, path: &Path, layout: formats::Layout, file: Vec<u8>, suggestions: Vec<Suggestion>) -> Result<Self, String> {
        let element = project.active_index();
        let project_len = project.active_element().length as usize;
        if project_len == 0 {
            return Err("The project has no element to import into.".into());
        }
        let parent = project.versions().working_base_version_id.clone();
        let name = path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
        let original = project.versions().original_version_id.clone();
        let sum8_original = project.version_bytes(&original, element).map(|b| le_core::project::sum8(&b)).unwrap_or(0);
        let mut w = Self {
            path: path.to_path_buf(),
            layout,
            sum8_file: le_core::project::sum8(&file),
            file,
            project_len,
            step: Step::Information,
            parent,
            parent_bytes: None,
            offset: 0,
            offset_text: String::new(),
            fill: Fill::Parent,
            suggestions,
            element,
            element_id: project.active_element().element_id.clone(),
            original_input: None,
            source_dates: None,
            registered: None,
            bytes: Vec::new(),
            duplicate: None,
            name,
            state: String::new(),
            description: description(path),
            extras: VersionExtras::default(),
            ranges: Vec::new(),
            maps: MapReview::default(),
            evidence: Vec::new(),
            sum8_original,
            problem: None,
            grow: false,
            grow_confirmed: false,
            grow_preview: None,
            resized: false,
            conversion: None,
            read_check: Default::default(),
        };
        w.load_parent(project);
        if w.size_differs() {
            w.offset = w.suggestions.first().map_or(0, |s| s.offset);
        }
        w.offset_text = hex_offset(w.offset);
        w.refit(project);
        Ok(w)
    }

    fn fitted_layout(&self, len: usize, offset: i64) -> Result<Option<formats::Layout>, String> {
        if self.layout.format() == FileFormat::Binary {
            return Ok(None);
        }
        let offset = if self.file.len() == len { 0 } else { offset };
        self.layout.placed(offset, len as u64).map(Some).map_err(|e| e.to_string())
    }

    pub fn size_differs(&self) -> bool {
        self.file.len() != self.project_len
    }

    fn load_parent(&mut self, project: &Project) {
        match project.version_bytes(&self.parent, self.element) {
            Ok(b) => self.parent_bytes = Some(b),
            Err(e) => {
                self.parent_bytes = None;
                self.problem = Some(e.to_string());
            }
        }
    }

    /// Build the version's bytes again after the place, fill or parent changed.
    pub fn refit(&mut self, project: &Project) {
        let base = match self.fill {
            Fill::Parent => self.parent_bytes.as_deref().map(|b| b.as_slice()),
            Fill::Byte(_) => None,
        };
        let fill = match self.fill {
            Fill::Byte(b) => b,
            Fill::Parent => 0xFF,
        };
        self.bytes = if self.size_differs() { fit(&self.file, self.project_len, self.offset, base, fill) } else { self.file.clone() };
        let sha = le_core::project::fsio::sha256_hex(&self.bytes);
        let element = self.element_id.clone();
        let layout = self.fitted_layout(self.project_len, self.offset);
        self.duplicate = project
            .versions()
            .versions
            .iter()
            .find(|v| v.elements.get(&element).is_some_and(|h| h.sha256 == sha && layout.as_ref().is_ok_and(|l| *l == h.layout)))
            .map(|v| (v.version_id.clone(), v.name.clone()));
        self.ranges = self.parent_bytes.as_ref().map_or_else(Vec::new, |p| le_core::project::changed_ranges(p, &self.bytes));
        // Defer the map scan until the Properties step actually shows this fit.
        self.maps.generation = None;
        self.evidence = if self.element == 0 {
            project.identity().map(|raw| crate::services::ident::evidence_in(&raw, &self.bytes)).unwrap_or_default()
        } else {
            Vec::new()
        };
    }

    fn next(&mut self) {
        self.step = match self.step {
            Step::Information if self.size_differs() => Step::Size,
            Step::Information | Step::Size | Step::Properties => Step::Properties,
        };
    }

    fn back(&mut self) {
        self.step = match self.step {
            Step::Properties if self.size_differs() => Step::Size,
            _ => Step::Information,
        };
    }

    /// How the project grows to hold the whole file at the chosen place.
    pub fn grow_plan(&self) -> Resize {
        let front = (-self.offset).max(0);
        let back = (self.offset + self.file.len() as i64 - self.project_len as i64).max(0);
        let fill = match self.fill {
            Fill::Byte(b) => b,
            Fill::Parent => 0xFF,
        };
        Resize { front, back, fill }
    }

    fn growing(&self) -> bool {
        self.grow && self.file.len() > self.project_len
    }

    fn entered_offset(&self) -> Option<i64> {
        parse_offset(&self.offset_text).filter(|o| o.unsigned_abs() <= self.file.len().max(self.project_len) as u64)
    }

    /// A bad edit leaves the previous preview in memory. Never write that preview
    /// or a version made entirely from the parent or fill byte.
    fn check_placement(&self) -> Result<(), &'static str> {
        if self.entered_offset() != Some(self.offset) {
            return Err("Enter a hex place such as 0x10000 or -0x8000 within the file or project length.");
        }
        // A confirmed resize extends the project to include the whole file.
        if !self.growing() && placement(self.file.len(), self.project_len, self.offset).project.is_empty() {
            return Err("At this place none of the file lands in the project. Change the place on the Size step.");
        }
        Ok(())
    }

    /// Write the version. Returns its ID. When growing, the project is made
    /// larger first (every version, with a backup), then the file goes in whole.
    pub fn finish(&mut self, project: &mut Project) -> Result<Imported, String> {
        self.check_placement()?;
        if self.element != project.active_index()
            || self.element_id != project.active_element().element_id
            || self.project_len != project.active_element().length as usize
            || !project.is_writable()
            || project.version_bytes(&self.parent, self.element).ok().as_deref() != self.parent_bytes.as_deref()
            || self.parent_bytes.is_none()
        {
            return Err("The project, parent version or memory element changed. Restart the import.".into());
        }
        if self.name.trim().is_empty() {
            return Err("Give the version a name.".into());
        }
        if self.growing() {
            if !self.grow_confirmed {
                return Err("Tick \"Make the project larger when I import\" on the Size step first, or choose to cut the file.".into());
            }
            let plan = self.grow_plan();
            // Validate the new file's placement before resizing every existing version.
            let len = self.project_len as i64 + plan.front + plan.back;
            self.fitted_layout(len as usize, self.offset + plan.front)?;
            let report = project.resize_element(self.element, plan).map_err(|e| format!("The project was not made larger: {e}"))?;
            self.resized = true;
            self.project_len = report.new_length as usize;
            self.offset += plan.front;
            self.offset_text = hex_offset(self.offset);
            self.grow = false;
            self.load_parent(project);
            self.refit(project);
        }
        let name = self.name.trim();
        let props =
            VersionProps { name: name.to_string(), notes: self.description.trim().to_string(), state: self.state.trim().to_string() };
        let layout = self.fitted_layout(self.project_len, self.offset)?;
        let source = le_core::project::versions::ImportDetails { path: Some(&self.path), layout, dates: self.source_dates };
        let id = project.import_with_details(&self.parent, self.element, self.bytes.clone(), props, source).map_err(|e| e.to_string())?;
        let pending = if self.extras.is_empty() {
            None
        } else {
            project.set_version_extras(&id, self.extras.clone()).err().map(|e| PendingDetails {
                id: id.clone(),
                extras: self.extras.clone(),
                problem: e.to_string(),
            })
        };
        Ok(Imported { id, resized: self.resized, pending })
    }

    pub fn show(&mut self, ctx: &egui::Context, project: &mut Project, pending: Option<&str>) -> Option<Outcome> {
        // Only a resize reloads the editor and resets its other forms.
        let blocked = pending.filter(|_| self.growing());
        let mut outcome = None;
        let mut open = true;
        let writable = project.is_writable();
        dialog::window(ctx, "Import a file as a version")
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .fixed_size(egui::vec2(720.0, 590.0).min(ctx.content_rect().size() - egui::vec2(24.0, 24.0)))
            .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
            .show(ctx, |ui| {
                let steps: &[(Step, &str)] = if self.size_differs() {
                    &[(Step::Information, "Information"), (Step::Size, "Size"), (Step::Properties, "Properties")]
                } else {
                    &[(Step::Information, "Information"), (Step::Properties, "Properties")]
                };
                ui.horizontal_wrapped(|ui| {
                    for (i, &(step, label)) in steps.iter().enumerate() {
                        if i > 0 {
                            let (r, _) = ui.allocate_exact_size(egui::Vec2::splat(20.0), egui::Sense::hover());
                            kit::glyph(ui, r.center(), icon::NEXT, 11.0, pal().muted);
                        }
                        let label = format!("{}. {label}", i + 1);
                        if step == self.step {
                            dialog::heading(ui, &label);
                        } else {
                            ui.colored_label(pal().muted, label);
                        }
                    }
                });
                ui.separator();
                let notice = self.problem.is_some() || !writable || blocked.is_some() || self.check_placement().is_err();
                let reserve = if notice { 128.0 } else { 60.0 };
                let height = (ui.available_height() - reserve).max(60.0);
                egui::ScrollArea::vertical()
                    .id_salt(("import-wizard-body", self.step as usize))
                    .min_scrolled_height(height)
                    .max_height(height)
                    .auto_shrink([false, false])
                    .show(ui, |ui| match self.step {
                        Step::Information => self.information(ui, project, &mut outcome),
                        Step::Size => self.size(ui, project),
                        Step::Properties => self.properties(ui, project),
                    });
                let placement = self.check_placement();
                let confirmed = !self.growing() || self.grow_confirmed;
                if let Some(form) = blocked {
                    let message = format!("Finish or cancel {form} before making this project larger.");
                    kit::notice(ui, icon::WARNING, pal().warning(), &message);
                } else if let Err(message) = placement {
                    kit::notice(ui, icon::WARNING, ui.visuals().error_fg_color, message);
                } else if let Some(p) = &self.problem {
                    kit::notice(ui, icon::WARNING, ui.visuals().error_fg_color, p);
                }
                if !writable {
                    kit::notice(ui, icon::INFO, pal().warning(), "This project is open read-only, so nothing can be imported into it.");
                }
                dialog::actions(ui, |ui| {
                    let cancel = dialog::secondary(ui, "Cancel", true).clicked() || ui.input(|i| i.key_pressed(Key::Escape));
                    let ready = writable && self.parent_bytes.is_some() && blocked.is_none() && placement.is_ok() && confirmed;
                    let last = self.step == Step::Properties;
                    let import = if last {
                        dialog::primary(ui, "Import", ready)
                    } else {
                        dialog::secondary(ui, "Import now", ready).on_hover_text("Import with the defaults for the remaining steps")
                    };
                    let next = if last {
                        dialog::secondary(ui, "Next >", false)
                    } else {
                        dialog::primary(ui, "Next >", self.step == Step::Information || (placement.is_ok() && confirmed))
                    };
                    let back = dialog::secondary(ui, "< Back", self.step != Step::Information);
                    if cancel {
                        outcome = Some(Outcome::Cancelled);
                    } else if back.clicked() {
                        self.back();
                    } else if next.clicked() {
                        self.next();
                    } else if import.clicked() {
                        match (self.finish(project), self.resized) {
                            (Ok(saved), _) => outcome = Some(Outcome::Imported(saved)),
                            (Err(e), false) => self.problem = Some(e),
                            (Err(e), true) => outcome = Some(Outcome::Resized(e)),
                        }
                    }
                });
            });
        if !open {
            outcome = Some(Outcome::Cancelled);
        }
        outcome
    }

    fn information(&mut self, ui: &mut egui::Ui, project: &Project, outcome: &mut Option<Outcome>) {
        dialog::heading(ui, "Source file");
        egui::Grid::new("import-info").num_columns(2).spacing([16.0, 4.0]).show(ui, |ui| {
            ui.label("File");
            ui.add(egui::Label::new(self.path.display().to_string()).wrap());
            ui.end_row();
            ui.label("File type");
            ui.label(self.layout.format().label());
            ui.end_row();
            ui.label("Length");
            ui.monospace(length_text(self.file.len()));
            ui.end_row();
            ui.label("Project length");
            ui.monospace(length_text(self.project_len));
            ui.end_row();
            ui.label("8-bit sum");
            ui.monospace(format!("{:X} ({})", self.sum8_file, self.sum8_file));
            ui.end_row();
        });
        ui.add_space(6.0);
        // The file as read, not the bytes fitted or filled to the project.
        self.read_check.show(ui, &self.file);
        if self.size_differs() {
            let diff = self.file.len() as i64 - self.project_len as i64;
            let how = if diff > 0 { "larger" } else { "smaller" };
            kit::notice(
                ui,
                icon::WARNING,
                pal().warning(),
                &format!(
                    "The file is {} bytes ({:#X}) {how} than the project. The next step says where it goes.",
                    diff.unsigned_abs(),
                    diff.unsigned_abs()
                ),
            );
        } else {
            kit::notice(ui, icon::CHECK, pal().success(), "The file is the same length as the project.");
        }
        if self.check_placement().is_err() {
            return;
        }
        if !self.growing()
            && let Some((id, name)) = self.duplicate.clone()
        {
            ui.add_space(6.0);
            dialog::heading(ui, "Version already exists");
            ui.label(format!("\"{name}\" holds exactly these bytes."));
            ui.horizontal_wrapped(|ui| {
                if ui.button(format!("Cancel import and open \"{name}\"")).clicked() {
                    *outcome = Some(Outcome::OpenExisting(id));
                }
                ui.weak("or carry on to import it again under another name.");
            });
        }
        ui.add_space(8.0);
        dialog::preview(ui, |ui| {
            dialog::heading(ui, &format!("Destination · {}", project.manifest().name));
            if let Some(parent) = project.version(&self.parent) {
                ui.label(format!("New version “{}” based on “{}”", self.name, parent.name));
            }
            if self.growing() {
                let plan = self.grow_plan();
                let bytes = self.project_len as i64 + plan.front + plan.back;
                ui.label(format!("Every version will grow to {bytes} bytes to fit the whole file."));
            } else {
                let p = placement(self.file.len(), self.project_len, self.offset);
                self.coverage(ui, &p);
                ui.monospace(format!("{} bytes at {:#X}–{:#X}", p.project.len(), p.project.start, p.project.end - 1));
                let cut = self.file.len() - p.file.len();
                if cut > 0 {
                    ui.colored_label(pal().warning(), format!("{cut} bytes of the file fall outside this range."));
                }
            }
        });
    }

    /// The entire project, with exactly the address range the import will write highlighted.
    fn coverage(&self, ui: &mut egui::Ui, placement: &Placement) {
        let (r, _) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 10.0), egui::Sense::hover());
        ui.painter().rect_filled(r, 2.0, pal().line);
        if !placement.project.is_empty() {
            let x = |i: usize| egui::lerp(r.x_range(), i as f32 / self.project_len as f32);
            let start = x(placement.project.start).min(r.right() - 1.0);
            let end = x(placement.project.end).max(start + 1.0);
            ui.painter().rect_filled(egui::Rect::from_x_y_ranges(start..=end, r.y_range()), 2.0, pal().accent);
        }
    }

    fn size(&mut self, ui: &mut egui::Ui, project: &Project) {
        let (file_len, len) = (self.file.len(), self.project_len);
        ui.label(format!("The file holds {}; the project holds {}.", length_text(file_len), length_text(len)));
        ui.add_space(4.0);
        dialog::heading(ui, "Where the file goes");
        ui.weak("The project address of the file's first byte. A negative place cuts the file's start.");
        let mut changed = false;
        for s in self.suggestions.clone() {
            let text = format!("{}: {}", hex_offset(s.offset), s.why);
            if ui.radio(self.offset == s.offset, text).clicked() {
                self.offset = s.offset;
                self.offset_text = hex_offset(s.offset);
                changed = true;
            }
        }
        ui.horizontal(|ui| {
            let l = ui.label("Place (hex)");
            let r = ui
                .add(egui::TextEdit::singleline(&mut self.offset_text).font(egui::TextStyle::Monospace).desired_width(120.0))
                .labelled_by(l.id);
            if r.changed()
                && let Some(offset) = self.entered_offset()
            {
                self.offset = offset;
                changed = true;
            }
        });
        if self.entered_offset().is_none() {
            return;
        }
        ui.add_space(4.0);
        dialog::heading(ui, "Project bytes the file does not cover");
        let parent_name = project.version(&self.parent).map_or(self.parent.clone(), |v| v.name.clone());
        for (fill, text) in [
            (Fill::Parent, format!("Keep the bytes of \"{parent_name}\"")),
            (Fill::Byte(0xFF), "Fill with FF (erased flash)".to_string()),
            (Fill::Byte(0x00), "Fill with 00".to_string()),
        ] {
            if ui.radio(self.fill == fill, text).clicked() {
                self.fill = fill;
                changed = true;
            }
        }
        if changed {
            self.problem = None;
            self.refit(project);
        }
        ui.add_space(6.0);
        let p = placement(file_len, len, self.offset);
        dialog::preview(ui, |ui| {
            dialog::heading(ui, if self.growing() { "If cut to the current length" } else { "Result" });
            self.coverage(ui, &p);
            if !p.project.is_empty() {
                ui.monospace(format!(
                    "File bytes {:#X}–{:#X} go to project {:#X}–{:#X}.",
                    p.file.start,
                    p.file.end - 1,
                    p.project.start,
                    p.project.end - 1
                ));
            }
        });
        let (front, back, uncovered) = (p.cut_front(), p.cut_back(file_len), p.uncovered(len));
        if front > 0 || back > 0 {
            ui.colored_label(
                ui.visuals().warn_fg_color,
                format!("{} bytes of the file are cut off: {front} at its start and {back} at its end.", front + back),
            );
        }
        if uncovered > 0 {
            let with = match self.fill {
                Fill::Parent => format!("from \"{parent_name}\""),
                Fill::Byte(b) => format!("filled with {b:02X}"),
            };
            ui.label(format!("{uncovered} project bytes are not in the file and are {with}."));
        }
        if file_len > len {
            self.grow_choice(ui, project);
        }
    }

    /// For a file larger than the project: cut it, or make the project larger.
    fn grow_choice(&mut self, ui: &mut egui::Ui, project: &Project) {
        ui.add_space(6.0);
        dialog::heading(ui, "The file is larger than the project");
        if ui.radio(!self.grow, "Cut the file to the project's length (above)").clicked() {
            self.grow = false;
        }
        if ui.radio(self.grow, "Make the project larger to hold the whole file").clicked() {
            self.grow = true;
        }
        if !self.grow {
            return;
        }
        let plan = self.grow_plan();
        if self.grow_preview.as_ref().is_none_or(|(p, _)| *p != plan) {
            self.grow_preview = Some((plan, project.resize_preview(self.element, plan).map_err(|e| e.to_string())));
            self.grow_confirmed = false;
        }
        let n = project.versions().versions.len();
        ui.label(format!(
            "Every version ({n}) grows by {} bytes at its start and {} at its end, to {}. In the other versions the new bytes are {:02X}.",
            plan.front,
            plan.back,
            length_text(self.project_len + (plan.front + plan.back) as usize),
            plan.fill
        ));
        match self.grow_preview.as_ref().map(|(_, r)| r) {
            Some(Ok(r)) => {
                if r.maps_moved > 0 || r.notes_moved > 0 {
                    ui.label(format!("{} maps and {} notes, markers or bookmarks move with the data.", r.maps_moved, r.notes_moved));
                }
                if r.symbols_moved > 0 || r.fault_tables_moved > 0 {
                    ui.label(format!("{} symbols and {} fault tables move with the data.", r.symbols_moved, r.fault_tables_moved));
                }
                for line in removed_lines(r) {
                    ui.colored_label(ui.visuals().warn_fg_color, line);
                }
                ui.weak(format!("This cannot be undone with Undo. The old files are kept in {}.", r.backup.display()));
            }
            Some(Err(e)) => {
                ui.colored_label(ui.visuals().error_fg_color, format!("The project cannot be made larger: {e}"));
            }
            None => {}
        }
        if project.has_working_changes() {
            ui.colored_label(
                ui.visuals().warn_fg_color,
                "The working copy has unsaved edits: save them as a version or discard them first.",
            );
        }
        let ok = matches!(self.grow_preview.as_ref().map(|(_, r)| r), Some(Ok(_)));
        ui.add_enabled(ok, egui::Checkbox::new(&mut self.grow_confirmed, "Make the project larger when I import"));
    }

    fn properties(&mut self, ui: &mut egui::Ui, project: &Project) {
        let field_width = (ui.available_width() - 160.0).clamp(120.0, 500.0);
        let mut reparent = false;
        egui::Grid::new("import-props").num_columns(2).spacing([16.0, 6.0]).show(ui, |ui| {
            let l = ui.label("Name");
            ui.add(egui::TextEdit::singleline(&mut self.name).desired_width(field_width)).labelled_by(l.id);
            ui.end_row();
            ui.label("Made from");
            let current = project.version(&self.parent).map_or(self.parent.clone(), |v| v.name.clone());
            let combo =
                egui::ComboBox::from_id_salt("import-parent").selected_text(current).width(field_width).truncate().show_ui(ui, |ui| {
                    for v in &project.versions().versions {
                        if ui.selectable_label(v.version_id == self.parent, &v.name).clicked() && v.version_id != self.parent {
                            self.parent = v.version_id.clone();
                            reparent = true;
                        }
                    }
                });
            combo.response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::ComboBox, true, "Made from"));
            ui.end_row();
            ui.label("Output");
            ui.horizontal(|ui| {
                ui.add(egui::TextEdit::singleline(&mut self.extras.output_ps).desired_width(60.0))
                    .widget_info(|| egui::WidgetInfo::labeled(egui::Role::TextInput, true, "Output PS"));
                ui.label("PS");
                ui.add(egui::TextEdit::singleline(&mut self.extras.output_kw).desired_width(60.0))
                    .widget_info(|| egui::WidgetInfo::labeled(egui::Role::TextInput, true, "Output kW"));
                ui.label("kW");
            });
            ui.end_row();
            ui.label("Max. torque");
            ui.horizontal(|ui| {
                ui.add(egui::TextEdit::singleline(&mut self.extras.torque_nm).desired_width(60.0))
                    .widget_info(|| egui::WidgetInfo::labeled(egui::Role::TextInput, true, "Max. torque Nm"));
                ui.label("Nm");
            });
            ui.end_row();
            let l = ui.label("State");
            ui.add(egui::TextEdit::singleline(&mut self.state).desired_width(field_width)).labelled_by(l.id);
            ui.end_row();
            if self.growing() {
                ui.label("Source file 8-bit sum");
                ui.label(format!("{:X} ({})", self.sum8_file, self.sum8_file));
            } else {
                ui.label("8-bit sum");
                let sum = le_core::project::sum8(&self.bytes);
                ui.label(format!("version {sum:X} ({sum}), original {:X} ({})", self.sum8_original, self.sum8_original));
            }
            ui.end_row();
        });
        if reparent {
            self.suggestions.clear();
            self.load_parent(project);
            self.refit(project);
        }
        ui.add_space(4.0);
        let l = ui.label("Description");
        ui.add(egui::TextEdit::multiline(&mut self.description).desired_rows(4).desired_width(f32::INFINITY)).labelled_by(l.id);
        ui.add_space(6.0);
        // Until the resize, the comparison and identity evidence describe only
        // the cropped image on the Size step. Show the full destination instead.
        if self.growing() {
            let plan = self.grow_plan();
            let start = (self.offset + plan.front) as usize;
            let end = start + self.file.len() - 1;
            let len = self.project_len + (plan.front + plan.back) as usize;
            dialog::heading(ui, "After resizing");
            ui.label(format!("The whole file goes to {start:#X}–{end:#X}. Every version grows to {}.", length_text(len)));
            ui.weak("Compare opens after import to show changes against the enlarged working copy.");
            return;
        }
        dialog::heading(ui, "Changes");
        let parent_name = project.version(&self.parent).map_or(self.parent.clone(), |v| v.name.clone());
        if self.ranges.is_empty() {
            ui.label(format!("The bytes are the same as \"{parent_name}\"."));
        } else {
            let changed: u64 = self.ranges.iter().map(|r| r.end - r.start).sum();
            let n = self.ranges.len();
            ui.label(format!("{n} changed range{}, {changed} bytes, against \"{parent_name}\".", if n == 1 { "" } else { "s" }));
            self.maps.show(ui, project, self.element, &self.ranges);
        }
        if let Some((_, name)) = &self.duplicate {
            ui.colored_label(ui.visuals().warn_fg_color, format!("\"{name}\" already holds exactly these bytes."));
        }
        if !self.evidence.is_empty() {
            ui.add_space(4.0);
            dialog::heading(ui, "Identity");
            for (line, agrees) in &self.evidence {
                if *agrees {
                    ui.label(line);
                } else {
                    ui.colored_label(ui.visuals().warn_fg_color, line);
                }
            }
        }
    }
}

#[derive(Default)]
struct MapReview {
    generation: Option<u64>,
    rows: Vec<MapDifferent>,
    packs: std::collections::HashMap<String, String>,
    query: String,
    filtered: Option<Vec<usize>>,
    reset_scroll: bool,
}

impl MapReview {
    fn show(&mut self, ui: &mut egui::Ui, project: &Project, element: usize, ranges: &[Range<u64>]) {
        if self.generation != Some(project.pack_generation()) {
            self.rows = match project.maps_in_ranges(element, ranges) {
                Ok(rows) => rows,
                Err(e) => {
                    ui.colored_label(ui.visuals().error_fg_color, format!("Cannot list the affected maps. {e}"));
                    return;
                }
            };
            // Include the pack's position so even identically named packs are distinct.
            self.packs = project
                .pack_list()
                .enumerate()
                .map(|(i, (pack, _))| (pack.pack_id.clone(), format!("#{} · {}", i + 1, pack.name)))
                .collect();
            self.generation = Some(project.pack_generation());
            self.filter();
        }
        let n = self.rows.len();
        ui.label(format!("{n} map{} of the enabled packs touched.", if n == 1 { "" } else { "s" }));
        if n > 0 {
            egui::CollapsingHeader::new("Maps touched").id_salt("import-maps").show(ui, |ui| self.table(ui));
        }
    }

    // Build row indices only when the data or search changes. The normal
    // unfiltered view indexes the original list directly.
    fn filter(&mut self) {
        let query = self.query.trim().to_lowercase();
        let hex = query.strip_prefix("0x").unwrap_or(&query);
        let address = !hex.is_empty() && hex.bytes().all(|b| b.is_ascii_hexdigit());
        self.filtered = (!query.is_empty()).then(|| {
            self.rows
                .iter()
                .enumerate()
                .filter_map(|(i, m)| {
                    let matched = m.name.to_lowercase().contains(&query)
                        || self.packs[&m.pack_id].to_lowercase().contains(&query)
                        || (address && format!("{:08x}", m.address).contains(hex));
                    matched.then_some(i)
                })
                .collect()
        });
        self.reset_scroll = true;
    }

    fn table(&mut self, ui: &mut egui::Ui) {
        use egui_extras::{Column, TableBuilder};
        let width = ui.available_width();
        let count = ui
            .horizontal_wrapped(|ui| {
                let label = ui.label("Search maps");
                let field = egui::TextEdit::singleline(&mut self.query)
                    .hint_text("Map, pack or hex address")
                    .desired_width((width - 290.).max(100.));
                let search = ui.add(field).labelled_by(label.id);
                if self.reset_scroll {
                    search.scroll_to_me(Some(egui::Align::Min));
                }
                let clear = ui.add_enabled(!self.query.is_empty(), egui::Button::new("Clear")).clicked();
                if clear {
                    self.query.clear();
                }
                if clear || search.changed() {
                    self.filter();
                }
                let count = self.filtered.as_ref().map_or(self.rows.len(), Vec::len);
                ui.weak(format!("{count} of {} shown", self.rows.len()));
                count
            })
            .inner;
        let reset = std::mem::take(&mut self.reset_scroll);
        if count == 0 {
            ui.weak("No matching maps.");
            return;
        }
        let line = ui.text_style_height(&egui::TextStyle::Body).max(ui.spacing().interact_size.y);
        let mut table = TableBuilder::new(ui)
            .id_salt("affected-maps")
            .striped(true)
            .cell_layout(egui::Layout::left_to_right(egui::Align::Center))
            .min_scrolled_height(0.)
            .max_scroll_height(184.)
            .column(Column::exact(96.).clip(true))
            .column(Column::remainder().clip(true))
            .column(Column::exact(width * 0.32).clip(true));
        if reset {
            table = table.vertical_scroll_offset(0.);
        }
        table
            .header(line, |mut header| {
                for title in ["Address", "Map", "Pack"] {
                    header.col(|ui| {
                        ui.strong(title);
                    });
                }
            })
            .body(|body| {
                body.rows(line, count, |mut row| {
                    let i = row.index();
                    let m = &self.rows[self.filtered.as_ref().map_or(i, |indices| indices[i])];
                    row.col(|ui| {
                        ui.monospace(format!("{:#X}", m.address));
                    });
                    for text in [&m.name, &self.packs[&m.pack_id]] {
                        row.col(|ui| {
                            ui.add(egui::Label::new(text).truncate()).on_hover_text(text);
                        });
                    }
                });
            });
    }
}

/// What a resize would take out, by name: the lines the preview warns with.
fn removed_lines(r: &ResizeReport) -> Vec<String> {
    let mut lines = Vec::new();
    if !r.symbols_removed.is_empty() || !r.fault_tables_removed.is_empty() {
        lines.push(format!(
            "Removed: {} symbols ({}) and {} fault tables ({}). A map's input that named a removed symbol is cleared.",
            r.symbols_removed.len(),
            r.symbols_removed.join(", "),
            r.fault_tables_removed.len(),
            r.fault_tables_removed.join(", ")
        ));
    }
    if !r.maps_removed.is_empty() || r.notes_removed > 0 {
        lines.push(format!("Removed: {} maps ({}) and {} notes.", r.maps_removed.len(), r.maps_removed.join(", "), r.notes_removed));
    }
    if !r.patches_removed.is_empty() || !r.mirrors_removed.is_empty() {
        lines.push(format!(
            "Removed: {} patches ({}) and {} mirror pairs ({}).",
            r.patches_removed.len(),
            r.patches_removed.join(", "),
            r.mirrors_removed.len(),
            r.mirrors_removed.join(", ")
        ));
    }
    lines
}

fn length_text(n: usize) -> String {
    format!("{n:#X} ({n} bytes)")
}

fn hex_offset(o: i64) -> String {
    if o < 0 { format!("-{:#X}", o.unsigned_abs()) } else { format!("{o:#X}") }
}

fn parse_offset(s: &str) -> Option<i64> {
    let s = s.trim();
    let (neg, s) = match s.strip_prefix('-') {
        Some(rest) => (true, rest.trim()),
        None => (false, s.strip_prefix('+').unwrap_or(s)),
    };
    let s = s.strip_prefix("0x").or_else(|| s.strip_prefix("0X")).unwrap_or(s);
    let digits = s.replace('_', "");
    if !digits.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let v = i64::from_str_radix(&digits, 16).ok()?;
    Some(if neg { -v } else { v })
}

/// "Imported from file: … by … on …", as WinOLS fills the description.
fn description(path: &Path) -> String {
    let modified = std::fs::metadata(path)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| format!(" ({})", &le_core::project::fsio::format_utc(d.as_secs() as i64)[..10]))
        .unwrap_or_default();
    let today = &le_core::project::fsio::now_utc()[..10];
    let user = crate::project::details::os_user();
    let by = if user.is_empty() { String::new() } else { format!("by {user} ") };
    format!("Imported from file:\n{}{modified}\n{by}on {today}", path.display())
}

#[cfg(test)]
mod tests;
