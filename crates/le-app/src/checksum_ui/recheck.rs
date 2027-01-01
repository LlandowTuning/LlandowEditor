//! The checksum state between checks, and the check that follows an edit.
//!
//! A finished check is kept with the bytes it read. When the file's bytes
//! change, those are compared with what is there now: an edit that leaves them
//! alone leaves the result standing, one that changes them makes the state
//! "changed, not checked" on the next frame, and undoing it brings the result
//! back. Nothing is checked on the frame for this.
//!
//! About a second after the last such edit the blocks are checked again on
//! another thread, unless the user has switched that off. Only the built-in
//! algorithms are run this way. A method of a plugin or an extension is run
//! when the user asks and never by itself: the editor cannot know what such a
//! method costs or where it sends the file.
//!
//! Nothing here writes to the file. Correcting stays the user's own step.

use std::ops::Range;
use std::time::{Duration, Instant};

use super::*;
use crate::app::document::{DocumentStamp, ImageSession};

/// How long the edits must have stopped before the blocks are checked again.
const QUIET: Duration = Duration::from_secs(1);

const CHANGED: &str = "The file, checksum settings or provider changed. Nothing was written. Check again.";

const SWITCH: &str = "Check again by itself after an edit";

/// How the chip on the status bar is coloured.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Tone {
    /// Every block passed.
    Good,
    /// A block is wrong or could not be checked.
    Bad,
    /// Not checked, or being checked.
    Warn,
    /// There is nothing to check.
    Quiet,
}

/// The checksum state as the status bar shows it.
pub(crate) struct Chip {
    pub(crate) text: String,
    /// The hover text: what is wrong, and what a click does.
    pub(crate) tip: String,
    pub(crate) tone: Tone,
}

#[cfg_attr(not(test), derive(Default))]
pub(super) struct Recheck {
    /// The last finished check with the bytes it read, until another check begins.
    kept: Option<Kept>,
    /// Bytes that a block reads are no longer the ones that were checked.
    stale: bool,
    /// When the bytes last changed with no check since. The quiet time counts from here.
    edited: Option<Instant>,
    /// The image and revision last looked at.
    seen: Option<(ImageSession, u64)>,
    /// The check that is running was started here and not by the user.
    own: bool,
    /// The time the quiet wait is measured against. It stands still in tests
    /// until one moves it, so no test depends on how fast the machine is.
    #[cfg(test)]
    pub(super) clock: Instant,
}

// Only the test build has the clock, which has no default of its own.
#[cfg(test)]
impl Default for Recheck {
    fn default() -> Self {
        Recheck { kept: None, stale: false, edited: None, seen: None, own: false, clock: Instant::now() }
    }
}

impl Recheck {
    fn now(&self) -> Instant {
        #[cfg(test)]
        return self.clock;
        #[cfg(not(test))]
        Instant::now()
    }

    /// Another document or memory: nothing known about the last one holds.
    pub(super) fn forget(&mut self) {
        self.kept = None;
        self.stale = false;
        self.edited = None;
        self.seen = None;
        self.own = false;
    }

    /// A check begins. What was kept belonged to the check before it.
    pub(super) fn begun(&mut self) {
        self.kept = None;
    }
}

/// A finished check and what it read.
struct Kept {
    reports: Vec<Report>,
    methods: Vec<ChecksumMethodUse>,
    /// Where the check read: what the blocks cover and where their values are stored.
    read: Vec<Range<usize>>,
    /// The bytes that were there, one range after the other.
    bytes: Vec<u8>,
    /// How long the file was.
    len: usize,
    /// Where the file was last found to differ: the offset in it, and the place in `bytes`.
    differs: Option<(usize, usize)>,
}

impl Kept {
    fn of(blocks: &[Block], reports: Vec<Report>, methods: Vec<ChecksumMethodUse>, data: &[u8]) -> Kept {
        let len = data.len();
        let read = if blocks.iter().any(is_routine) {
            // A provider's method is handed the whole file, and only it knows what it reads.
            std::iter::once(0..len).collect()
        } else {
            let reach = checksum::Reach::of(blocks, len, &Registry::empty());
            le_core::selection::merge(reach.covered.into_iter().chain(reach.storage).collect())
        };
        let mut bytes = Vec::with_capacity(read.iter().map(Range::len).sum());
        for r in &read {
            bytes.extend_from_slice(&data[r.clone()]);
        }
        Kept { reports, methods, read, bytes, len, differs: None }
    }

    /// Whether the file still holds the bytes that were checked.
    fn holds(&mut self, data: &[u8]) -> bool {
        if data.len() != self.len {
            return false;
        }
        // An edit usually leaves the last difference where it was: look there first.
        if let Some((at, kept)) = self.differs
            && data[at] != self.bytes[kept]
        {
            return false;
        }
        let mut start = 0;
        for r in &self.read {
            let (now, then) = (&data[r.clone()], &self.bytes[start..start + r.len()]);
            if now != then {
                let i = now.iter().zip(then).position(|(a, b)| a != b).unwrap_or(0);
                self.differs = Some((r.start + i, start + i));
                return false;
            }
            start += r.len();
        }
        self.differs = None;
        true
    }
}

/// The first few names, and how many more there are.
fn listed(names: &[&str]) -> String {
    const SHOWN: usize = 3;
    let mut text = names.iter().take(SHOWN).copied().collect::<Vec<_>>().join(", ");
    if names.len() > SHOWN {
        text.push_str(&format!(" and {} more", names.len() - SHOWN));
    }
    text
}

/// What the last check found wrong, for the chip's hover text.
fn failures(reports: &[Report]) -> String {
    let (mut wrong, mut unknown) = (Vec::new(), Vec::new());
    for r in reports {
        match r.status {
            Status::Verified => {}
            Status::Invalid { .. } => wrong.push(r.name.as_str()),
            _ => unknown.push(r.name.as_str()),
        }
    }
    let mut parts = Vec::new();
    if !wrong.is_empty() {
        parts.push(format!("{} wrong ({})", wrong.len(), listed(&wrong)));
    }
    if !unknown.is_empty() {
        parts.push(format!("{} could not be checked ({})", unknown.len(), listed(&unknown)));
    }
    let blocks = if reports.len() == 1 { "block" } else { "blocks" };
    format!("Of {} checksum {blocks}: {}. Click to open Checksums.", reports.len(), parts.join(", "))
}

impl ChecksumWindow {
    /// Whether this memory has a block, and whether one of them uses a provider's method.
    fn kinds(&self) -> (bool, bool) {
        let mut blocks = self.file.blocks_in(&self.element, &self.first).peekable();
        (blocks.peek().is_some(), blocks.any(is_routine))
    }

    /// What the status bar says while there is no result for the bytes on screen.
    pub(super) fn unchecked_text(&self) -> &'static str {
        if !self.kinds().0 {
            "no checksum blocks"
        } else if self.recheck.stale {
            "checksums changed, not checked"
        } else {
            "checksums unchecked"
        }
    }

    /// The state for the status bar, with what is wrong in its hover text.
    pub(crate) fn chip(&self, grid: &HexGrid) -> Chip {
        let (any, routine) = self.kinds();
        let (tone, tip) = if self.job.is_some() {
            (Tone::Warn, "The checksum blocks are being checked now. Click to open Checksums.".to_string())
        } else if let Some(ok) = self.status_ok(grid) {
            if ok {
                (Tone::Good, "Every checksum block passed its last check. Click to open Checksums.".to_string())
            } else {
                (Tone::Bad, failures(self.current(grid).unwrap_or_default()))
            }
        } else if !any {
            (Tone::Quiet, "This memory has no checksum blocks, so nothing is checked. Click to open Checksums and add one.".to_string())
        } else if !self.recheck.stale {
            (Tone::Warn, "The checksums of this working copy have not been checked. Click to open Checksums.".to_string())
        } else if routine {
            let tip = "The file has changed since the last check. A block uses a method of a plugin or an extension, \
                       which is not run by itself. Click to open Checksums and verify.";
            (Tone::Warn, tip.to_string())
        } else {
            let then = if self.auto_check {
                "They are checked again by themselves about a second after the last edit. Click to open Checksums."
            } else {
                "Click to open Checksums and verify."
            };
            (Tone::Warn, format!("Bytes that a checksum block covers, or a stored checksum, have changed since the last check. {then}"))
        };
        Chip { text: self.status_text(grid), tip, tone }
    }

    /// The switch for the check that follows an edit, in the window.
    pub(super) fn recheck_switch(&mut self, ui: &mut egui::Ui) {
        ui.checkbox(&mut self.auto_check, SWITCH).on_hover_text(
            "About a second after your last edit under a block, check every block again in the background. Nothing is corrected. \
             With a block that uses a method of a plugin or an extension, the blocks are checked only when you select Verify.",
        );
    }

    /// Bring the state up to date with the file, the blocks and the providers.
    /// This runs every frame, so it compares in place, and it reads the file
    /// only when its bytes have changed.
    pub(super) fn follow(&mut self, grid: &HexGrid, project: Option<&Project>, providers: Providers) {
        if self.job.is_none() {
            self.recheck.own = false;
        }
        let at = (grid.session, grid.image.revision());
        // The same image with other bytes. Another image is not an edit.
        let edited = self.recheck.seen.replace(at).is_some_and(|seen| seen.0 == at.0 && seen.1 != at.1);
        let Some(stamp) = &self.stamp else {
            // Nothing was ever checked, so there is no result to hold up or to drop. An edit still asks for a check.
            if edited {
                self.recheck.edited = Some(self.recheck.now());
            }
            return;
        };
        if !stamp.settings.is_current(self, project, providers) {
            self.forget_check();
        } else if !stamp.document.matches(grid, project) {
            self.bytes_changed(grid, project);
        } else if self.recheck.kept.is_none() && self.current(grid).is_some() {
            // A check has just finished: keep what it read, for the edits to come.
            let blocks = self.blocks();
            self.recheck.kept = Some(Kept::of(&blocks, self.reports.clone(), self.methods.clone(), grid.image.data()));
            self.recheck.stale = false;
            self.recheck.edited = None;
        }
    }

    /// End a check or a reviewed fix that was worked out for other bytes or
    /// settings. A check that started by itself ends without a word: it starts again.
    fn stop_work(&mut self) {
        let own = std::mem::take(&mut self.recheck.own);
        let job = self.job.take().is_some();
        let review = self.selected.take().is_some();
        if (job && !own) || review {
            self.problem = Some(CHANGED.into());
        }
    }

    /// The blocks, their methods or the Original changed: no earlier result says anything now.
    fn forget_check(&mut self) {
        self.stop_work();
        self.checked = None;
        self.stamp = None;
        self.methods.clear();
        self.reports.clear();
        self.recheck.kept = None;
        self.recheck.stale = false;
        self.recheck.edited = None;
    }

    /// The file's bytes are not the ones the last check began with. The
    /// result stands if every byte it read is as it was, as after an edit
    /// elsewhere or an undo; otherwise it is dropped and a new check is due.
    fn bytes_changed(&mut self, grid: &HexGrid, project: Option<&Project>) {
        self.stop_work();
        let checked = self.checked.is_some() && !self.reports.is_empty();
        let held = self.recheck.kept.as_mut().is_some_and(|kept| kept.holds(grid.image.data()));
        if let Some(kept) = self.recheck.kept.as_ref().filter(|_| held) {
            self.reports.clone_from(&kept.reports);
            self.methods.clone_from(&kept.methods);
            self.checked = Some(grid.image.revision());
            self.recheck.stale = false;
            self.recheck.edited = None;
        } else {
            self.recheck.stale |= checked || self.recheck.kept.is_some();
            self.checked = None;
            self.reports.clear();
            self.methods.clear();
            self.recheck.edited = Some(self.recheck.now());
        }
        if let Some(stamp) = &mut self.stamp {
            stamp.document = DocumentStamp::capture(grid, project);
        }
    }

    /// Check the blocks again once the edits have stopped for [`QUIET`]. This
    /// runs every frame; the check itself runs on another thread.
    pub(super) fn recheck_when_quiet(&mut self, ctx: &egui::Context, grid: &HexGrid, project: Option<&Project>, providers: Providers) {
        let Some(edited) = self.recheck.edited else { return };
        // Not over a question the user is answering, and not for settings that must be read again first.
        if !self.auto_check || self.job.is_some() || self.selected.is_some() || self.reload_needed || grid.coverage_review.is_some() {
            return;
        }
        let (any, routine) = self.kinds();
        if !any || routine {
            // Nothing to check, or a method that is run only when the user asks.
            self.recheck.edited = None;
            return;
        }
        let wait = QUIET.saturating_sub(self.recheck.now().saturating_duration_since(edited));
        if !wait.is_zero() {
            ctx.request_repaint_after(wait);
            return;
        }
        self.recheck.edited = None;
        self.begin_check(grid, project, providers);
        let revision = grid.image.revision();
        let s = self.snapshot(grid, project, self.blocks(), Registry::empty());
        let rx = spawn(ctx, move || Verified { reports: checksum::verify(&s.blocks, &s.image, s.original(), &s.registry), stopped: None });
        self.job = Some(Job::Verify { revision, rx, uses: Vec::new() });
        self.recheck.own = true;
    }
}

#[cfg(test)]
mod tests;
