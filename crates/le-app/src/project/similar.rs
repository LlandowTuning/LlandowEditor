//! Maps from similar projects: after a project is made from a file, and on
//! request later, the library is looked through for projects whose Original
//! is the same file or nearly the same, and that have maps. Choosing one
//! hands its maps to the ordinary map list import with its review
//! (`crate::maps_ui::import_ui`); nothing is added before that review.
//!
//! - **Everything stays on this PC.** Nothing here contacts a service.
//! - **Never on a frame.** The look and the reading of the chosen project
//!   run on a worker thread ([`Background`]).
//! - **The other project is only read.** It is opened read-only, which
//!   neither asks for its lock nor writes to it.
//! - **A fingerprint only picks what to read.** The library's fingerprints
//!   (`le_core::index::fingerprints`) say which projects are worth opening;
//!   the figure shown comes from comparing the bytes themselves.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::time::Duration;

use eframe::egui;
use le_core::index::fingerprints::{self, Fingerprints, ImagePrint};
use le_core::index::{keys, sketch};
use le_core::ltdef;
use le_core::maps::{Origin, Pack};
use le_core::project::{Project, fsio};
use le_ui::dialog;

use crate::EditorWindow;
use crate::app::background::Background;
use crate::chrome::icon;
use crate::kit;

/// The most projects that are opened to be compared, however many look close.
const MOST_READ: usize = 24;

/// A project is close when at least this share of its Original's bytes are
/// equal to this project's. A tuned file differs from its stock file by far
/// less; another software version of the same size differs by far more, and
/// its maps would sit in the wrong places.
const CLOSE: f64 = 0.95;

/// By its fingerprint alone, a project is worth opening when this many
/// hundredths of the file look equal.
const WORTH_READING: u64 = 75;

/// A project of the library whose maps are offered.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Candidate {
    pub path: PathBuf,
    pub name: String,
    /// Its vehicle and ECU fields, in one line.
    pub about: String,
    /// The same bytes as this project's Original.
    pub same: bool,
    /// The share of bytes equal to this project's Original, from 0 to 1.
    pub equal: f64,
    pub maps: usize,
}

/// What a look through the library gave.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Found {
    /// The library has fingerprints to go by. Without them nothing is known.
    pub ready: bool,
    /// Closest first.
    pub candidates: Vec<Candidate>,
}

/// The maps of a chosen project as a definition, ready for the import review.
pub(crate) struct Held {
    pub file_name: String,
    /// Stands for the project the maps came from, so that taking them again
    /// refreshes the pack they made.
    pub key: String,
    pub bytes: Vec<u8>,
}

/// The projects worth opening, closest first by their fingerprints: those
/// holding a saved image of the same length that is the same file or looks
/// nearly the same. No file is read.
fn worth_reading(prints: &Fingerprints, own: &ImagePrint) -> Vec<String> {
    let full = sketch::FULL * own.length;
    let mut seen = HashSet::new();
    fingerprints::similar(own, 0..own.length, prints.projects())
        .into_iter()
        .filter(|c| c.image.length == own.length)
        .filter(|c| c.identical || c.estimate.is_some_and(|estimate| 100 * estimate >= WORTH_READING * full))
        .filter(|c| seen.insert(c.project.rel_path.clone()))
        .take(MOST_READ)
        .map(|c| c.project.rel_path.clone())
        .collect()
}

/// The memory of `project` whose Original is closest to `original`, with
/// whether it is the same file and the share of equal bytes. `None` when no
/// memory has that length.
fn closest_memory(project: &Project, original: &[u8]) -> Option<(usize, bool, f64)> {
    let memories = (0..project.manifest().elements.len()).filter_map(|i| {
        let theirs = project.original(i).filter(|b| b.len() == original.len())?;
        let same = theirs == original;
        Some((i, same, if same { 1.0 } else { le_core::compare::agreement(original, theirs, 0..original.len(), 0) }))
    });
    memories.max_by(|a, b| a.2.total_cmp(&b.2))
}

/// Every confirmed map, patch, symbol and fault table `project` has on one of
/// its memories, as one pack named after the project. Maps a detector found
/// and nobody confirmed stay behind, as they do in an export.
fn maps_on(project: &Project, element_id: &str) -> Pack {
    let mut all = Pack::new(&project.manifest().name, Origin::Imported);
    let mut packs = 0;
    let mut taken = HashSet::new();
    for (pack, _) in project.pack_list() {
        let mut p = ltdef::selection(pack, None);
        p.maps.retain(|m| m.element_id == element_id && taken.insert(m.map_id.clone()));
        p.patches.retain(|patch| patch.element_id == element_id);
        p.fault_tables.retain(|t| t.element_id == element_id);
        p.symbols.retain(|s| s.kind != le_core::symbols::SymbolKind::File || s.element_id == element_id);
        if p.maps.is_empty() && p.patches.is_empty() && p.fault_tables.is_empty() && p.symbols.is_empty() {
            continue;
        }
        packs += 1;
        if packs == 1 {
            all.language.clone_from(&p.language);
            all.memory.clone_from(&p.memory);
            (all.description, all.author, all.licence, all.revision) =
                (p.description.clone(), p.author.clone(), p.licence.clone(), p.revision.clone());
        } else {
            // What one pack says about itself does not hold for several.
            (all.description, all.author, all.licence, all.revision) = Default::default();
            if p.language != all.language {
                for m in p.maps.iter_mut().filter(|m| m.text_language.is_none()) {
                    m.text_language.clone_from(&p.language);
                }
            }
        }
        for folder in p.folders {
            if !all.folders.contains(&folder) {
                all.folders.push(folder);
            }
        }
        all.maps.extend(p.maps);
        all.patches.extend(p.patches);
        all.fault_tables.extend(p.fault_tables);
        for s in p.symbols {
            if !all.symbols.iter().any(|held| held.id == s.id) {
                all.symbols.push(s);
            }
        }
        for t in p.value_tables {
            if !all.value_tables.iter().any(|held| held.id == t.id) {
                all.value_tables.push(t);
            }
        }
    }
    all
}

/// The vehicle and ECU fields of a project, those that are filled in.
fn about(project: &Project) -> String {
    let fields = [keys::MAKE, keys::MODEL, keys::ENGINE_CODE, keys::ECU_MAKER, keys::ECU_MODEL, keys::ECU_SOFTWARE];
    let properties = &project.manifest().properties;
    let filled: Vec<&str> = fields.iter().filter_map(|key| properties.get(*key)).map(|v| v.trim()).filter(|v| !v.is_empty()).collect();
    filled.join(" · ")
}

/// Open the projects the fingerprints point at and keep those that are close
/// and have maps, closest first. `own` is the project the look is for: it is
/// never offered its own maps.
fn measure(root: &Path, rel_paths: &[String], own: &Path, original: &[u8]) -> Vec<Candidate> {
    let mut out = Vec::new();
    for rel in rel_paths {
        let path = rel.split('/').fold(root.to_path_buf(), |p, part| p.join(part));
        if crate::app::session::same_path(&path, own) {
            continue;
        }
        // A project that does not open or has changed since is simply not offered.
        let Ok(project) = Project::open_read_only(&path) else { continue };
        let Some((memory, same, equal)) = closest_memory(&project, original) else { continue };
        let maps = maps_on(&project, &project.manifest().elements[memory].element_id).maps.len();
        if maps > 0 && (same || equal >= CLOSE) {
            out.push(Candidate { path, name: project.manifest().name.clone(), about: about(&project), same, equal, maps });
        }
    }
    out.sort_by(|a, b| b.same.cmp(&a.same).then(b.equal.total_cmp(&a.equal)).then(b.maps.cmp(&a.maps)).then(a.name.cmp(&b.name)));
    out
}

/// Look through the library under `root`, going by the fingerprints saved in
/// `cache`. Reads files: for a worker thread.
pub(crate) fn look(root: &Path, cache: &Path, own: &Path, original: &[u8]) -> Found {
    let Some(prints) = Fingerprints::load(cache, root).filter(|prints| prints.image_count() > 0) else {
        return Found::default();
    };
    if original.is_empty() {
        return Found { ready: true, candidates: Vec::new() };
    }
    let worth = worth_reading(&prints, &ImagePrint::of(original));
    // The fingerprints are large and no longer needed while projects are read.
    drop(prints);
    Found { ready: true, candidates: measure(root, &worth, own, original) }
}

/// Read the maps of the project at `path` for a project whose Original is
/// `original`. The project is checked again here: what the list showed may be
/// minutes old. Reads files: for a worker thread.
pub(crate) fn hold(path: &Path, original: &[u8]) -> Result<Held, String> {
    let project = Project::open_read_only(path).map_err(|e| format!("That project could not be read: {e}"))?;
    let changed = "That project has changed since the list was made. Look again.";
    let (memory, same, equal) = closest_memory(&project, original).ok_or(changed)?;
    if !same && equal < CLOSE {
        return Err(changed.into());
    }
    let manifest = project.manifest();
    let element = &manifest.elements[memory];
    let pack = maps_on(&project, &element.element_id);
    if pack.maps.is_empty() {
        return Err(changed.into());
    }
    let mut target = ltdef::target_of(manifest, &element.element_id, project.identity().as_ref()).ok_or(changed)?;
    // The hash says "made on exactly this file", and the review believes it.
    // It is given only when that is so; a file that is merely close is
    // reviewed as one that fits by its length.
    target.sha256 = if same { fsio::sha256_hex(original) } else { String::new() };
    target.checks.clear();
    let text = ltdef::write(&pack, None, target, Some(ltdef::memory_of(element)));
    Ok(Held {
        file_name: ltdef::file_name(&manifest.name),
        key: format!("library-project:{}", manifest.project_id),
        bytes: text.into_bytes(),
    })
}

/// "the same file" or "99.2% equal".
fn closeness(c: &Candidate) -> String {
    if c.same {
        "the same file".into()
    } else {
        // Rounded down, so that a file that differs never reads as 100%.
        format!("{:.1}% equal", (c.equal * 1000.0).floor() / 10.0)
    }
}

fn count(n: usize, one: &str, many: &str) -> String {
    if n == 1 { format!("1 {one}") } else { format!("{n} {many}") }
}

/// The line of the banner.
fn offer(candidates: &[Candidate]) -> Option<String> {
    let first = candidates.first()?;
    let has = count(first.maps, "map", "maps");
    Some(match candidates.len() {
        1 if first.same => format!("1 project in your library has the same file and {has}."),
        1 => format!("1 project in your library is close to this file. It is {} and has {has}.", closeness(first)),
        n if first.same => format!("{n} projects in your library are close to this file. The closest has the same file and {has}."),
        n => format!("{n} projects in your library are close to this file. The closest is {} and has {has}.", closeness(first)),
    })
}

/// The look for one open project, its banner and its window.
#[derive(Default)]
pub(crate) struct SimilarMaps {
    /// The project all of this is about. Another project starts afresh.
    project: Option<PathBuf>,
    looking: Option<Background<Found>>,
    found: Option<Found>,
    /// The look was started for a new project: its result is offered in a banner.
    offering: bool,
    open: bool,
    /// The maps of the chosen project are being read.
    holding: Option<Background<Result<Held, String>>>,
    problem: Option<String>,
}

impl SimilarMaps {
    fn start(&mut self, project: &Project, root: PathBuf, cache: PathBuf) {
        let own = project.root().to_path_buf();
        let original = project.original(project.active_index()).unwrap_or_default().to_vec();
        self.project = Some(own.clone());
        self.found = None;
        self.problem = None;
        // Polled on every frame while it runs, so it needs no window to wake.
        self.looking = Some(Background::start(None, "lt-similar-maps", move || look(&root, &cache, &own, &original)));
    }

    fn busy(&self) -> bool {
        self.looking.is_some() || self.holding.is_some()
    }
}

impl EditorWindow {
    /// Where the library and its saved fingerprints are, when there is a library.
    fn library_places(&self) -> Option<(PathBuf, PathBuf)> {
        let root = self.settings.projects_root.clone()?;
        let cache = fingerprints::file_beside(&crate::app::settings::index_file(&root)?);
        Some((root, cache))
    }

    /// A project was just made from a file: look for close projects, unless
    /// the preference says no or the project came with maps.
    pub(crate) fn look_for_similar_maps(&mut self) {
        // A test that makes a project never starts a look: it would read the
        // real cache of this PC.
        if cfg!(test) || !self.settings.offer_similar_maps {
            return;
        }
        let Some(project) = self.project.as_ref().filter(|p| p.is_writable()) else { return };
        if project.pack_list().any(|(pack, _)| !pack.maps.is_empty()) {
            return;
        }
        let Some((root, cache)) = self.library_places() else { return };
        self.tools.similar = SimilarMaps { offering: true, ..Default::default() };
        self.tools.similar.start(project, root, cache);
    }

    /// The command: open the window and look again.
    pub(crate) fn open_similar_maps(&mut self) {
        let Some(project) = self.project.as_ref() else { return };
        let places = self.library_places();
        let similar = &mut self.tools.similar;
        similar.open = true;
        similar.offering = false;
        if similar.busy() && similar.project.as_deref() == Some(project.root()) {
            return;
        }
        *similar = SimilarMaps { open: true, project: Some(project.root().to_path_buf()), ..Default::default() };
        match places {
            Some((root, cache)) => similar.start(project, root, cache),
            None => similar.found = Some(Found::default()),
        }
    }

    /// Once a frame while a project is on screen: take the answers of the
    /// workers, and show the banner and the window.
    pub(crate) fn similar_maps(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        self.poll_definitions(&ctx);
        let similar = &mut self.tools.similar;
        if similar.project.as_deref() != self.project.as_ref().map(|p| p.root()) {
            // Nothing of another project is shown, and no answer of its workers is taken.
            *similar = SimilarMaps::default();
        }
        if let Some(answer) = similar.looking.as_ref().and_then(Background::poll) {
            similar.looking = None;
            match answer {
                Ok(found) => similar.found = Some(found),
                Err(failed) => similar.problem = Some(failed.message("Looking through the library stopped.")),
            }
        }
        if let Some(answer) = similar.holding.as_ref().and_then(|job| job.answer("Reading the project stopped.")) {
            similar.holding = None;
            self.take_held_maps(answer);
        }
        if self.tools.similar.busy() {
            ctx.request_repaint_after(Duration::from_millis(100));
        }
        self.offers_bar(ui);
        self.similar_maps_window(&ctx);
        self.definitions_window(&ctx);
    }

    /// The one banner for what was found for a new or newly opened project:
    /// definitions of the definitions folder (`super::definitions`), close
    /// projects of the library, or both in one line.
    fn offers_bar(&mut self, ui: &mut egui::Ui) {
        let (similar, definitions) = (&mut self.tools.similar, &mut self.tools.definitions);
        let projects = similar.found.as_ref().filter(|_| similar.offering && !similar.open).and_then(|found| offer(&found.candidates));
        let files = definitions.line();
        let line = match (&files, &projects) {
            (Some(files), Some(projects)) => format!("{files} {projects}"),
            (Some(line), None) | (None, Some(line)) => line.clone(),
            (None, None) => return,
        };
        let both = files.is_some() && projects.is_some();
        egui::Panel::top("similar-maps-bar").resizable(false).show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if kit::small_command(ui, icon::CLOSE, "Not now")
                        .on_hover_text("Later: Definitions for this file… and Maps from similar projects… on the Maps tab")
                        .clicked()
                    {
                        (similar.offering, definitions.offering) = (false, false);
                    }
                    if projects.is_some() && kit::small_command(ui, icon::IMPORT, if both { "Projects…" } else { "Show…" }).clicked() {
                        (similar.open, similar.offering) = (true, false);
                    }
                    if files.is_some() && kit::small_command(ui, icon::IMPORT, if both { "Definitions…" } else { "Show…" }).clicked() {
                        (definitions.open, definitions.offering) = (true, false);
                    }
                    ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                        ui.add(egui::Label::new(&line).truncate()).on_hover_text(&line);
                    });
                });
            });
        });
    }

    fn similar_maps_window(&mut self, ctx: &egui::Context) {
        let writable = self.project.as_ref().is_some_and(|p| p.is_writable());
        let similar = &mut self.tools.similar;
        if !similar.open {
            return;
        }
        let mut open = true;
        let mut chosen = None;
        let mut again = false;
        dialog::window(ctx, "Maps from similar projects").open(&mut open).collapsible(false).default_width(620.).show(ctx, |ui| {
            ui.weak(
                "Projects in your library whose Original is the same file as this project's, or nearly the same. Nothing leaves this PC.",
            );
            ui.add_space(4.);
            match &similar.found {
                None if similar.looking.is_some() => {
                    ui.horizontal(|ui| {
                        ui.spinner();
                        ui.label("Looking through your library…");
                    });
                }
                None => {}
                Some(found) if !found.ready => {
                    ui.label(
                        "The library has no fingerprints yet. Open the project list and let it finish fingerprinting, then look again.",
                    );
                }
                Some(found) if found.candidates.is_empty() => {
                    ui.label("No project in your library with maps is close to this file.");
                }
                Some(found) => {
                    let holding = similar.holding.is_some();
                    egui::ScrollArea::vertical().max_height(320.).auto_shrink([false, true]).show(ui, |ui| {
                        egui::Grid::new("similar-maps").num_columns(5).striped(true).spacing([14., 6.]).show(ui, |ui| {
                            for heading in ["Project", "Vehicle and ECU", "Compared", "Maps", ""] {
                                ui.strong(heading);
                            }
                            ui.end_row();
                            for (i, c) in found.candidates.iter().enumerate() {
                                ui.label(&c.name).on_hover_text(c.path.display().to_string());
                                ui.label(&c.about);
                                ui.label(closeness(c));
                                ui.label(c.maps.to_string());
                                let take = kit::small_command(ui, icon::IMPORT, "Import maps…")
                                    .on_hover_text("Review this project's maps before anything is added");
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
                            ui.label("Reading that project's maps…");
                        });
                    }
                }
            }
            if let Some(problem) = &similar.problem {
                kit::notice(ui, icon::WARNING, ui.visuals().warn_fg_color, problem);
            }
            dialog::actions(ui, |ui| {
                if dialog::secondary(ui, "Close", true).clicked() {
                    similar.open = false;
                }
                again = dialog::secondary(ui, "Look again", !similar.busy()).clicked();
            });
        });
        similar.open &= open;
        if again {
            self.open_similar_maps();
            return;
        }
        let Some(project) = &self.project else { return };
        if let Some(candidate) = chosen.and_then(|i| similar.found.as_ref()?.candidates.get(i)) {
            let path = candidate.path.clone();
            let original = project.original(project.active_index()).unwrap_or_default().to_vec();
            similar.problem = None;
            similar.holding = Some(Background::start(None, "lt-similar-maps-read", move || hold(&path, &original)));
        }
    }

    /// Hand the maps that were read to the map list import. Its review comes
    /// next; no map is added here.
    pub(crate) fn take_held_maps(&mut self, held: Result<Held, String>) {
        match self.review_held(held) {
            Ok(()) => self.tools.similar.open = false,
            Err(problem) => self.tools.similar.problem = Some(problem),
        }
    }

    /// Start the import review of a definition held in memory and show the
    /// map list. The error says why no review began.
    pub(crate) fn review_held(&mut self, held: Result<Held, String>) -> Result<(), String> {
        let held = held?;
        let project = self.project.as_ref().ok_or("The project was closed.")?;
        self.maps.map_registry = self.plugins.services().clone();
        if !self.maps.import_held(project, &held.file_name, &held.key, held.bytes) {
            return Err(self.maps.problem.take().unwrap_or_else(|| "The maps could not be reviewed.".into()));
        }
        self.maps.show_list = true;
        Ok(())
    }
}

#[cfg(test)]
mod tests;
