//! The definitions folder: a folder of the user's own `.ltdef` files, set in
//! the preferences. When a project without maps is made or opened, and on
//! request later, the folder is looked through for definitions made for this
//! file. Choosing one hands it to the ordinary map list import with its review
//! (`crate::maps_ui::import_ui`); nothing is added before that review.
//!
//! - **Everything stays on this PC.** Nothing here contacts a service.
//! - **The folder is only read.** Nothing is written into it. What is learnt
//!   about its files is remembered in a per-user file beside the library's
//!   index, so that a big folder is not parsed on every open.
//! - **Never on a frame.** The look and the reading of the chosen file run on
//!   a worker thread ([`Background`]).
//! - **Bounded.** At most [`MOST_FILES`] definitions, [`DEEPEST`] levels of
//!   subfolders, no link followed, and each file no larger than the import
//!   reads.
//! - **The memory only picks.** The chosen file is read again and reviewed as
//!   any definition file is; what was remembered about it decides nothing.
//!
//! A definition is offered for one of two reasons, and the window says which:
//! its target has the SHA-256 of this file, or, second best, its target has
//! this file's length and the ECU software number the project knows for this
//! file, and the bytes the definition checks are there.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, UNIX_EPOCH};

use eframe::egui;
use le_core::limits::MAX_DEFINITION_BYTES;
use le_core::ltdef;
use le_core::project::{Project, fsio};
use le_ui::dialog;
use serde::{Deserialize, Serialize};

use super::similar::Held;
use crate::EditorWindow;
use crate::app::background::Background;
use crate::chrome::icon;
use crate::kit;

/// The most definition files that are looked at.
pub(crate) const MOST_FILES: usize = 20_000;
/// The most folder entries of any kind that are passed on the way, so that a
/// folder full of other files ends the look too.
const MOST_ENTRIES: usize = 200_000;
/// How many levels of subfolders below the definitions folder are looked into.
pub(crate) const DEEPEST: usize = 5;

/// The number of the memory's own format. Another number is not read.
const MEMORY_VERSION: u32 = 1;
/// Far above a real memory: 20,000 files are a few megabytes.
const MEMORY_MAX_BYTES: u64 = 64 << 20;

/// What is remembered about one file of the folder, and for which state of it.
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(rename_all = "camelCase", default)]
struct Known {
    /// Below the definitions folder, with `/` between the parts.
    path: String,
    size: u64,
    /// Nanoseconds since 1970.
    modified: u64,
    /// This build reads it as a definition. One it does not read is remembered
    /// too, so that it is not parsed again on every open.
    readable: bool,
    name: String,
    sha256: String,
    length: u64,
    software_number: String,
    software_version: String,
    maps: usize,
}

#[derive(Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
struct Memory {
    version: u32,
    folder: String,
    files: Vec<Known>,
}

/// What was remembered about `folder`. Anything wrong with the file (missing,
/// damaged, another version, another folder) is the same as nothing known.
fn remembered(file: &Path, folder: &Path) -> HashMap<String, Known> {
    let read = || -> Option<Memory> {
        let memory: Memory = serde_json::from_slice(&fsio::read_bounded(file, MEMORY_MAX_BYTES).ok()?).ok()?;
        (memory.version == MEMORY_VERSION && memory.folder == folder.to_string_lossy()).then_some(memory)
    };
    read().map(|memory| memory.files.into_iter().map(|k| (k.path.clone(), k)).collect()).unwrap_or_default()
}

fn remember(file: &Path, folder: &Path, known: &HashMap<String, Known>) {
    let mut files: Vec<Known> = known.values().cloned().collect();
    files.sort_by(|a, b| a.path.cmp(&b.path));
    let memory = Memory { version: MEMORY_VERSION, folder: folder.to_string_lossy().into_owned(), files };
    // A memory that cannot be saved only costs time at the next look.
    if let Ok(bytes) = serde_json::to_vec(&memory)
        && file.parent().is_none_or(|dir| std::fs::create_dir_all(dir).is_ok())
    {
        let _ = fsio::atomic_write(file, &bytes);
    }
}

/// The file the look is for: one memory of the open project.
pub(crate) struct Own {
    pub element_id: String,
    pub element_name: String,
    pub original: Vec<u8>,
    /// What the project knows of the ECU software on this file; empty when nothing.
    pub software_number: String,
    pub software_version: String,
}

impl Own {
    fn of(project: &Project) -> Option<Self> {
        let index = project.active_index();
        let element = project.manifest().elements.get(index)?;
        let target = ltdef::target_of(project.manifest(), &element.element_id, project.identity().as_ref());
        let (software_number, software_version) = target.map(|t| (t.software_number, t.software_version)).unwrap_or_default();
        Some(Self {
            element_id: element.element_id.clone(),
            element_name: element.name.clone(),
            original: project.original(index)?.to_vec(),
            software_number,
            software_version,
        })
    }
}

/// A software number or version as it is compared: without spaces and in capitals.
fn plain(text: &str) -> String {
    text.chars().filter(|c| !c.is_whitespace()).flat_map(char::to_uppercase).collect()
}

/// Why a definition is offered.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum How {
    /// Its target has the SHA-256 of this file.
    SameFile,
    /// Its target has this file's length and this software number.
    SameSoftware(String),
}

/// A definition of the folder that is offered.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Match {
    pub path: PathBuf,
    pub name: String,
    /// Its folder below the definitions folder; empty for the folder itself.
    pub folder: String,
    pub how: How,
    pub maps: usize,
}

/// What a look through the definitions folder gave.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Found {
    /// The folder as it was looked through. `None`: none is set.
    pub folder: Option<PathBuf>,
    /// The folder could not be read.
    pub missing: bool,
    /// Definition files looked at, and how many of them this build does not read.
    pub files: usize,
    pub unreadable: usize,
    /// There were more files than are looked at.
    pub more_files: bool,
    /// There were subfolders below the deepest level.
    pub deeper: bool,
    /// Those for the same file first.
    pub matches: Vec<Match>,
}

/// How `known` matches the file, going by what is remembered of it.
fn how(known: &Known, sha256: &str, own: &Own) -> Option<How> {
    if !known.readable {
        return None;
    }
    if !known.sha256.is_empty() && known.sha256.eq_ignore_ascii_case(sha256) {
        return Some(How::SameFile);
    }
    let number = plain(&known.software_number);
    let (theirs, ours) = (plain(&known.software_version), plain(&own.software_version));
    let same_software = known.length == own.original.len() as u64
        && !number.is_empty()
        && number == plain(&own.software_number)
        // A version that both name has to agree; one side alone says nothing.
        && (theirs.is_empty() || ours.is_empty() || theirs == ours);
    same_software.then(|| How::SameSoftware(known.software_number.trim().to_owned()))
}

/// Read one file of the folder as a definition. `None`: this build does not read it.
fn parsed(path: &Path) -> Option<ltdef::File> {
    let bytes = fsio::read_bounded(path, MAX_DEFINITION_BYTES).ok()?;
    ltdef::parse(&bytes).ok().map(|parsed| parsed.file)
}

fn known_of(file: Option<&ltdef::File>, path: String, size: u64, modified: u64) -> Known {
    let Some(file) = file else { return Known { path, size, modified, ..Default::default() } };
    Known {
        path,
        size,
        modified,
        readable: true,
        name: file.definition.name.trim().to_owned(),
        sha256: file.target.sha256.trim().to_ascii_lowercase(),
        length: file.target.length,
        software_number: file.target.software_number.trim().to_owned(),
        software_version: file.target.software_version.trim().to_owned(),
        maps: file.maps.len(),
    }
}

/// The definition files of `folder` in a steady order, with their place below
/// it. Links are passed by, and so is what lies deeper than [`DEEPEST`].
fn walk(folder: &Path, found: &mut Found, stop: &AtomicBool) -> Vec<(PathBuf, String, std::fs::Metadata)> {
    let mut out = Vec::new();
    let mut entries_seen = 0;
    let mut waiting = vec![(folder.to_path_buf(), String::new(), 0)];
    while let Some((dir, below, depth)) = waiting.pop() {
        let Ok(reading) = std::fs::read_dir(&dir) else {
            found.missing |= depth == 0;
            continue;
        };
        let mut entries: Vec<_> = reading.flatten().collect();
        entries.sort_by_key(std::fs::DirEntry::file_name);
        let mut folders = Vec::new();
        for entry in entries {
            entries_seen += 1;
            if stop.load(Ordering::Acquire) {
                return out;
            }
            if entries_seen > MOST_ENTRIES {
                found.more_files = true;
                return out;
            }
            // Neither of these follows a link.
            let (Ok(kind), Ok(meta)) = (entry.file_type(), entry.metadata()) else { continue };
            let name = entry.file_name().to_string_lossy().into_owned();
            let place = if below.is_empty() { name } else { format!("{below}/{name}") };
            if kind.is_symlink() {
                continue;
            } else if kind.is_dir() {
                if depth < DEEPEST {
                    folders.push((entry.path(), place, depth + 1));
                } else {
                    found.deeper = true;
                }
            } else if kind.is_file() && entry.path().extension().is_some_and(|e| e.eq_ignore_ascii_case(ltdef::EXTENSION)) {
                if out.len() == MOST_FILES {
                    found.more_files = true;
                    return out;
                }
                out.push((entry.path(), place, meta));
            }
        }
        // Popped from the end: the first folder by name is looked into first.
        waiting.extend(folders.into_iter().rev());
    }
    out
}

/// Look through `folder` for definitions for `own`. What is learnt is kept in
/// `memory`, when there is one. `stop` ends the look early. Reads files: for a
/// worker thread.
pub(crate) fn look(folder: &Path, memory: Option<&Path>, own: &Own, stop: &AtomicBool) -> Found {
    let mut found = Found { folder: Some(folder.to_path_buf()), ..Default::default() };
    let sha256 = fsio::sha256_hex(&own.original);
    let element = ltdef::ElementInfo {
        element_id: own.element_id.clone(),
        name: own.element_name.clone(),
        length: own.original.len() as u64,
        sha256: sha256.clone(),
    };
    let before = memory.map(|file| remembered(file, folder)).unwrap_or_default();
    let mut after = HashMap::new();
    let mut stopped = false;
    for (path, place, meta) in walk(folder, &mut found, stop) {
        if stop.load(Ordering::Acquire) {
            stopped = true;
            break;
        }
        let size = meta.len();
        let modified = meta.modified().ok().and_then(|t| t.duration_since(UNIX_EPOCH).ok()).map(|d| d.as_nanos() as u64);
        let held = before.get(&place).filter(|k| k.size == size && Some(k.modified) == modified);
        // The target as the file has it now, when the file was read in this look.
        let mut file = None;
        let known = match held {
            Some(known) => known.clone(),
            None => {
                file = parsed(&path);
                known_of(file.as_ref(), place.clone(), size, modified.unwrap_or_default())
            }
        };
        found.files += 1;
        found.unreadable += usize::from(!known.readable);
        if let Some(how) = how(&known, &sha256, own) {
            // The same software is no promise that the maps are in the same
            // places: the bytes the definition checks have to be there too,
            // and that takes the file itself, not what was remembered.
            let fits = how == How::SameFile || {
                let file = file.take().or_else(|| parsed(&path));
                file.is_some_and(|f| {
                    plain(&f.target.software_number) == plain(&own.software_number)
                        && ltdef::classify(&f.target, &element, Some(&own.original)) == ltdef::Fit::Fits
                })
            };
            if fits {
                let stem = || path.file_stem().unwrap_or_default().to_string_lossy().into_owned();
                found.matches.push(Match {
                    name: if known.name.is_empty() { stem() } else { known.name.clone() },
                    folder: place.rsplit_once('/').map(|(folder, _)| folder.to_owned()).unwrap_or_default(),
                    path,
                    how,
                    maps: known.maps,
                });
            }
        }
        // A file whose time cannot be told is read again next time.
        if modified.is_some() {
            after.insert(place, known);
        }
    }
    if let Some(file) = memory {
        // A look that was ended early keeps what was known of the files it did not reach.
        if stopped || found.more_files {
            for (place, known) in &before {
                after.entry(place.clone()).or_insert_with(|| known.clone());
            }
        }
        if after != before {
            remember(file, folder, &after);
        }
    }
    found
        .matches
        .sort_by(|a, b| (a.how != How::SameFile).cmp(&(b.how != How::SameFile)).then(a.name.cmp(&b.name)).then(a.path.cmp(&b.path)));
    found
}

/// Read the chosen definition for the import review. The file is read again
/// here: the list may be minutes old, and nothing remembered stands in for it.
/// Reads a file: for a worker thread.
pub(crate) fn hold(path: &Path) -> Result<Held, String> {
    let gone = "That definition is no longer there. Look again.";
    let meta = std::fs::symlink_metadata(path).map_err(|_| gone)?;
    if !meta.is_file() {
        return Err(gone.into());
    }
    // The same key as Import map list gives this file, so that importing it
    // either way refreshes one pack.
    let canonical = path.canonicalize().map_err(|_| gone)?;
    let bytes = fsio::read_bounded(&canonical, MAX_DEFINITION_BYTES).map_err(|e| format!("That definition could not be read: {e}"))?;
    Ok(Held {
        file_name: path.file_name().unwrap_or_default().to_string_lossy().into_owned(),
        key: canonical.to_string_lossy().into_owned(),
        bytes,
    })
}

fn count(n: usize, one: &str, many: &str) -> String {
    if n == 1 { format!("1 {one}") } else { format!("{n} {many}") }
}

fn matching(how: &How) -> String {
    match how {
        How::SameFile => "made for this file".into(),
        How::SameSoftware(number) => format!("same length and software {number}"),
    }
}

/// The line of the banner.
pub(crate) fn offer(matches: &[Match]) -> Option<String> {
    let first = matches.first()?;
    let named = format!("{} ({})", first.name, count(first.maps, "map", "maps"));
    Some(match (matches.len(), &first.how) {
        (1, How::SameFile) => format!("A definition for this file is in your definitions folder: {named}."),
        (1, How::SameSoftware(_)) => format!("A definition for the same ECU software is in your definitions folder: {named}."),
        (n, How::SameFile) => format!("{n} definitions for this file are in your definitions folder. The first is {named}."),
        (n, How::SameSoftware(_)) => {
            format!("{n} definitions for the same ECU software are in your definitions folder. The first is {named}.")
        }
    })
}

/// A look that is running. Letting go of it ends it at the next file.
struct Looking {
    job: Background<Found>,
    stop: Arc<AtomicBool>,
}

impl Drop for Looking {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
    }
}

/// The look for one open project, its line in the banner and its window.
#[derive(Default)]
pub(crate) struct DefinitionOffers {
    /// The project all of this is about. Another project starts afresh.
    project: Option<PathBuf>,
    looking: Option<Looking>,
    pub(crate) found: Option<Found>,
    /// The look was started when the project was opened: its result is offered in the banner.
    pub(crate) offering: bool,
    pub(crate) open: bool,
    /// The chosen definition is being read.
    holding: Option<Background<Result<Held, String>>>,
    pub(crate) problem: Option<String>,
}

impl DefinitionOffers {
    fn start(&mut self, project: &Project, folder: PathBuf) {
        self.project = Some(project.root().to_path_buf());
        self.found = None;
        self.problem = None;
        let Some(own) = Own::of(project) else {
            self.found = Some(Found { folder: Some(folder), ..Default::default() });
            return;
        };
        // A test never reads or writes the memory of this PC.
        let memory = if cfg!(test) { None } else { memory_file(&folder) };
        let stop = Arc::new(AtomicBool::new(false));
        let worker = stop.clone();
        // Polled on every frame while it runs, so it needs no window to wake.
        let job = Background::start(None, "lt-definitions", move || look(&folder, memory.as_deref(), &own, &worker));
        self.looking = Some(Looking { job, stop });
    }

    fn busy(&self) -> bool {
        self.looking.is_some() || self.holding.is_some()
    }

    /// The line this has for the banner, when it has one.
    pub(crate) fn line(&self) -> Option<String> {
        self.found.as_ref().filter(|_| self.offering && !self.open).and_then(|found| offer(&found.matches))
    }
}

/// Where what is learnt about `folder` is kept: beside the library's index,
/// local to this PC, one file per folder.
fn memory_file(folder: &Path) -> Option<PathBuf> {
    crate::app::settings::index_file(folder).map(|index| index.with_extension("definitions.json"))
}

impl EditorWindow {
    fn definitions_folder(&self) -> Option<PathBuf> {
        self.settings.definitions_folder.clone().filter(|folder| !folder.as_os_str().is_empty())
    }

    /// A project was just made or opened: look for its definitions, unless no
    /// folder is set or the project has maps already.
    pub(crate) fn look_for_definitions(&mut self) {
        let Some(folder) = self.definitions_folder() else { return };
        let Some(project) = self.project.as_ref().filter(|p| p.is_writable()) else { return };
        if project.pack_list().any(|(pack, _)| !pack.maps.is_empty()) {
            return;
        }
        self.tools.definitions = DefinitionOffers { offering: true, ..Default::default() };
        self.tools.definitions.start(project, folder);
    }

    /// The command: open the window and look again.
    pub(crate) fn open_definitions(&mut self) {
        let Some(project) = self.project.as_ref() else { return };
        let folder = self.definitions_folder();
        let offers = &mut self.tools.definitions;
        offers.open = true;
        offers.offering = false;
        if offers.busy() && offers.project.as_deref() == Some(project.root()) {
            return;
        }
        *offers = DefinitionOffers { open: true, project: Some(project.root().to_path_buf()), ..Default::default() };
        match folder {
            Some(folder) => offers.start(project, folder),
            None => offers.found = Some(Found::default()),
        }
    }

    /// Once a frame while a project is on screen: take the answers of the workers.
    pub(crate) fn poll_definitions(&mut self, ctx: &egui::Context) {
        let offers = &mut self.tools.definitions;
        if offers.project.as_deref() != self.project.as_ref().map(|p| p.root()) {
            *offers = DefinitionOffers::default();
        }
        if let Some(answer) = offers.looking.as_ref().and_then(|looking| looking.job.poll()) {
            offers.looking = None;
            match answer {
                Ok(found) => offers.found = Some(found),
                Err(failed) => offers.problem = Some(failed.message("Looking through the definitions folder stopped.")),
            }
        }
        if let Some(answer) = offers.holding.as_ref().and_then(|job| job.answer("Reading the definition stopped.")) {
            offers.holding = None;
            self.take_definition(answer);
        }
        if self.tools.definitions.busy() {
            ctx.request_repaint_after(Duration::from_millis(100));
        }
    }

    pub(crate) fn definitions_window(&mut self, ctx: &egui::Context) {
        let writable = self.project.as_ref().is_some_and(|p| p.is_writable());
        let offers = &mut self.tools.definitions;
        if !offers.open {
            return;
        }
        let mut open = true;
        let mut chosen = None;
        let mut again = false;
        dialog::window(ctx, "Definitions for this file").open(&mut open).collapsible(false).default_width(620.).show(ctx, |ui| {
            ui.weak("Definitions in your definitions folder that were made for this project's file. Nothing leaves this PC.");
            ui.add_space(4.);
            match &offers.found {
                None if offers.looking.is_some() => {
                    ui.horizontal(|ui| {
                        ui.spinner();
                        ui.label("Looking through your definitions folder…");
                    });
                }
                None => {}
                Some(Found { folder: None, .. }) => {
                    ui.label("No definitions folder is set. Choose one in Preferences, on the Projects page.");
                }
                Some(Found { folder: Some(folder), missing: true, .. }) => {
                    ui.label(format!("The definitions folder could not be read: {}", folder.display()));
                }
                Some(found) => {
                    if found.matches.is_empty() {
                        ui.label(match found.files {
                            0 => "Your definitions folder holds no definition file (.ltdef).".to_owned(),
                            n => format!("None of the {} in your definitions folder is for this file.", count(n, "definition", "definitions")),
                        });
                    } else {
                        let holding = offers.holding.is_some();
                        egui::ScrollArea::vertical().max_height(320.).auto_shrink([false, true]).show(ui, |ui| {
                            egui::Grid::new("file-definitions").num_columns(5).striped(true).spacing([14., 6.]).show(ui, |ui| {
                                for heading in ["Definition", "Folder", "Match", "Maps", ""] {
                                    ui.strong(heading);
                                }
                                ui.end_row();
                                for (i, m) in found.matches.iter().enumerate() {
                                    ui.label(&m.name).on_hover_text(m.path.display().to_string());
                                    ui.label(&m.folder);
                                    ui.label(matching(&m.how));
                                    ui.label(m.maps.to_string());
                                    let take = kit::small_command(ui, icon::IMPORT, "Import maps…")
                                        .on_hover_text("Review this definition before anything is added");
                                    if take.clicked() && writable && !holding {
                                        chosen = Some(i);
                                    }
                                    ui.end_row();
                                }
                            });
                        });
                        if !writable {
                            ui.weak("Open a writable project to import maps.");
                        }
                        if holding {
                            ui.horizontal(|ui| {
                                ui.spinner();
                                ui.label("Reading that definition…");
                            });
                        }
                    }
                    if found.unreadable > 0 {
                        ui.weak(format!(
                            "{} in the folder could not be read as a definition by this version.",
                            count(found.unreadable, "file", "files")
                        ));
                    }
                    if found.more_files {
                        ui.weak(format!(
                            "The folder holds more than is looked at: the look ends after {MOST_FILES} definition files or {MOST_ENTRIES} files of any kind."
                        ));
                    }
                    if found.deeper {
                        ui.weak(format!("Subfolders more than {DEEPEST} levels down are not looked into."));
                    }
                }
            }
            if let Some(problem) = &offers.problem {
                kit::notice(ui, icon::WARNING, ui.visuals().warn_fg_color, problem);
            }
            dialog::actions(ui, |ui| {
                if dialog::secondary(ui, "Close", true).clicked() {
                    offers.open = false;
                }
                again = dialog::secondary(ui, "Look again", !offers.busy()).clicked();
            });
        });
        offers.open &= open;
        if again {
            self.open_definitions();
            return;
        }
        if let Some(found) = chosen.and_then(|i| offers.found.as_ref()?.matches.get(i)) {
            let path = found.path.clone();
            offers.problem = None;
            offers.holding = Some(Background::start(None, "lt-definitions-read", move || hold(&path)));
        }
    }

    /// Hand the definition that was read to the map list import. Its review
    /// comes next; no map is added here.
    pub(crate) fn take_definition(&mut self, held: Result<Held, String>) {
        match self.review_held(held) {
            Ok(()) => self.tools.definitions.open = false,
            Err(problem) => self.tools.definitions.problem = Some(problem),
        }
    }
}

#[cfg(test)]
mod tests;
