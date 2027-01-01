//! A comparison between two open projects, each in its own window.
//!
//! Every open project has a complete window: ribbon, map list, hex view, 2D
//! view, map windows, its own undo history and journal. A link joins two of
//! them at an offset: byte `a` of the first is byte `a + offset` of the
//! second. While linked, each window shows its own file with the other one
//! laid over it: cells coloured higher or lower than the other file, the other
//! file's curve in the 2D view, a second row of overview ticks for the
//! differences between the two, and (with Connect on) scrolling, the cursor,
//! the cell width and the 2D view moving together.
//!
//! A copy lands in the receiving window's own hex view as one undo step, and
//! is saved by that window as any other edit is. Nothing here opens, locks or
//! writes a project.
//!
//! This file holds the link itself ([`Link`]: offset, search results, the copy
//! and step commands) and the types that cross between it and the windows
//! ([`Cmd`], [`View`], [`Place`]). The rest is in modules beside it:
//!
//! * `bar.rs`: drawing the bar in its three places, from a [`View`];
//! * `find.rs`: what the search arrows would find (the Find tick box);
//! * `search.rs`: a click on a search arrow, run off the UI thread;
//! * `held.rs`: a copy that waits for the checksum coverage review;
//! * `transfer.rs`: the Transfer values box and its choices;
//! * `copy_map.rs`: writing a map's values into the other file, for one map or
//!   several, as one undo step;
//! * `map_state.rs`: which maps the other project has and whether they agree
//!   (the marks of the compare window's map lists), and the matching of
//!   selected maps to their partners for a transfer.
//!
//! The maps view of the comparison and the Import changes assistant ([`Tools`])
//! belong to the link. They are shown in the window that asked for them: that
//! window's maps are listed (side A), each is looked for in the other project
//! (side B, with its own map list), and Import changes writes into the other
//! project.

use std::sync::Arc;
use std::time::{Duration, Instant};

mod bar;
mod copy_map;
mod find;
pub(super) mod held;
pub mod map_state;
mod search;
mod transfer;
use super::protection::{self, Location, Storage};
pub use bar::bar;
pub use copy_map::MapPair;
use find::Availability;
pub use find::Found;
pub use transfer::{TransferBox, TransferSettings, transfer_box};

use eframe::egui;
use le_core::compare::{self, Candidate};
use le_core::diff::Diffs;
use le_core::edit::{Patch, Proposal};
use le_core::project::Project;

use crate::app::document::ImageSession;
use crate::compare::common::{Seen, cell_colour, fmt_offset, follow, parse_offset};
use crate::compare::import_changes::{Excluded, ImportChanges};
use crate::compare::maps::{CompareMaps, SideInput, Sides, Which};
use crate::grid::{DiffStep, ExtraTicks, HexGrid};
use crate::plot::{OtherCurve, Plot2D};
use crate::theme::Colours;

/// What a linked window's bar asks for. Offsets are as that window sees them:
/// where the other file is, relative to this one.
#[derive(Clone, Debug, PartialEq)]
pub enum Cmd {
    Connect,
    Offset(i64),
    /// Move the offset by this many cells.
    Nudge(i64),
    /// Line the two cursors up.
    AtCursor,
    /// Step through the differences between the two files.
    Between(DiffStep),
    /// The maps view of the comparison, with this window's maps listed.
    Maps,
    /// Look in side `into` for what the other side has at its cursor: the
    /// bytes around it, its selection, or its map. The offset goes to the
    /// place found.
    Search(What, usize),
    /// Cells may differ by this many percent and still be found.
    Tolerance(u8),
    /// Only places inside a map of the file searched count.
    InsideMaps,
    /// Look for the map under the cursor whenever the cursor enters another one.
    Auto,
    /// Go to the next (`1`) or previous (`-1`) place the last search found.
    Result(i64),
    /// Step through side `0` or `1`'s own changes against its original.
    Own(usize, DiffStep),
    /// Copy the other side's selection, map or difference into side `into`.
    /// A map's text and the notes are the windows' to copy: they are kept in
    /// the projects.
    Copy(CopyWhat, usize),
    /// How a copy of cells is carried over.
    Transfer(Transfer),
    /// Copy a selection into the other file as soon as it is made.
    AutoCopy,
    /// Open the Transfer values box for the map under the cursor of the other
    /// side, to be written into side `into`.
    TransferValues(usize),
    /// A change to the box's choices.
    TransferEdit(TransferSettings),
    /// Do the transfer with these choices (the box's OK, or a click with Shift).
    /// The windows do it: the receiving project may get the map's definition.
    TransferApply(usize, TransferSettings),
    /// Close the box and write nothing.
    TransferCancel,
    /// Colour each file against the other one, or (off) against its own original.
    Overlay,
    /// Bring the other window to the front.
    ShowOther,
    /// Show the compare window: both files, one above the other.
    CompareWindow,
    Unlink,
}

/// What a search looks for in the other file.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum What {
    /// The bytes around the cursor.
    Cursor,
    /// The selected cells.
    Selection,
    /// The map under the cursor, by its values.
    Map,
    /// The map with the same name or ID as the one under the cursor.
    MapName,
}

impl What {
    fn index(self) -> usize {
        match self {
            What::Cursor => 0,
            What::Selection => 1,
            What::Map => 2,
            What::MapName => 3,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            What::Cursor => "the bytes around the cursor",
            What::Selection => "the selection",
            What::Map => "the map under the cursor",
            What::MapName => "the map of the same name",
        }
    }
}

/// What a copy takes from the source side.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CopyWhat {
    /// The selection, else the map under the cursor, else the difference under it.
    Auto,
    Selection,
    Map,
    Difference,
    /// The name, description, units and scaling of the map under the cursor.
    MapInfo,
    /// The notes on the selection, on the map under the cursor, or all of them.
    Notes,
}

/// How copied cells are carried over (WinOLS: transfer values).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Transfer {
    /// The source's values as they are.
    #[default]
    Absolute,
    /// What the source changed against its original, added to the target's values.
    Difference,
    /// The ratio the source changed by against its original, applied to the target's values.
    Percent,
}

impl Transfer {
    pub const ALL: [Transfer; 3] = [Transfer::Absolute, Transfer::Difference, Transfer::Percent];

    pub fn short(self) -> &'static str {
        match self {
            Transfer::Absolute => "Abs",
            Transfer::Difference => "Diff",
            Transfer::Percent => "%",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Transfer::Absolute => "Absolute: the values as they are",
            Transfer::Difference => "Difference · maps use Original, bytes use current target",
            Transfer::Percent => "Percent · maps use Original, bytes use current target",
        }
    }
}

/// Where a bar is shown, for the way its arrows point.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Place {
    /// Above one project's hex view: the other project is in another window.
    #[default]
    Window,
    /// Between the two files, A above B.
    Stacked,
    /// Between the two files, A left of B: the bar is a column.
    SideBySide,
}

/// What a linked window shows in its bar.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct View {
    /// The other window's project.
    pub other: String,
    pub connect: bool,
    /// Where the other file is, relative to this one.
    pub offset: i64,
    /// Workspace sync expressed in this view's direction, only when it differs.
    pub sync_offset: Option<i64>,
    pub offset_text: String,
    /// The offsets Find offered, as this window sees them.
    pub candidates: Vec<Candidate>,
    pub note: Option<String>,
    /// How many runs of bytes differ between the two files.
    pub differences: usize,
    pub writable: bool,
    pub other_writable: bool,
    /// Which side of the link this window is.
    pub side: usize,
    pub place: Place,
    /// Search tolerance, in percent.
    pub tolerance: u8,
    pub inside_maps: bool,
    pub auto: bool,
    pub overlay: bool,
    pub transfer: Transfer,
    pub auto_copy: bool,
    /// A search arrow was clicked and the other file is being gone through.
    pub searching: bool,
    /// The place in use among those the last search found: which, of how many, and how well it agrees.
    pub result: Option<(usize, usize, f64)>,
    /// What each search arrow says, by search kind and by the side searched.
    /// Only with Find on; else plain.
    pub found: [[Found; 2]; 4],
    /// The box's choices as last used, and the box when it is open.
    pub settings: TransferSettings,
    pub dialog: Option<TransferBox>,
    /// What each side, as the source, lacks right now.
    pub lacks: [Lacks; 2],
}

/// What a side has no use of as the source of a search or copy: the arrows
/// that need it are greyed, and their tooltips say why.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Lacks {
    pub selection: bool,
    pub map: bool,
}

/// One window's part in a link, for one call.
pub struct Pane<'a> {
    pub grid: &'a mut HexGrid,
    pub plot: &'a mut Plot2D,
    /// Its project takes edits.
    pub writable: bool,
    pub title: String,
    /// The pointer is over this window.
    pub hovered: bool,
}

struct Between {
    key: (u64, u64, i64),
    diffs: [Arc<Diffs>; 2],
}

/// A raw delta is cumulative. Only a deliberate repeat against the same
/// images, cell interpretation and source selection can confirm its preview.
#[derive(PartialEq)]
struct RawReview {
    from: usize,
    what: CopyWhat,
    how: Transfer,
    cells: (le_core::DataMode, bool),
    at: [Option<(ImageSession, u64)>; 2],
    ranges: Vec<(std::ops::Range<usize>, i64)>,
    message: String,
}

/// The Compare panes and the project editors have independent selections.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum CopyView {
    Editors,
    Compare,
}

struct AutoCopy {
    view: CopyView,
    documents: [(ImageSession, usize, bool); 2],
    selections: [Vec<std::ops::Range<usize>>; 2],
    /// A selection is being drawn in that view.
    selecting: bool,
}

impl AutoCopy {
    fn documents(panes: &[Pane; 2]) -> [(ImageSession, usize, bool); 2] {
        std::array::from_fn(|i| (panes[i].grid.session, panes[i].grid.element_index, panes[i].writable))
    }
}

pub struct Link {
    /// The two windows, by the app's window numbers.
    pub windows: [u64; 2],
    pub connect: bool,
    /// Byte `a` of the first window is byte `a + offset` of the second.
    pub offset: i64,
    /// Suggested comparison offset from Workspace. Applied only on request.
    pub(crate) sync_offset: Option<i64>,
    pub candidates: Vec<Candidate>,
    pub note: Option<String>,
    seen: [Seen; 2],
    followed: Option<usize>,
    /// Each side's bytes, and the image session and revision they were read at.
    bytes: [Arc<Vec<u8>>; 2],
    read_at: [Option<(ImageSession, u64)>; 2],
    elements: [usize; 2],
    /// Counts changes of each side's bytes.
    gens: [u64; 2],
    between: Option<Between>,
    started: bool,
    /// Search tolerance, in percent.
    pub tolerance: u8,
    pub inside_maps: bool,
    pub auto: bool,
    /// Each file is coloured against the other one (else against its own original).
    pub overlay: bool,
    /// The map the automatic search last looked for: side and bytes.
    auto_at: Option<(usize, std::ops::Range<usize>)>,
    pub transfer: Transfer,
    auto_copy: Option<AutoCopy>,
    raw_review: Option<RawReview>,
    /// The places each search found, by kind and side searched: offsets of the
    /// second file against the first.
    places: [[Vec<i64>; 2]; 4],
    avail: Availability,
    /// The search a click on an arrow started, while it runs.
    search: Option<search::Search>,
    /// A copy waiting for the checksum coverage review of the receiving window.
    held: Option<held::Held>,
    held_moved: bool,
    /// How long the cursor, selection and offset rest before Find looks.
    pub debounce: Duration,
    /// The Transfer values box's choices as last used, and the box when open.
    pub settings: TransferSettings,
    pub dialog: Option<TransferBox>,
    /// The window the box is shown in (the compare window is `u64::MAX`).
    pub dialog_at: Option<u64>,
    /// The two sides are separate projects, not versions of one.
    pub separate: bool,
    /// The compare window works out what Find shows, not the project windows.
    pub compare_shown: bool,
    /// Cells the last map transfer wrote.
    pub copied: Option<usize>,
    pub(crate) registry: le_core::checksum::Registry,
    locations: Option<[Location; 2]>,
    /// Captured only when copying a map without the maps view open.
    definitions: Option<[SideInput; 2]>,
    definition_keys: Option<[SideKey; 2]>,
}

impl Link {
    pub fn new(first: u64, second: u64) -> Link {
        Link {
            windows: [first, second],
            connect: true,
            offset: 0,
            sync_offset: None,
            candidates: Vec::new(),
            note: None,
            seen: [Seen::default(); 2],
            followed: None,
            bytes: [Arc::new(Vec::new()), Arc::new(Vec::new())],
            read_at: [None, None],
            elements: [0, 0],
            gens: [0, 0],
            between: None,
            started: false,
            tolerance: 0,
            inside_maps: false,
            auto: false,
            overlay: true,
            auto_at: None,
            transfer: Transfer::Absolute,
            auto_copy: None,
            raw_review: None,
            places: Default::default(),
            avail: Availability::default(),
            search: None,
            held: None,
            held_moved: false,
            debounce: Duration::from_millis(250),
            settings: TransferSettings::default(),
            dialog: None,
            dialog_at: None,
            separate: true,
            compare_shown: false,
            copied: None,
            registry: Default::default(),
            locations: None,
            definitions: None,
            definition_keys: None,
        }
    }

    /// Which side of the link window `id` is.
    pub fn side(&self, id: u64) -> Option<usize> {
        self.windows.iter().position(|w| *w == id)
    }

    /// The shift from `side`'s positions to the other side's.
    pub fn shift(&self, side: usize) -> i64 {
        if side == 0 { self.offset } else { -self.offset }
    }

    fn read(&mut self, panes: &[Pane; 2]) {
        for (i, p) in panes.iter().enumerate() {
            self.elements[i] = p.grid.element_index;
            let at = (p.grid.session, p.grid.image.revision());
            if self.read_at[i] != Some(at) {
                let data = p.grid.image.data();
                if self.read_at[i].is_some_and(|(session, _)| session != p.grid.session) {
                    self.auto_at = None;
                    self.candidates.clear();
                    self.places = Default::default();
                }
                if self.read_at[i].is_none_or(|(session, _)| session != p.grid.session) || data != &self.bytes[i][..] {
                    self.bytes[i] = Arc::new(data.to_vec());
                    self.gens[i] += 1;
                }
                self.read_at[i] = Some(at);
            }
        }
        self.compare_bytes();
    }

    /// Read the panes of a command made in `view`. The compare window's panes
    /// are private copies with image sessions of their own, so they are not
    /// taken for other files: only their bytes count, which are ahead of the
    /// project window's while an edit made there is still to be passed on.
    fn read_view(&mut self, view: CopyView, panes: &[Pane; 2]) {
        if view == CopyView::Editors {
            return self.read(panes);
        }
        for (i, p) in panes.iter().enumerate() {
            let data = p.grid.image.data();
            if data != &self.bytes[i][..] {
                self.bytes[i] = Arc::new(data.to_vec());
                self.gens[i] += 1;
                // The next look at the project window compares its bytes again.
                if let Some((_, revision)) = &mut self.read_at[i] {
                    *revision = u64::MAX;
                }
            }
        }
        self.compare_bytes();
    }

    /// The differences between the files at the offset, if either changed.
    fn compare_bytes(&mut self) {
        let key = (self.gens[0], self.gens[1], self.offset);
        if self.between.as_ref().is_none_or(|b| b.key != key) {
            let (a, b) = (&self.bytes[0], &self.bytes[1]);
            let on_a = compare::diff_runs(a, b, self.offset).diffs;
            let on_b = compare::diff_runs(b, a, -self.offset).diffs;
            self.between = Some(Between { key, diffs: [Arc::new(on_a), Arc::new(on_b)] });
        }
    }

    /// Before the windows are drawn: each one gets the other file's colours,
    /// ticks and curve. The first time, the second window goes where the
    /// first one is.
    pub fn before(&mut self, mut panes: [Pane; 2], colours: &Colours) {
        self.check_copy_documents(&panes);
        self.settle_held(&panes);
        self.read(&panes);
        if !self.started {
            self.started = true;
            let [a, b] = &mut panes;
            if self.connect {
                follow(a.grid, a.plot, b.grid, b.plot, self.offset);
            }
            self.seen = [Seen::of(a.grid, a.plot), Seen::of(b.grid, b.plot)];
        }
        for (i, p) in panes.iter_mut().enumerate() {
            self.lay_over(i, p.grid, p.plot, colours);
        }
    }

    /// Lay side `side`'s other file over a view of side `side`: cells
    /// coloured higher or lower, the ticks of the differences between the two,
    /// the other file's curve. For the linked windows and the compare window.
    pub fn lay_over(&self, side: usize, grid: &mut HexGrid, plot: &mut Plot2D, colours: &Colours) {
        let Some(between) = self.between.as_ref() else { return };
        if !self.overlay {
            // Each file against its own original, as it is when not compared.
            clear(grid, plot);
            return;
        }
        let shift = self.shift(side);
        let (mine, theirs) = (self.bytes[side].clone(), self.bytes[1 - side].clone());
        let (mode, signed) = (grid.view.mode, grid.view.signed);
        let (higher, lower) = (colours.higher, colours.lower);
        let other = theirs.clone();
        grid.cell_tint = Some(Box::new(move |at, _w| cell_colour(&mine, &other, at, shift, mode, signed, higher, lower)));
        grid.extra_ticks = Some(ExtraTicks { diffs: between.diffs[side].clone(), colour: colours.between });
        plot.other = Some(OtherCurve {
            bytes: theirs,
            shift,
            revision: self.gens[1 - side],
            colour: colours.other_trace,
            higher,
            lower,
            reference: false,
        });
    }

    /// After the windows were drawn: with Connect on, the window that moved
    /// leads and the other follows at the offset. True when one was moved.
    #[cfg(test)]
    pub fn after(&mut self, panes: [Pane; 2]) -> bool {
        self.after_with(panes, None)
    }

    pub fn after_with(&mut self, mut panes: [Pane; 2], tools: Option<&Tools>) -> bool {
        let now = [Seen::of(panes[0].grid, panes[0].plot), Seen::of(panes[1].grid, panes[1].plot)];
        let mut moved = false;
        if self.connect {
            let hovered = panes.iter().position(|p| p.hovered);
            let leader = match [now[0] != self.seen[0], now[1] != self.seen[1]] {
                [true, true] => Some(hovered.unwrap_or(0)),
                [true, false] => Some(0),
                [false, true] => Some(1),
                [false, false] => None,
            }
            // A window settling after it followed does not lead.
            .filter(|&s| self.followed != Some(s) || hovered == Some(s));
            self.followed = None;
            if let Some(leader) = leader {
                self.follow_from(leader, &mut panes);
                moved = true;
            }
        }
        if self.auto {
            // The cursor entered another map: look for it in the other file.
            let side = hovered_side(&panes).unwrap_or(0);
            if let Some((range, ..)) = map_at(panes[side].grid)
                && self.auto_at.as_ref() != Some(&(side, range.clone()))
            {
                self.auto_at = Some((side, range));
                self.search(What::Map, 1 - side, CopyView::Editors, &mut panes, tools);
                moved = true;
            }
        }
        self.check_copy_documents(&panes);
        // The copy first: it goes where the files were lined up as it was selected.
        moved |= self.copy_new_selection(CopyView::Editors, &mut panes);
        moved |= self.take_search(CopyView::Editors, &mut panes);
        self.seen = [Seen::of(panes[0].grid, panes[0].plot), Seen::of(panes[1].grid, panes[1].plot)];
        moved
    }

    pub fn copying_in(&self, view: CopyView) -> bool {
        self.auto_copy.as_ref().is_some_and(|auto| auto.view == view)
    }

    /// The compare window was closed: what it was doing for its own views ends.
    pub fn compare_closed(&mut self) {
        self.stop_compare_search();
        if self.copying_in(CopyView::Compare) {
            self.auto_copy = None;
        }
    }

    pub(super) fn check_copy_documents(&mut self, panes: &[Pane; 2]) {
        if self.auto_copy.as_ref().is_some_and(|auto| auto.documents != AutoCopy::documents(panes)) {
            self.auto_copy = None;
            self.note = Some("Automatic copy stopped because a file or its write access changed.".into());
        }
    }

    /// Remember the displayed selections, but track the real working images.
    /// The Compare window reloads its private grids after every edit.
    pub(super) fn toggle_copy(&mut self, view: CopyView, documents: &[Pane; 2], grids: [&HexGrid; 2]) {
        self.raw_review = None;
        self.auto_copy = (!self.copying_in(view)).then(|| AutoCopy {
            view,
            documents: AutoCopy::documents(documents),
            selections: grids.map(selected),
            selecting: false,
        });
    }

    pub(super) fn copy_new_selection(&mut self, view: CopyView, panes: &mut [Pane; 2]) -> bool {
        let Some(auto) = self.auto_copy.as_mut().filter(|auto| auto.view == view) else { return false };
        auto.selecting = panes.iter().any(|p| p.grid.is_selecting());
        let mut changed = [false; 2];
        for (side, pane) in panes.iter().enumerate() {
            if !pane.grid.is_selecting() {
                let now = selected(pane.grid);
                changed[side] = !now.is_empty() && now != auto.selections[side];
                auto.selections[side] = now;
            }
        }
        let side = match changed {
            [false, false] => return false,
            [true, false] => 0,
            [false, true] => 1,
            [true, true] => {
                self.note = Some("Both selections changed. Choose a copy direction.".into());
                return false;
            }
        };
        self.copy(side, true, CopyWhat::Selection, view, panes, None);
        true
    }

    fn follow_from(&mut self, leader: usize, panes: &mut [Pane; 2]) {
        let shift = self.shift(leader);
        let [a, b] = panes;
        match leader {
            0 => follow(a.grid, a.plot, b.grid, b.plot, shift),
            _ => follow(b.grid, b.plot, a.grid, a.plot, shift),
        }
        self.followed = Some(1 - leader);
    }

    fn set_offset(&mut self, offset: i64, leader: usize, panes: &mut [Pane; 2]) {
        self.stop_search();
        self.offset = offset;
        if self.connect {
            self.follow_from(leader, panes);
        }
    }

    /// What window `side` shows in its bar.
    pub fn view(&self, side: usize, panes: &[Pane; 2]) -> View {
        self.view_for(side, panes, [panes[0].grid, panes[1].grid], CopyView::Editors)
    }

    pub(super) fn view_for(&self, side: usize, panes: &[Pane; 2], grids: [&HexGrid; 2], view: CopyView) -> View {
        let sign = if side == 0 { 1 } else { -1 };
        View {
            other: panes[1 - side].title.clone(),
            connect: self.connect,
            offset: self.shift(side),
            sync_offset: self.sync_offset.filter(|&offset| offset != self.offset).map(|offset| offset * sign),
            offset_text: fmt_offset(self.shift(side)),
            candidates: self.candidates.iter().map(|c| Candidate { offset: c.offset * sign, score: c.score }).collect(),
            note: self.note.clone(),
            differences: self.between.as_ref().map_or(0, |b| b.diffs[side].len()),
            writable: panes[side].writable,
            other_writable: panes[1 - side].writable,
            side,
            place: Place::Window,
            tolerance: self.tolerance,
            inside_maps: self.inside_maps,
            auto: self.auto,
            overlay: self.overlay,
            transfer: self.transfer,
            auto_copy: self.copying_in(view),
            searching: self.search.is_some(),
            result: self
                .candidates
                .iter()
                .position(|c| c.offset == self.offset)
                .map(|i| (i, self.candidates.len(), self.candidates[i].score)),
            found: std::array::from_fn(|w| std::array::from_fn(|into| Found::of(&self.places[w][into], self.offset, self.auto))),
            settings: self.settings.clone(),
            dialog: self.dialog.clone(),
            lacks: grids.map(|grid| Lacks { selection: !grid.has_selection(), map: map_at(grid).is_none() }),
        }
    }

    /// Run a command from window `side`'s bar. `Unlink`, `ShowOther` and
    /// `Maps` are the caller's. With the maps view's rows, a copy takes the
    /// map under the cursor.
    pub fn command(&mut self, side: usize, cmd: Cmd, panes: [Pane; 2], tools: Option<&Tools>) {
        self.command_in(CopyView::Editors, side, cmd, panes, tools);
    }

    /// As [`Link::command`], from a bar of `view`: `panes` are that view's.
    pub(super) fn command_in(&mut self, view: CopyView, side: usize, cmd: Cmd, mut panes: [Pane; 2], tools: Option<&Tools>) {
        if !matches!(cmd, Cmd::Copy(..)) {
            self.raw_review = None;
        }
        match cmd {
            Cmd::Unlink | Cmd::ShowOther | Cmd::Maps | Cmd::CompareWindow | Cmd::TransferApply(..) => return,
            Cmd::TransferValues(into) => self.open_transfer(into.min(1), &panes, None, tools),
            Cmd::TransferEdit(settings) => {
                if let Some(open) = &mut self.dialog {
                    open.settings = settings.clone();
                }
                self.settings = settings;
            }
            Cmd::TransferCancel => {
                self.dialog = None;
                self.dialog_at = None;
            }
            Cmd::Connect => {
                self.connect = !self.connect;
                if self.connect {
                    self.follow_from(side, &mut panes);
                }
            }
            Cmd::Offset(o) => self.set_offset(if side == 0 { o } else { -o }, side, &mut panes),
            Cmd::Nudge(cells) => {
                let w = panes[side].grid.view.mode.width() as i64;
                let o = self.shift(side) + cells * w;
                self.set_offset(if side == 0 { o } else { -o }, side, &mut panes);
            }
            Cmd::AtCursor => {
                let o = panes[1].grid.cursor as i64 - panes[0].grid.cursor as i64;
                self.set_offset(o, side, &mut panes);
            }
            Cmd::Search(what, into) => self.search(what, into.min(1), view, &mut panes, tools),
            Cmd::Tolerance(percent) => {
                self.stop_search();
                self.tolerance = percent.min(50);
            }
            Cmd::InsideMaps => {
                self.stop_search();
                self.inside_maps = !self.inside_maps;
                self.candidates.clear();
                self.places[What::Selection.index()] = Default::default();
            }
            Cmd::Auto => {
                self.auto = !self.auto;
                self.auto_at = None;
            }
            Cmd::Result(step) => {
                let n = self.candidates.len() as i64;
                if n > 0 {
                    let at = self.candidates.iter().position(|c| c.offset == self.offset).map_or(0, |i| (i as i64 + step).clamp(0, n - 1));
                    let c = self.candidates[at as usize];
                    self.note = Some(format!("place {} of {n}: offset {}, {:.0} % agree", at + 1, fmt_offset(c.offset), c.score * 100.0));
                    self.set_offset(c.offset, side, &mut panes);
                }
            }
            Cmd::Own(which, step) => {
                let which = which.min(1);
                panes[which].grid.step_difference(step);
                self.note = panes[which].grid.note.clone();
                if self.connect {
                    self.follow_from(which, &mut panes);
                }
            }
            Cmd::Overlay => self.overlay = !self.overlay,
            Cmd::Transfer(how) => self.transfer = how,
            Cmd::AutoCopy => {
                self.toggle_copy(CopyView::Editors, &panes, [panes[0].grid, panes[1].grid]);
            }
            Cmd::Between(step) => self.step(side, step, view, &mut panes),
            // The side copied from chooses what: its selection, or what is under its cursor.
            Cmd::Copy(what, into) => {
                let from = 1 - into.min(1);
                self.copy(from, false, what, view, &mut panes, tools);
            }
        }
        // The command lined the windows up itself: nothing to follow next.
        self.seen = [Seen::of(panes[0].grid, panes[0].plot), Seen::of(panes[1].grid, panes[1].plot)];
    }

    /// Jump both windows to a difference between the files.
    fn step(&mut self, side: usize, step: DiffStep, view: CopyView, panes: &mut [Pane; 2]) {
        self.read_view(view, panes);
        let Some(between) = &self.between else { return };
        let diffs = between.diffs[side].clone();
        let n = diffs.len();
        let (cursor, w) = (panes[side].grid.cursor, panes[side].grid.view.mode.width());
        let found = match step {
            DiffStep::First => (n > 0).then_some(0),
            DiffStep::Last => n.checked_sub(1),
            DiffStep::Next => diffs.next(cursor + w - 1),
            DiffStep::Prev => diffs.prev(cursor),
        };
        match found {
            Some(i) => {
                let run = diffs.runs()[i].clone();
                panes[side].grid.jump(run.start);
                let there = run.start as i64 + self.shift(side);
                if self.connect && there >= 0 {
                    panes[1 - side].grid.jump(there as usize);
                }
                self.note = Some(format!(
                    "difference {} of {n}: {} byte{} at {:08X} here, {:08X} in {}",
                    i + 1,
                    run.len(),
                    if run.len() == 1 { "" } else { "s" },
                    run.start,
                    there.max(0),
                    panes[1 - side].title
                ));
                if self.connect {
                    self.follow_from(side, panes);
                }
            }
            None if n == 0 => self.note = Some("the two files do not differ at this offset".into()),
            None => {
                self.note = Some(format!("no {} difference between the files", if step == DiffStep::Next { "later" } else { "earlier" }))
            }
        }
    }

    /// Window-local grids borrow the same project definitions and Original
    /// as the main views. Reuse them while their project and pack are stable.
    pub fn bind_copy(&mut self, projects: [&Project; 2], need_definitions: bool) {
        self.separate = projects[0].root() != projects[1].root();
        let locations = std::array::from_fn(|i| Location::new(projects[i], self.elements[i]));
        if self.locations.as_ref() != Some(&locations) {
            self.definitions = None;
            self.definition_keys = None;
            self.locations = Some(locations);
        }
        if need_definitions && !self.definition_keys.as_ref().is_some_and(|keys| (0..2).all(|i| keys[i].matches(projects[i], None))) {
            self.definitions = Some(std::array::from_fn(|i| side_input(projects[i], self.elements[i], Arc::default())));
            self.definition_keys = Some(projects.map(|p| SideKey::capture(p, None)));
        }
    }

    /// Copy from `from` to the other window. The source chooses the bytes:
    /// its selection (at the offset); else the map under its cursor that the
    /// maps view found in the other project with the same structure (wherever
    /// it was found); else the run of differences under its cursor.
    fn copy(&mut self, from: usize, automatic: bool, what: CopyWhat, view: CopyView, panes: &mut [Pane; 2], tools: Option<&Tools>) {
        let previous = self.raw_review.take();
        let to = 1 - from;
        if !panes[to].writable {
            self.note = Some(format!("{} is read-only, so nothing can be copied into it.", panes[to].title));
            return;
        }
        self.read_view(view, panes);
        let Some(between) = &self.between else { return };
        // The ranges, in the source's positions, each with the shift to the other file.
        let at_offset = self.shift(from);
        let g = &panes[from].grid;
        let (cursor, w) = (g.cursor, g.view.mode.width());
        let wants = |w: CopyWhat| what == CopyWhat::Auto || what == w;
        let storage = match self.locations.as_ref().or_else(|| tools.map(|t| &t.locations)) {
            Some(roots) => match protection::read(roots, &self.registry) {
                Ok(ranges) => ranges,
                Err(e) => {
                    self.note = Some(e);
                    return;
                }
            },
            None => Storage::default(), // stand-alone grids without a project
        };
        let chosen: Vec<(std::ops::Range<usize>, i64)> = if wants(CopyWhat::Selection) && g.has_selection() {
            g.full_selection().ranges(&g.layout()).into_iter().map(|r| (r, at_offset)).collect()
        } else if wants(CopyWhat::Map)
            && let Some(result) = self.map_copy(from, panes, tools, &storage, &TransferSettings::default())
        {
            self.note = Some(result.map(|carried| self.carried(carried).0).unwrap_or_else(|e| format!("Map copy stopped. {e}")));
            return;
        } else if wants(CopyWhat::Difference) {
            let diffs = &between.diffs[from];
            (cursor..cursor + w).find_map(|o| diffs.index_at(o)).map(|i| vec![(diffs.runs()[i].clone(), at_offset)]).unwrap_or_default()
        } else {
            Vec::new()
        };
        if chosen.is_empty() {
            self.note = Some(match what {
                CopyWhat::Auto => {
                    "Nothing to copy: select bytes, or put the cursor on a matched map or a difference between the files".to_string()
                }
                CopyWhat::Selection => format!("Nothing to copy: select the cells of {} first", panes[from].title),
                CopyWhat::Map => format!("Nothing to copy: put the cursor in a map of {} first", panes[from].title),
                CopyWhat::Difference => {
                    format!("Nothing to copy: put the cursor of {} on a difference between the files", panes[from].title)
                }
                CopyWhat::MapInfo | CopyWhat::Notes => "A map's text and the notes are copied between two projects".to_string(),
            });
            return;
        }
        let how = self.transfer;
        if how != Transfer::Absolute
            && let Err(reason) = check_relative_ranges(panes[from].grid, panes[to].grid, &chosen)
        {
            self.note = Some(format!("Nothing copied. {reason}"));
            return;
        }
        let source = self.bytes[from].clone();
        let cells = (panes[from].grid.view.mode, panes[from].grid.view.signed);
        let original: Vec<u8> = if how == Transfer::Absolute { Vec::new() } else { panes[from].grid.image.baseline().to_vec() };
        let (mut clamped, mut refused) = (0, 0);
        let at = std::array::from_fn(|i| Some((panes[i].grid.session, panes[i].grid.image.revision())));
        let target = &mut *panes[to].grid;
        let mut patches = Vec::new();
        let mut overlap = 0;
        let (mut bytes, mut first) = (0, None);
        let mut edited = false;
        let mut example = None;
        for (r, shift) in &chosen {
            let (src, dst) = (r.start as i64, r.start as i64 + shift);
            // Keep to the bytes both files have.
            let skip = (-src).max(-dst).max(0);
            let n = (r.len() as i64 - skip).min(source.len() as i64 - (src + skip)).min(target.image.len() as i64 - (dst + skip));
            if n <= 0 {
                continue;
            }
            let (src, s, n) = ((src + skip) as usize, (dst + skip) as usize, n as usize);
            overlap += n;
            let e = s + n;
            if protection::hit(&storage[from], src..src + n) || protection::hit(&storage[to], s..e) {
                self.note = Some(protection::REFUSAL.into());
                return;
            }
            let before = &target.image.data()[s..e];
            let carried;
            let after: &[u8] = if how == Transfer::Absolute {
                &source[src..src + n]
            } else {
                let (v, c, z) = match carry(how, cells, &source[src..src + n], &original[src..src + n], before) {
                    Ok(values) => values,
                    Err(at) => {
                        self.note =
                            Some(format!("Nothing copied. Non-finite input or result at source 0x{:X}, target 0x{:X}.", src + at, s + at));
                        return;
                    }
                };
                clamped += c;
                refused += z;
                carried = v;
                &carried
            };
            if before != after {
                if how != Transfer::Absolute {
                    let width = cells.0.width();
                    for (i, (old, new)) in before.chunks_exact(width).zip(after.chunks_exact(width)).enumerate() {
                        if old == new {
                            continue;
                        }
                        let at = s + i * width;
                        let base = target.image.baseline().get(at..at + width);
                        let changed = base != Some(old);
                        if example.is_none() || (changed && !edited) {
                            let value = |b: &[u8]| cells.0.number(raw_cell(cells.0, b), cells.1);
                            let saved = base.map(|b| value(b).to_string()).unwrap_or_else(|| "unavailable".into());
                            example = Some(format!("0x{at:X} · baseline {saved} · current {} → {}", value(old), value(new)));
                        }
                        edited |= changed;
                        if edited {
                            break;
                        }
                    }
                }
                bytes += before.iter().zip(after).filter(|(x, y)| x != y).count();
                first.get_or_insert(s);
                patches.push(Patch { offset: s, before: before.to_vec(), after: after.to_vec() });
            }
        }
        let requested: usize = chosen.iter().map(|(r, _)| r.len()).sum();
        if overlap == 0 {
            self.note = Some(format!("Nothing copied. The selected bytes do not overlap {} at this offset.", panes[to].title));
            return;
        }
        let partial = overlap < requested;
        if patches.is_empty() {
            let what = "those bytes";
            self.note = Some(match how {
                Transfer::Absolute if partial => format!("Only {overlap} of {requested} bytes fit. The overlapping bytes already match."),
                Transfer::Absolute => format!("{} already holds {what}", panes[to].title),
                _ if refused > 0 => {
                    format!("Nothing to carry over: {} holds 0 in its original there, so there is no percentage", panes[from].title)
                }
                _ => format!("Nothing to carry over: {} has not changed {what} against its original", panes[from].title),
            });
            return;
        }
        let as_what = match how {
            Transfer::Absolute => "",
            Transfer::Difference => " as a difference against current target bytes",
            Transfer::Percent => " as a percentage against current target bytes",
        };
        let mut label = format!(
            "copy {bytes} raw byte{}{as_what} from {} at {:X}",
            if bytes == 1 { "" } else { "s" },
            panes[from].title,
            first.unwrap_or(0)
        );
        if clamped > 0 {
            label.push_str(&format!(" ({clamped} cell{} held at the limit)", if clamped == 1 { "" } else { "s" }));
        }
        if refused > 0 {
            label.push_str(&format!(" ({refused} left: 0 in the original, so no percentage)"));
        }
        let preview = if partial {
            label.push_str(&format!(" ({overlap} of {requested} bytes fit)"));
            Some(format!("Only {overlap} of {requested} bytes fit in {}. Repeat Copy to copy just those bytes.", panes[to].title))
        } else {
            example
                .as_ref()
                .filter(|_| edited || clamped > 0 || refused > 0)
                .map(|example| format!("Raw preview · {example}. Repeat Copy to apply. Deltas accumulate. {label}"))
        };
        if let Some(message) = preview {
            let review = RawReview { from, what, how, cells, at, ranges: chosen, message };
            if automatic || previous.as_ref() != Some(&review) || self.note.as_ref() != Some(&review.message) {
                self.note = Some(review.message.clone());
                self.raw_review = Some(review);
                return;
            }
        }
        if let Some(example) = example {
            label.push_str(&format!(" · {example}"));
        }
        let proposal = Proposal { label: label.clone(), patches, cells: bytes, clamped, merge_key: None };
        match held::commit(to, target, &panes[to].title, proposal) {
            held::Outcome::Done => {}
            held::Outcome::Held(held) => return self.hold(held),
            held::Outcome::Refused(why) => {
                self.note = Some(why);
                return;
            }
        }
        target.note = Some(label.clone());
        self.note = Some(format!("{}: {label}", panes[to].title));
    }
}

/// The generation covers all definition edits, including conversions, axes
/// and write permissions. Generations are local to an open project.
#[derive(Clone, Debug, PartialEq, Eq)]
struct SideKey {
    project: String,
    original: String,
    session: Option<ImageSession>,
    generation: u64,
    writable: bool,
}

impl SideKey {
    fn capture(p: &Project, session: Option<ImageSession>) -> Self {
        Self {
            project: p.manifest().project_id.clone(),
            original: p.versions().original_version_id.clone(),
            session,
            generation: p.pack_generation(),
            writable: p.is_writable(),
        }
    }

    fn matches(&self, p: &Project, session: Option<ImageSession>) -> bool {
        self.project == p.manifest().project_id
            && self.original == p.versions().original_version_id
            && self.session == session
            && self.generation == p.pack_generation()
            && self.writable == p.is_writable()
    }
}

fn side_input(project: &Project, element: usize, bytes: Arc<Vec<u8>>) -> SideInput {
    let (maps, pack_ids) = crate::compare::maps::enabled_maps_and_packs_for(project, element);
    SideInput {
        title: project.manifest().name.clone(),
        element_id: project.manifest().elements[element].element_id.clone(),
        pack_ids: Arc::new(pack_ids),
        pack_names: Arc::new(project.pack_list().map(|(p, _)| (p.pack_id.clone(), p.name.clone())).collect()),
        maps: Arc::new(maps),
        bytes,
        reference: project.original(element).map(|o| Arc::new(o.to_vec())),
        reference_name: "Original".into(),
        reference_is_other_side: false,
        read_only: !project.is_writable(),
    }
}

/// The maps view of a linked comparison and its Import changes assistant.
pub struct Tools {
    /// The side of the link whose maps are listed (side A of the maps view).
    /// The other one is side B: Import changes writes into it.
    pub home: usize,
    pub maps: CompareMaps,
    pub import: ImportChanges,
    // The reviewed destinations are copies. A new pairing must be sent again
    // even when neither image nor its pack changed.
    import_revision: Option<u64>,
    key: [SideKey; 2],
    prepared_at: [Option<(ImageSession, u64)>; 2],
    excluded: Option<((usize, usize, i64, usize), Vec<Excluded>)>,
    locations: [Location; 2],
    storage: Option<(Instant, Result<Storage, String>)>,
    map_effects: Vec<crate::compare::maps::Effect>,
    import_effects: Vec<crate::compare::import_changes::Effect>,
    /// An import waiting for the checksum coverage review.
    held: Option<held::Held>,
}

/// A report for the caller to keep in side B's project.
pub struct Report {
    pub file_name: String,
    pub text: String,
}

impl Tools {
    fn key(link: &Link, projects: [&Project; 2]) -> [SideKey; 2] {
        std::array::from_fn(|i| SideKey::capture(projects[i], link.read_at[i].map(|at| at.0)))
    }

    /// The maps view, opened from `home`'s window. `projects` are the link's two, in its order.
    pub fn open(link: &Link, home: usize, projects: [&Project; 2]) -> Tools {
        let sides = Sides {
            a: side_input(projects[home], link.elements[home], link.bytes[home].clone()),
            b: side_input(projects[1 - home], link.elements[1 - home], link.bytes[1 - home].clone()),
        };
        let maps = CompareMaps::open(sides, compare::Alignment { offset: link.shift(home) });
        Tools {
            home,
            maps,
            import: ImportChanges::default(),
            import_revision: None,
            key: Self::key(link, projects),
            prepared_at: link.read_at,
            excluded: None,
            locations: std::array::from_fn(|i| Location::new(projects[i], link.elements[i])),
            storage: None,
            map_effects: Vec::new(),
            import_effects: Vec::new(),
            held: None,
        }
    }

    /// Called both before drawing and immediately before admitting writes.
    /// Another viewport can edit a pack in between these two calls.
    pub fn refresh_projects(&mut self, link: &Link, projects: [&Project; 2]) {
        if (0..2).all(|i| self.key[i].matches(projects[i], link.read_at[i].map(|at| at.0))) {
            self.map_effects.retain(|effect| {
                if let crate::compare::maps::Effect::Write(write) = effect {
                    let i = if write.to == Which::A { self.home } else { 1 - self.home };
                    if !write.matches(projects[i]) {
                        self.maps.note = Some("The destination map changed or is ambiguous. Review the comparison again.".into());
                        return false;
                    }
                }
                true
            });
            return;
        }
        self.key = Self::key(link, projects);
        self.locations = std::array::from_fn(|i| Location::new(projects[i], link.elements[i]));
        self.storage = None;
        self.maps.set_sides(Sides {
            a: side_input(projects[self.home], link.elements[self.home], link.bytes[self.home].clone()),
            b: side_input(projects[1 - self.home], link.elements[1 - self.home], link.bytes[1 - self.home].clone()),
        });
        self.excluded = None;
        self.map_effects.clear();
        self.import_effects.clear();
        self.import_revision = None;
        self.import.invalidate_maps();
    }

    fn discard_stale_import(&mut self, link: &Link) {
        if self
            .import_revision
            .is_some_and(|revision| revision != self.maps.pairing_revision || self.maps.alignment().offset != link.shift(self.home))
        {
            self.import_revision = None;
            self.import.invalidate_maps();
            self.import_effects.retain(|e| !matches!(e, crate::compare::import_changes::Effect::Apply { .. }));
        }
    }

    /// Before the windows are drawn: the offset, the bytes and the map lists
    /// as they are now.
    pub fn prepare(&mut self, link: &Link, projects: [&Project; 2], colours: &Colours) {
        self.refresh_projects(link, projects);
        self.prepared_at = link.read_at;
        let (home, other) = (self.home, 1 - self.home);
        let offset = link.shift(home);
        self.maps.higher = colours.higher;
        self.maps.lower = colours.lower;
        self.maps.set_alignment(compare::Alignment { offset });
        self.maps.set_bytes(Which::A, link.bytes[home].clone());
        self.maps.set_bytes(Which::B, link.bytes[other].clone());
        self.discard_stale_import(link);
        if !self.import.open {
            self.storage = None;
            return;
        }
        // Import changes works on the sides as the maps view holds them.
        let sides = self.maps.sides();
        let ckey = (Arc::as_ptr(&sides.a.maps) as usize, Arc::as_ptr(&sides.b.maps) as usize, offset, sides.b.bytes.len());
        if self.excluded.as_ref().is_none_or(|(k, _)| *k != ckey) {
            self.excluded =
                Some((ckey, crate::compare::import_changes::checksum_ranges(&sides.a.maps, &sides.b.maps, offset, sides.b.bytes.len())));
        }
        let excluded = self.excluded.as_ref().map(|(_, v)| v.clone()).unwrap_or_default();
        // Keep file I/O off the render path between refreshes. Apply always
        // re-reads the configuration and refuses a stale preview.
        if self.storage.as_ref().is_none_or(|(at, _)| at.elapsed() >= Duration::from_secs(2)) {
            self.storage = Some((Instant::now(), protection::read(&self.locations, &link.registry)));
        }
        let mut inputs = crate::compare::import_changes::Inputs::from_sides(sides, offset, excluded);
        if let Some((_, storage)) = &self.storage {
            inputs.storage = storage.clone().map(|ranges| [ranges[home].clone(), ranges[other].clone()]);
        }
        self.import.set_inputs(inputs);
        // The other project is open in its own window: there is nothing to unlock.
        self.import.can_unlock = false;
    }

    /// Read the checksum storage again in the next frame, as if the list had
    /// been kept for its two seconds (tests).
    #[cfg(test)]
    pub fn expire_storage(&mut self) {
        self.storage = None;
    }

    /// Draw both, in the window that asked for them.
    pub fn show(&mut self, ctx: &egui::Context) {
        let effects = self.maps.show(ctx);
        self.map_effects.extend(effects);
        if self.import.open {
            let effects = self.import.show(ctx);
            self.import_effects.extend(effects);
        }
    }

    /// After the windows were drawn: carry out what the two asked for. Every
    /// write is one undo step in the receiving window's own history. Returns
    /// the reports to keep in side B's project.
    pub fn apply(&mut self, link: &mut Link, mut panes: [Pane; 2]) -> Vec<Report> {
        let (home, other) = (self.home, 1 - self.home);
        let mut reports = Vec::new();
        if let Some(answer) = self.held.as_ref().and_then(|held| held.answered(&panes)) {
            self.held = None;
            self.import.answered(answer);
        }
        let prepared_at = self.prepared_at;
        let unchanged = |panes: &[Pane; 2]| (0..2).all(|i| prepared_at[i] == Some((panes[i].grid.session, panes[i].grid.image.revision())));
        for effect in std::mem::take(&mut self.map_effects) {
            match effect {
                crate::compare::maps::Effect::Write(w) => {
                    if !unchanged(&panes) {
                        link.note = Some("The comparison changed. Review the map again before copying.".into());
                        continue;
                    }
                    let to = if w.to == Which::A { home } else { other };
                    let p = &mut panes[to];
                    if !p.writable {
                        link.note = Some(format!("{} is read-only, so nothing can be written to it.", p.title));
                        continue;
                    }
                    match protection::read(&self.locations, &link.registry) {
                        Err(e) => {
                            link.note = Some(e);
                            continue;
                        }
                        Ok(ranges) if w.touches(&ranges[1 - to], &ranges[to]) => {
                            link.note = Some(protection::REFUSAL.into());
                            continue;
                        }
                        Ok(_) => {}
                    }
                    match w.proposal(&p.grid.image) {
                        Ok(proposal) => {
                            let label = proposal.label.clone();
                            match held::commit(to, p.grid, &p.title, proposal) {
                                held::Outcome::Done => {}
                                held::Outcome::Held(held) => {
                                    link.hold(held);
                                    continue;
                                }
                                held::Outcome::Refused(why) => {
                                    link.note = Some(why);
                                    continue;
                                }
                            }
                            p.grid.note = Some(label.clone());
                            link.note = Some(format!("{}: {label}", p.title));
                        }
                        Err(e) => link.note = Some(e),
                    }
                }
                crate::compare::maps::Effect::Import(maps, revision) => {
                    // A queued Apply still belongs to the previous preview.
                    self.import_effects.retain(|e| !matches!(e, crate::compare::import_changes::Effect::Apply { .. }));
                    self.import_revision = Some(revision);
                    self.import.start(maps);
                }
                crate::compare::maps::Effect::Alignment(al) => {
                    link.set_offset(if home == 0 { al.offset } else { -al.offset }, home, &mut panes)
                }
            }
        }
        // The toolbar or the maps window may have changed the target while
        // drawing this frame, after prepare() accepted the preview.
        self.discard_stale_import(link);
        for effect in std::mem::take(&mut self.import_effects) {
            match effect {
                crate::compare::import_changes::Effect::Apply { proposal, plan } => {
                    if !self.import.is_current(plan) {
                        self.import.refuse(crate::compare::import_changes::REBUILT.into());
                        continue;
                    }
                    if !unchanged(&panes) {
                        self.import.refuse("The comparison changed. Review the preview again before applying.".into());
                        continue;
                    }
                    let p = &mut panes[other];
                    if !p.writable {
                        self.import.refuse(format!("{} is read-only, so nothing can be written to it.", p.title));
                        continue;
                    }
                    let storage = protection::read(&self.locations, &link.registry);
                    if storage.is_err() || self.storage.as_ref().is_none_or(|(_, preview)| *preview != storage) {
                        self.storage = None;
                        self.import.refuse(storage.err().unwrap_or_else(|| "Checksum storage changed. Review the preview again.".into()));
                        continue;
                    }
                    // Bound to B as previewed: every byte it replaces must still be there.
                    let data = p.grid.image.data();
                    if proposal.patches.iter().any(|x| data.get(x.offset..x.offset + x.before.len()) != Some(&x.before[..])) {
                        self.import.refuse(format!("{} changed since the preview was made. Look at the preview again and apply.", p.title));
                        continue;
                    }
                    let label = proposal.label.clone();
                    match held::commit(other, p.grid, &p.title, proposal) {
                        held::Outcome::Done => {}
                        held::Outcome::Held(held) => {
                            self.import.hold(&held.after(p.grid.image.data()), held.note.clone());
                            self.held = Some(held.clone());
                            link.hold(held);
                            continue;
                        }
                        held::Outcome::Refused(why) => {
                            link.note = Some(why.clone());
                            self.import.refuse(why);
                            continue;
                        }
                    }
                    p.grid.note = Some(label.clone());
                    link.note = Some(format!("{}: {label}", p.title));
                    self.import.applied(p.grid.image.data());
                }
                crate::compare::import_changes::Effect::Unlock => {}
                crate::compare::import_changes::Effect::SaveReport { file_name, text } => reports.push(Report { file_name, text }),
            }
        }
        link.seen = [Seen::of(panes[0].grid, panes[0].plot), Seen::of(panes[1].grid, panes[1].plot)];
        reports
    }

    /// The smallest map under `side`'s cursor that the maps view found in the
    /// other project with the same structure: its bytes in `side`, the shift
    /// to the other side, and its name.
    pub fn map_under(&self, side: usize, cursor: usize, width: usize) -> Option<(std::ops::Range<usize>, i64, String)> {
        self.resolved_map(side, cursor, width, false)
    }

    fn resolved_map(&self, side: usize, cursor: usize, width: usize, by_name: bool) -> Option<(std::ops::Range<usize>, i64, String)> {
        let a_maps = &self.maps.sides().a.maps;
        let mut matches = self.maps.rows().iter().filter(|r| r.comparable()).filter_map(|r| {
            let am = a_maps.get(r.row.a)?;
            if by_name && !r.picked && !matches!(r.row.how, compare::How::ById | compare::How::ByName | compare::How::BySymbol) {
                return None;
            }
            let b = r.row.b?;
            let delta = b.address as i64 - am.address as i64;
            let (definition, start, shift) = if side == self.home {
                (am, am.address as usize, delta)
            } else {
                let bm = b.map.and_then(|i| self.maps.sides().b.maps.get(i)).unwrap_or(am);
                (bm, b.address as usize, -delta)
            };
            let range = start..start.checked_add(definition.extent().len())?;
            if range.start >= cursor.saturating_add(width.max(1)) || cursor >= range.end {
                return None;
            }
            let at = (definition.address as usize).checked_add(cursor.saturating_sub(start))?;
            definition.contains_cell_byte(at).then(|| (range, shift, am.name.clone()))
        });
        let only = matches.next()?;
        matches.next().is_none().then_some(only)
    }
}

/// The smallest map under a view's cursor: its values' bytes, its name and its ID.
fn map_at(grid: &HexGrid) -> Option<(std::ops::Range<usize>, String, String)> {
    let cursor = grid.cursor;
    grid.map_labels
        .iter()
        .filter(|l| l.contains(cursor))
        .min_by_key(|l| l.range.len())
        .map(|l| (l.range.clone(), l.text.clone(), l.map_id.clone()))
}

/// What is selected in a hex view, as byte ranges.
fn selected(grid: &HexGrid) -> Vec<std::ops::Range<usize>> {
    if grid.has_selection() { grid.full_selection().ranges(&grid.layout()) } else { Vec::new() }
}

/// A byte difference can straddle two displayed words, even when its length
/// is exactly one word. Check the entire selection before carrying any cells.
/// Absolute copies are byte operations and may still clip to the common range.
fn check_relative_ranges(source: &HexGrid, target: &HexGrid, ranges: &[(std::ops::Range<usize>, i64)]) -> Result<(), &'static str> {
    let mode = source.view.mode;
    if mode != target.view.mode || (!mode.is_float() && source.view.signed != target.view.signed) {
        return Err("For Difference or Percent, match the cell width, byte order and number type in both views.");
    }
    for (range, shift) in ranges {
        if range.end > source.image.len() || source.align(range.start) != range.start || !range.len().is_multiple_of(mode.width()) {
            return Err("The source range cuts through a cell. Select whole cells and use Copy selection.");
        }
        let start = shift.checked_add(range.start as i64).and_then(|at| usize::try_from(at).ok());
        let Some(start) = start.filter(|&at| range.len() <= target.image.len().saturating_sub(at)) else {
            return Err("The range extends outside the target. Adjust the offset or select fewer cells.");
        };
        if target.align(start) != start {
            return Err("The target range cuts through a cell. Align the offset with the target's cell boundaries.");
        }
    }
    Ok(())
}

/// One raw cell from its bytes.
fn raw_cell(mode: le_core::DataMode, b: &[u8]) -> u32 {
    match (b.len(), mode.is_hilo()) {
        (1, _) => b[0] as u32,
        (2, true) => u16::from_be_bytes([b[0], b[1]]) as u32,
        (2, false) => u16::from_le_bytes([b[0], b[1]]) as u32,
        (_, true) => u32::from_be_bytes([b[0], b[1], b[2], b[3]]),
        (_, false) => u32::from_le_bytes([b[0], b[1], b[2], b[3]]),
    }
}

/// Carry the source's change against its grid baseline onto the current target
/// using whole cells checked by `check_relative_ranges`. Count clipped cells
/// and zero denominators for the preview.
fn carry(
    how: Transfer,
    (mode, signed): (le_core::DataMode, bool),
    source: &[u8],
    original: &[u8],
    target: &[u8],
) -> Result<(Vec<u8>, usize, usize), usize> {
    let mut out = target.to_vec();
    let mode_of = match how {
        Transfer::Percent => le_core::transfer::Mode::Percent,
        _ => le_core::transfer::Mode::Difference,
    };
    let w = mode.width();
    let (mut clamped, mut refused) = (0, 0);
    for at in (0..source.len()).step_by(w) {
        let cell = at..at + w;
        if source[cell.clone()] == original[cell.clone()] {
            continue;
        }
        let number = |b: &[u8]| mode.number(raw_cell(mode, b), signed);
        let [base, edited, dest] = [original, source, target].map(|b| number(&b[cell.clone()]));
        if ![base, edited, dest].into_iter().all(f64::is_finite) {
            return Err(at);
        }
        let Ok(value) = le_core::transfer::transfer_value(mode_of, base, edited, dest) else {
            refused += 1;
            continue;
        };
        let raw = if mode.is_float() {
            let value = value as f32;
            if !value.is_finite() {
                return Err(at);
            }
            value.to_bits()
        } else {
            let (lo, hi) = mode.int_range(signed);
            let rounded = value.round();
            if rounded < lo as f64 || rounded > hi as f64 {
                clamped += 1;
            }
            (rounded.clamp(lo as f64, hi as f64) as i64) as u32
        };
        mode.encode(raw, &mut out[cell]);
    }
    Ok((out, clamped, refused))
}

fn hovered_side(panes: &[Pane; 2]) -> Option<usize> {
    panes.iter().position(|p| p.hovered)
}

/// Take the link's colours, ticks and curve off a window that is no longer linked.
pub fn clear(grid: &mut HexGrid, plot: &mut Plot2D) {
    grid.cell_tint = None;
    grid.extra_ticks = None;
    plot.other = None;
}

#[cfg(test)]
mod tests;
