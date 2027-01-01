//! The virtualised hex grid (SPEC3 HEX-1…HEX-11, spike subset).
//!
//! Only the visible rows are painted. Scrolling is tracked in f64 pixels by the
//! grid itself, not by an egui `ScrollArea`, so a 64 MiB image (millions of
//! rows) keeps sub-pixel precision.

use eframe::egui::{Align2, Color32, Event, FontId, Key, Pos2, Rect, Sense, Stroke, StrokeKind, Ui, Vec2};
use le_core::diff::Diffs;
use le_core::edit::{self, Op, Proposal, Source};
use le_core::overview::{self, Class};
use le_core::selection::{self, Block, Change, Layout, Selection};
use le_core::view::{DataView, Show};
use le_core::{DataMode, Image};

pub use self::bookmarks::BookmarkMark;
pub use self::clipboard::PastePlan;
pub(crate) use self::figures::Figures;
use self::marks::{MARKER_COLOUR, NOTE_COLOUR, mark_menu};
pub use self::marks::{MarkAsk, Marks, NoteMark};
pub use self::paint::class_colour;
pub use self::shading::HexShading;
use crate::clip::{self, ClipFormat, Pasted};
use crate::nav::{Bookmarks, History};
use le_core::address::AddressMap;

/// Bookmarks with a label: stepping through them, and their marks on cells and on the overview bar.
mod bookmarks;
/// Copy and paste of cells as text.
mod clipboard;
/// The selection and the cursor.
mod cursor;
/// Edits made in the grid: previewing, committing, undo and redo.
mod editing;
/// The selection's minimum, maximum, mean and sum.
mod figures;
/// Going to an address: jumping, history, bookmarks, and stepping through maps, hits and differences.
mod goto;
/// Keyboard handling for the grid and its marks.
mod keys;
/// Whole maps moved with the mouse.
pub(crate) mod map_drag;
/// Notes and markers on cells: their data, menu and stepping.
mod marks;
/// Drawing the grid: the rows, the selection, the overview strip and the context menu.
mod paint;
/// Difference steps against the Original only, and the reference pause.
mod reference;
/// The shading switches, and what they do to a cell.
mod shading;
/// One view of the file, kept apart from the grid: the split view's other pane.
pub(crate) mod views;

const FONT_SIZE: f32 = 14.0;
/// Zoom limits and the step per wheel notch or button press.
pub const ZOOM_MIN: f32 = 0.5;
pub const ZOOM_MAX: f32 = 2.5;
pub const ZOOM_STEP: f32 = 1.1;
/// Space between cells, in character widths.
const CELL_GAP: f32 = 0.5;
const ADDR_DIGITS: usize = 8;
/// Wide enough to show the overview colours and difference ticks.
const SCROLLBAR_W: f32 = 18.0;
const MIN_COLUMNS: usize = 1;
const MAX_COLUMNS: usize = 64;
/// `Ctrl+PgUp`/`Ctrl+PgDn` move this far (WinOLS default).
pub const BLOCK: usize = 0x8000;
/// `Z` and new views use this many columns.
pub const DEFAULT_COLUMNS: usize = 16;

/// Selection commands the app carries out, because they need a file dialog.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Request {
    SaveSelection,
    LoadSelection,
    /// Open the change dialog on this operation.
    Change(ChangeTab),
    /// Show or hide the differences list (`U`).
    Differences,
    /// Open the find window (`Ctrl+F`).
    Find,
    /// Open the find window on the selected cells (`Ctrl+Alt+F`).
    FindSelection,
    /// Define a map from the selection (`K`, as in WinOLS).
    DefineMap,
    /// Look at the selected bytes as a table and graphs.
    PreviewSelection,
    /// Something done to the map whose values are at this offset (right-click menu).
    Map(MapCmd, usize),
    /// Move an edge of the map whose values were `from..`: its values are now `start..end`.
    MapResize {
        from: usize,
        start: usize,
        end: usize,
    },
}

/// Moving one edge of a map with the mouse ("Drag start", "Drag end").
#[derive(Clone, Debug, PartialEq)]
pub struct EdgeDrag {
    /// The start moves (the end stays), or the end moves.
    pub start: bool,
    /// The map's values as they are.
    pub from: std::ops::Range<usize>,
    /// The edge moves in whole map rows (a curve: whole cells).
    pub step: usize,
    /// Where the values would be if the button were released now.
    pub proposed: std::ops::Range<usize>,
}

impl EdgeDrag {
    /// Put the moving edge at the cell at `at` (`width` bytes): the start on it, or the
    /// end just after it, in whole steps, and never less than one step long.
    pub fn follow(&mut self, at: usize, width: usize) {
        let step = self.step.max(1);
        // A map with spare bytes between its lines ends at its last value, so it
        // is that much shorter than a whole number of steps.
        let gap = step - (self.from.len().saturating_sub(1) % step + 1);
        let steps = |bytes: usize| ((bytes + gap) as f64 / step as f64).round().max(1.0) as usize;
        self.proposed = if self.start {
            let end = self.from.end;
            end.saturating_sub(steps(end.saturating_sub(at)) * step - gap)..end
        } else {
            let start = self.from.start;
            start..start + steps((at + width).saturating_sub(start)) * step - gap
        };
    }
}

/// What the hex view's right-click menu asks of a map.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MapCmd {
    Open,
    /// Lay the hex view out as the map: its width, columns, factor and start.
    ShowAsMap,
    Properties,
    Delete,
    /// A potential map: confirm it (it is a map) or dismiss it (it is not).
    Confirm,
    Dismiss,
}

/// A map's name, drawn on the hex view where its values start (as WinOLS does).
#[derive(Clone, Debug, PartialEq)]
pub struct MapLabel {
    /// Its values' bytes.
    pub range: std::ops::Range<usize>,
    /// Physical cell layout for strided maps. Contiguous maps need only the range.
    pub layout: Option<le_core::maps::CellLayout>,
    /// Stored axis values for this map only, in address order.
    pub axes: Vec<(std::ops::Range<usize>, &'static str)>,
    pub text: String,
    pub pack_id: String,
    pub map_id: String,
    /// Bytes an edge moves by when dragged: one map row (a curve: one cell).
    pub step: usize,
    /// Found by a detector and not yet checked (`F` / `Shift+F` step through these).
    pub potential: bool,
}

impl MapLabel {
    /// The map's name: the label's text up to its size.
    pub(crate) fn name(&self) -> &str {
        self.text.split("  ").next().unwrap_or(&self.text)
    }

    pub(crate) fn contains(&self, offset: usize) -> bool {
        self.range.contains(&offset) && self.layout.is_none_or(|layout| layout.contains(offset))
    }
}

/// Steps through differences (`E`/`V`/`N`/`L`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DiffStep {
    First,
    Prev,
    Next,
    Last,
}

/// The operations the change dialog offers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChangeTab {
    Set,
    Add,
    Percent,
    Round,
    Limit,
    Shift,
}

/// What is drawn right of the cells (SPEC3 HEX-10).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RightPane {
    Ascii,
    /// One bar per cell, its height the cell's value.
    Bars,
    None,
}

pub struct HexGrid {
    /// Manifest index of the image this viewport owns, even while parked.
    pub(crate) element_index: usize,
    pub(crate) session: crate::app::document::ImageSession,
    /// The colours to paint with; the app sets them from the settings.
    pub colours: crate::theme::Colours,
    /// Which cells are shaded or faded; the app sets it from the settings.
    pub shading: HexShading,
    /// What the checksum blocks reach, while it is shown (empty otherwise).
    pub(crate) coverage: le_core::checksum::Reach,
    /// What `coverage` was worked out from.
    pub(crate) coverage_basis: Option<crate::checksum_ui::CoverageBasis>,
    /// How often `coverage` was worked out.
    #[cfg(test)]
    pub(crate) coverage_builds: usize,
    /// Maps defined in the open project: the bytes of each (values, then axes
    /// marked `true`), sorted by start. Shaded behind the cells and in the plot.
    pub map_bands: Vec<(std::ops::Range<usize>, bool)>,
    /// The bytes (values and axes) of potential maps, found by a detector and
    /// not yet checked, sorted by start: drawn in the potential colour with a
    /// dashed underline instead of the map colours.
    pub potential_bands: Vec<std::ops::Range<usize>>,
    /// The potential map `F` / `Shift+F` just went to (pack, map), for the map
    /// list to select; it takes it.
    pub picked_potential: Option<(String, String)>,
    /// A map window has the keyboard: the grid leaves keys alone.
    pub keys_elsewhere: bool,
    /// What a held peek key shows in place of `view.show`, for the next paint only.
    pub(crate) peek: Option<Show>,
    /// What the last paint showed.
    #[cfg(test)]
    pub(crate) painted_show: Show,
    /// Text size of the hex view, 1.0 = normal. Ctrl+wheel or Alt+wheel changes it.
    pub zoom: f32,
    /// The map being defined or changed in the properties dialog: its bytes and
    /// the bytes of one of its rows (so each row's start can be marked).
    pub map_preview: Option<(std::ops::Range<usize>, usize)>,
    /// The enabled maps' names, sorted by where their values start.
    pub map_labels: Vec<MapLabel>,
    pub(crate) source_packs: std::collections::HashSet<String>,
    /// Affects painting only. Hidden maps still support navigation and matching.
    pub map_locations: bool,
    /// Draw the maps' names over their first cells.
    pub map_names: bool,
    /// A line of the right-click menu that shows the cell in another window
    /// (`{}` is the address); `goto_other_at` is the cell it was chosen on.
    pub goto_other: Option<String>,
    pub goto_other_at: Option<usize>,
    /// The editor updates this for the shared hex and plot context menu.
    pub(crate) can_edit_maps: bool,
    /// The cell the right-click menu is open on.
    menu_at: usize,
    /// A click landed on a map's bytes: (pack ID, map ID), for the map list to pick.
    pub clicked_map: Option<(String, String)>,
    /// A map double-clicked in the view: open its window.
    pub opened_map: Option<(String, String)>,
    /// Height of the lane above each row's values that map names sit in
    /// (0 when no map is defined), from the last painted frame.
    tag_lane: f32,
    /// The cell and time of the last plain click, to tell a double-click.
    last_click: Option<(usize, f64)>,
    /// A map edge following the mouse, until a click puts it there (Esc: leave it).
    pub edge_drag: Option<EdgeDrag>,
    /// A whole map following the mouse, until it is dropped (Esc: leave it).
    pub map_drag: Option<map_drag::MapDrag>,
    /// A map was dropped somewhere else: the map list moves or copies its definition.
    pub moved_map: Option<map_drag::MapMove>,
    /// The map picked in the map list (pack ID, map ID): the one a drag takes
    /// when several maps lie on the same cells.
    pub picked_map: Option<(String, String)>,
    pub image: Image,
    /// Width, sign, base, factor and the display toggles (HEX-2).
    pub view: DataView,
    /// Cells per row.
    pub columns: usize,
    /// A byte offset that starts a row (`Ctrl+←/→`, `Ctrl+J`). Kept as an
    /// absolute offset so changing the column count keeps that byte at the left edge.
    pub origin: usize,
    pub right: RightPane,
    /// Bars scale to the cells on screen rather than the type's whole range.
    pub bars_dynamic: bool,
    /// The column divider is being dragged.
    dragging_divider: bool,
    divider_x: f32,
    /// Byte offset of the cursor cell.
    pub cursor: usize,
    /// Start of the block being drawn (drag or Shift+move); the cursor is its other corner.
    pub anchor: Option<usize>,
    /// The mode, finished blocks and explicit cells (HEX-6).
    pub sel: Selection,
    /// What was selected before the last clear, for `Ctrl+Shift+R`.
    last_sel: Option<Selection>,
    /// Rows picked by dragging in the address column: the row pressed, and
    /// what was selected before the press.
    addr_drag: Option<(usize, Selection)>,
    /// The next `Alt+Shift+D` selects these changes.
    next_change: Change,
    /// For the app: save or load the selection.
    pub request: Option<Request>,
    /// Cell count and bounds of the last selection asked about. A whole-file
    /// column is half a million ranges, too many to rebuild every frame.
    sel_summary: std::cell::RefCell<Option<cursor::SelectionSummary>>,
    sel_stats: std::cell::RefCell<Option<figures::Cached>>,
    /// Vertical scroll position in pixels.
    pub scroll_px: f64,
    /// Typing hex digits overwrites the cursor byte (8-bit mode only).
    pub editing: bool,
    nibble: u8,
    dragging_scrollbar: bool,
    /// A press started on a cell and the button is still down.
    selecting: bool,
    /// Row height and visible row count from the last painted frame.
    row_h: f32,
    view_h: f32,
    /// Left edge of the hex area, cell pitch and top edge from the last painted frame.
    hex_x: f32,
    cell_w: f32,
    half_gap: f32,
    view_top: f32,
    view_right: f32,
    hex8: Vec<String>,
    /// Logical edits awaiting project submission, in the order made.
    pub(crate) edits: Vec<edit::PendingEdit>,
    pub(crate) advanced: crate::maps_ui::AdvancedGuard,
    pub(crate) checksum_guard: Option<crate::checksum_ui::EditGuard>,
    pub(crate) coverage_review: Option<crate::checksum_ui::EditReview>,
    /// Every change, in order, for undo and redo (HEX-8).
    pub changes: edit::History,
    /// For `F9`.
    last_op: Option<(Op, Source)>,
    /// Changed runs against the baseline, and the image revision they were found at.
    diffs: Diffs,
    diffs_rev: Option<u64>,
    /// The difference steps stop only where the data differs from the Original; the app sets it from the settings.
    pub(crate) steps_original_only: bool,
    /// Changed runs against the Original, and the image revision they were found at.
    original_diffs: (Diffs, Option<u64>),
    /// What each 256-byte block looks like, worked out off the UI thread at the start.
    classes: Option<Vec<Class>>,
    /// The classes of the image before its last change, until the new ones are worked out.
    classes_before: Option<Vec<Class>>,
    classes_rx: Option<crate::app::background::Background<Vec<Class>>>,
    /// Overview bar colours, difference ticks and hit ticks per pixel row, and what they were made for.
    track_cache: Option<((usize, u64, bool, u64), Vec<Option<Class>>, Vec<bool>, Vec<bool>)>,
    /// Search hits: start offsets (ascending), bytes per hit, and a counter bumped when they change.
    hits: Vec<usize>,
    /// Exact byte selected by Find. The visible cursor stays on a whole cell.
    hit_offset: Option<usize>,
    pub hit_len: usize,
    hits_rev: u64,
    /// Working-image results expire with the bytes that produced them.
    hits_for: Option<u64>,
    /// Positions left by jumps, for back/forward and the go-to window.
    pub history: History,
    pub bookmarks: Bookmarks,
    /// One line for the status bar about the last navigation key, such as
    /// "bookmark 3 is not set".
    pub note: Option<String>,
    /// Shift+wheel turned less than a notch so far (touchpads send small steps).
    step_wheel: f32,
    /// Until this time the wheel is stepping values or zooming, not scrolling.
    wheel_until: f64,
    /// Show only the rows that hold these bytes (find's "result as view filter",
    /// or the rows with differences).
    row_filter: Option<RowFilter>,
    /// A background for a cell, given its offset and width, painted over the
    /// map shading and under the cursor and selection. The compare workspace
    /// colours differences with it; `None` everywhere else.
    pub cell_tint: Option<CellTint>,
    /// More difference ticks for the overview bar, beside the usual ones (the
    /// compare workspace: differences from the other side).
    pub extra_ticks: Option<ExtraTicks>,
    /// The other side's selection, lined up with this one (the compare
    /// workspace): byte ranges, sorted, drawn paler than a selection.
    pub echo: Vec<std::ops::Range<usize>>,
    /// Notes, logical addresses and the paste waiting for Apply (see `Marks`).
    pub marks: Marks,
}

/// See [`HexGrid::cell_tint`].
pub type CellTint = Box<dyn Fn(usize, usize) -> Option<Color32>>;

/// Runs to tick on the overview bar, and their colour.
pub struct ExtraTicks {
    pub diffs: std::sync::Arc<Diffs>,
    pub colour: Color32,
}

/// The byte ranges a filtered view keeps, and the rows they fall on for the
/// layout they were last worked out for (bytes per row, padding).
struct RowFilter {
    ranges: Vec<std::ops::Range<usize>>,
    /// The rows with differences, as of this image revision; `None` for any other filter.
    differences: Option<u64>,
    rows: std::cell::RefCell<Option<ShownRows>>,
}

/// (bytes per row, padding) and the rows shown for that layout.
type ShownRows = ((usize, usize), std::rc::Rc<Vec<usize>>);

impl HexGrid {
    pub fn new(image: Image) -> Self {
        let image_len = image.len();
        Self {
            element_index: 0,
            session: crate::app::document::ImageSession::new(),
            colours: crate::theme::Colours::default(),
            shading: HexShading::default(),
            coverage: Default::default(),
            coverage_basis: None,
            #[cfg(test)]
            coverage_builds: 0,
            image,
            view: DataView::default(),
            columns: DEFAULT_COLUMNS,
            origin: 0,
            right: RightPane::Ascii,
            bars_dynamic: true,
            dragging_divider: false,
            divider_x: 0.0,
            cursor: 0,
            anchor: None,
            sel: Selection::default(),
            last_sel: None,
            addr_drag: None,
            next_change: Change::Any,
            request: None,
            sel_summary: std::cell::RefCell::new(None),
            sel_stats: std::cell::RefCell::new(None),
            scroll_px: 0.0,
            editing: false,
            nibble: 0,
            dragging_scrollbar: false,
            selecting: false,
            row_h: 18.0,
            view_h: 600.0,
            hex_x: 0.0,
            cell_w: 1.0,
            half_gap: 0.0,
            view_top: 0.0,
            view_right: 0.0,
            hex8: (0..256).map(|v| format!("{v:02X}")).collect(),
            edits: Vec::new(),
            advanced: Default::default(),
            checksum_guard: None,
            coverage_review: None,
            changes: edit::History::default(),
            last_op: None,
            diffs: Diffs::default(),
            diffs_rev: None,
            steps_original_only: false,
            original_diffs: Default::default(),
            classes: None,
            classes_before: None,
            classes_rx: None,
            track_cache: None,
            hits: Vec::new(),
            hit_offset: None,
            hit_len: 0,
            hits_rev: 0,
            hits_for: None,
            map_bands: Vec::new(),
            potential_bands: Vec::new(),
            picked_potential: None,
            keys_elsewhere: false,
            peek: None,
            #[cfg(test)]
            painted_show: Show::Current,
            zoom: 1.0,
            map_preview: None,
            map_labels: Vec::new(),
            source_packs: Default::default(),
            map_locations: true,
            map_names: true,
            goto_other: None,
            goto_other_at: None,
            can_edit_maps: false,
            menu_at: 0,
            clicked_map: None,
            opened_map: None,
            tag_lane: 0.0,
            last_click: None,
            edge_drag: None,
            map_drag: None,
            moved_map: None,
            picked_map: None,
            history: History::default(),
            bookmarks: Bookmarks::default(),
            note: None,
            step_wheel: 0.0,
            wheel_until: 0.0,
            row_filter: None,
            cell_tint: None,
            echo: Vec::new(),
            extra_ticks: None,
            // No regions known yet: logical addresses are file offsets.
            marks: Marks { addresses: AddressMap::new(Vec::new(), image_len as u64), ..Marks::default() },
        }
    }

    pub fn bytes_per_row(&self) -> usize {
        self.columns * self.view.mode.width()
    }

    pub fn total_rows(&self) -> usize {
        match self.shown_rows() {
            Some(rows) => rows.len(),
            None => self.all_rows(),
        }
    }

    /// Rows of the whole file, filtered or not.
    fn all_rows(&self) -> usize {
        (self.image.len() + self.pad()).div_ceil(self.bytes_per_row().max(1))
    }

    /// Show only the rows holding these bytes, or every row again (`None`, or
    /// no ranges). The top row stays where it was if it is still shown.
    pub fn set_row_filter(&mut self, ranges: Option<Vec<std::ops::Range<usize>>>) {
        // A selection made across gaps must not expand when the filter is cleared.
        if self.row_filter_active() && self.has_selection() {
            self.sel = self.full_selection();
            self.anchor = None;
        }
        self.sel_summary.replace(None);
        let filter = ranges.and_then(|mut ranges| {
            for range in &mut ranges {
                range.end = range.end.min(self.image.len());
            }
            let ranges = selection::merge(ranges);
            (!ranges.is_empty()).then(|| RowFilter { ranges, differences: None, rows: std::cell::RefCell::new(None) })
        });
        self.relayout(|g| g.row_filter = filter);
        self.ensure_cursor_visible();
    }

    pub fn row_filter_active(&self) -> bool {
        self.row_filter.is_some()
    }

    /// Show only the rows that differ from the original, or from the reference in use.
    pub fn show_difference_rows(&mut self) {
        let runs = self.diffs().runs().to_vec();
        let against = self.image.baseline_label().to_ascii_lowercase();
        if runs.is_empty() {
            self.note = Some(format!("no differences from the {against} to show"));
            return;
        }
        self.set_row_filter(Some(runs));
        let revision = self.image.revision();
        if let Some(f) = &mut self.row_filter {
            f.differences = Some(revision);
        }
        let n = self.total_rows();
        self.note = Some(format!("showing only the {n} row{} with differences from the {against}", if n == 1 { "" } else { "s" }));
    }

    /// The row filter in use is the one for differences.
    pub fn difference_rows_only(&self) -> bool {
        self.row_filter.as_ref().is_some_and(|f| f.differences.is_some())
    }

    /// Add the rows changed since the difference filter was set, such as by an
    /// edit in a map window. A row put back as it was stays until the filter is
    /// chosen again, so no row disappears while it is being edited.
    fn follow_differences(&mut self) {
        let revision = self.image.revision();
        let Some(f) = self.row_filter.as_ref().filter(|f| f.differences.is_some_and(|r| r != revision)) else { return };
        let mut ranges = f.ranges.clone();
        ranges.extend_from_slice(self.diffs().runs());
        let ranges = selection::merge(ranges);
        let same = self.row_filter.as_ref().is_some_and(|f| f.ranges == ranges);
        if same {
            if let Some(f) = &mut self.row_filter {
                f.differences = Some(revision);
            }
            return;
        }
        // A difference in a row that is shown already adds no row: nothing moves, and a selection being made goes on.
        let rows = self.shown_rows();
        let filter = RowFilter { ranges, differences: Some(revision), rows: std::cell::RefCell::new(None) };
        let before = self.row_filter.replace(filter);
        if self.shown_rows() == rows {
            return;
        }
        let filter = std::mem::replace(&mut self.row_filter, before);
        // As when a filter is cleared: a selection across gaps must not grow with the new rows.
        if self.has_selection() {
            self.sel = self.full_selection();
            self.anchor = None;
        }
        self.sel_summary.replace(None);
        self.relayout(|g| g.row_filter = filter);
    }

    /// Another reference has other differences: filter by those, or show every row if there are none.
    fn refilter_differences(&mut self) {
        if self.difference_rows_only() {
            if self.diffs().is_empty() {
                self.set_row_filter(None);
            }
            self.show_difference_rows();
        }
    }

    /// The rows a filter keeps (ascending, whole-file row numbers), worked out
    /// again when the layout changes.
    fn shown_rows(&self) -> Option<std::rc::Rc<Vec<usize>>> {
        let f = self.row_filter.as_ref()?;
        let key = (self.bytes_per_row().max(1), self.pad());
        let mut cache = f.rows.borrow_mut();
        if let Some((_, rows)) = cache.as_ref().filter(|(k, _)| *k == key) {
            return Some(rows.clone());
        }
        let (bpr, pad) = key;
        let mut rows: Vec<usize> = Vec::new();
        for r in f.ranges.iter().filter(|r| !r.is_empty()) {
            let (a, b) = ((r.start + pad) / bpr, (r.end - 1 + pad) / bpr);
            let from = rows.last().map_or(a, |&l| a.max(l + 1));
            rows.extend(from..=b);
        }
        rows.sort_unstable();
        rows.dedup();
        if rows.is_empty() {
            rows.push(0);
        }
        let rows = std::rc::Rc::new(rows);
        *cache = Some((key, rows.clone()));
        Some(rows)
    }

    /// Blank bytes before offset 0 on the first row, so that `origin` starts a row.
    fn pad(&self) -> usize {
        let bpr = self.bytes_per_row().max(1);
        (bpr - self.origin % bpr) % bpr
    }

    /// The row an offset is on. With a row filter, the shown row at or after it.
    pub fn row_of(&self, offset: usize) -> usize {
        let raw = (offset + self.pad()) / self.bytes_per_row().max(1);
        match self.shown_rows() {
            Some(rows) => rows.partition_point(|&r| r < raw).min(rows.len() - 1),
            None => raw,
        }
    }

    /// Offset of a row's first cell; negative for the padding on the first row.
    /// With a row filter, rows past the last shown one lie past the file's end.
    pub fn row_start(&self, row: usize) -> i64 {
        let raw = match self.shown_rows() {
            Some(rows) => rows.get(row).copied().unwrap_or(self.all_rows() + row - rows.len()),
            None => row,
        };
        (raw * self.bytes_per_row()) as i64 - self.pad() as i64
    }

    /// Cells sit at offsets in step with the origin: in 16-bit with an odd
    /// origin, every cell starts at an odd offset.
    pub fn first_cell(&self) -> usize {
        self.origin % self.view.mode.width()
    }

    pub fn align(&self, offset: usize) -> usize {
        let (w, p) = (self.view.mode.width(), self.first_cell());
        if offset < p { p } else { p + (offset - p) / w * w }
    }

    fn max_scroll(&self) -> f64 {
        (self.total_rows() as f64 * self.row_h as f64 - self.view_h as f64).max(0.0)
    }

    /// Height of a row in points, from the last painted frame.
    pub fn row_height(&self) -> f32 {
        self.row_h
    }

    /// The rows drawn in the last painted frame, those only partly in view too.
    pub(crate) fn rows_in_view(&self) -> std::ops::Range<usize> {
        let row = f64::from(self.row_h.max(1.0));
        let first = (self.scroll_px / row).floor() as usize;
        let end = ((self.scroll_px + f64::from(self.view_h)) / row).ceil() as usize;
        first..end.clamp(first + 1, self.total_rows().max(first + 1))
    }

    /// As if a frame had painted a view this many rows high (tests).
    #[cfg(test)]
    pub(crate) fn show_rows_for_test(&mut self, rows: usize) {
        self.view_h = rows as f32 * self.row_h;
    }

    pub fn visible_rows(&self) -> usize {
        (self.view_h / self.row_h).floor().max(1.0) as usize
    }

    pub fn scroll_by(&mut self, pixels: f64) {
        self.scroll_px = (self.scroll_px + pixels).clamp(0.0, self.max_scroll());
    }

    /// Screen position of the middle of the cell at `offset`, from the last painted frame.
    /// `None` if that cell is scrolled out of view.
    #[cfg_attr(not(test), allow(dead_code))]
    pub fn cell_center(&self, offset: usize) -> Option<Pos2> {
        let bpr = self.bytes_per_row().max(1);
        let row = self.row_of(offset) as f64;
        let col = ((offset + self.pad()) % bpr / self.view.mode.width()) as f32;
        let y = (row * self.row_h as f64 - self.scroll_px) as f32;
        if y < 0.0 || y + self.row_h > self.view_h {
            return None;
        }
        Some(Pos2::new(self.hex_x - self.half_gap + (col + 0.5) * self.cell_w, self.view_top + y + self.row_h * 0.5))
    }

    /// Horizontal middle of the scrollbar track, from the last painted frame.
    #[cfg_attr(not(test), allow(dead_code))]
    pub fn scrollbar_x(&self) -> f32 {
        self.view_right - SCROLLBAR_W * 0.5
    }

    /// Change the column count, keeping the byte at the top-left in place.
    pub fn set_columns(&mut self, columns: usize) {
        let columns = columns.clamp(MIN_COLUMNS, MAX_COLUMNS);
        self.relayout(|g| g.columns = columns);
    }

    /// Apply changed view settings, keeping the top row in place.
    pub fn set_view(&mut self, view: DataView) {
        let mode = view.mode;
        self.view.rescale_columns = view.rescale_columns;
        self.set_mode(mode);
        self.view = view;
        if !self.view.is_plain_hex8() {
            self.editing = false;
        }
    }

    pub fn set_mode(&mut self, mode: DataMode) {
        let (old, new) = (self.view.mode.width(), mode.width());
        let columns =
            if self.view.rescale_columns && old != new { (self.columns * old / new).clamp(MIN_COLUMNS, MAX_COLUMNS) } else { self.columns };
        if mode.width() > 1 {
            self.view.prefer_hilo = mode.is_hilo();
        }
        // Keep the cursor's row where it is on screen, so the same data can be compared
        // in each width; if the cursor is out of view, keep the top row instead.
        let anchor = self.cell_row_visible(self.cursor).then(|| {
            let y = self.row_of(self.cursor) as f64 * self.row_h as f64 - self.scroll_px;
            (self.cursor, y)
        });
        self.relayout(|g| {
            g.view.mode = mode;
            g.columns = columns;
        });
        if let Some((at, y)) = anchor {
            let at = self.align(at).min(self.last_cell());
            self.scroll_px = (self.row_of(at) as f64 * self.row_h as f64 - y).clamp(0.0, self.max_scroll());
        }
        self.cursor = self.align(self.cursor).min(self.last_cell());
        // Keep the selected bytes; their corners mean something else in the new width.
        self.commit_block();
        let layout = self.layout();
        self.sel.freeze(&layout);
        self.nibble = 0;
        if !self.view.is_plain_hex8() {
            self.editing = false;
        }
    }

    fn toggle_show(&mut self, show: Show) {
        self.view.show = if self.view.show == show { Show::Current } else { show };
        self.editing = false;
    }

    /// Byte offset of the first cell of the top visible row.
    pub fn top_offset(&self) -> usize {
        self.row_start((self.scroll_px / self.row_h as f64).floor() as usize).max(0) as usize
    }

    /// Move the origin by `cells` (`Ctrl+←/→`): the row edges move, the bytes do not.
    pub fn shift_origin(&mut self, cells: i64) {
        let bpr = self.bytes_per_row() as i64;
        let mut origin = self.origin as i64 + cells * self.view.mode.width() as i64;
        if origin < 0 || origin >= self.image.len() as i64 {
            origin = origin.rem_euclid(bpr.max(1));
        }
        self.relayout(|g| g.origin = origin as usize);
        self.origin_note();
    }

    pub fn set_origin(&mut self, origin: usize) {
        self.relayout(|g| g.origin = origin);
    }

    /// Start rows at the cursor (`Ctrl+J`), so a table's first cell is at the left edge.
    pub fn origin_at_cursor(&mut self) {
        let cursor = self.cursor;
        self.relayout(|g| g.origin = cursor);
        self.ensure_cursor_visible();
        self.origin_note();
    }

    fn origin_note(&mut self) {
        self.note = Some(if self.pad() == 0 {
            "rows start at the usual places".into()
        } else {
            format!("rows start at {:X} (+{:X} on each row)", self.origin, self.origin % self.bytes_per_row())
        });
    }

    /// Lay the view out as `m`: its cell width and byte order, one stored row
    /// per line (as many cells as the row's bytes hold), rows starting at its
    /// first cell, values in decimal through its factor, and the cursor on it.
    /// `Z` puts the usual layout back.
    pub fn show_as_map(&mut self, m: &le_core::maps::MapDef) {
        let start = m.address as usize;
        if start >= self.image.len() {
            return;
        }
        let width = m.width().max(1);
        let cells = (m.line_step() / width).max(1);
        let mut view = self.view.clone();
        view.mode = m.storage;
        view.rescale_columns = false;
        view.signed = m.signed;
        view.factor = m.factor;
        view.offset = m.offset + m.pre_offset * m.factor;
        view.precision = m.precision;
        view.unit = m.unit.clone();
        view.ignore_factor = false;
        view.base = le_core::view::Base::Decimal;
        self.set_view(view);
        self.relayout(|g| {
            g.columns = cells.clamp(MIN_COLUMNS, MAX_COLUMNS);
            g.origin = start;
        });
        self.select_ranges(m.cell_ranges());
        self.cursor = start;
        self.anchor = None;
        self.ensure_cursor_visible();
        let wide = if cells > MAX_COLUMNS { format!(" (rows are {cells} cells; {MAX_COLUMNS} shown per line)") } else { String::new() };
        let reciprocal = if m.formula.is_some() {
            "; its formula is not applied in the hex view, which shows the nearest straight line"
        } else if m.reciprocal {
            "; reciprocal factor not applied in the hex view"
        } else {
            ""
        };
        self.note = Some(format!(
            "showing \"{}\": {} columns from {start:X}, × {}{wide}{reciprocal}.  Z: usual layout",
            m.name,
            cells.min(MAX_COLUMNS),
            m.factor
        ));
    }

    /// `Z`: 16 columns, rows starting at 0.
    pub fn default_layout(&mut self) {
        self.relayout(|g| {
            g.columns = DEFAULT_COLUMNS;
            g.origin = 0;
        });
        self.cursor = self.align(self.cursor).min(self.last_cell());
    }

    /// Bytes covered by the fully visible rows.
    pub fn visible_bytes(&self) -> usize {
        self.visible_rows() * self.bytes_per_row()
    }

    /// Scroll so the row holding `offset` is the top row.
    pub fn scroll_to_offset(&mut self, offset: usize) {
        let row = self.row_of(offset);
        self.scroll_px = (row as f64 * self.row_h as f64).clamp(0.0, self.max_scroll());
    }

    fn relayout(&mut self, change: impl FnOnce(&mut Self)) {
        let top_offset = self.top_offset();
        change(self);
        if self.row_filter_active() && !self.shown_cell(self.cursor) {
            let row = self.row_of(self.cursor);
            let span = self.row_cells(row);
            let at = if span.is_empty() {
                self.row_cell(row.saturating_sub(1))
            } else {
                self.align(self.cursor).clamp(span.start, span.end - self.view.mode.width())
            };
            if self.cursor != at {
                self.changes.seal();
                self.cursor = at;
                self.nibble = 0;
                self.anchor = None;
            }
        }
        self.hit_offset = self.selected_hit_offset();
        let row = self.row_of(top_offset);
        self.scroll_px = (row as f64 * self.row_h as f64).clamp(0.0, self.max_scroll());
    }

    /// Changed runs against the baseline, brought up to date if the image changed.
    pub fn diffs(&mut self) -> &Diffs {
        let rev = self.image.revision();
        if self.diffs_rev != Some(rev) {
            self.diffs = Diffs::compute(self.image.data(), self.image.baseline());
            self.diffs_rev = Some(rev);
        }
        &self.diffs
    }

    /// Show these search hits (highlighted, ticked on the overview bar, F3 / Shift+F3).
    pub fn set_hits(&mut self, starts: Vec<usize>, len: usize) {
        self.set_search_hits(starts, len, false);
    }

    pub(crate) fn set_search_hits(&mut self, starts: Vec<usize>, len: usize, original_only: bool) {
        self.hits_for = (!original_only).then(|| self.image.revision());
        self.hit_offset = self.hit_offset.filter(|at| starts.binary_search(at).is_ok());
        self.hits = starts;
        self.hit_len = len;
        self.hits_rev += 1;
    }

    pub fn hits(&self) -> &[usize] {
        if self.hits_stale() { &[] } else { &self.hits }
    }

    fn hits_stale(&self) -> bool {
        !self.hits.is_empty() && self.hits_for.is_some_and(|revision| revision != self.image.revision())
    }

    fn selected_hit_offset(&self) -> Option<usize> {
        self.hit_offset.filter(|&at| self.align(at).min(self.last_cell()) == self.cursor && self.row_shown(at))
    }

    /// Find can select any byte of a cell. Manual navigation targets the
    /// cursor byte itself, never a later match in the same displayed word.
    pub fn hit_at_cursor(&self) -> Option<usize> {
        if let Some(at) = self.selected_hit_offset() {
            return self.hits().binary_search(&at).ok();
        }
        self.hit_covering(self.cursor, 1).filter(|&i| self.row_shown(self.hits[i]))
    }

    fn hit_covering(&self, off: usize, w: usize) -> Option<usize> {
        let i = self.hits().partition_point(|&s| s < off + w);
        i.checked_sub(1).filter(|&i| self.hits[i] + self.hit_len > off)
    }

    /// Show other bytes (another version became the working copy, or the
    /// Original moved): undo history and cached summaries start again; the
    /// cursor, view and bookmarks stay.
    pub fn reload(&mut self, baseline: Vec<u8>, data: Vec<u8>) {
        let Some(image) = le_core::Image::with_baseline(baseline, data) else { return };
        self.hit_offset = None;
        let rev = self.image.revision() + 1;
        self.session = crate::app::document::ImageSession::new();
        self.marks.paste = None;
        if self.row_filter_active() {
            self.set_row_filter(None);
        }
        // Remote highlights belong to the old image. Sync will translate
        // the other windows' selections again for the new session.
        self.echo.clear();
        self.image = image;
        self.set_hits(Vec::new(), 0);
        self.image.bump_revision(rev);
        self.changes = edit::History::default();
        self.edits = Default::default();
        self.coverage_review = None;
        self.checksum_guard = None;
        self.last_op = None;
        self.clear_image_caches();
        self.cursor = self.cursor.min(self.image.len().saturating_sub(1));
    }

    fn clear_image_caches(&mut self) {
        self.diffs_rev = None;
        self.original_diffs.1 = None;
        if let Some(classes) = self.classes.take() {
            self.classes_before = Some(classes);
        }
        self.classes_rx = None;
        self.track_cache = None;
    }

    /// A new reference changes differences, but the document, undo history,
    /// pending edits and synchronised selections still belong to this grid.
    #[cfg(test)]
    pub fn compare_with(&mut self, baseline: Vec<u8>) {
        if self.image.replace_baseline(baseline) {
            self.clear_image_caches();
            self.refilter_differences();
        }
    }

    /// Keep a comparison separate from the marked Original. A reference
    /// may intentionally be disabled even when the display shows differences.
    pub(crate) fn set_sources(&mut self, original: &[u8], baseline: Vec<u8>, reference: bool) {
        if self.image.set_sources(original, baseline, reference) {
            self.clear_image_caches();
            self.refilter_differences();
        }
    }

    pub(crate) fn show_original_baseline(&mut self, original: &[u8]) {
        self.set_sources(original, original.to_vec(), false);
    }

    /// The overview classes, once worked out.
    pub fn overview_classes(&mut self) -> Option<&[Class]> {
        self.classes()
    }

    /// Start classifying the image for the overview bar, on another thread.
    fn classes(&mut self) -> Option<&[Class]> {
        self.poll_classes(None);
        self.classes.as_deref()
    }

    /// Start the classification or take its answer; `wake` is repainted when it is ready.
    fn poll_classes(&mut self, wake: Option<&eframe::egui::Context>) {
        if self.classes.is_none() {
            match &self.classes_rx {
                None => {
                    let bytes = self.image.data().to_vec();
                    self.classes_rx =
                        Some(crate::app::background::Background::start(wake.cloned(), "lt-overview", move || overview::classify(&bytes)));
                }
                Some(rx) => {
                    // A failed job is kept, so it is not started again until the image changes.
                    if let Some(answer) = rx.poll() {
                        self.classes_before = None;
                        if let Ok(c) = answer {
                            self.classes = Some(c);
                            self.classes_rx = None;
                        }
                    }
                }
            }
        }
    }

    /// Wait for the overview classes (tests).
    #[cfg(test)]
    pub fn wait_for_classes(&mut self) -> Vec<Class> {
        loop {
            if let Some(c) = self.classes() {
                return c.to_vec();
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
    }

    /// Changes whenever the overview strip would look different (bytes, classes, hits).
    pub fn overview_key(&mut self) -> (u64, bool, u64) {
        let have_classes = self.classes().is_some();
        (self.image.revision(), have_classes, self.hits_rev)
    }

    /// The whole image as `rows` slices: the overview class, whether it holds a
    /// difference, and whether it holds a search hit. The hex view's overview bar
    /// draws it down; the plot's scrollbar draws it across.
    pub fn overview_strip(&mut self, rows: usize) -> (Vec<Option<Class>>, Vec<bool>, Vec<bool>) {
        let _ = self.classes();
        let len = self.image.len();
        let ticks = self.diffs().ticks(len, rows);
        let mut hit_ticks = vec![false; rows];
        if len > 0 && rows > 0 {
            for &h in self.hits() {
                hit_ticks[(h * rows / len).min(rows - 1)] = true;
            }
        }
        let colours = match &self.classes {
            Some(c) if !c.is_empty() && rows > 0 => (0..rows)
                .map(|r| {
                    // The most common class among the blocks this pixel row covers.
                    let (a, b) = (r * c.len() / rows, ((r + 1) * c.len() / rows).max(r * c.len() / rows + 1).min(c.len()));
                    let mut n = [0usize; 3];
                    for class in &c[a..b] {
                        n[*class as usize] += 1;
                    }
                    let best = (0..3).max_by_key(|&i| n[i]).unwrap();
                    Some([Class::Empty, Class::Data, Class::Code][best])
                })
                .collect(),
            _ => vec![None; rows],
        };
        (colours, ticks, hit_ticks)
    }

    /// Overview colours and difference ticks for a track `rows` pixels tall.
    fn track_rows(&mut self, rows: usize) -> (&[Option<Class>], &[bool], &[bool]) {
        let (rev, have_classes, hits_rev) = self.overview_key();
        let key = (rows, rev, have_classes, hits_rev);
        if self.track_cache.as_ref().is_none_or(|(k, _, _, _)| *k != key) {
            let (colours, ticks, hit_ticks) = self.overview_strip(rows);
            self.track_cache = Some((key, colours, ticks, hit_ticks));
        }
        let (_, c, t, h) = self.track_cache.as_ref().unwrap();
        (c, t, h)
    }

    /// The map whose values hold `offset` (the smallest, if maps overlap).
    pub fn map_at(&self, offset: usize) -> Option<&MapLabel> {
        let i = self.map_labels.partition_point(|l| l.range.start <= offset);
        // Keep the same stable first label as the painted row when two
        // definitions cover exactly the same span.
        self.map_labels[i.saturating_sub(64)..i].iter().filter(|l| l.contains(offset)).min_by_key(|l| l.range.len())
    }

    /// A map picked in the sidebar can have smaller maps inside it.
    /// Prefer that full selection, otherwise follow the cell under the cursor.
    pub(crate) fn active_map(&self) -> Option<&MapLabel> {
        if let [range] = self.sel.cells.as_slice()
            && self.sel.blocks.is_empty()
            && self.active_block().is_none()
            && range.contains(&self.cursor)
        {
            let start = self.map_labels.partition_point(|m| m.range.start < range.start);
            if let Some(m) = self.map_labels[start..]
                .iter()
                .take_while(|m| m.range.start == range.start)
                .find(|m| m.range == *range && m.contains(self.cursor))
            {
                return Some(m);
            }
        }
        self.map_at(self.cursor)
    }

    #[cfg(test)]
    pub fn map_band_at(&self, offset: usize) -> Option<bool> {
        self.visible_band(offset, self.active_map()).map(|(_, axis, _)| axis)
    }

    /// Inactive axes must never hide another map's values.
    fn visible_band<'a>(&'a self, offset: usize, active: Option<&'a MapLabel>) -> Option<(&'a std::ops::Range<usize>, bool, bool)> {
        if !self.map_locations {
            return None;
        }
        if let Some(m) = active {
            if m.contains(offset) {
                return Some((&m.range, false, m.potential));
            }
            if let Some((r, _)) = m.axes.iter().find(|(r, _)| r.contains(&offset)) {
                return Some((r, true, m.potential));
            }
        }
        self.map_at(offset).map(|m| (&m.range, false, m.potential))
    }

    /// Whether `offset` belongs to a potential map (its values or axes).
    #[cfg(test)]
    pub fn potential_at(&self, offset: usize) -> bool {
        let i = self.potential_bands.partition_point(|r| r.start <= offset);
        self.potential_bands[..i].iter().rev().take(64).any(|r| r.contains(&offset))
    }

    /// The cells a change works on: the selection, or else the cursor cell.
    pub fn target_ranges(&self) -> Vec<std::ops::Range<usize>> {
        if self.has_selection() {
            self.full_selection().ranges(&self.layout())
        } else {
            let w = self.view.mode.width();
            if self.shown_cell(self.cursor) { vec![self.cursor..self.cursor + w] } else { Vec::new() }
        }
    }

    /// Set the zoom, within its limits.
    pub fn set_zoom(&mut self, zoom: f32) {
        self.zoom = zoom.clamp(ZOOM_MIN, ZOOM_MAX);
        if (self.zoom - 1.0).abs() < 0.03 {
            self.zoom = 1.0;
        }
    }
}

/// Navigation keys read in one frame.
#[derive(Default, PartialEq)]
struct Nav {
    /// Rows to scroll without moving the cursor.
    scroll_rows: i64,
    /// Cells to move the origin by.
    origin: i64,
    /// Steps back (negative) or forward through the position history.
    history: i64,
    /// A bookmark digit, and whether Shift was held (set rather than jump).
    bookmark: Option<(u8, bool)>,
}

// --- Notes, maps and pointers, logical addresses, clipboard -------------------------------
// (SPEC3 HEX-3, HEX-10, HEX-11, HEX-14.) Kept apart from the rest of the
// grid: `show_in` and `handle_keys` call in here at a few marked places.

impl HexGrid {
    /// The address column's text for a row starting at `offset`: the file offset,
    /// or the logical address (dashes where no region has these bytes).
    pub fn address_label(&self, offset: i64) -> String {
        if !self.marks.logical || offset < 0 {
            return format!("{offset:08X}");
        }
        match self.marks.addresses.to_logical(offset as u64) {
            Some(a) => format!("{a:08X}"),
            None => "--------".into(),
        }
    }

    /// Show logical addresses in the address column, or file offsets.
    pub fn set_logical(&mut self, on: bool) {
        self.marks.logical = on;
        self.note = Some(if on { "addresses are logical (CPU) addresses" } else { "addresses are file offsets" }.into());
    }

    /// For the go-to window.
    pub fn goto_context(&self) -> crate::nav::GotoContext<'_> {
        crate::nav::GotoContext {
            cursor: self.cursor,
            len: self.image.len(),
            addresses: &self.marks.addresses,
            logical: self.marks.logical,
            maps: &self.map_labels,
            notes: &self.marks.notes,
        }
    }
}

#[cfg(test)]
mod mark_tests;

#[cfg(test)]
mod tests;
