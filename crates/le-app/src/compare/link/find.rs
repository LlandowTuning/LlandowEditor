//! Find: what each search arrow would find, worked out without moving anything.
//!
//! WinOLS colours its search arrows before they are clicked. Here the **Find**
//! tick box (`Cmd::Auto`, `Link::auto`) turns that on. Ticked, [`Link::availability`]
//! looks, in both directions, for every kind of search (the bytes around the
//! cursor, the selection, the map under the cursor, the map of the same name)
//! and keeps the places found in `Link::places`. The bar then shows, per arrow
//! (see [`View::found`](super::View)):
//!
//! * red ([`Light::Found`]): the search finds places, and the files are not lined
//!   up at one of them;
//! * green ([`Light::Aligned`]): the offset in use is one of the places found;
//! * plain: nothing found, or Find is off.
//!
//! Rules this file enforces:
//!
//! * **The offset is never changed here.** Only a click on an arrow (`Link::search`)
//!   moves it.
//! * **The UI never waits.** The two searches that read the whole file (bytes
//!   around the cursor, selection) run on a thread of their own, from copies of
//!   the bytes (`Link::bytes` are `Arc`s). One job runs at a time and its answer
//!   is taken when it arrives. The map searches only read the maps view's answer,
//!   which is cheap, so they are done on the spot.
//! * **It waits for rest.** A change of cursor, selection, offset, tolerance or
//!   either file starts a timer ([`Link::debounce`]); the job starts when it has
//!   run out without another change, and a change while a job runs drops that
//!   job (its answer would be about something else). A dropped job stops.
//! * **Search limits match the click.** The cell and cursor searches each
//!   return a bounded list, so every result can be shown on the arrow.
//!
//! The windows ask [`Link::busy`] to know when to keep drawing while Find waits
//! or a job runs.

use std::sync::Arc;
use std::time::Instant;

use le_core::compare;

use super::search::Looking;
use super::{Link, Pane, Tools, What, map_at, selected};
use crate::compare::common::FIND_WINDOW;
use crate::grid::HexGrid;
use crate::kit::Light;

/// What a search arrow says: how many places the search finds, and whether the
/// files are lined up at one of them.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Found {
    pub places: usize,
    pub light: Light,
}

/// What Find looked at when it last worked: a change of any of it starts it again.
#[derive(Clone, PartialEq)]
struct AvailKey {
    cursor: [usize; 2],
    selection: [Vec<std::ops::Range<usize>>; 2],
    maps: [Option<std::ops::Range<usize>>; 2],
    cells: [(le_core::DataMode, bool); 2],
    offset: i64,
    gens: [u64; 2],
    tolerance: u8,
    inside_maps: bool,
}

/// One search of a whole file, with what it needs of the grids.
pub(super) enum Look {
    /// The bytes around this cursor, looking from this offset.
    Cursor(usize, i64),
    Cells(Cells),
}

/// The arrow and the click use the same selection, bounds and target bands.
pub(super) struct Cells {
    pub(super) range: std::ops::Range<usize>,
    mode: le_core::DataMode,
    signed: bool,
    near: i64,
    starts: Option<Vec<std::ops::Range<usize>>>,
}

impl Cells {
    pub(super) fn selection(source: &HexGrid, target: &HexGrid, near: i64, inside: bool) -> Option<Self> {
        let first = selected(source).into_iter().next()?;
        let mode = source.view.mode;
        let range = first.start..first.end.min(first.start + 500 * mode.width());
        let starts = inside.then(|| target.map_bands.iter().map(|(band, _)| band.clone()).collect());
        Some(Self { range, mode, signed: source.view.signed, near, starts })
    }

    fn find(self, mine: &[u8], theirs: &[u8], tolerance: f64, stop: &dyn Fn() -> bool) -> Option<Vec<compare::Candidate>> {
        compare::find_cells_until(mine, theirs, self.range, self.mode, self.signed, tolerance, self.near, self.starts, stop)
    }
}

/// What a finished Find job reports: kind, side searched, places found.
type Places = Vec<(usize, usize, Vec<i64>)>;

#[derive(Default)]
pub(super) struct Availability {
    key: Option<AvailKey>,
    // Bands can change without moving either cursor or editing the images.
    bands: [Vec<(std::ops::Range<usize>, bool)>; 2],
    since: Option<Instant>,
    dirty: bool,
    pub(super) job: Option<Looking<Places>>,
}

impl Found {
    /// What an arrow says, from the places its search found and the offset in
    /// use. With Find off, or nothing found, the arrow stays plain.
    pub fn of(places: &[i64], offset: i64, find_on: bool) -> Found {
        if !find_on || places.is_empty() {
            return Found::default();
        }
        // Green only when the files are lined up at one of the places found.
        let light = if places.contains(&offset) { Light::Aligned } else { Light::Found };
        Found { places: places.len(), light }
    }
}

/// One finished search of a [`Look`]: the places it found (offsets of the second
/// file against the first when `mine` is the first), best first. `None` once
/// `stop` says so.
pub(super) fn run_look(look: Look, mine: &[u8], theirs: &[u8], tolerance: f64, stop: &dyn Fn() -> bool) -> Option<Vec<compare::Candidate>> {
    match look {
        Look::Cursor(cursor, near) => {
            let max_shift = mine.len().max(theirs.len()) as u64;
            compare::best_offset_until(mine, theirs, cursor, FIND_WINDOW, near, max_shift, stop)
        }
        Look::Cells(cells) => cells.find(mine, theirs, tolerance, stop),
    }
}

impl Link {
    /// Is a search running, or Find about to look? The windows keep drawing while it is.
    pub fn busy(&self) -> bool {
        self.search.is_some() || self.auto && (self.avail.dirty || self.avail.job.is_some())
    }

    /// With Find on: what each search would find, in both directions, without
    /// moving the offset. It waits until the cursor, selection and offset have
    /// rested for [`Link::debounce`], then looks on a thread of its own (the
    /// searches go through the whole file). One look at a time; a change in the
    /// meantime drops it. Maps are only known with the maps view open.
    ///
    /// Called every frame by the window that owns the grids (the project windows,
    /// or the compare window when it is shown). `read` must have been called
    /// for the current bytes, as every frame's `before` does.
    pub fn availability(&mut self, panes: &[Pane; 2], tools: Option<&Tools>) {
        if !self.auto {
            // Off: nothing is worked out, and a job that is running is let go.
            self.avail.job = None;
            self.avail.key = None;
            return;
        }
        self.take_finished_job();
        let key = self.avail_key(panes);
        let mut changed = self.avail.key.as_ref() != Some(&key);
        if self.inside_maps {
            for (into, pane) in panes.iter().enumerate() {
                if !key.selection[1 - into].is_empty() && self.avail.bands[into] != pane.grid.map_bands {
                    self.avail.bands[into].clone_from(&pane.grid.map_bands);
                    changed = true;
                }
            }
        }
        if changed {
            // Something changed: start the rest timer, and forget a look at the old state.
            self.places[What::Selection.index()] = Default::default();
            self.avail.key = Some(key);
            self.avail.since = Some(Instant::now());
            self.avail.dirty = true;
            self.avail.job = None;
        }
        if !self.avail.dirty || self.avail.since.is_some_and(|t| t.elapsed() < self.debounce) {
            return;
        }
        self.avail.dirty = false;
        let jobs = self.plan_looks(panes, tools);
        self.start_job(jobs);
    }

    /// Take the places a finished job found, if it has finished.
    fn take_finished_job(&mut self) {
        let Some(answer) = self.avail.job.as_ref().and_then(Looking::poll) else { return };
        self.avail.job = None;
        // A job that failed leaves the arrows as they are.
        for (what, into, places) in answer.unwrap_or_default() {
            self.places[what][into] = places;
        }
    }

    /// Everything a look depends on, to tell when it must be made again.
    fn avail_key(&self, panes: &[Pane; 2]) -> AvailKey {
        AvailKey {
            cursor: [panes[0].grid.cursor, panes[1].grid.cursor],
            selection: [selected(panes[0].grid), selected(panes[1].grid)],
            maps: [map_at(panes[0].grid).map(|m| m.0), map_at(panes[1].grid).map(|m| m.0)],
            cells: [(panes[0].grid.view.mode, panes[0].grid.view.signed), (panes[1].grid.view.mode, panes[1].grid.view.signed)],
            offset: self.offset,
            gens: self.gens,
            tolerance: self.tolerance,
            inside_maps: self.inside_maps,
        }
    }

    /// The searches to make: `(kind, side searched, sign, look)` for the two
    /// that read whole files. The two map searches are answered here, at once,
    /// from the maps view. A search whose source has nothing to look for (no
    /// selection, no map under the cursor) is cleared, not left stale.
    fn plan_looks(&mut self, panes: &[Pane; 2], tools: Option<&Tools>) -> Vec<(usize, usize, i64, Look)> {
        let inside = self.inside_maps;
        let mut jobs = Vec::new();
        for into in 0..2 {
            let from = 1 - into;
            let g = &*panes[from].grid;
            let near = self.shift(from);
            // Offsets are kept as the second file's against the first's.
            let sign = if from == 0 { 1 } else { -1 };
            jobs.push((What::Cursor.index(), into, sign, Look::Cursor(g.cursor, near)));
            self.places[What::Selection.index()][into].clear();
            if let Some(cells) = Cells::selection(g, panes[into].grid, near, inside) {
                jobs.push((What::Selection.index(), into, sign, Look::Cells(cells)));
            }
            for what in [What::Map, What::MapName] {
                self.places[what.index()][into].clear();
                if map_at(g).is_some()
                    && let Some((_, shift, _)) = tools.and_then(|t| t.resolved_map(from, g.cursor, 1, what == What::MapName))
                {
                    self.places[what.index()][into] = vec![if from == 0 { shift } else { -shift }];
                }
            }
        }
        jobs
    }

    /// Run the looks on a thread of their own, from copies of the bytes; the
    /// answer is taken by [`Link::take_finished_job`]. A job let go stops there.
    fn start_job(&mut self, jobs: Vec<(usize, usize, i64, Look)>) {
        let bytes: [Arc<Vec<u8>>; 2] = self.bytes.clone();
        let tolerance = self.tolerance as f64 / 100.0;
        self.avail.job = Some(Looking::start("lt-link-find", move |stop| {
            let mut done: Places = Vec::new();
            for (what, into, sign, look) in jobs {
                let found = run_look(look, &bytes[1 - into], &bytes[into], tolerance, stop)?;
                done.push((what, into, found.into_iter().map(|c| c.offset * sign).collect()));
            }
            Some(done)
        }));
    }
}
