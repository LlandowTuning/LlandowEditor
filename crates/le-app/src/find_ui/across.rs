//! Read-only searches beyond the image on screen: the saved image of every
//! version of the project, or the working copy in every open window.
//!
//! The dialog turns its fields into a [`Plan`]. The images it needs are out of
//! its reach, so the editor window supplies the project's versions and the
//! desktop (`windows`) supplies the open windows. The search itself runs off
//! the UI thread, one image at a time, with one limit on hits for all of them.
//! These hits never reach the hex view's own list, so nothing here can be
//! selected as a whole or replaced.

use super::*;
use crate::EditorWindow;
use crate::app::background::Background;
use crate::windows::Ask;
use le_core::project::Project;
use le_core::view::DataView;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};

/// Errors are listed up to this many, then counted.
const ERRORS: usize = 5;

/// How far a search reaches.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
pub(crate) enum Across {
    /// The image on screen, and the project's other memories if asked.
    #[default]
    Here,
    /// The memory on screen, in every saved version of the project.
    Versions,
    /// The working copy in every open window.
    Windows,
}

impl Across {
    fn label(self) -> &'static str {
        match self {
            Across::Here => "this window",
            Across::Versions => "every version of this project",
            Across::Windows => "every open window",
        }
    }
}

/// The inputs of a search. Its results stay usable while these are the same.
#[derive(Clone, PartialEq)]
struct Key {
    across: Across,
    query: Query,
    view: DataView,
    phase: usize,
    range: Result<Option<Range<usize>>, String>,
    within: Option<Arc<[Range<usize>]>>,
    code: CodeScope,
    map_scope: MapScope,
    changes: ChangeScope,
    only_open: bool,
    /// The revision of the ticked maps, when only they count.
    chosen: Option<u64>,
    element: Option<String>,
}

/// A search that is ready to run on any image.
#[derive(Clone)]
pub(crate) struct Plan {
    key: Key,
    range: Option<Range<usize>>,
    compiled: Compiled,
    /// The ticked maps, for [`Key::chosen`].
    chosen: Arc<HashSet<(String, String)>>,
}

impl Plan {
    /// Both sides of the map state are needed only when it is filtered.
    fn compares(&self) -> bool {
        self.key.changes != ChangeScope::All && matches!(self.key.map_scope, MapScope::Inside(_))
    }

    /// The enabled maps of `element` that the filters may count.
    fn maps(&self, project: &Project, element: &str, open: &[(String, String)]) -> Vec<MapDef> {
        if self.key.map_scope == MapScope::Anywhere {
            return Vec::new();
        }
        let only_open = self.key.only_open && matches!(self.key.map_scope, MapScope::Inside(_));
        let open: HashSet<(&str, &str)> = open.iter().map(|(p, m)| (p.as_str(), m.as_str())).collect();
        project
            .pack_list()
            .filter(|(_, enabled)| *enabled)
            .flat_map(|(pack, _)| pack.maps.iter().map(move |m| (pack, m)))
            .filter(|(pack, m)| m.element_id == element && (!only_open || open.contains(&(pack.pack_id.as_str(), m.map_id.as_str()))))
            .filter(|(pack, m)| self.key.chosen.is_none() || self.chosen.contains(&(pack.pack_id.clone(), m.map_id.clone())))
            .map(|(_, m)| m.clone())
            .collect()
    }

    /// Search one image. Its maps count by their state in that image.
    fn search(&self, bytes: &[u8], original: &[u8], maps: &[MapDef], limit: usize) -> find::Found {
        let wanted = self.key.changes == ChangeScope::Changed;
        let areas = find::map_areas(maps.iter().filter(|m| !self.compares() || m.is_changed_bytes(bytes, original) == wanted));
        let classes = (self.key.code != CodeScope::Everywhere).then(|| le_core::overview::classify(bytes));
        let scope = Scope {
            phase: self.key.phase,
            within: self.key.within.as_deref(),
            range: self.range.clone(),
            code: self.key.code,
            classes: classes.as_deref(),
            maps: Some(&areas),
            map_scope: self.key.map_scope,
        };
        find::find_all(&self.compiled, bytes, &scope, limit)
    }
}

/// A copy of what one open window shows.
pub(crate) struct WindowImage {
    id: u64,
    session: ImageSession,
    /// The image's revision when it was copied: an edit since can have moved a hit.
    revision: u64,
    name: String,
    bytes: Vec<u8>,
    original: Vec<u8>,
    maps: Vec<MapDef>,
}

impl WindowImage {
    pub(crate) fn of(plan: &Plan, id: u64, mut name: String, app: &EditorWindow, project: Option<&Project>) -> Self {
        let grid = &app.grid;
        let mut maps = Vec::new();
        if let Some((p, element)) = project.and_then(|p| Some((p, p.manifest().elements.get(grid.element_index)?))) {
            maps = plan.maps(p, &element.element_id, &app.maps.open_map_ids());
            if p.element_count() > 1 {
                name.push_str(&format!("  ·  {}", element.name));
            }
        }
        let original = if plan.compares() { grid.image.original().to_vec() } else { Vec::new() };
        Self { id, session: grid.session, revision: grid.image.revision(), name, bytes: grid.image.data().to_vec(), original, maps }
    }
}

#[derive(Clone, Debug, PartialEq)]
enum Target {
    Version(String),
    /// The window, the image it showed and that image's revision.
    Window(u64, ImageSession, u64),
}

/// The hits in one version or window.
struct Group {
    target: Target,
    name: String,
    offsets: Vec<usize>,
}

struct Results {
    key: Key,
    /// Only those with a hit.
    groups: Vec<Group>,
    /// How many images there are, and how many were read before the limit.
    total: usize,
    searched: usize,
    truncated: bool,
    errors: Vec<String>,
    ms: f64,
}

impl Results {
    fn new(key: Key, total: usize) -> Self {
        Self { key, groups: Vec::new(), total, searched: 0, truncated: false, errors: Vec::new(), ms: 0. }
    }

    fn hits(&self) -> usize {
        self.groups.iter().map(|g| g.offsets.len()).sum()
    }

    /// Add one image's hits. False once the limit leaves no room for more.
    fn add(&mut self, target: Target, name: impl FnOnce() -> String, found: find::Found, limit: usize) -> bool {
        self.searched += 1;
        self.truncated |= found.truncated;
        if !found.starts.is_empty() {
            self.groups.push(Group { target, name: name(), offsets: found.starts });
        }
        let more = !self.truncated && self.hits() < limit;
        self.truncated |= !more && self.searched + self.errors.len() < self.total;
        more
    }
}

fn search_windows(plan: &Plan, windows: Vec<WindowImage>, limit: usize, stop: &AtomicBool) -> Results {
    let mut results = Results::new(plan.key.clone(), windows.len());
    for w in windows {
        if stop.load(Ordering::Relaxed) {
            break;
        }
        let found = plan.search(&w.bytes, &w.original, &w.maps, limit - results.hits());
        if !results.add(Target::Window(w.id, w.session, w.revision), || w.name, found, limit) {
            break;
        }
    }
    results
}

/// Open the project for reading only, beside the editor that writes it, and
/// search element `index` of each version. A version that cannot be rebuilt
/// is reported and the rest are still searched.
fn search_versions(
    plan: &Plan,
    root: &std::path::Path,
    index: usize,
    maps: &[MapDef],
    limit: usize,
    stop: &AtomicBool,
) -> Result<Results, String> {
    let p = Project::open_read_only(root).map_err(|e| format!("Could not read the project. {e}"))?;
    if p.manifest().elements.get(index).map(|e| &e.element_id) != plan.key.element.as_ref() {
        return Err("The project's memories changed. Search again.".into());
    }
    let original_id = &p.versions().original_version_id;
    let original = if plan.compares() {
        p.version_bytes(original_id, index).map_err(|e| format!("Could not read the Original. {e}"))?
    } else {
        Default::default()
    };
    let versions = &p.versions().versions;
    let mut results = Results::new(plan.key.clone(), versions.len());
    for (i, v) in versions.iter().enumerate() {
        if stop.load(Ordering::Relaxed) {
            break;
        }
        // The number tells versions of the same name apart, as in the command palette.
        let name = || {
            let mark = if &v.version_id == original_id && v.name != "Original" { " [Original]" } else { "" };
            format!("{} ({}){mark}", v.name, i + 1)
        };
        let bytes = match p.version_bytes(&v.version_id, index) {
            Ok(bytes) => bytes,
            Err(e) => {
                results.errors.push(format!("{} could not be read. {e}", name()));
                continue;
            }
        };
        let found = plan.search(&bytes, &original, maps, limit - results.hits());
        if !results.add(Target::Version(v.version_id.clone()), name, found, limit) {
            break;
        }
    }
    Ok(results)
}

/// A search on its way. Dropping it stops the worker after the image it is on.
struct Running {
    job: Background<Result<Results, String>>,
    stop: Arc<AtomicBool>,
}

impl Drop for Running {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

/// The dialog's state of these searches.
#[derive(Default)]
pub(crate) struct Wide {
    /// A search waiting for the images it needs.
    plan: Option<Plan>,
    running: Option<Running>,
    results: Option<Result<Results, String>>,
    /// A hit to go to, for the app.
    open: Option<(Target, usize)>,
}

impl Wide {
    fn busy(&self) -> bool {
        self.plan.is_some() || self.running.is_some()
    }

    fn start(&mut self, ctx: &egui::Context, work: impl FnOnce(&AtomicBool) -> Result<Results, String> + Send + 'static) {
        let stop = Arc::new(AtomicBool::new(false));
        let flag = stop.clone();
        let job = Background::spawn(ctx, "lt-wide-search", move || {
            let start = Instant::now();
            work(&flag).map(|mut r| {
                r.ms = start.elapsed().as_secs_f64() * 1e3;
                r
            })
        });
        self.running = Some(Running { job, stop });
    }

    fn poll(&mut self) {
        if let Some(answer) = self.running.as_ref().and_then(|r| r.job.answer("The search stopped before it finished.")) {
            self.running = None;
            self.results = Some(answer);
        }
    }

    /// The search that waits for the open windows, once.
    pub(crate) fn take_plan(&mut self) -> Option<Plan> {
        self.plan.take()
    }

    pub(crate) fn search_windows(&mut self, ctx: &egui::Context, plan: Plan, windows: Vec<WindowImage>) {
        self.start(ctx, move |stop| Ok(search_windows(&plan, windows, LIMIT, stop)));
    }
}

impl EditorWindow {
    /// Give the find window's wider search what it needs, and go where it points.
    pub(crate) fn drive_wide_search(&mut self, ctx: &egui::Context) {
        let wide = &mut self.tools.find.wide;
        match wide.plan.as_ref().map(|p| p.key.across) {
            Some(Across::Windows) if self.asks.contains(&Ask::FindInWindows) => {}
            Some(Across::Windows) => self.asks.push(Ask::FindInWindows),
            Some(_) => {
                let plan = wide.plan.take().unwrap();
                if let Some(p) = &self.project {
                    let (root, index): (PathBuf, _) = (p.root().to_owned(), p.active_index());
                    let maps = plan.maps(p, &p.active_element().element_id, &self.maps.open_map_ids());
                    wide.start(ctx, move |stop| search_versions(&plan, &root, index, &maps, LIMIT, stop));
                } else {
                    wide.results = Some(Err(NO_PROJECT.into()));
                }
            }
            None => {}
        }
        match self.tools.find.wide.open.take() {
            Some((Target::Window(id, session, revision), at)) => self.asks.push(Ask::GoToWindow(id, session, revision, at)),
            Some((Target::Version(version), at)) => {
                if let Some(p) = &self.project {
                    let element = p.active_element().element_id.clone();
                    self.asks.push(Ask::OpenVersionAt(p.root().to_owned(), version, element, at));
                }
            }
            None => {}
        }
    }
}

const NO_PROJECT: &str = "This file is not in a project, so it has no saved versions.";

impl FindDialog {
    /// The scope the tab on screen uses. Differences are always this window's.
    pub(super) fn reach(&self) -> Across {
        if matches!(self.tab, Tab::Difference | Tab::Maps) { Across::Here } else { self.across }
    }

    fn wide_key(&self, grid: &mut HexGrid, element: Option<&str>) -> Key {
        Key {
            across: self.reach(),
            query: Query { original: false, ..self.effective_query() },
            view: grid.view.clone(),
            phase: grid.first_cell(),
            range: self.range(),
            within: self.in_selection.then(|| grid.selected_ranges()),
            code: self.prefs.code,
            map_scope: self.map_scope(),
            changes: self.changes,
            only_open: self.only_open,
            chosen: self.by_chosen().then(|| self.chosen.revision()),
            element: element.map(str::to_owned),
        }
    }

    pub(super) fn start_wide(&mut self, grid: &mut HexGrid, element: Option<&str>) {
        if !self.has_query() {
            return;
        }
        let key = self.wide_key(grid, element);
        // An older search is of no more use.
        self.wide = Wide::default();
        let plan = if key.across == Across::Versions && element.is_none() {
            Err(NO_PROJECT.into())
        } else if key.across == Across::Windows && key.within.is_some() {
            Err("A selection belongs to one window. Clear the selection filter to search every open window.".into())
        } else {
            key.range
                .clone()
                .and_then(|range| Ok(Plan { range, compiled: find::compile(&key.query, &key.view)?, chosen: self.chosen.ids(), key }))
        };
        match plan {
            Ok(plan) => self.wide.plan = Some(plan),
            Err(e) => self.wide.results = Some(Err(e)),
        }
    }

    pub(super) fn scope_choice(&mut self, ui: &mut egui::Ui, in_project: bool) {
        combo(ui, "find-across", "Search across", self.across.label(), 230., |ui| {
            for across in [Across::Here, Across::Versions, Across::Windows] {
                ui.add_enabled_ui(in_project || across != Across::Versions, |ui| {
                    ui.selectable_value(&mut self.across, across, across.label()).on_disabled_hover_text(NO_PROJECT);
                });
            }
        });
    }

    /// The results of a wider search, in place of this window's hits and the replacement.
    pub(super) fn wide_section(&mut self, ui: &mut egui::Ui, grid: &mut HexGrid, element: Option<&str>, asks: &mut Asks) {
        // This window's own hits belong to another scope.
        if self.last.is_some() || !grid.hits().is_empty() {
            self.clear_results(grid);
        }
        self.wide.poll();
        let key = self.wide_key(grid, element);
        let what = if key.across == Across::Versions { "version" } else { "window" };
        ui.add_space(3.);
        dialog::preview(ui, |ui| {
            match &self.wide.results {
                _ if self.wide.busy() => {
                    ui.label("Searching…");
                }
                None => {
                    ui.label("Enter searches.");
                }
                Some(Err(e)) => {
                    ui.colored_label(ui.visuals().error_fg_color, e);
                }
                Some(Ok(r)) => results(ui, r, r.key == key, what, asks),
            }
            ui.horizontal_wrapped(|ui| {
                if dialog::primary(ui, "Search", self.has_query() && !self.wide.busy()).clicked() {
                    asks.search_now = true;
                }
                if ui.button("Clear").clicked() {
                    asks.clear = true;
                }
                // A view filter left on by a search in this window: its control is not drawn in this scope.
                if grid.row_filter_active() && ui.button("Show all rows").on_hover_text("Every row of the hex view again").clicked() {
                    asks.unfilter = true;
                }
            });
        });
        ui.weak(if key.across == Across::Versions {
            "Reads this memory in every saved version. Edits not saved as a version are left out."
        } else {
            "Reads the memory shown in every open window, with its unsaved edits."
        });
        ui.weak("Replace works in one window only. Open a hit to change it there.");
    }

    /// Do what the dialog asked for while a wider scope is chosen.
    pub(super) fn carry_out_wide(&mut self, grid: &mut HexGrid, element: Option<&str>, asks: Asks) {
        if asks.unfilter || asks.clear {
            grid.set_row_filter(None);
        }
        if asks.clear {
            self.texts[self.tab as usize].clear();
            self.wide = Wide::default();
        } else if asks.search_now || asks.step.is_some() {
            self.start_wide(grid, element);
        } else if let Some((group, at)) = asks.open_wide
            && let Some(Ok(r)) = &self.wide.results
        {
            self.wide.open = r.groups.get(group).map(|g| (g.target.clone(), at));
        }
    }
}

fn plural(n: usize, one: &str) -> String {
    if n == 1 { format!("1 {one}") } else { format!("{n} {one}s") }
}

fn results(ui: &mut egui::Ui, r: &Results, current: bool, what: &str, asks: &mut Asks) {
    let hits = r.hits();
    ui.horizontal_wrapped(|ui| {
        let line = if hits == 0 {
            format!("Not found in {}", plural(r.searched, what))
        } else {
            format!("{} in {} of {}", plural(hits, "hit"), r.groups.len(), plural(r.total, what))
        };
        dialog::heading(ui, &line);
        ui.add_space(8.);
        ui.label(RichText::new(format!("{:.0} ms", r.ms)).weak());
    });
    if r.truncated {
        let line = format!("Stopped at {hits} hits after {} of {}. Narrow the search to see the rest.", r.searched, plural(r.total, what));
        ui.colored_label(ui.visuals().warn_fg_color, line);
    }
    if !current {
        ui.colored_label(ui.visuals().warn_fg_color, "The options changed since. Search again to open hits.");
    }
    for e in r.errors.iter().take(ERRORS) {
        ui.colored_label(ui.visuals().error_fg_color, e);
    }
    if r.errors.len() > ERRORS {
        ui.colored_label(ui.visuals().error_fg_color, format!("{} more could not be read.", r.errors.len() - ERRORS));
    }
    ui.add_enabled_ui(current, |ui| {
        for (i, group) in r.groups.iter().enumerate() {
            let n = group.offsets.len();
            egui::CollapsingHeader::new(format!("{}: {}", group.name, plural(n, "hit"))).id_salt(("wide-hits", i)).show(ui, |ui| {
                let height = ui.spacing().interact_size.y;
                egui::ScrollArea::vertical().id_salt("offsets").max_height(115.).show_rows(ui, height, n, |ui, rows| {
                    for &offset in &group.offsets[rows] {
                        if ui.button(format!("Open {} · 0x{offset:08X}", group.name)).clicked() {
                            asks.open_wide = Some((i, offset));
                        }
                    }
                });
            });
        }
    });
}

#[cfg(test)]
mod tests;
