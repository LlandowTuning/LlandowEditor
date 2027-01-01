//! A click on a search arrow: look in the other file, then line the files up.
//!
//! The searches for the bytes around the cursor and for the selection read the
//! whole other file, so they run on a thread of their own ([`Looking`]) from
//! copies of the bytes. The window goes on drawing and says that a search is
//! running (`View::searching`). [`Link::take_search`] takes the answer in the
//! frame it arrives and moves the offset.
//!
//! One click search runs at a time. A newer one stops the older one, and so
//! does anything that makes its answer pointless: another offset, tolerance or
//! "inside maps" choice. A map search stops it only by moving the offset: with
//! Find on, one is made whenever the mouse or cursor reaches another map. A file that changes under it ends it with a note. A
//! search belongs to the view it was clicked in (the compare window's panes or
//! the project windows), since those are the views its answer moves.
//!
//! The two map searches only read the maps view's answer and are done at once.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use le_core::compare::Candidate;

use super::find::{Cells, Look, run_look};
use super::{CopyView, Link, Pane, Tools, What, fmt_offset, map_at};
use crate::app::background::Background;

/// Work on a thread of its own that ends early when this is dropped.
pub(super) struct Looking<T> {
    job: Background<Option<T>>,
    pub(super) stop: Arc<AtomicBool>,
}

impl<T> Drop for Looking<T> {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

impl<T: Send + 'static> Looking<T> {
    /// `work` asks the function it is given now and then, and answers `None`
    /// once that says to stop. The windows poll while [`Link::busy`].
    pub(super) fn start(name: &str, work: impl FnOnce(&dyn Fn() -> bool) -> Option<T> + Send + 'static) -> Self {
        let stop = Arc::new(AtomicBool::new(false));
        let flag = stop.clone();
        let job = Background::start(None, name, move || work(&|| flag.load(Ordering::Relaxed)));
        Looking { job, stop }
    }

    /// Work that answers when the returned reply does (tests).
    #[cfg(test)]
    fn waiting() -> (Self, crate::app::background::Reply<Option<T>>) {
        let (job, reply) = Background::waiting();
        (Looking { job, stop: Arc::default() }, reply)
    }

    pub(super) fn poll(&self) -> Option<Result<T, String>> {
        const STOPPED: &str = "The search stopped before it finished.";
        self.job.poll().map(|answer| match answer {
            Ok(found) => found.ok_or_else(|| STOPPED.into()),
            Err(failed) => Err(failed.message(STOPPED)),
        })
    }
}

/// A click search on its way, and what is needed to say what it found.
pub(super) struct Search {
    pub(super) looking: Looking<Vec<Candidate>>,
    view: CopyView,
    what: What,
    /// The side looked in.
    into: usize,
    /// Where the cells looked for begin, in the other side.
    start: usize,
    gens: [u64; 2],
    /// Only maps were searched, and whether there were any.
    maps: Option<bool>,
    /// What the bar says while it runs.
    note: String,
}

impl Link {
    /// Look in side `into` for what the other side has at its cursor, and
    /// line the files up at the best place found. The others stay in the
    /// results, to step through.
    pub(super) fn search(&mut self, what: What, into: usize, view: CopyView, panes: &mut [Pane; 2], tools: Option<&Tools>) {
        self.read_view(view, panes);
        if matches!(what, What::Map | What::MapName) {
            return self.search_map(what, into, panes, tools);
        }
        self.stop_search();
        let from = 1 - into;
        let g = &*panes[from].grid;
        let near = self.shift(from);
        let (look, start) = match what {
            What::Cursor => (Look::Cursor(g.cursor, near), g.cursor),
            What::Selection => {
                let Some(cells) = Cells::selection(g, panes[into].grid, near, self.inside_maps) else {
                    self.note = Some(format!("Select the cells of {} to look for first", panes[from].title));
                    return;
                };
                let start = cells.range.start;
                (Look::Cells(cells), start)
            }
            What::Map | What::MapName => return,
        };
        let maps = (what == What::Selection && self.inside_maps).then(|| !panes[into].grid.map_bands.is_empty());
        let (mine, theirs) = (self.bytes[from].clone(), self.bytes[into].clone());
        let tolerance = self.tolerance as f64 / 100.0;
        let looking = Looking::start("lt-link-search", move |stop| run_look(look, &mine, &theirs, tolerance, stop));
        let note = format!("Searching {} for {}…", panes[into].title, what.label());
        self.note = Some(note.clone());
        self.search = Some(Search { looking, view, what, into, start, gens: self.gens, maps, note });
    }

    /// A click search in B for the bytes around the cursor of A that finds what the reply says when it says it (tests).
    #[cfg(test)]
    pub(crate) fn search_waiting(&mut self, view: CopyView) -> crate::app::background::Reply<Option<Vec<Candidate>>> {
        let (looking, reply) = Looking::waiting();
        let note = "Searching Original for the bytes around the cursor…".to_string();
        self.note = Some(note.clone());
        self.search = Some(Search { looking, view, what: What::Cursor, into: 1, start: 0, gens: self.gens, maps: None, note });
        reply
    }

    /// Let a running click search go, with what the bar says about it.
    pub(super) fn stop_search(&mut self) {
        if let Some(search) = self.search.take()
            && self.note.as_ref() == Some(&search.note)
        {
            self.note = None;
        }
    }

    /// The compare window was closed: nothing is left to show its search in.
    pub(super) fn stop_compare_search(&mut self) {
        if self.search.as_ref().is_some_and(|s| s.view == CopyView::Compare) {
            self.stop_search();
        }
    }

    /// Take the answer of a click search made in `view`, if it has arrived, and
    /// line these panes up at the best place. True when it did something. The
    /// answer waits while a selection to copy is being drawn: it would be
    /// copied to another place than the one shown when it was started.
    pub(in crate::compare) fn take_search(&mut self, view: CopyView, panes: &mut [Pane; 2]) -> bool {
        let Some(search) = self.search.as_ref().filter(|s| s.view == view) else { return false };
        if search.gens != self.gens {
            self.search = None;
            self.note = Some("The files changed during the search. Search again.".into());
            return true;
        }
        if self.auto_copy.as_ref().is_some_and(|auto| auto.selecting) {
            return false;
        }
        let Some(answer) = search.looking.poll() else { return false };
        let Some(search) = self.search.take() else { return false };
        let found = match answer {
            Ok(found) => found,
            Err(why) => {
                self.note = Some(why);
                return true;
            }
        };
        let (what, into, from) = (search.what, search.into, 1 - search.into);
        // Offsets are kept as the second file's against the first's.
        let sign = if from == 0 { 1 } else { -1 };
        self.candidates = found.iter().map(|c| Candidate { offset: c.offset * sign, score: c.score }).collect();
        self.places[what.index()][into] = self.candidates.iter().map(|c| c.offset).collect();
        let Some(best) = found.first().copied() else {
            self.note = Some(self.nothing_found(&search, &panes[into].title));
            return true;
        };
        let title = &panes[into].title;
        let pick = if what == What::Cursor {
            let (offset, percent) = (fmt_offset(best.offset), best.score * 100.0);
            self.note = Some(match found.len() {
                1 => format!("offset {offset} found: {percent:.0} % of the bytes around the cursor agree"),
                n => format!("offset {offset} is the best of {n}: {percent:.0} % agree; the others are in the list"),
            });
            best
        } else {
            // Among the best, the place nearest where the files are lined up now.
            let near = self.shift(from);
            let pick =
                found.iter().filter(|c| c.score >= best.score - 1e-9).min_by_key(|c| c.offset.abs_diff(near)).copied().unwrap_or(best);
            let (at, percent) = ((search.start as i64 + pick.offset).max(0), pick.score * 100.0);
            self.note = Some(match found.len() {
                1 => format!("{} found in {title} at {at:08X}: {percent:.0} % of its cells agree", what.label()),
                n => format!("{} found in {n} places in {title}; this one, at {at:08X}, agrees {percent:.0} %", what.label()),
            });
            pick
        };
        self.set_offset(pick.offset * sign, from, panes);
        true
    }

    fn nothing_found(&self, search: &Search, title: &str) -> String {
        if search.what == What::Cursor {
            return "Find needs bytes around the cursor that are not all one value".into();
        }
        let why = match search.maps {
            Some(false) => "there are no maps to search".to_string(),
            _ if self.tolerance == 0 => "try a tolerance: the values may have been changed".to_string(),
            _ => format!("not within {} %", self.tolerance),
        };
        format!("{} was not found in {title}{}: {why}", search.what.label(), if search.maps.is_some() { "'s maps" } else { "" })
    }

    /// Auto-follow, map search and search by name only navigate a resolved
    /// pair. Cursor movement never grants an upload.
    fn search_map(&mut self, what: What, into: usize, panes: &mut [Pane; 2], tools: Option<&Tools>) {
        let from = 1 - into;
        let g = &*panes[from].grid;
        self.candidates.clear();
        if map_at(g).is_none() {
            self.note = Some(format!("Put the cursor in a map of {} first", panes[from].title));
            return;
        }
        let Some((range, shift, name)) = tools.and_then(|t| t.resolved_map(from, g.cursor, 1, what == What::MapName)) else {
            self.note = Some("Open Compare maps and match online or choose a pair first.".into());
            return;
        };
        let at = range.start as i64 + shift;
        self.note = Some(format!("Map {name} in {} at {at:08X}", panes[into].title));
        let place = if from == 0 { shift } else { -shift };
        self.places[what.index()][into] = vec![place];
        self.set_offset(place, from, panes);
    }
}
