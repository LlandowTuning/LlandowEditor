//! One view of the file: where it is, what is selected and how the cells are laid out.
//!
//! The grid is always the active view. "Split view" keeps a second view beside it and
//! swaps the two, so both panes show the one image through the one undo history and the
//! one queue of edits. Nothing here copies bytes.

use super::*;
use crate::app::document::ImageSession;

/// Overview bar colours and ticks for one track height (see `HexGrid::track_cache`).
type TrackCache = Option<((usize, u64, bool, u64), Vec<Option<Class>>, Vec<bool>, Vec<bool>)>;
/// Overview ticks for maps and notes for one track height (see `Marks::ticks`).
type TickCache = Option<((usize, usize, u64), Vec<bool>, Vec<bool>)>;

/// The fields of [`HexGrid`] that belong to a view, while that view is not the grid's own.
pub(crate) struct ViewState {
    /// The image this view was last shown on, and its length. Another image, or
    /// another length, means the view is put right before it is used again.
    session: ImageSession,
    len: usize,
    menu_at: usize,
    tag_lane: f32,
    last_click: Option<(usize, f64)>,
    edge_drag: Option<EdgeDrag>,
    map_drag: Option<map_drag::MapDrag>,
    view: DataView,
    columns: usize,
    origin: usize,
    right: RightPane,
    bars_dynamic: bool,
    dragging_divider: bool,
    divider_x: f32,
    cursor: usize,
    anchor: Option<usize>,
    sel: Selection,
    last_sel: Option<Selection>,
    addr_drag: Option<(usize, Selection)>,
    next_change: Change,
    sel_summary: std::cell::RefCell<Option<cursor::SelectionSummary>>,
    sel_stats: std::cell::RefCell<Option<figures::Cached>>,
    scroll_px: f64,
    editing: bool,
    nibble: u8,
    dragging_scrollbar: bool,
    selecting: bool,
    row_h: f32,
    view_h: f32,
    hex_x: f32,
    cell_w: f32,
    half_gap: f32,
    view_top: f32,
    view_right: f32,
    track_cache: TrackCache,
    hit_offset: Option<usize>,
    history: History,
    step_wheel: f32,
    wheel_until: f64,
    row_filter: Option<RowFilter>,
    peek: Option<Show>,
    paste: Option<PastePlan>,
    ticks: TickCache,
}

impl ViewState {
    /// A second view of what `grid` shows: the same place, cell width, base and
    /// columns, with no selection and a back/forward history of its own.
    pub(crate) fn like(grid: &HexGrid) -> Self {
        let sel = Selection { mode: grid.sel.mode, ..Default::default() };
        Self {
            session: grid.session,
            len: grid.image.len(),
            menu_at: 0,
            tag_lane: grid.tag_lane,
            last_click: None,
            edge_drag: None,
            map_drag: None,
            view: grid.view.clone(),
            columns: grid.columns,
            origin: grid.origin,
            right: grid.right,
            bars_dynamic: grid.bars_dynamic,
            dragging_divider: false,
            divider_x: grid.divider_x,
            cursor: grid.cursor,
            anchor: None,
            sel,
            last_sel: None,
            addr_drag: None,
            next_change: Change::Any,
            sel_summary: std::cell::RefCell::new(None),
            sel_stats: std::cell::RefCell::new(None),
            scroll_px: grid.scroll_px,
            editing: false,
            nibble: 0,
            dragging_scrollbar: false,
            selecting: false,
            row_h: grid.row_h,
            view_h: grid.view_h,
            hex_x: grid.hex_x,
            cell_w: grid.cell_w,
            half_gap: grid.half_gap,
            view_top: grid.view_top,
            view_right: grid.view_right,
            track_cache: None,
            hit_offset: None,
            history: History::default(),
            step_wheel: 0.0,
            wheel_until: 0.0,
            row_filter: None,
            peek: None,
            paste: None,
            ticks: None,
        }
    }
}

impl HexGrid {
    /// Make `parked` the grid's view and leave the grid's view in `parked`. Only
    /// the view changes hands: the image, the undo history, the edits waiting for
    /// the project and everything else about the file stay where they are.
    ///
    /// A view that was parked while the image was replaced is put right as it
    /// comes in, so no caller has to remember it when it loads other bytes.
    pub(crate) fn swap_view(&mut self, parked: &mut ViewState) {
        let stale = parked.session != self.session || parked.len != self.image.len();
        // Every field is named, and there is no `..`: a new field of the grid does
        // not compile until someone has said here whether it belongs to the view.
        // A view field left shared would let a click in one pane land in the other.
        let HexGrid {
            element_index: _,
            session: _,
            colours: _,
            shading: _,
            coverage: _,
            coverage_basis: _,
            #[cfg(test)]
                coverage_builds: _,
            map_bands: _,
            potential_bands: _,
            picked_potential: _,
            keys_elsewhere: _,
            peek,
            #[cfg(test)]
                painted_show: _,
            zoom: _,
            map_preview: _,
            map_labels: _,
            source_packs: _,
            map_locations: _,
            map_names: _,
            goto_other: _,
            goto_other_at: _,
            can_edit_maps: _,
            menu_at,
            clicked_map: _,
            opened_map: _,
            tag_lane,
            last_click,
            edge_drag,
            map_drag,
            moved_map: _,
            picked_map: _,
            image: _,
            view,
            columns,
            origin,
            right,
            bars_dynamic,
            dragging_divider,
            divider_x,
            cursor,
            anchor,
            sel,
            last_sel,
            addr_drag,
            next_change,
            request: _,
            sel_summary,
            sel_stats,
            scroll_px,
            editing,
            nibble,
            dragging_scrollbar,
            selecting,
            row_h,
            view_h,
            hex_x,
            cell_w,
            half_gap,
            view_top,
            view_right,
            hex8: _,
            edits: _,
            advanced: _,
            checksum_guard: _,
            coverage_review: _,
            changes: _,
            last_op: _,
            diffs: _,
            diffs_rev: _,
            steps_original_only: _,
            original_diffs: _,
            classes: _,
            classes_before: _,
            classes_rx: _,
            track_cache,
            hits: _,
            hit_offset,
            hit_len: _,
            hits_rev: _,
            hits_for: _,
            history,
            bookmarks: _,
            note: _,
            step_wheel,
            wheel_until,
            row_filter,
            cell_tint: _,
            extra_ticks: _,
            echo: _,
            marks,
        } = self;
        let Marks {
            notes: _,
            notes_rev: _,
            bookmarks: _,
            addresses: _,
            logical: _,
            paste,
            ask: _,
            ticks,
            #[cfg(test)]
                copied: _,
        } = marks;
        macro_rules! swap {
            ($($field:ident),+ $(,)?) => { $(std::mem::swap($field, &mut parked.$field);)+ };
        }
        swap!(
            peek,
            menu_at,
            tag_lane,
            last_click,
            edge_drag,
            map_drag,
            view,
            columns,
            origin,
            right,
            bars_dynamic,
            dragging_divider,
            divider_x,
            cursor,
            anchor,
            sel,
            last_sel,
            addr_drag,
            next_change,
            sel_summary,
            sel_stats,
            scroll_px,
            editing,
            nibble,
            dragging_scrollbar,
            selecting,
            row_h,
            view_h,
            hex_x,
            cell_w,
            half_gap,
            view_top,
            view_right,
            track_cache,
            hit_offset,
            history,
            step_wheel,
            wheel_until,
            row_filter,
            paste,
            ticks,
        );
        // The view going out was the grid's own until now, so it fits this image.
        parked.session = self.session;
        parked.len = self.image.len();
        if stale {
            self.rebase_view();
        }
    }

    /// The view was made for other bytes: keep its place, cell width, base and
    /// columns, and drop whatever named cells or rows of the image it was made for.
    fn rebase_view(&mut self) {
        self.row_filter = None;
        self.sel.clear();
        self.anchor = None;
        self.last_sel = None;
        self.addr_drag = None;
        self.sel_summary.replace(None);
        self.sel_stats.replace(None);
        self.hit_offset = None;
        self.marks.paste = None;
        self.marks.ticks = None;
        self.track_cache = None;
        self.edge_drag = None;
        self.map_drag = None;
        self.last_click = None;
        self.peek = None;
        self.selecting = false;
        self.dragging_scrollbar = false;
        self.dragging_divider = false;
        self.editing = false;
        self.nibble = 0;
        if self.origin >= self.image.len() {
            self.origin = 0;
        }
        self.cursor = self.align(self.cursor.min(self.image.len().saturating_sub(1))).min(self.last_cell());
        self.scroll_px = self.scroll_px.clamp(0.0, self.max_scroll());
    }

    /// The view is about to stop being the active one: a byte half typed is
    /// finished as it stands, and the next edit is an undo step of its own.
    pub(crate) fn leave_view(&mut self) {
        self.changes.seal();
        self.nibble = 0;
    }

    /// The mouse is in the middle of something in this view (a block being drawn,
    /// a scrollbar or a map held): the other pane does not take over until it ends.
    pub(crate) fn view_busy(&self) -> bool {
        self.selecting
            || self.dragging_scrollbar
            || self.dragging_divider
            || self.addr_drag.is_some()
            || self.edge_drag.is_some()
            || self.map_drag.is_some()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn grid(len: usize) -> HexGrid {
        HexGrid::new(Image::new((0..len).map(|i| i as u8).collect()))
    }

    /// What of the file a view must never touch: bytes, revision, undo steps, waiting edits.
    fn document(g: &HexGrid) -> (Vec<u8>, u64, usize, usize, usize) {
        (g.image.data().to_vec(), g.image.revision(), g.changes.len(), g.changes.redo_len(), g.edits.len())
    }

    #[test]
    fn swapping_twice_gives_the_view_back_and_never_touches_the_file() {
        let mut g = grid(4096);
        g.commit(Proposal::bytes(&g.image, 0x20, &[0xAA], "one".to_string()).unwrap());
        g.set_mode(DataMode::U16LoHi);
        g.set_columns(8);
        g.cursor = 0x100;
        g.anchor = Some(0x108);
        g.scroll_px = 54.0;
        let before = document(&g);
        let place = |g: &HexGrid| (g.view.clone(), g.columns, g.cursor, g.anchor, g.scroll_px, g.full_selection());
        let first = place(&g);

        let mut other = ViewState::like(&g);
        g.swap_view(&mut other);
        // The new view starts where the first one is, with nothing selected.
        assert_eq!((g.cursor, g.columns, g.view.mode, g.scroll_px), (0x100, 8, DataMode::U16LoHi, 54.0));
        assert!(!g.has_selection());
        assert_eq!(document(&g), before);
        // It goes its own way: another width, another place.
        g.set_mode(DataMode::U8);
        g.set_columns(32);
        g.cursor = 0x800;
        let second = place(&g);

        g.swap_view(&mut other);
        assert_eq!(place(&g), first, "the first view is as it was left");
        g.swap_view(&mut other);
        assert_eq!(place(&g), second, "and so is the second");
        assert_eq!(document(&g), before, "no swap changed the bytes, the undo steps or the waiting edits");
    }

    #[test]
    fn an_edit_made_in_one_view_is_undone_from_the_other() {
        let mut g = grid(4096);
        let original = g.image.data().to_vec();
        let mut other = ViewState::like(&g);
        // The second view, in 16 bit, changes a cell.
        g.swap_view(&mut other);
        g.set_mode(DataMode::U16LoHi);
        g.commit(Proposal::bytes(&g.image, 0x40, &[0x12, 0x34], "in the second view".to_string()).unwrap());
        g.leave_view();
        g.swap_view(&mut other);
        // The first view shows it at once: there is one image.
        assert_eq!(g.view.mode, DataMode::U8);
        assert_eq!(&g.image.data()[0x40..0x42], &[0x12, 0x34]);
        assert_eq!((g.changes.len(), g.edits.len()), (1, 1));
        g.undo();
        assert_eq!(g.image.data(), &original[..]);
        assert_eq!((g.changes.len(), g.changes.redo_len()), (0, 1));
        // The edit and its undo wait for the project in the order they were made.
        assert_eq!(g.edits.len(), 2);
        // And the second view shows the byte put back.
        g.swap_view(&mut other);
        assert_eq!(&g.image.data()[0x40..0x42], &original[0x40..0x42]);
    }

    #[test]
    fn a_view_kept_while_the_file_was_replaced_is_put_right_when_it_comes_back() {
        let mut g = grid(4096);
        let mut other = ViewState::like(&g);
        g.swap_view(&mut other);
        // The second view: 16 bit, near the end, a block selected, only some rows shown.
        g.set_mode(DataMode::U16LoHi);
        g.set_columns(8);
        g.cursor = 0xF00;
        g.anchor = Some(0xF10);
        g.set_row_filter(Some(vec![0xE00..0xE80, 0xF00..0xFFF]));
        g.scroll_to_offset(0xF00);
        g.swap_view(&mut other);
        // A much shorter file is loaded while that view is put away.
        g.reload(vec![0; 256], vec![7; 256]);
        g.swap_view(&mut other);
        assert!(g.cursor + 2 <= g.image.len(), "the cursor {:#X} is inside the file", g.cursor);
        assert_eq!(g.cursor % 2, 0);
        assert!(!g.has_selection());
        assert!(!g.row_filter_active());
        assert!(g.scroll_px <= g.max_scroll());
        // What the user chose for the view stays.
        assert_eq!((g.view.mode, g.columns), (DataMode::U16LoHi, 8));
        // The first view was the grid's own during the reload and needs nothing.
        g.swap_view(&mut other);
        assert!(g.cursor < g.image.len());
    }
}
