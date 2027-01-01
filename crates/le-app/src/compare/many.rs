//! "Compare several…": one table of maps across two to eight versions, of this
//! project or of others. Read-only: nothing here edits or copies.
//!
//! The rows are the maps of the first side. A map is the same map on another
//! side when that side's enabled packs hold the same pack ID and map ID, or,
//! as the pair compare has it for a match by ID, the same map ID where that ID
//! is used once on each side. Versions of one project share its definitions.
//! Nothing is looked for by its bytes.
//!
//! The work runs off the UI thread and is kept until the open project's side of
//! it changes: its definitions, its saved versions, or the working copy when
//! that is one of the sides.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use eframe::egui;
use le_core::compare::{self, Across, Direction};
use le_core::maps::{AxisDir, MapDef};
use le_core::project::Project;

use crate::app::background::Background;
use crate::app::document::ImageSession;
use crate::browser::{IndexUpdate, Refresh};
use crate::compare::maps::enabled_maps_and_packs_for;
use crate::grid::HexGrid;

mod view;

pub(crate) const MOST_SIDES: usize = 8;

/// Where a side's bytes come from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum SideRef {
    /// The working copy of the open project, as it is on screen.
    Working,
    /// A saved version of the open project.
    Version(String),
    /// A saved version of another project.
    Other { root: PathBuf, version: String },
}

/// A side the user ticked, with the words it is shown by.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Chosen {
    pub side: SideRef,
    pub title: String,
}

/// Why this many sides cannot be compared.
pub(crate) fn refusal(sides: usize) -> Option<&'static str> {
    match sides {
        0 | 1 => Some("Choose at least two sides to compare."),
        n if n > MOST_SIDES => Some("Choose up to eight sides."),
        _ => None,
    }
}

/// One side as read: its definitions and its bytes.
#[derive(Clone)]
pub(crate) struct SideData {
    pub title: String,
    pub maps: Arc<Vec<MapDef>>,
    /// The pack of each map at the same index.
    pub packs: Arc<Vec<String>>,
    pub bytes: Arc<Vec<u8>>,
    /// The memory read, by its ID in the side's own project.
    pub element: String,
}

/// The memory of another project that answers to the one on screen: the same
/// ID (a copy of the project), else the same name, else its only memory.
pub(crate) fn pick_memory<'a>(memories: impl Iterator<Item = (&'a str, &'a str)> + Clone, id: &str, name: &str) -> Option<usize> {
    let count = memories.clone().count();
    memories.clone().position(|(i, _)| i == id).or_else(|| memories.clone().position(|(_, n)| n == name)).or((count == 1).then_some(0))
}

/// A side before the background work: read here, or still to be opened there.
enum Load {
    Ready(SideData),
    Other { root: PathBuf, version: String, title: String },
}

/// One map of the first side.
#[derive(Clone, Debug)]
pub(crate) struct Row {
    /// Index into the first side's maps.
    pub map: usize,
    /// One for each side after the first.
    pub cells: Vec<Across>,
}

pub(crate) struct Report {
    pub sides: Vec<SideData>,
    pub rows: Vec<Row>,
    /// For each side after the first, where each of the first side's maps is.
    found: Vec<Vec<Option<usize>>>,
}

impl Report {
    pub fn map(&self, row: usize) -> &MapDef {
        &self.sides[0].maps[self.rows[row].map]
    }

    fn key(&self, row: usize) -> (String, String) {
        let at = self.rows[row].map;
        (self.sides[0].packs[at].clone(), self.sides[0].maps[at].map_id.clone())
    }

    /// The definition of `row`'s map on `side`, when that side has it.
    pub fn map_on(&self, side: usize, row: usize) -> Option<&MapDef> {
        if side == 0 {
            return Some(self.map(row));
        }
        self.sides[side].maps.get(self.found[side - 1][self.rows[row].map]?)
    }

    fn row_of(&self, key: &(String, String)) -> Option<usize> {
        (0..self.rows.len()).find(|&r| self.key(r) == *key)
    }
}

/// How often each map ID is used on a side.
fn uses(side: &SideData) -> HashMap<&str, usize> {
    let mut uses = HashMap::new();
    for m in side.maps.iter() {
        *uses.entry(m.map_id.as_str()).or_insert(0) += 1;
    }
    uses
}

/// Where each map of `first` is on `side`.
fn find(first: &SideData, first_uses: &HashMap<&str, usize>, side: &SideData) -> Vec<Option<usize>> {
    let mut by_pack = HashMap::new();
    let mut by_id = HashMap::new();
    for (i, (m, pack)) in side.maps.iter().zip(side.packs.iter()).enumerate() {
        by_pack.insert((pack.as_str(), m.map_id.as_str()), i);
        by_id.insert(m.map_id.as_str(), i);
    }
    let uses = uses(side);
    first
        .maps
        .iter()
        .zip(first.packs.iter())
        .map(|(m, pack)| {
            let id = m.map_id.as_str();
            let once = first_uses.get(id) == Some(&1) && uses.get(id) == Some(&1);
            by_pack.get(&(pack.as_str(), id)).or_else(|| by_id.get(id).filter(|_| once)).copied()
        })
        .collect()
}

/// Compare every map of the first side with every other side. `None` when cancelled.
fn compute(sides: Vec<SideData>, progress: &AtomicUsize, cancel: &AtomicBool) -> Option<Report> {
    let first = &sides[0];
    let first_uses = uses(first);
    let found: Vec<Vec<Option<usize>>> = sides.iter().skip(1).map(|side| find(first, &first_uses, side)).collect();
    let mut rows = Vec::with_capacity(first.maps.len());
    for (at, map) in first.maps.iter().enumerate() {
        if cancel.load(Ordering::Relaxed) {
            return None;
        }
        let cells = sides
            .iter()
            .skip(1)
            .zip(&found)
            .map(|(side, found)| {
                let other = found[at].map(|i| (&side.maps[i], side.bytes.as_slice()));
                compare::compare_across(map, &first.bytes, other)
            })
            .collect();
        rows.push(Row { map: at, cells });
        progress.store(at + 1, Ordering::Relaxed);
    }
    Some(Report { sides, rows, found })
}

pub(crate) fn fmt_num(v: f64) -> String {
    if v.abs() >= 1000.0 || v.fract() == 0.0 {
        format!("{v:.0}")
    } else if v.abs() >= 10.0 {
        format!("{v:.2}")
    } else {
        format!("{v:.3}")
    }
}

/// What a table cell says; `unit` is the first side's.
pub(crate) fn cell_text(across: &Across, unit: &str) -> String {
    match across {
        Across::Same => "same".into(),
        Across::Differs { cells, axes, max_delta } => {
            let mut text = match cells {
                0 => String::new(),
                1 => "1 cell".into(),
                n => format!("{n} cells"),
            };
            if let Some(d) = max_delta {
                let unit = if unit.trim().is_empty() { String::new() } else { format!(" {}", unit.trim()) };
                text.push_str(&format!(" · max {}{unit}", fmt_num(*d)));
            }
            if *axes {
                text.push_str(if text.is_empty() { "axes" } else { " + axes" });
            }
            text
        }
        Across::Missing => "not present".into(),
        Across::OtherSize { columns, rows } => format!("cannot compare: {columns}×{rows}"),
        Across::Incomparable(_) => "cannot compare".into(),
    }
}

/// The longer explanation behind a cell.
pub(crate) fn cell_tip(across: &Across) -> Option<String> {
    match across {
        Across::Same => None,
        Across::Differs { .. } => Some("Compared with the first side. The largest difference is in the first side's unit.".into()),
        Across::Missing => Some("This side's enabled packs have no map with this ID.".into()),
        Across::OtherSize { .. } => Some("The map has another size here.".into()),
        Across::Incomparable(why) => Some(why.clone()),
    }
}

/// What the table is sorted by: the map, its ID, or a side's column.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SortBy {
    Name,
    Id,
    Side(usize),
}

fn rank(across: &Across) -> (u8, usize, f64) {
    match across {
        Across::Same => (0, 0, 0.0),
        Across::Differs { cells, max_delta, .. } => (1, *cells, max_delta.unwrap_or(0.0)),
        Across::OtherSize { .. } => (2, 0, 0.0),
        Across::Incomparable(_) => (3, 0, 0.0),
        Across::Missing => (4, 0, 0.0),
    }
}

/// The rows to list, in order.
pub(crate) fn shown_rows(report: &Report, differing_only: bool, search: &str, sort: SortBy, descending: bool) -> Vec<usize> {
    let needle = search.trim().to_lowercase();
    let mut shown: Vec<usize> = (0..report.rows.len())
        .filter(|&r| !differing_only || report.rows[r].cells.iter().any(|c| *c != Across::Same))
        .filter(|&r| {
            let m = report.map(r);
            needle.is_empty() || m.name.to_lowercase().contains(&needle) || m.map_id.to_lowercase().contains(&needle)
        })
        .collect();
    match sort {
        SortBy::Name => shown.sort_by_cached_key(|&r| report.map(r).name.to_lowercase()),
        SortBy::Id => shown.sort_by(|&a, &b| report.map(a).map_id.cmp(&report.map(b).map_id)),
        SortBy::Side(0) => shown.sort_by_key(|&r| report.map(r).cells()),
        SortBy::Side(side) => shown.sort_by(|&a, &b| {
            let (a, b) = (rank(&report.rows[a].cells[side - 1]), rank(&report.rows[b].cells[side - 1]));
            a.0.cmp(&b.0).then(a.1.cmp(&b.1)).then(a.2.total_cmp(&b.2))
        }),
    }
    if descending {
        shown.reverse();
    }
    shown
}

/// A value of the opened map, and which way it differs from the first side's.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Value {
    pub text: String,
    pub direction: Direction,
}

/// One line of the opened map.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Line {
    /// The side the lines below belong to, and why it has none.
    Side(String),
    /// The column breakpoints.
    Columns(Vec<Value>),
    /// A row breakpoint and the row's values.
    Row(Value, Vec<Value>),
}

fn value(v: Option<f64>, first: Option<f64>) -> Value {
    let Some(x) = v.filter(|x| x.is_finite()) else { return Value { text: "–".into(), direction: Direction::Same } };
    let delta = first.filter(|f| f.is_finite()).map_or(0.0, |f| compare::physical_delta(f, x));
    let direction = compare::shade(Some(delta), 1.0).direction;
    let text = match direction {
        Direction::Same => fmt_num(x),
        Direction::Higher => format!("{} (+{})", fmt_num(x), fmt_num(delta)),
        Direction::Lower => format!("{} ({})", fmt_num(x), fmt_num(delta)),
    };
    Value { text, direction }
}

/// The map of `row` for every side, one under the other, each value with its
/// difference from the first side's.
pub(crate) fn detail_lines(report: &Report, row: usize) -> Vec<Line> {
    let first = report.map(row);
    let columns = first.columns as usize;
    let base = &report.sides[0];
    let base_values = compare::map_values(first, &base.bytes, 0);
    let base_x = first.axis_values_in(AxisDir::X, &base.bytes);
    let base_y = first.axis_values_in(AxisDir::Y, &base.bytes);
    let mut lines = Vec::new();
    for (i, side) in report.sides.iter().enumerate() {
        let (values, x, y) = if i == 0 {
            lines.push(Line::Side(format!("{}  (first)", side.title)));
            (base_values.clone(), base_x.clone(), base_y.clone())
        } else {
            let across = &report.rows[row].cells[i - 1];
            let read = report.map_on(i, row).and_then(|m| compare::values_across(first, &base.bytes, m, &side.bytes).ok());
            let Some(read) = read else {
                let why = match across {
                    Across::Incomparable(why) => format!("cannot compare: {why}"),
                    other => cell_text(other, &first.unit),
                };
                lines.push(Line::Side(format!("{}  ·  {why}", side.title)));
                continue;
            };
            lines.push(Line::Side(format!("{}  ·  {}", side.title, cell_text(across, &first.unit))));
            (read.values, read.x, read.y)
        };
        lines.push(Line::Columns(x.iter().enumerate().map(|(c, &v)| value(Some(v), base_x.get(c).copied())).collect()));
        for (r, chunk) in values.chunks(columns.max(1)).enumerate() {
            let head = value(y.get(r).copied(), base_y.get(r).copied());
            let cells = chunk.iter().enumerate().map(|(c, &v)| value(v, base_values[r * columns + c])).collect();
            lines.push(Line::Row(head, cells));
        }
    }
    lines
}

/// What a result was made from. Saved versions of other projects cannot change.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Key {
    session: ImageSession,
    /// The working copy's edits, when it is one of the sides.
    revision: u64,
    packs: u64,
    versions: Option<String>,
    element: String,
}

impl Key {
    fn of(project: &Project, grid: &HexGrid, sides: &[Chosen]) -> Self {
        let working = sides.iter().any(|s| s.side == SideRef::Working);
        Key {
            session: grid.session,
            revision: if working { grid.image.revision() } else { 0 },
            packs: project.pack_generation(),
            versions: project.versions_fingerprint().map(str::to_owned),
            element: project.active_element().element_id.clone(),
        }
    }
}

struct Job {
    rx: Background<Result<Report, String>>,
    progress: Arc<AtomicUsize>,
    total: usize,
    cancel: Arc<AtomicBool>,
}

impl Drop for Job {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Relaxed);
    }
}

/// Everything read off the UI thread.
fn load(sides: Vec<Load>, element: (&str, &str)) -> Result<Vec<SideData>, String> {
    sides
        .into_iter()
        .map(|side| match side {
            Load::Ready(data) => Ok(data),
            Load::Other { root, version, title } => {
                let fail = |e: le_core::project::Error| format!("Could not read {title}: {e}");
                let mut project = crate::compare::side::open_side(&root).map_err(fail)?;
                let memories = project.manifest().elements.iter().map(|e| (e.element_id.as_str(), e.name.as_str()));
                let index = pick_memory(memories, element.0, element.1);
                let Some(index) = index.filter(|&i| project.set_active_index(i)) else {
                    return Err(format!("{title} has no memory called {}.", element.1));
                };
                let bytes = project.version_bytes(&version, index).map_err(fail)?;
                let (maps, packs) = enabled_maps_and_packs_for(&project, index);
                let element = project.manifest().elements[index].element_id.clone();
                Ok(SideData { title, maps: Arc::new(maps), packs: Arc::new(packs), bytes, element })
            }
        })
        .collect()
}

/// The projects under the projects folder, listed when the user asks for them.
#[derive(Default)]
struct Others {
    root: Option<PathBuf>,
    index_file: Option<PathBuf>,
    index: Option<Arc<le_core::index::Index>>,
    refresh: Option<Refresh>,
    started: bool,
    problem: Option<String>,
}

impl Others {
    fn poll(&mut self, ctx: &egui::Context) {
        let Some(root) = &self.root else { return };
        if !self.started {
            self.started = true;
            let index = self.index.get_or_insert_with(|| Arc::new(le_core::index::Index::empty(root)));
            match Refresh::compare(root.clone(), self.index_file.clone(), index.clone()) {
                Ok(job) => self.refresh = Some(job),
                Err(e) => self.problem = Some(format!("Could not start the project list update. {e}")),
            }
        }
        match self.refresh.as_ref().and_then(|job| job.poll(ctx)) {
            Some(IndexUpdate::Cached(index)) => self.index = Some(index),
            Some(IndexUpdate::Done(result)) => {
                self.refresh = None;
                match result {
                    Some(done) => {
                        self.index = Some(done.index);
                        self.problem = done.problem;
                    }
                    None => self.problem = Some("The project list update stopped.".into()),
                }
            }
            None => {}
        }
    }
}

/// The opened map.
struct Detail {
    key: (String, String),
    title: String,
    lines: Vec<Line>,
}

/// What the editor must do after a frame.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Effect {
    /// Open the ordinary Compare: the working copy against this side, in the
    /// memory with this ID.
    Compare(SideRef, String),
}

/// The "Compare several" window.
pub(crate) struct CompareMany {
    pub open: bool,
    /// The project the window was opened for.
    owner: Option<PathBuf>,
    /// The ticked sides, first one first.
    pub chosen: Vec<Chosen>,
    /// The sides of the result on screen or in the works.
    compared: Vec<Chosen>,
    /// The list of sides is showing.
    pub choosing: bool,
    others: Others,
    job: Option<Job>,
    report: Option<Arc<Report>>,
    key: Option<Key>,
    version: u64,
    pub differing_only: bool,
    pub search: String,
    pub sort: SortBy,
    pub descending: bool,
    shown: Arc<Vec<usize>>,
    shown_key: Option<(u64, bool, String, SortBy, bool)>,
    detail: Option<Detail>,
    pub note: Option<String>,
}

impl Default for CompareMany {
    fn default() -> Self {
        CompareMany {
            open: false,
            owner: None,
            chosen: Vec::new(),
            compared: Vec::new(),
            choosing: true,
            others: Others::default(),
            job: None,
            report: None,
            key: None,
            version: 0,
            differing_only: false,
            search: String::new(),
            sort: SortBy::Name,
            descending: false,
            shown: Arc::default(),
            shown_key: None,
            detail: None,
            note: None,
        }
    }
}

impl CompareMany {
    /// Open for `project`. Sides chosen for it before are kept.
    pub fn open(&mut self, project: &Project, projects_root: Option<PathBuf>, index_file: Option<PathBuf>) {
        if self.owner.as_deref() != Some(project.root()) {
            *self = CompareMany {
                owner: Some(project.root().to_owned()),
                chosen: vec![Chosen { side: SideRef::Working, title: "Working copy".into() }],
                ..CompareMany::default()
            };
        }
        self.open = true;
        self.others = Others { root: projects_root, index_file, ..Others::default() };
    }

    /// Tick or untick a side. A ninth is not taken.
    pub fn toggle(&mut self, side: SideRef, title: &str) {
        if let Some(at) = self.chosen.iter().position(|c| c.side == side) {
            self.chosen.remove(at);
        } else if self.chosen.len() < MOST_SIDES {
            self.chosen.push(Chosen { side, title: title.to_owned() });
        } else {
            self.note = refusal(MOST_SIDES + 1).map(str::to_owned);
        }
    }

    pub fn make_first(&mut self, at: usize) {
        if at < self.chosen.len() {
            let side = self.chosen.remove(at);
            self.chosen.insert(0, side);
        }
    }

    #[cfg(test)]
    pub fn report(&self) -> Option<&Report> {
        self.report.as_deref()
    }

    /// The "Compare" button.
    pub fn start(&mut self, project: &Project, grid: &HexGrid, ctx: &egui::Context) {
        if let Some(why) = refusal(self.chosen.len()) {
            self.note = Some(why.into());
            return;
        }
        self.compared = self.chosen.clone();
        self.report = None;
        self.detail = None;
        self.choosing = false;
        self.run(project, grid, ctx);
    }

    pub fn cancel(&mut self) {
        self.job = None;
        self.compared.clear();
        self.key = None;
        self.report = None;
        self.choosing = true;
    }

    /// Work out the compared sides again. The old result stays on screen until then.
    fn run(&mut self, project: &Project, grid: &HexGrid, ctx: &egui::Context) {
        self.note = None;
        self.key = Some(Key::of(project, grid, &self.compared));
        let loads = match self.gather(project, grid) {
            Ok(loads) => loads,
            Err(why) => {
                self.cancel();
                self.note = Some(why);
                return;
            }
        };
        let element = project.active_element();
        let (id, name) = (element.element_id.clone(), element.name.clone());
        let total = match &loads[0] {
            Load::Ready(data) => data.maps.len(),
            Load::Other { .. } => 0,
        };
        let progress = Arc::new(AtomicUsize::new(0));
        let cancel = Arc::new(AtomicBool::new(false));
        let (p, c) = (progress.clone(), cancel.clone());
        let rx = Background::spawn(ctx, "lt-compare-several", move || {
            let sides = load(loads, (&id, &name))?;
            compute(sides, &p, &c).ok_or_else(|| "Cancelled".to_owned())
        });
        self.job = Some(Job { rx, progress, total, cancel });
    }

    /// What can be read from the open project now, and what is left to open.
    fn gather(&mut self, project: &Project, grid: &HexGrid) -> Result<Vec<Load>, String> {
        let index = project.active_index();
        let (maps, packs) = enabled_maps_and_packs_for(project, index);
        let (maps, packs) = (Arc::new(maps), Arc::new(packs));
        let element = project.active_element().element_id.clone();
        let mine = |title: &str, bytes| {
            let (maps, packs, element) = (maps.clone(), packs.clone(), element.clone());
            Load::Ready(SideData { title: title.to_owned(), maps, packs, bytes, element })
        };
        let gone = |title: &str| format!("{title} is no longer in this project. Choose the sides again.");
        let sides = self.compared.clone();
        sides
            .iter()
            .map(|chosen| match &chosen.side {
                SideRef::Working => Ok(mine(&chosen.title, Arc::new(grid.image.data().to_vec()))),
                SideRef::Version(id) => {
                    if project.version(id).is_none() {
                        self.chosen.retain(|c| c.side != chosen.side);
                        return Err(gone(&chosen.title));
                    }
                    let bytes = project.version_bytes(id, index).map_err(|e| format!("Could not read {}: {e}", chosen.title))?;
                    Ok(mine(&chosen.title, bytes))
                }
                SideRef::Other { root, version } => {
                    Ok(Load::Other { root: root.clone(), version: version.clone(), title: chosen.title.clone() })
                }
            })
            .collect()
    }

    /// Follow the open project and take finished work. Called every frame the
    /// window is open; nothing is redone unless a side changed.
    fn poll(&mut self, project: &Project, grid: &HexGrid, ctx: &egui::Context) {
        if !self.compared.is_empty() && self.key.as_ref() != Some(&Key::of(project, grid, &self.compared)) {
            self.run(project, grid, ctx);
        }
        let Some(job) = &self.job else { return };
        match job.rx.answer("Comparing the maps stopped without an answer.") {
            None => ctx.request_repaint_after(std::time::Duration::from_millis(100)),
            Some(Ok(report)) => {
                self.job = None;
                self.install(report);
            }
            Some(Err(why)) => {
                // The key stays, so a failure is not retried every frame.
                self.job = None;
                self.report = None;
                self.detail = None;
                self.choosing = true;
                self.note = Some(why);
            }
        }
    }

    fn install(&mut self, report: Report) {
        if let Some(open) = self.detail.take() {
            self.detail = report.row_of(&open.key).map(|row| detail_of(&report, row));
        }
        self.report = Some(Arc::new(report));
        self.version += 1;
    }

    /// Open the map of `row`.
    pub fn open_map(&mut self, row: usize) {
        self.detail = self.report.as_deref().filter(|r| row < r.rows.len()).map(|r| detail_of(r, row));
    }

    /// The listed rows, worked out again only when the result or a filter changes.
    fn shown(&mut self) -> Arc<Vec<usize>> {
        let current = self.shown_key.as_ref().is_some_and(|(version, only, search, sort, descending)| {
            (*version, *only, search, *sort, *descending) == (self.version, self.differing_only, &self.search, self.sort, self.descending)
        });
        if !current {
            self.shown = Arc::new(
                self.report
                    .as_deref()
                    .map_or_else(Vec::new, |r| shown_rows(r, self.differing_only, &self.search, self.sort, self.descending)),
            );
            self.shown_key = Some((self.version, self.differing_only, self.search.clone(), self.sort, self.descending));
        }
        self.shown.clone()
    }

    /// A click on a column heading: sort by it, or turn the order round.
    pub fn sort_by(&mut self, sort: SortBy) {
        self.descending = self.sort == sort && !self.descending;
        self.sort = sort;
    }

    /// Wait for the background work (tests).
    #[cfg(test)]
    pub fn wait(&mut self) {
        let Some(job) = self.job.take() else { return };
        // Long enough for a busy disk: other projects are opened in the job.
        match job.rx.wait(std::time::Duration::from_secs(600)) {
            Some(Ok(Ok(report))) => self.install(report),
            Some(Ok(Err(why))) => {
                self.choosing = true;
                self.note = Some(why);
            }
            other => panic!("no answer: {}", other.is_some()),
        }
    }
}

fn detail_of(report: &Report, row: usize) -> Detail {
    let m = report.map(row);
    let unit = if m.unit.trim().is_empty() { String::new() } else { format!(" · {}", m.unit.trim()) };
    Detail { key: report.key(row), title: format!("{} · {}{unit}", m.name, m.size_text()), lines: detail_lines(report, row) }
}

#[cfg(test)]
mod tests;
