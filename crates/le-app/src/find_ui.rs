//! The find dialog (`Ctrl+F`, SPEC3 HEX-12). Four tabs: a number as the view
//! shows it (Decimal), a hex value or byte pattern (Hexadecimal), text
//! (ASCII), and the map list. The first three search as you type, show the
//! hits in the hex view and on the overview bar, step through them (`F3`,
//! `Shift+F3`), turn them into a selection or a view of only their rows, and
//! replace them through the same undoable edit path as every other change.
//! The map tab finds maps by name, ID, description, folder or address and
//! opens the one picked. The Difference tab finds cells that changed from the
//! baseline by an amount or in a direction. Hits can also become markers
//! (notes, `notes_ui`), and a project with several elements can be searched
//! whole. The wider scopes ([`across`]) search every version of the project or
//! every open window, for reading only.

use le_core::maps::CellLayout;
use std::collections::HashSet;
mod across;
mod chosen;
mod rules;
mod scope;
use std::ops::Range;
use std::sync::Arc;
use std::time::Instant;

use eframe::egui::{self, Key, Modifiers, RichText};
use le_core::find::{
    self, CodeScope, Compiled, DiffQuery, Direction, ElementScope, Kind, MapField, MapScope, Monotonic, Query, Scope, Shapes,
};
use le_core::maps::{MapDef, Pack, Shape};
use le_ui::dialog;

use crate::app::document::ImageSession;
use crate::grid::HexGrid;
use crate::keymap::{self, Action as KeyAction, Keymap};
use crate::kit::{TabItem, tabs};
pub(crate) use across::WindowImage;
use across::{Across, Wide};
use scope::{Areas, ScopeCache};

/// At most this many hits are kept.
const LIMIT: usize = 200_000;
/// A search slower than this is not repeated by itself after every edit.
const LIVE_MS: f64 = 20.0;
/// The map tab lists at most this many maps.
const MAP_LIMIT: usize = 5_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Tab {
    Decimal,
    #[default]
    Hex,
    Ascii,
    Maps,
    /// Cells that differ from the baseline by an amount or in a direction.
    Difference,
}

impl Tab {
    const ALL: [Tab; 5] = [Tab::Decimal, Tab::Hex, Tab::Ascii, Tab::Difference, Tab::Maps];

    fn label(self) -> &'static str {
        match self {
            Tab::Decimal => "Decimal",
            Tab::Hex => "Hexadecimal",
            Tab::Ascii => "ASCII",
            Tab::Maps => "Map list",
            Tab::Difference => "Difference",
        }
    }

    fn kind(self) -> Kind {
        match self {
            Tab::Decimal => Kind::Decimal,
            Tab::Ascii => Kind::Text,
            _ => Kind::Hex,
        }
    }
}

/// Where hits may lie relative to the defined maps.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
enum MapWhere {
    #[default]
    Anywhere,
    Inside,
    Outside,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
enum ChangeScope {
    #[default]
    All,
    Changed,
    Unchanged,
}

struct MemoryHits {
    id: String,
    name: String,
    offsets: Vec<usize>,
}

/// The gear menu's choices.
#[derive(Clone, Debug, PartialEq)]
struct Prefs {
    /// Search after every keystroke; off, only on Enter.
    live: bool,
    /// Only at cell starts, as the hex view's cells lie.
    aligned: bool,
    /// Show the list of hits under the results.
    list: bool,
    code: CodeScope,
}

impl Default for Prefs {
    fn default() -> Self {
        Prefs { live: true, aligned: false, list: false, code: CodeScope::Everywhere }
    }
}

/// Working and Original bytes are distinct from any temporary comparison baseline.
/// The first entry is always the memory on screen.
pub(crate) struct Memory<'a> {
    id: &'a str,
    name: &'a str,
    working: &'a [u8],
    original: &'a [u8],
    original_id: &'a str,
}

impl<'a> Memory<'a> {
    pub(crate) fn for_project(project: &'a le_core::project::Project) -> Vec<Self> {
        let mut memories: Vec<_> = project
            .manifest()
            .elements
            .iter()
            .enumerate()
            .map(|(i, element)| Self {
                id: &element.element_id,
                name: &element.name,
                working: project.working(i).unwrap_or_default(),
                original: project.original(i).unwrap_or_default(),
                original_id: &project.versions().original_version_id,
            })
            .collect();
        memories.swap(0, project.active_index());
        memories
    }
}

/// Inputs that determine where a hit can occur. The grid shares its exact
/// selection snapshot, so equal counts and bounds cannot alias different scopes.
#[derive(PartialEq)]
struct SearchKey {
    session: ImageSession,
    original_id: Option<String>,
    query: Query,
    difference: Option<DiffQuery>,
    elements: ElementScope,
    code: CodeScope,
    range: Result<Option<Range<usize>>, String>,
    map_scope: MapScope,
    areas: Areas,
    other_areas: Vec<(String, Areas)>,
    changes: ChangeScope,
    only_open: bool,
    only_chosen: bool,
    view: le_core::view::DataView,
    phase: usize,
    within: Option<Arc<[Range<usize>]>>,
    classes_ready: bool,
}

pub struct FindDialog {
    pub open: bool,
    pub tab: Tab,
    /// What is typed on each tab.
    texts: [String; 5],
    /// The options that are not per tab (tolerance, run direction, case).
    query: Query,
    /// Strictly monotonic runs of at least `run_min` values.
    runs: bool,
    run_min: usize,
    in_selection: bool,
    in_original: bool,
    /// Search only from `range_from` to `range_to` (hex, both inclusive).
    range_on: bool,
    range_from: String,
    range_to: String,
    map_where: MapWhere,
    map_shapes: Shapes,
    changes: ChangeScope,
    only_open: bool,
    open_maps: HashSet<(String, String)>,
    /// With `map_where` inside, only the maps ticked in `chosen` count.
    only_chosen: bool,
    chosen: chosen::Chosen,
    scope: ScopeCache,
    /// The count of changes to the maps, for the coming frame.
    generation: Option<u64>,
    rules: rules::Library,
    replace_text: String,
    replace_summary: Option<(String, find::ReplaceCounts)>,
    prefs: Prefs,
    focus: bool,
    /// The inputs of the last search, and what came of it.
    last_key: Option<SearchKey>,
    last: Option<Result<Outcome, String>>,
    /// The last search was slow (or live search is off) and its inputs changed since.
    stale: bool,
    /// The image revision the hits were found at.
    last_rev: u64,
    map_field: MapField,
    map_list_shapes: Shapes,
    closed_folders: bool,
    /// A map picked on the map tab, for the app to open and show in the list.
    pub open_map: Option<(String, String)>,
    /// The Difference tab's amount and direction; an upper limit if `diff_most_on`.
    diff: DiffQuery,
    diff_most_on: bool,
    diff_most: f64,
    /// Search the element shown, or every element of the project (SPEC3 ADR-5).
    element_scope: ElementScope,
    /// This window, or a read-only search of every version or window.
    across: Across,
    pub(crate) wide: Wide,
    /// Hits in inactive memories retain their identity and exact address.
    elsewhere: Vec<MemoryHits>,
    pub(crate) open_hit: Option<(String, usize)>,
    /// Hits to turn into markers, for the app to hand to the notes (bytes, text).
    pub markers: Option<(Vec<Range<usize>>, String)>,
}

impl Default for FindDialog {
    fn default() -> Self {
        FindDialog {
            open: false,
            tab: Tab::Hex,
            texts: Default::default(),
            query: Query { monotonic: Monotonic::Rising, ..Query::default() },
            runs: false,
            run_min: 4,
            in_selection: false,
            in_original: false,
            range_on: false,
            range_from: String::new(),
            range_to: String::new(),
            map_where: MapWhere::Anywhere,
            map_shapes: Shapes::default(),
            changes: ChangeScope::All,
            only_open: false,
            open_maps: HashSet::new(),
            only_chosen: false,
            chosen: chosen::Chosen::default(),
            scope: ScopeCache::default(),
            generation: None,
            rules: rules::Library::default(),
            replace_text: String::new(),
            replace_summary: None,
            prefs: Prefs::default(),
            focus: false,
            last_key: None,
            last: None,
            stale: false,
            last_rev: 0,
            map_field: MapField::Everywhere,
            map_list_shapes: Shapes::default(),
            closed_folders: true,
            open_map: None,
            diff: DiffQuery::default(),
            diff_most_on: false,
            diff_most: 100.0,
            element_scope: ElementScope::Current,
            across: Across::Here,
            wide: Wide::default(),
            elsewhere: Vec::new(),
            open_hit: None,
            markers: None,
        }
    }
}

struct Outcome {
    /// `None` for a difference search.
    compiled: Option<Compiled>,
    count: usize,
    /// Bytes of each hit when they differ (runs).
    lens: Vec<usize>,
    truncated: bool,
    omitted: Option<TailCount>,
    ms: f64,
}

/// Count beyond the display cap in bounded chunks while the replacement
/// preview is open. Retain offsets for the displayed hits only.
struct TailCount {
    start: usize,
    end: usize,
    count: usize,
    classes: Option<Vec<le_core::overview::Class>>,
    areas: Vec<(Range<usize>, le_core::maps::Shape)>,
}
impl TailCount {
    fn advance(&mut self, c: &Compiled, key: &SearchKey, bytes: &[u8]) {
        if self.start >= self.end {
            return;
        }
        let next = self.start.saturating_add(65536).min(self.end);
        // Include patterns crossing the chunk edge exactly once.
        let stop = next.saturating_add(c.len().saturating_sub(1)).min(self.end);
        let scope = Scope {
            phase: key.phase,
            within: key.within.as_deref(),
            range: Some(self.start..stop),
            code: key.code,
            classes: self.classes.as_deref(),
            maps: Some(&self.areas),
            map_scope: key.map_scope,
        };
        self.count += find::find_all(c, bytes, &scope, 65536).starts.len();
        self.start = next;
    }
}

/// A hex address, with or without `0x` / `$`.
fn parse_hex(text: &str) -> Option<usize> {
    let t = text.trim();
    let t = t.strip_prefix("0x").or_else(|| t.strip_prefix("0X")).or_else(|| t.strip_prefix('$')).unwrap_or(t);
    usize::from_str_radix(t, 16).ok()
}

/// Whether a map sits in a folded pack or folder of the map list.
fn in_closed_folder(pack: &Pack, map: &MapDef, folded: &HashSet<String>) -> bool {
    if folded.contains(&pack.pack_id) {
        return true;
    }
    let mut f = map.folder.trim_matches('/');
    while !f.is_empty() {
        if folded.contains(&crate::maps_ui::list::folder_key(&pack.pack_id, f)) {
            return true;
        }
        f = crate::maps_ui::list::parent(f);
    }
    false
}

/// Map offsets belong to one element. Only the displayed element can
/// supply ranges, presets or navigation targets for the grid.
struct ShownMaps<'a> {
    packs: &'a [(&'a Pack, bool)],
    element: Option<&'a str>,
    /// The project's count of changes to `packs`. `None` when there is none,
    /// and then nothing made from the maps is kept between frames.
    generation: Option<u64>,
}

impl ShownMaps<'_> {
    fn iter(&self) -> impl Iterator<Item = (&Pack, &MapDef, bool)> {
        self.packs.iter().flat_map(|&(pack, enabled)| {
            pack.maps.iter().filter(|m| Some(m.element_id.as_str()) == self.element).map(move |m| (pack, m, enabled))
        })
    }
}

/// A combo box with a name for screen readers.
fn combo<R>(ui: &mut egui::Ui, id: &str, name: &str, shown: impl Into<egui::WidgetText>, width: f32, add: impl FnOnce(&mut egui::Ui) -> R) {
    let r = egui::ComboBox::from_id_salt(id).selected_text(shown).width(width).show_ui(ui, add);
    r.response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::ComboBox, true, name));
}

struct FindShortcuts {
    next: HitShortcut,
    previous: HitShortcut,
    selection: String,
}

struct HitShortcut {
    label: String,
    tooltip: String,
}

impl HitShortcut {
    fn new(keys: &Keymap, action: KeyAction, enter: &str) -> Self {
        let bindings = keys.bindings(action);
        let mut labels: Vec<_> = bindings.iter().map(|b| if b.is_typed() { format!("{} (grid)", b.label()) } else { b.label() }).collect();
        let tooltip = if labels.is_empty() {
            format!("{enter} in the query box")
        } else {
            format!("{} or {enter} in the query box", labels.join(", "))
        };
        if bindings.iter().all(|b| b.is_typed()) {
            labels.push(format!("{enter} (query)"));
        }
        Self { label: labels.join(", "), tooltip }
    }
}

/// The grid yields to text edits. Handle its navigation commands only in
/// Find's own fields, leaving normal typing (including bare letters) alone.
fn focused_step(ui: &egui::Ui, keys: &Keymap) -> Option<bool> {
    let ctx = ui.ctx();
    if !ctx.text_edit_focused() || ctx.read_response(ctx.memory(|m| m.focused())?)?.layer_id != ui.layer_id() {
        return None;
    }
    let mut step = None;
    let mut swallow_text = false;
    ui.input_mut(|i| {
        i.events.retain(|event| match event {
            egui::Event::Key { key, physical_key, pressed: true, modifiers, .. } => {
                swallow_text = false;
                let forward = match keys.key_action(*key, *physical_key, *modifiers) {
                    Some(KeyAction::FindNext) => true,
                    Some(KeyAction::FindPrevious) => false,
                    _ => return true,
                };
                // Consume the key before the grid runs, even if focus changes this frame.
                step = Some(forward);
                swallow_text = true;
                false
            }
            egui::Event::Text(_) => !std::mem::take(&mut swallow_text),
            _ => true,
        })
    });
    step
}

impl FindDialog {
    pub fn open(&mut self) {
        self.open = true;
        self.focus = true;
    }

    /// `Ctrl+Alt+F`: search for the selected cells (at most 64), in hex.
    pub fn open_on_selection(&mut self, grid: &mut HexGrid) {
        const MAX_CELLS: usize = 64;
        let mode = grid.view.mode;
        let w = mode.width();
        let digits = mode.hex_digits();
        let ranges = grid.target_ranges();
        let (Some(first), Some(last)) = (ranges.first(), ranges.last()) else {
            grid.note = Some("Select a visible cell to find.".into());
            return;
        };
        if ranges.len() > 1 && last.end - first.start > MAX_CELLS * w {
            grid.note = Some("Select one continuous range or keep the selection and gaps within 64 cells.".into());
            return;
        }
        let mut cells = Vec::new();
        for r in &ranges {
            let offset = r.start - first.start;
            if !offset.is_multiple_of(w) || !r.len().is_multiple_of(w) || r.end > grid.image.len() {
                grid.note = Some("Select whole cells or switch to 8-bit view to find these bytes.".into());
                return;
            }
            // Keep gaps in place without matching their unselected contents.
            cells.resize_with(offset / w, || "?".repeat(digits));
            for at in r.clone().step_by(w).take(MAX_CELLS - cells.len()) {
                if let Some(raw) = grid.image.read(at, mode) {
                    cells.push(format!("{raw:0digits$X}"));
                }
            }
        }
        self.tab = Tab::Hex;
        self.texts[Tab::Hex as usize] = cells.join(" ");
        self.in_selection = false;
        self.runs = false;
        // The selection is in this window, and so are its other places.
        self.across = Across::Here;
        self.open();
    }

    /// The text typed on the current tab.
    pub fn text(&self) -> &str {
        &self.texts[self.tab as usize]
    }

    #[cfg(test)]
    pub fn set_text(&mut self, text: &str) {
        self.texts[self.tab as usize] = text.to_string();
    }

    /// The query for the current tab, with its options.
    fn effective_query(&self) -> Query {
        let kind = self.tab.kind();
        let runs = self.runs && kind != Kind::Text;
        Query {
            text: self.text().to_string(),
            kind,
            aligned: self.prefs.aligned,
            monotonic: if runs { self.query.monotonic } else { Monotonic::Off },
            run_min: if runs { self.run_min } else { 0 },
            original: self.in_original,
            ..self.query.clone()
        }
    }

    /// The address range, if one is set: from..to with `to` inclusive.
    fn range(&self) -> Result<Option<Range<usize>>, String> {
        if !self.range_on {
            return Ok(None);
        }
        let from = if self.range_from.trim().is_empty() { Some(0) } else { parse_hex(&self.range_from) };
        let to = if self.range_to.trim().is_empty() { Some(usize::MAX - 1) } else { parse_hex(&self.range_to) };
        match (from, to) {
            (Some(a), Some(b)) if a <= b => Ok(Some(a..b + 1)),
            (Some(_), Some(_)) => Err("the range ends before it starts".into()),
            _ => Err("the range is two hex addresses, such as 1A000 and 1BFFF".into()),
        }
    }

    fn map_scope(&self) -> MapScope {
        match self.map_where {
            MapWhere::Anywhere => MapScope::Anywhere,
            MapWhere::Inside => MapScope::Inside(self.map_shapes),
            MapWhere::Outside => MapScope::Outside,
        }
    }

    /// Call before each [`Self::show`] of a project: lets the maps that count
    /// be kept until they change.
    pub(crate) fn set_pack_generation(&mut self, generation: Option<u64>) {
        self.generation = generation;
    }

    pub(crate) fn set_open_maps(&mut self, maps: Vec<(String, String)>) {
        self.open_maps = maps.into_iter().collect();
    }

    #[cfg(test)]
    fn scope_builds(&self) -> usize {
        self.scope.builds
    }

    fn key(&mut self, grid: &mut HexGrid, maps: &ShownMaps<'_>, elements: &[Memory<'_>]) -> SearchKey {
        let shown = elements.first();
        let original_id = shown.map_or("", |m| m.original_id);
        let areas = self.scoped_maps(
            grid.session,
            maps,
            grid.image.data(),
            shown.map_or(grid.image.original(), |m| m.original),
            Some((grid.image.revision(), original_id)),
        );
        let mut other_areas = Vec::new();
        if self.element_scope == ElementScope::All && self.tab != Tab::Difference {
            for m in elements.iter().skip(1) {
                let scoped = ShownMaps { packs: maps.packs, element: Some(m.id), generation: maps.generation };
                other_areas.push((m.id.to_owned(), self.scoped_maps(grid.session, &scoped, m.working, m.original, None)));
            }
        }
        SearchKey {
            session: grid.session,
            original_id: elements.first().filter(|_| self.in_original).map(|m| m.original_id.to_owned()),
            query: self.effective_query(),
            difference: (self.tab == Tab::Difference).then(|| self.diff_query()),
            elements: self.element_scope,
            code: self.prefs.code,
            range: self.range(),
            map_scope: self.map_scope(),
            areas,
            changes: self.changes,
            only_open: self.only_open,
            only_chosen: self.by_chosen(),
            other_areas,
            view: grid.view.clone(),
            phase: grid.first_cell(),
            within: self.in_selection.then(|| grid.selected_ranges()),
            classes_ready: self.prefs.code != CodeScope::Everywhere
                && ((self.tab != Tab::Difference && self.in_original) || grid.overview_classes().is_some()),
        }
    }

    /// The Difference tab's query.
    fn diff_query(&self) -> DiffQuery {
        DiffQuery { at_most: self.diff_most_on.then_some(self.diff_most), ..self.diff.clone() }
    }

    /// Whether there is something to search for on this tab.
    fn has_query(&self) -> bool {
        self.tab == Tab::Difference || !self.text().is_empty() || (self.runs && self.tab != Tab::Ascii)
    }

    fn search(&mut self, grid: &mut HexGrid, key: SearchKey, elements: &[Memory<'_>]) {
        self.replace_summary = None;
        let start = Instant::now();
        self.elsewhere.clear();
        let compiled = if key.difference.is_some() { Ok(None) } else { find::compile(&key.query, &key.view).map(Some) };
        let outcome = key.range.clone().and_then(|range| {
            if key.code != CodeScope::Everywhere && !key.classes_ready {
                return Err("Waiting for the program-code overview. No hits are available yet.".into());
            }
            if key.elements == ElementScope::All && !key.other_areas.is_empty() && key.within.is_some() {
                return Err("A selection belongs to one memory. Choose the current element or clear the selection filter.".into());
            }
            let areas = |layouts: &[(CellLayout, Shape)]| {
                layouts.iter().flat_map(|(layout, shape)| layout.ranges().into_iter().map(move |r| (r, *shape))).collect::<Vec<_>>()
            };
            let current_areas = areas(&key.areas);
            compiled.map(|compiled| {
                let classes = if !key.classes_ready {
                    None
                } else if key.query.original && key.difference.is_none() {
                    let original = elements.first().map_or(grid.image.original(), |m| m.original);
                    Some(le_core::overview::classify(original))
                } else {
                    grid.overview_classes().map(|c| c.to_vec())
                };
                let scope = Scope {
                    phase: key.phase,
                    within: key.within.as_deref(),
                    range,
                    code: key.code,
                    classes: classes.as_deref(),
                    maps: Some(&current_areas),
                    map_scope: key.map_scope,
                };
                let (found, hit_len) = match &compiled {
                    None => {
                        let found = find::find_differences(
                            grid.image.data(),
                            grid.image.baseline(),
                            &key.view,
                            key.difference.as_ref().unwrap(),
                            &scope,
                            LIMIT,
                        );
                        (found, key.view.mode.width())
                    }
                    Some(compiled) => {
                        // The live grid includes edits not yet submitted to the project. When searching
                        // Original, use the project's marked version even while comparing with another file.
                        let active = match elements.first() {
                            Some(m) if key.query.original => m.original,
                            _ => compiled.source(&grid.image),
                        };
                        let found = if key.elements == ElementScope::All && elements.len() > 1 {
                            let others = elements[1..]
                                .iter()
                                .zip(&key.other_areas)
                                .map(|(m, (_, layouts))| {
                                    let bytes = if key.query.original { m.original } else { m.working };
                                    let classes = (key.code != CodeScope::Everywhere).then(|| le_core::overview::classify(bytes));
                                    (bytes, areas(layouts), classes)
                                })
                                .collect::<Vec<_>>();
                            let entries = std::iter::once((0, active, scope.clone())).chain(others.iter().enumerate().map(
                                |(i, (bytes, ranges, classes))| {
                                    (i + 1, *bytes, Scope { maps: Some(ranges), classes: classes.as_deref(), ..scope.clone() })
                                },
                            ));
                            let mut all = find::find_in_scoped_elements(compiled, entries, LIMIT).into_iter();
                            let mut first = all.next().map(|(_, f)| f).unwrap_or_default();
                            for (i, f) in all {
                                first.truncated |= f.truncated;
                                self.elsewhere.push(MemoryHits {
                                    id: elements[i].id.into(),
                                    name: elements[i].name.into(),
                                    offsets: f.starts,
                                });
                            }
                            first.truncated |= self.elsewhere.len() + 1 < elements.len();
                            first
                        } else {
                            find::find_all(compiled, active, &scope, LIMIT)
                        };
                        // Runs differ in length: highlight the part every run has.
                        let hit_len = if compiled.finds_runs() { found.lens.iter().copied().min().unwrap_or(0) } else { compiled.len() };
                        (found, hit_len)
                    }
                };
                let count = found.starts.len();
                let omitted =
                    if found.truncated && count == LIMIT && compiled.as_ref().is_some_and(|c| !c.finds_runs()) && !key.query.original {
                        Some(TailCount {
                            start: found.starts[count - 1] + 1,
                            end: scope.range.as_ref().map_or(grid.image.len(), |r| r.end.min(grid.image.len())),
                            count: 0,
                            classes,
                            areas: current_areas,
                        })
                    } else {
                        None
                    };
                grid.set_search_hits(found.starts, hit_len, self.in_original && self.tab != Tab::Difference);
                Outcome { compiled, count, lens: found.lens, truncated: found.truncated, omitted, ms: start.elapsed().as_secs_f64() * 1e3 }
            })
        });
        if outcome.is_err() {
            grid.set_hits(Vec::new(), 0);
        }
        self.last_key = Some(key);
        self.last_rev = grid.image.revision();
        self.last = Some(outcome);
        self.stale = false;
    }

    /// The bytes of every hit, each as long as it is.
    fn hit_ranges(&self, grid: &HexGrid) -> Vec<Range<usize>> {
        let lens = match &self.last {
            Some(Ok(o)) if o.lens.len() == grid.hits().len() => Some(&o.lens),
            _ => None,
        };
        let end = grid.image.len();
        grid.hits().iter().enumerate().map(|(i, &s)| s..(s + lens.map_or(grid.hit_len, |l| l[i])).min(end)).collect()
    }

    /// Range presets: the whole file, the selection, what is on screen, and each map.
    fn presets(grid: &HexGrid, maps: &ShownMaps<'_>) -> Vec<(String, Range<usize>)> {
        let len = grid.image.len();
        let (lo, hi) = grid.selection();
        let top = grid.top_offset();
        let mut out = vec![
            ("Whole file".to_string(), 0..len),
            ("The selection".to_string(), lo..hi + 1),
            ("The visible area".to_string(), top..(top + grid.visible_bytes()).min(len)),
        ];
        for (pack, m, _) in maps.iter() {
            out.push((format!("{}  ({})", m.name, pack.name), m.extent()));
        }
        out
    }

    /// Draw the dialog. `packs` are the project's map packs (with whether each
    /// is enabled) and `folded` the packs and folders closed in the map list.
    /// `elements` lists the active memory first.
    pub fn show(
        &mut self,
        ctx: &egui::Context,
        grid: &mut HexGrid,
        packs: &[(&Pack, bool)],
        folded: &HashSet<String>,
        elements: &[Memory<'_>],
        element: Option<&str>,
    ) {
        // Taken, so that a frame that is not told does not trust an old count.
        let generation = self.generation.take();
        if !self.open {
            return;
        }
        let mut open = true;
        let mut asks = Asks::default();
        let maps = ShownMaps { packs, element, generation };
        let keys = keymap::get(ctx);
        let shortcuts = FindShortcuts {
            next: HitShortcut::new(&keys, KeyAction::FindNext, "Enter"),
            previous: HitShortcut::new(&keys, KeyAction::FindPrevious, "Shift+Enter"),
            selection: keys.shortcut(KeyAction::FindSelection),
        };
        let width = (egui::TextStyle::Body.resolve(&ctx.global_style()).size * 38.).max(512.);
        let top = crate::app::placing::tool_top(ctx);
        dialog::window(ctx, "Find")
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .default_width(width)
            .anchor(egui::Align2::RIGHT_TOP, egui::vec2(-24.0, top))
            .show(ctx, |ui| {
                if self.tab != Tab::Maps {
                    asks.step = focused_step(ui, &keys);
                }
                ui.spacing_mut().item_spacing.y = 6.;
                let room = (ctx.content_rect().height() - top - 100.).max(130.);
                egui::ScrollArea::vertical().min_scrolled_height(room).max_height(room).show(ui, |ui| {
                    ui.horizontal_wrapped(|ui| {
                        let modes = Tab::ALL.map(|tab| TabItem::new(tab, tab.label()));
                        if let Some(tab) = tabs(ui, self.tab, &modes) {
                            self.tab = tab;
                            self.focus = true;
                        }
                        self.gear(ui, &shortcuts);
                        ui.label(RichText::new("?").strong().color(crate::theme::pal().accent)).on_hover_text(self.help());
                    });
                    if self.tab == Tab::Maps {
                        self.map_tab(ui, &maps, folded);
                        return;
                    }
                    if self.tab == Tab::Difference {
                        self.difference_box(ui, grid);
                    } else {
                        self.query_box(ui, grid, &mut asks);
                    }
                    ui.add_space(4.0);
                    self.options(ui, grid, &maps, elements);
                    self.chosen_box(ui, grid.session, &maps, elements);
                    if self.tab != Tab::Difference {
                        self.rule_controls(ui, grid);
                    }
                    if self.reach() != Across::Here {
                        self.wide_section(ui, grid, element, &mut asks);
                        return;
                    }
                    self.search_as_you_type(grid, &maps, elements, asks.search_now);

                    ui.add_space(3.);
                    let here = grid.hit_at_cursor();
                    let have_hits = !grid.hits().is_empty();
                    dialog::preview(ui, |ui| {
                        self.result_line(ui, grid, here, &mut asks, &shortcuts);
                        self.result_buttons(ui, grid, have_hits, &mut asks, &shortcuts);
                    });
                    // Replacing.
                    let runs = matches!(&self.last, Some(Ok(o)) if o.compiled.as_ref().is_none_or(Compiled::finds_runs));
                    if !runs && self.tab != Tab::Difference {
                        self.replace_box(ui, grid, have_hits, here, &mut asks, &shortcuts);
                    }
                    if self.prefs.list && have_hits && !self.stale {
                        ui.separator();
                        hit_list(ui, grid, here, &mut asks);
                    }
                });
            });

        if self.reach() == Across::Here {
            self.carry_out(grid, &maps, elements, asks);
        } else {
            self.carry_out_wide(grid, element, asks);
        }
        self.rules.review_window(ctx);
        if !open || ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape)) {
            // The hits stay available to the grid's navigation shortcuts.
            self.open = false;
        }
    }

    /// What to look for, on the Decimal, Hexadecimal and ASCII tabs.
    fn query_box(&mut self, ui: &mut egui::Ui, grid: &HexGrid, asks: &mut Asks) {
        let what = dialog::heading(
            ui,
            match self.tab {
                Tab::Decimal => "Find the value",
                Tab::Hex => "Find the hex value",
                _ => "Find the text",
            },
        );
        let hint = match self.tab {
            Tab::Hex => "e.g. 12 34 ?? ?F 11/22 >10<20",
            Tab::Decimal if self.runs => "a condition for every value, e.g. >0 (or empty)",
            Tab::Decimal => "e.g. 25.5 ? >100<200",
            _ => "characters",
        };
        let tab = self.tab as usize;
        let r = ui
            .add(
                egui::TextEdit::singleline(&mut self.texts[tab])
                    .hint_text(hint)
                    .margin(egui::Margin::symmetric(8, 5))
                    .desired_width(f32::INFINITY)
                    .font(egui::TextStyle::Monospace),
            )
            .labelled_by(what.id);
        if self.focus {
            r.request_focus();
            self.focus = false;
        }
        if r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) {
            asks.search_now = self.stale;
            asks.step = Some(!ui.input(|i| i.modifiers.shift));
            // Keep typing in the box after Enter.
            r.request_focus();
        }
        match self.tab {
            Tab::Ascii => {
                ui.checkbox(&mut self.query.match_case, "Match case");
            }
            _ => {
                let v = &grid.view;
                let mut kind = format!("{} cells, {}", v.mode.label(), if v.signed { "signed" } else { "unsigned" });
                if self.tab == Tab::Decimal && (v.factor != 1.0 || v.offset != 0.0) && !v.ignore_factor {
                    kind.push_str(&format!(", × {} + {}", v.factor, v.offset));
                }
                ui.label(RichText::new(format!("As the hex view shows them: {kind}")).weak());
            }
        }
    }

    /// Search as you type; after an edit to the bytes only if searching is quick.
    pub(crate) fn after_memory_change(&mut self, grid: &mut HexGrid) {
        self.clear_results(grid);
        self.open_map = None;
        self.markers = None;
        self.open_maps.clear();
        self.focus = false;
    }

    fn clear_results(&mut self, grid: &mut HexGrid) {
        if self.last.take().is_some() || !grid.hits().is_empty() {
            grid.set_hits(Vec::new(), 0);
        }
        self.last_key = None;
        self.elsewhere.clear();
        self.stale = false;
    }

    fn bytes_changed(&self, grid: &HexGrid) -> bool {
        self.last_rev != grid.image.revision() && (!self.in_original || self.tab == Tab::Difference)
    }

    fn search_as_you_type(&mut self, grid: &mut HexGrid, maps: &ShownMaps<'_>, elements: &[Memory<'_>], search_now: bool) {
        if !self.has_query() {
            self.clear_results(grid);
            return;
        }
        let key = self.key(grid, maps, elements);
        let changed = self.last_key.as_ref() != Some(&key);
        let quick = matches!(&self.last, Some(Ok(o)) if o.ms < LIVE_MS);
        self.stale = changed || self.bytes_changed(grid);
        if search_now || (self.prefs.live && self.stale && (changed || quick)) {
            self.search(grid, key, elements);
        }
    }

    /// The outcome of the last search, or what to do next.
    fn result_line(&self, ui: &mut egui::Ui, grid: &HexGrid, here: Option<usize>, asks: &mut Asks, shortcuts: &FindShortcuts) {
        match &self.last {
            None if self.stale => {
                ui.label("Enter searches.");
            }
            None => {
                let mut hint = format!("{} next · {} previous", shortcuts.next.label, shortcuts.previous.label);
                if !shortcuts.selection.is_empty() {
                    hint.push_str(&format!(" · {} finds the selection", shortcuts.selection));
                }
                ui.label(RichText::new(hint).weak());
            }
            Some(Err(e)) => {
                ui.colored_label(ui.visuals().error_fg_color, e);
            }
            Some(Ok(o)) => {
                let mut line = match (o.count, here) {
                    (0, _) if self.elsewhere.iter().any(|m| !m.offsets.is_empty()) => "No hits in this memory".to_string(),
                    (0, _) => "Not found".to_string(),
                    (n, Some(i)) => format!("Found at {:08X}: hit {} of {n}", grid.hits()[i], i + 1),
                    (n, None) => format!("{n} hit{} · Next {}", if n == 1 { "" } else { "s" }, shortcuts.next.label),
                };
                if o.truncated {
                    line.push_str(&format!(" (stopped at {LIMIT})"));
                }
                ui.horizontal_wrapped(|ui| {
                    dialog::heading(ui, &line);
                    ui.add_space(8.);
                    ui.label(RichText::new(format!("{:.0} ms", o.ms)).weak());
                });
                for memory in &self.elsewhere {
                    let n = memory.offsets.len();
                    let label = format!("{n} more in element \"{}\"", memory.name);
                    if n == 0 {
                        ui.weak(label);
                        continue;
                    }
                    ui.add_enabled_ui(!self.stale, |ui| {
                        egui::CollapsingHeader::new(label).id_salt(("memory-hits", &memory.id)).show(ui, |ui| {
                            ui.weak("Open a hit to switch memory. Draft edits are kept and undo starts again.");
                            let height = ui.spacing().interact_size.y;
                            egui::ScrollArea::vertical().id_salt("offsets").max_height(115.).show_rows(ui, height, n, |ui, rows| {
                                for i in rows {
                                    let offset = memory.offsets[i];
                                    if ui.button(format!("Open {} · 0x{offset:08X}", memory.name)).clicked() {
                                        asks.open_hit = Some((memory.id.clone(), offset));
                                    }
                                }
                            });
                        });
                    });
                }
                if self.stale {
                    ui.colored_label(ui.visuals().warn_fg_color, "The bytes or options changed since; Enter searches again.");
                }
            }
        }
    }

    /// Stepping through the hits, and what to make of them.
    fn result_buttons(&mut self, ui: &mut egui::Ui, grid: &HexGrid, have_hits: bool, asks: &mut Asks, shortcuts: &FindShortcuts) {
        ui.horizontal_wrapped(|ui| {
            ui.add_enabled_ui(have_hits || self.stale, |ui| {
                if dialog::secondary(ui, "◀ Previous", true).on_hover_text(&shortcuts.previous.tooltip).clicked() {
                    asks.step = Some(false);
                }
                if dialog::primary(ui, "Next ▶", true).on_hover_text(&shortcuts.next.tooltip).clicked() {
                    asks.step = Some(true);
                }
                ui.toggle_value(&mut self.prefs.list, "List");
                if ui.button("Clear").on_hover_text("Remove the highlights (and the row filter)").clicked() {
                    asks.clear = true;
                }
            });
        });
        ui.horizontal_wrapped(|ui| {
            ui.label("Result as");
            ui.add_enabled_ui(have_hits && !self.stale, |ui| {
                if ui.button("Selection").on_hover_text("Select every hit, for a bulk change").clicked() {
                    asks.select_hits = true;
                }
                if ui.button("View filter").on_hover_text("Show only the hex view's rows that hold a hit").clicked() {
                    asks.filter_hits = true;
                }
                if ui.button("Markers").on_hover_text("A marker on every hit, kept with the project (the notes list clears them)").clicked()
                {
                    asks.to_markers = true;
                }
            });
            if grid.row_filter_active() && ui.button("Show all rows").clicked() {
                asks.unfilter = true;
            }
        });
    }

    /// Replace with: the replacement text and the Replace buttons.
    fn replace_box(
        &mut self,
        ui: &mut egui::Ui,
        grid: &HexGrid,
        have_hits: bool,
        here: Option<usize>,
        asks: &mut Asks,
        shortcuts: &FindShortcuts,
    ) {
        ui.add_space(3.);
        ui.horizontal(|ui| {
            let l = ui.label("Replace with");
            let hint = if self.tab == Tab::Ascii { "as many characters" } else { "one value per cell; ? keeps" };
            ui.add(
                egui::TextEdit::singleline(&mut self.replace_text)
                    .hint_text(hint)
                    .margin(egui::Margin::symmetric(8, 5))
                    .desired_width(f32::INFINITY)
                    .font(egui::TextStyle::Monospace),
            )
            .labelled_by(l.id);
        });
        let text = if self.tab == Tab::Ascii { self.replace_text.as_str() } else { self.replace_text.trim() };
        let replacement = match &self.last {
            Some(Ok(Outcome { compiled: Some(c), .. })) if !text.is_empty() => Some(find::replacement(c, text)),
            _ => None,
        };
        if let Some(Err(e)) = &replacement {
            ui.colored_label(ui.visuals().error_fg_color, e);
        }
        let can_replace = matches!(replacement, Some(Ok(_))) && have_hits && !self.in_original && !self.stale;
        let mut limited = false;
        let mut actionable = true;
        if can_replace
            && let Some(Ok(r)) = &replacement
            && let Some(Ok(Outcome { compiled: Some(c), truncated, omitted, .. })) = &mut self.last
        {
            if self.replace_summary.as_ref().is_none_or(|(t, _)| t != &self.replace_text) {
                self.replace_summary = Some((self.replace_text.clone(), find::replacement_review(c, grid.image.data(), grid.hits(), r).1));
            }
            let (_, n) = self.replace_summary.as_ref().unwrap();
            limited = *truncated;
            actionable = n.applicable > 0 && n.invalid == 0;
            ui.weak(format!(
                "Current memory · {} matched · {} to replace · {} overlap · {} unchanged",
                n.matched, n.applicable, n.overlapping, n.unchanged
            ));
            if limited {
                let message = if let (Some(tail), Some(key)) = (omitted, self.last_key.as_ref()) {
                    tail.advance(c, key, grid.image.data());
                    if tail.start < tail.end {
                        ui.ctx().request_repaint();
                        format!("Counting omitted hits in this memory ({} so far).", tail.count)
                    } else {
                        format!("{} matches in this memory, {} omitted.", n.matched + tail.count, tail.count)
                    }
                } else {
                    "Other memories reached the search limit.".into()
                };
                ui.colored_label(ui.visuals().warn_fg_color, format!("{message} Replace only listed hits in this memory."));
            }
        }
        ui.horizontal_wrapped(|ui| {
            ui.add_enabled_ui(can_replace, |ui| {
                if dialog::secondary(ui, "Replace", here.is_some())
                    .on_hover_text("The hit at the cursor, then go to the next")
                    .on_disabled_hover_text(format!("Go to a hit with {}", shortcuts.next.tooltip))
                    .clicked()
                {
                    asks.replace_one = here.map(|i| grid.hits()[i]);
                }
                if dialog::secondary(ui, if limited { "Replace listed hits only" } else { "Replace all" }, actionable)
                    .on_hover_text("Non-overlapping hits in this memory, as one undo step")
                    .clicked()
                {
                    asks.limited_accepted = limited;
                    asks.replace_all = true;
                }
            });
            if self.in_original {
                ui.label(RichText::new("The original is not changed").weak());
            }
        });
    }

    /// Do what the dialog asked for this frame, after it is drawn.
    fn carry_out(&mut self, grid: &mut HexGrid, maps: &ShownMaps<'_>, elements: &[Memory<'_>], asks: Asks) {
        if asks.unfilter || asks.clear {
            grid.set_row_filter(None);
        }
        if asks.clear {
            self.texts[self.tab as usize].clear();
            self.clear_results(grid);
            return;
        }
        if let Some(forward) = asks.step.filter(|_| self.tab != Tab::Maps) {
            if self.stale {
                let key = self.key(grid, maps, elements);
                self.search(grid, key, elements);
            }
            grid.step_hit(forward);
        }
        if !(asks.open_hit.is_some()
            || asks.select_hits
            || asks.filter_hits
            || asks.to_markers
            || asks.replace_one.is_some()
            || asks.replace_all
            || asks.jump_to.is_some())
        {
            return;
        }
        // Navigation can change the selection after the buttons were drawn.
        // Never reinterpret old offsets as the result of a new search.
        let now = self.key(grid, maps, elements);
        if self.stale || self.bytes_changed(grid) || self.last_key.as_ref() != Some(&now) {
            self.stale = true;
            grid.note = Some("The search changed. Search again before using these results.".into());
            return;
        }
        if let Some(hit) = asks.open_hit {
            self.open_hit = Some(hit);
            return;
        }
        if let Some(s) = asks.jump_to {
            grid.jump_hit(s);
            return;
        }
        if asks.select_hits {
            let ranges = self.hit_ranges(grid);
            grid.select_ranges(ranges);
            grid.note = Some(format!("{} hits selected", grid.hits().len()));
            return;
        }
        if asks.filter_hits {
            let ranges = self.hit_ranges(grid);
            grid.set_row_filter(Some(ranges));
            grid.note = Some(format!("showing only the rows with the {} hits", grid.hits().len()));
        }
        if asks.to_markers {
            let what = if self.tab == Tab::Difference { "difference".to_string() } else { format!("find: {}", self.text().trim()) };
            self.markers = Some((self.hit_ranges(grid), what));
        }
        if (asks.replace_one.is_some() || asks.replace_all)
            && !self.in_original
            && let Some(Ok(Outcome { compiled: Some(c), .. })) = &self.last
            && let Ok(r) = find::replacement(c, &self.replace_text)
        {
            let hits = if let Some(at) = &asks.replace_one {
                if grid.hit_at_cursor().map(|i| grid.hits()[i]) != Some(*at) {
                    grid.note = Some("The selected hit changed. Choose it again before replacing.".into());
                    return;
                }
                std::slice::from_ref(at)
            } else {
                grid.hits()
            };
            if asks.replace_all && !asks.limited_accepted && matches!(&self.last,Some(Ok(o)) if o.truncated) {
                grid.note = Some("Confirm the limited replacement before writing.".into());
                return;
            }
            let (p, n) = find::replacement_review(c, grid.image.data(), hits, &r);
            if n.invalid != 0 {
                grid.note = Some("The hits no longer match. Search again.".into());
                return;
            }
            // With picked maps, say how far into them the replacement reached.
            grid.note = Some(if (self.by_open() || self.by_chosen()) && !p.is_empty() {
                let original = elements.first().map_or(grid.image.original(), |m| m.original);
                let picked = maps
                    .iter()
                    .filter(|&(pack, map, enabled)| {
                        self.map_shapes.has(map.shape()) && self.map_counts(pack, map, enabled, grid.image.data(), original)
                    })
                    .map(|(_, map, _)| map);
                let (cells, in_maps) = find::changed_map_cells(&p, picked);
                let s = |n: usize| if n == 1 { "" } else { "s" };
                format!("{}: {cells} cell{} changed in {in_maps} map{}", p.label, s(cells), s(in_maps))
            } else {
                p.summary()
            });
            let revision = grid.image.revision();
            let changes_bytes = !p.is_empty();
            grid.commit(p);
            if changes_bytes && grid.image.revision() == revision {
                // A rejected or pending edit must keep its warning and selected hit.
                return;
            }
            // Search again whatever it costs: the hits have changed.
            let key = self.key(grid, maps, elements);
            self.search(grid, key, elements);
            if let Some(at) = asks.replace_one {
                grid.next_after_replacement(at);
            }
        }
    }

    /// The options shared by the Decimal, Hexadecimal and ASCII tabs.
    fn options(&mut self, ui: &mut egui::Ui, grid: &HexGrid, maps: &ShownMaps<'_>, elements: &[Memory<'_>]) {
        let numeric = matches!(self.tab, Tab::Decimal | Tab::Hex);
        egui::Grid::new("find-options").num_columns(2).spacing([10.0, 4.0]).show(ui, |ui| {
            if numeric {
                let l = ui.label("Maximum difference");
                ui.horizontal(|ui| {
                    let down = ui.label("down");
                    ui.add(crate::spin::Spin::new(&mut self.query.tolerance_down).range(0.0..=f64::MAX).step(1.0))
                        .labelled_by(down.id)
                        .labelled_by(l.id);
                    let up = ui.label("up");
                    ui.add(crate::spin::Spin::new(&mut self.query.tolerance_up).range(0.0..=f64::MAX).step(1.0))
                        .labelled_by(up.id)
                        .labelled_by(l.id);
                })
                .response
                .on_hover_text("Values from (value − down) to (value + up) count as found");
                ui.end_row();

                ui.checkbox(&mut self.runs, "Strictly monotonic")
                    .on_hover_text("Find runs of values that each rise (or fall) from the last: axes, mostly");
                ui.add_enabled_ui(self.runs, |ui| {
                    ui.horizontal(|ui| {
                        let dir = if self.query.monotonic == Monotonic::Falling { "falling" } else { "rising" };
                        combo(ui, "find-monotonic", "Direction", dir, 70.0, |ui| {
                            ui.selectable_value(&mut self.query.monotonic, Monotonic::Rising, "rising");
                            ui.selectable_value(&mut self.query.monotonic, Monotonic::Falling, "falling");
                        });
                        let l = ui.label("at least");
                        ui.add(crate::spin::Spin::new(&mut self.run_min).range(2..=4096)).labelled_by(l.id);
                        ui.label("values");
                    });
                });
                ui.end_row();
            }

            ui.label("In maps");
            ui.horizontal(|ui| {
                // The ticked maps are a fourth choice here and a flag beside `map_where`,
                // which saved searches store.
                let choices = [
                    (MapWhere::Anywhere, false, "anywhere"),
                    (MapWhere::Inside, false, "only inside maps"),
                    (MapWhere::Inside, true, "only inside chosen maps"),
                    (MapWhere::Outside, false, "only outside maps"),
                ];
                let now = (self.map_where, self.by_chosen());
                let shown = choices.iter().find(|c| (c.0, c.1) == now).map_or("", |c| c.2);
                combo(ui, "find-maps", "In maps", shown, 160.0, |ui| {
                    for (place, chosen, name) in choices {
                        if ui.selectable_label((place, chosen) == now, name).clicked() {
                            (self.map_where, self.only_chosen) = (place, chosen);
                        }
                    }
                });
                if self.map_where == MapWhere::Inside {
                    ui.checkbox(&mut self.map_shapes.value, "values");
                    ui.checkbox(&mut self.map_shapes.curve, "curves");
                    ui.checkbox(&mut self.map_shapes.table, "tables");
                }
            });
            ui.end_row();

            if self.map_where == MapWhere::Inside {
                ui.label("Map state");
                ui.horizontal_wrapped(|ui| {
                    ui.checkbox(&mut self.only_open, "Open maps only");
                    let choices = [
                        (ChangeScope::All, "Any state"),
                        (ChangeScope::Changed, "Changed from Original"),
                        (ChangeScope::Unchanged, "Unchanged from Original"),
                    ];
                    let selected = choices.iter().find(|v| v.0 == self.changes).unwrap().1;
                    combo(ui, "map-state", "Changes from Original", selected, 200., |ui| {
                        for (value, name) in choices {
                            ui.selectable_value(&mut self.changes, value, name);
                        }
                    });
                });
                ui.end_row();
            }
            ui.checkbox(&mut self.range_on, "Range");
            ui.horizontal(|ui| {
                ui.add_enabled_ui(self.range_on, |ui| {
                    let from = ui.label("from");
                    ui.add(
                        egui::TextEdit::singleline(&mut self.range_from)
                            .hint_text("0")
                            .desired_width(80.0)
                            .font(egui::TextStyle::Monospace),
                    )
                    .labelled_by(from.id);
                    let to = ui.label("to");
                    ui.add(
                        egui::TextEdit::singleline(&mut self.range_to)
                            .hint_text("end")
                            .desired_width(80.0)
                            .font(egui::TextStyle::Monospace),
                    )
                    .labelled_by(to.id);
                });
                let mut picked: Option<Range<usize>> = None;
                combo(ui, "find-range-presets", "Range presets", "Presets", 70.0, |ui| {
                    egui::ScrollArea::vertical().max_height(300.0).show(ui, |ui| {
                        for (name, r) in Self::presets(grid, maps) {
                            let text = format!("{name}   {:X}–{:X}", r.start, r.end.saturating_sub(1));
                            if ui.selectable_label(false, text).clicked() {
                                picked = Some(r);
                            }
                        }
                    });
                });
                if let Some(r) = picked {
                    self.range_on = true;
                    self.range_from = format!("{:X}", r.start);
                    self.range_to = format!("{:X}", r.end.saturating_sub(1));
                }
            });
            ui.end_row();

            if self.tab != Tab::Difference {
                ui.label("Search across");
                self.scope_choice(ui, !elements.is_empty());
                ui.end_row();
            }

            ui.label("Look in");
            ui.horizontal(|ui| {
                ui.checkbox(&mut self.in_selection, "the selection only");
                if self.tab != Tab::Difference && self.across == Across::Here {
                    ui.checkbox(&mut self.in_original, "the original")
                        .on_hover_text("Search the version marked Original. Standalone files use their opening bytes.");
                }
            });
            ui.end_row();

            if elements.len() > 1 && self.tab != Tab::Difference && self.across == Across::Here {
                ui.label("Elements");
                ui.horizontal(|ui| {
                    let shown = format!("\"{}\" only", elements[0].name);
                    ui.radio_value(&mut self.element_scope, ElementScope::Current, shown);
                    ui.radio_value(&mut self.element_scope, ElementScope::All, "every element")
                        .on_hover_text("Use each memory’s maps and code classification. Open an address to switch to that memory.");
                });
                ui.end_row();
            }
        });
    }

    /// The gear menu: defaults for searching.
    fn gear(&mut self, ui: &mut egui::Ui, shortcuts: &FindShortcuts) {
        let r = ui.menu_button("⚙", |ui| {
            ui.checkbox(&mut self.prefs.live, "Search as you type")
                .on_hover_text(format!("When off, search with {}.", shortcuts.next.tooltip));
            ui.checkbox(&mut self.prefs.aligned, "Only at cell starts")
                .on_hover_text("As the hex view's cells and origin lie; off finds every byte offset");
            ui.checkbox(&mut self.prefs.list, "List the hits");
            ui.separator();
            ui.label("Where (by the overview's guess of what is code)");
            ui.radio_value(&mut self.prefs.code, CodeScope::Everywhere, "everywhere");
            ui.radio_value(&mut self.prefs.code, CodeScope::OutsideCode, "outside code");
            ui.radio_value(&mut self.prefs.code, CodeScope::OnlyCode, "only code");
            ui.separator();
            if ui.button("Reset every option").clicked() {
                let keep = (std::mem::take(&mut self.texts), self.tab, self.open);
                *self = FindDialog { texts: keep.0, tab: keep.1, open: keep.2, ..FindDialog::default() };
                ui.close();
            }
        });
        r.response.on_hover_text("Search settings");
    }

    /// The Difference tab's inputs: which way, and how much.
    fn difference_box(&mut self, ui: &mut egui::Ui, grid: &HexGrid) {
        let v = &grid.view;
        let unit = if self.diff.percent {
            "%".to_string()
        } else if v.unit.is_empty() {
            "as shown".to_string()
        } else {
            v.unit.clone()
        };
        egui::Grid::new("find-difference").num_columns(2).spacing([10.0, 4.0]).show(ui, |ui| {
            ui.label("Changed");
            let shown = match self.diff.direction {
                Direction::Any => "either way",
                Direction::Up => "up",
                Direction::Down => "down",
            };
            combo(ui, "find-diff-direction", "Changed", shown, 90.0, |ui| {
                ui.selectable_value(&mut self.diff.direction, Direction::Any, "either way");
                ui.selectable_value(&mut self.diff.direction, Direction::Up, "up");
                ui.selectable_value(&mut self.diff.direction, Direction::Down, "down");
            });
            ui.end_row();
            let l = ui.label("By at least");
            ui.horizontal(|ui| {
                ui.add(crate::spin::Spin::new(&mut self.diff.at_least).range(0.0..=f64::MAX).step(1.0)).labelled_by(l.id);
                ui.label(&unit);
            });
            ui.end_row();
            let most = ui.checkbox(&mut self.diff_most_on, "By at most");
            ui.horizontal(|ui| {
                ui.add_enabled_ui(self.diff_most_on, |ui| {
                    ui.add(crate::spin::Spin::new(&mut self.diff_most).range(0.0..=f64::MAX).step(1.0))
                        .labelled_by(most.id)
                        .on_hover_text("The largest change that counts");
                });
                ui.label(&unit);
            });
            ui.end_row();
            ui.label("");
            ui.checkbox(&mut self.diff.percent, "in percent of the baseline value");
            ui.end_row();
        });
        let kind = format!("{} cells, {}", v.mode.label(), if v.signed { "signed" } else { "unsigned" });
        ui.label(
            RichText::new(format!("Against the baseline (what differences are measured from), in the hex view's units: {kind}")).weak(),
        );
    }

    fn help(&self) -> &'static str {
        match self.tab {
            Tab::Hex => {
                "One value per cell, in the hex view's cell width, separated by spaces:\n  3F        that value\n  ?? or ?   any cell\n  ?F  1?3?  ? is one hex digit\n  11/22/33  any of these\n  \"AA 11\"/\"11 AA\"  either whole sequence\n  >10 <20 >10<20  above, below, between\nWith a maximum difference, exact values also match that far below and above."
            }
            Tab::Decimal => {
                "Values as the hex view shows them (width, byte order, sign, factor and offset), one per cell:\n  25.5      that value, as rounded on screen\n  ?         any cell\n  10/20     either\n  >100<200  between\nStrictly monotonic finds runs instead; the box then holds one condition every value must meet, or nothing."
            }
            Tab::Ascii => "The characters typed, as bytes. Match case off treats A and a alike.",
            Tab::Difference => {
                "Cells whose value differs from the baseline (the original, or the version compared with), as the hex view shows them: either way, only up or only down, and by at least (and at most) an amount in the view's units or in percent. At least 0 finds every change."
            }
            Tab::Maps => {
                "Every word must match. Address takes a hex address: maps holding it, or whose start contains those digits. Click a map to open it and show it in the map list."
            }
        }
    }

    /// The map list tab: find maps and open one.
    fn map_tab(&mut self, ui: &mut egui::Ui, maps: &ShownMaps<'_>, folded: &HashSet<String>) {
        ui.horizontal(|ui| {
            ui.label("Find maps");
            let shown = match self.map_field {
                MapField::Everywhere => "everywhere",
                MapField::Name => "in the name",
                MapField::Symbol => "in the ID",
                MapField::Description => "in the description",
                MapField::Address => "by address",
            };
            combo(ui, "find-map-field", "Search in", shown, 110.0, |ui| {
                ui.selectable_value(&mut self.map_field, MapField::Everywhere, "everywhere");
                ui.selectable_value(&mut self.map_field, MapField::Name, "in the name");
                ui.selectable_value(&mut self.map_field, MapField::Symbol, "in the ID");
                ui.selectable_value(&mut self.map_field, MapField::Description, "in the description");
                ui.selectable_value(&mut self.map_field, MapField::Address, "by address");
            });
        });
        let l = dialog::heading(ui, "Map text");
        let r = ui
            .add(
                egui::TextEdit::singleline(&mut self.texts[Tab::Maps as usize])
                    .hint_text("name, ID, description, folder")
                    .margin(egui::Margin::symmetric(8, 5))
                    .desired_width(f32::INFINITY),
            )
            .labelled_by(l.id);
        if self.focus {
            r.request_focus();
            self.focus = false;
        }
        ui.horizontal_wrapped(|ui| {
            ui.checkbox(&mut self.map_list_shapes.value, "Single values");
            ui.checkbox(&mut self.map_list_shapes.curve, "Curves (1-D)");
            ui.checkbox(&mut self.map_list_shapes.table, "Tables (2-D)");
        });
        ui.checkbox(&mut self.closed_folders, "Also in closed folders").on_hover_text("Off: only maps the map list shows now");
        ui.separator();

        let text = self.texts[Tab::Maps as usize].trim().to_string();
        if maps.iter().next().is_none() {
            ui.weak("This file has no maps: maps live in a project's packs.");
            return;
        }
        if text.is_empty() {
            ui.weak("Type to find maps.");
            return;
        }
        let found: Vec<_> = maps
            .iter()
            .filter(|(pack, m, _)| {
                find::map_matches(m, &text, self.map_field, self.map_list_shapes)
                    && (self.closed_folders || !in_closed_folder(pack, m, folded))
            })
            .map(|(pack, m, _)| (pack, m))
            .take(MAP_LIMIT)
            .collect();
        let n = found.len();
        ui.label(match n {
            0 => "No map found".to_string(),
            1 => "1 map found; click it to open it".to_string(),
            n if n == MAP_LIMIT => format!("The first {n} maps found"),
            n => format!("{n} maps found; click one to open it"),
        });
        let row_h = ui.text_style_height(&egui::TextStyle::Body) + 6.0;
        egui::ScrollArea::vertical().max_height(300.0).auto_shrink([false, true]).show_rows(ui, row_h, n, |ui, rows| {
            for (pack, m) in &found[rows] {
                let symbol = if m.symbol.is_empty() { String::new() } else { format!("  {}", m.symbol) };
                let folder = if m.folder.is_empty() { String::new() } else { format!("  · {}", m.folder) };
                let text = format!("{}{symbol}   {:08X}   {}{folder}", m.name, m.address, m.size_text());
                let tip = if m.description.is_empty() { pack.name.clone() } else { format!("{}\n{}", m.description, pack.name) };
                if ui.add(egui::Button::selectable(false, text)).on_hover_text(tip).clicked() {
                    self.open_map = Some((pack.pack_id.clone(), m.map_id.clone()));
                }
            }
        });
    }
}

/// What the Find dialog asked for in one frame, carried out once it is drawn.
#[derive(Default)]
struct Asks {
    open_hit: Option<(String, usize)>,
    /// A group of a wider search and the address in it.
    open_wide: Option<(usize, usize)>,
    /// Go to the next (true) or previous hit.
    step: Option<bool>,
    search_now: bool,
    /// Exact start byte shown when Replace was pressed.
    replace_one: Option<usize>,
    replace_all: bool,
    limited_accepted: bool,
    select_hits: bool,
    filter_hits: bool,
    unfilter: bool,
    clear: bool,
    to_markers: bool,
    jump_to: Option<usize>,
}

/// The list of hits; a click goes to one.
fn hit_list(ui: &mut egui::Ui, grid: &HexGrid, here: Option<usize>, asks: &mut Asks) {
    let mode = grid.view.mode;
    let row_h = ui.text_style_height(&egui::TextStyle::Monospace) + 4.0;
    let n = grid.hits().len();
    egui::ScrollArea::vertical().max_height(220.0).auto_shrink([false, true]).show_rows(ui, row_h, n, |ui, rows| {
        for i in rows {
            let s = grid.hits()[i];
            let first = grid.image.read(s, mode).map(|raw| grid.view.format_value(raw)).unwrap_or_default();
            let text = format!("{:>6}  {s:08X}  {first}", i + 1);
            if ui.add(egui::Button::selectable(here == Some(i), RichText::new(text).monospace())).clicked() {
                asks.jump_to = Some(s);
            }
        }
    });
}

#[cfg(test)]
mod stale_tests;
#[cfg(test)]
mod tests;
