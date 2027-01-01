use super::*;
use std::ops::Range;
use std::sync::Arc;

pub(super) struct SelectionSummary {
    selection: Selection,
    active: Option<Block>,
    layout: Layout,
    count: usize,
    ranges: Arc<[Range<usize>]>,
}

impl HexGrid {
    /// Smallest and largest selected byte, inclusive (or the cursor cell).
    pub fn selection(&self) -> (usize, usize) {
        let w = self.view.mode.width();
        let summary = self.summary();
        let ranges = &summary.ranges;
        ranges
            .first()
            .zip(ranges.last())
            .map(|(a, b)| (a.start, b.end - 1))
            .unwrap_or((self.cursor, (self.cursor + w - 1).min(self.image.len().saturating_sub(1))))
    }

    /// Cell count and bounds, worked out again only when the selection or layout changes.
    fn summary(&self) -> std::cell::Ref<'_, SelectionSummary> {
        let (active, layout) = (self.active_block(), self.layout());
        // Compared in place: cloning a long list of cells every frame would cost more than it saves.
        if !self.sel_summary.borrow().as_ref().is_some_and(|s| s.selection == self.sel && s.active == active && s.layout == layout) {
            let ranges = self.full_selection().ranges(&layout);
            let count = ranges.iter().map(|r| r.len() / layout.width).sum::<usize>();
            self.sel_summary.replace(Some(SelectionSummary { selection: self.sel.clone(), active, layout, count, ranges: ranges.into() }));
        }
        std::cell::Ref::map(self.sel_summary.borrow(), |s| s.as_ref().unwrap())
    }

    /// Exact byte ranges for a search. A new selection or layout replaces
    /// this snapshot, leaving previously displayed results bound to the old one.
    pub(crate) fn selected_ranges(&self) -> Arc<[Range<usize>]> {
        self.summary().ranges.clone()
    }

    /// How cells sit in rows now.
    pub fn layout(&self) -> Layout {
        Layout { pad: self.pad(), bytes_per_row: self.bytes_per_row(), width: self.view.mode.width(), len: self.image.len() }
    }

    /// The block being drawn, once it covers more than the cursor cell.
    pub fn active_block(&self) -> Option<Block> {
        self.anchor.filter(|&a| a != self.cursor).map(|a| Block { a, b: self.cursor })
    }

    /// Whether `off` is in the other side's selection (see [`HexGrid::echo`]).
    pub(super) fn echo_at(&self, off: usize) -> bool {
        let i = self.echo.partition_point(|r| r.end <= off);
        self.echo.get(i).is_some_and(|r| r.start <= off)
    }

    pub fn has_selection(&self) -> bool {
        self.active_block().is_some() || !self.sel.is_empty()
    }

    /// A block is being drawn with the mouse.
    pub fn is_selecting(&self) -> bool {
        self.selecting
    }

    /// As if the mouse had started or ended drawing a block (tests).
    #[cfg(test)]
    pub(crate) fn set_selecting(&mut self, on: bool) {
        self.selecting = on;
    }

    /// Defer remote moves until the current edit or drag is complete.
    pub(crate) fn has_pending_input(&self) -> bool {
        self.marks.paste.is_some()
            || (self.editing && self.nibble != 0)
            || !self.edits.is_empty()
            || self.selecting
            || self.dragging_scrollbar
            || self.dragging_divider
            || self.addr_drag.is_some()
            || self.edge_drag.is_some()
            || self.map_drag.is_some()
    }

    /// Follow a file offset without changing the data view, selection, zoom or navigation history.
    pub(crate) fn follow_position(&mut self, cursor: usize, top: usize, show_cursor: bool) {
        let aligned = self.align(cursor);
        if cursor < self.first_cell() || aligned.saturating_add(self.view.mode.width()) > self.image.len() {
            return;
        }
        if self.cursor != aligned {
            // Preserve a finished Shift-selection without stretching it to the new cursor.
            self.commit_block();
            self.changes.seal();
            self.hit_offset = None;
            self.cursor = aligned;
        }
        if top < self.image.len() {
            self.scroll_to_offset(top);
        }
        if show_cursor {
            self.ensure_cursor_visible();
        }
    }

    pub(crate) fn cursor_visible(&self) -> bool {
        self.cell_row_visible(self.cursor)
    }

    /// Everything selected, the block being drawn included. Bulk edits use its `ranges`.
    pub fn full_selection(&self) -> Selection {
        let mut s = self.sel.clone();
        s.blocks.extend(self.active_block());
        if let Some(rows) = self.shown_rows() {
            // A drag or Shift-selection describes corners in the original
            // image. Intersect its spans with the rows the user can see.
            let layout = self.layout();
            let mut kept = Vec::new();
            for range in s.ranges(&layout) {
                let first = layout.row_col(range.start).0;
                let last = layout.row_col(range.end - 1).0;
                let start = rows.partition_point(|&r| r < first);
                for i in start..rows.len() {
                    if rows[i] > last {
                        break;
                    }
                    let span = self.row_cells(i);
                    kept.push(range.start.max(span.start)..range.end.min(span.end));
                }
            }
            s.blocks.clear();
            s.cells = selection::merge(kept);
        }
        s
    }

    /// How many cells are selected.
    pub fn selected_cells(&self) -> usize {
        self.summary().count
    }

    /// Membership in the filter, independent of viewport scrolling.
    pub(crate) fn row_shown(&self, at: usize) -> bool {
        self.shown_rows().is_none_or(|rows| rows.binary_search(&self.layout().row_col(at).0).is_ok())
    }

    pub(crate) fn shown_cell(&self, at: usize) -> bool {
        at.saturating_add(self.view.mode.width()) <= self.image.len() && self.align(at) == at && self.row_shown(at)
    }

    /// Complete cells only, excluding origin padding and any partial tail.
    pub(super) fn row_cells(&self, row: usize) -> Range<usize> {
        let start = self.row_start(row);
        let end = (start + self.bytes_per_row() as i64).max(0) as usize;
        start.max(self.first_cell() as i64) as usize..end.min(self.align(self.image.len()))
    }

    /// Move in display order, including repeated keys and typed byte advance.
    pub(super) fn horizontal_target(&self, cells: i64) -> i64 {
        let w = self.view.mode.width() as i64;
        if !self.row_filter_active() {
            return self.cursor as i64 + cells * w;
        }
        let bpr = self.bytes_per_row() as i64;
        let row = self.row_of(self.cursor);
        let column = (self.cursor as i64 - self.row_start(row)).clamp(0, bpr - w);
        let pos = (row as i64 * bpr + column + cells * w).clamp(0, self.total_rows() as i64 * bpr - w);
        let mut to = (pos / bpr) as usize;
        if self.row_cells(to).is_empty() && to > 0 {
            to -= 1;
            return self.row_cells(to).end as i64 - w;
        }
        self.row_start(to) + pos % bpr
    }

    /// The first whole cell on a row.
    pub(super) fn row_cell(&self, row: usize) -> usize {
        self.align(self.row_start(row).max(0) as usize).min(self.last_cell())
    }

    /// Clear, keeping what was there for `Ctrl+Shift+R`.
    pub fn clear_selection(&mut self) {
        if self.has_selection() {
            self.last_sel = Some(self.full_selection());
        }
        self.sel.clear();
        self.anchor = None;
    }

    /// Turn the block being drawn into a finished one, so another can be started.
    pub fn commit_block(&mut self) {
        if let Some(b) = self.active_block() {
            self.sel.blocks.push(b);
        }
        self.anchor = None;
    }

    pub fn cycle_selection_mode(&mut self) {
        self.sel.mode = self.sel.mode.next();
        self.note = Some(format!("selection mode: {}", self.sel.mode.label()));
    }

    /// `Alt+Shift+D`: select changed cells; again: only increased, then only decreased.
    pub fn select_changes(&mut self, add: bool) {
        let layout = self.layout();
        let which = self.next_change;
        let cells = selection::changed_cells(self.image.data(), self.image.baseline(), &layout, self.view.mode, self.view.signed, which);
        if !add {
            self.clear_selection();
        } else {
            self.commit_block();
        }
        let count: usize = cells.iter().map(|r| r.len() / layout.width).sum::<usize>();
        self.sel.add_cells(cells);
        self.next_change = match which {
            Change::Any => Change::Up,
            Change::Up => Change::Down,
            Change::Down => Change::Any,
        };
        let what = match which {
            Change::Any => "changed",
            Change::Up => "increased",
            Change::Down => "decreased",
        };
        self.note = Some(format!(
            "{count} {what} cells selected (Alt+Shift+D again: {})",
            match self.next_change {
                Change::Any => "all changes",
                Change::Up => "only increased",
                Change::Down => "only decreased",
            }
        ));
    }

    /// Drop selected cells that went up, went down, or did not change.
    pub fn drop_cells(&mut self, which: Option<Change>) {
        let layout = self.layout();
        let (mode, signed) = (self.view.mode, self.view.signed);
        let (data, base) = (self.image.data(), self.image.baseline());
        let mut sel = self.full_selection();
        sel.retain(&layout, |at| {
            let now = mode.number(le_core::decode(data, at, mode).unwrap_or(0), signed);
            let was = mode.number(le_core::decode(base, at, mode).unwrap_or(0), signed);
            match which {
                Some(Change::Up) => !(now > was),
                Some(Change::Down) => !(now < was),
                _ => data[at..at + layout.width] != base[at..at + layout.width],
            }
        });
        self.anchor = None;
        self.sel = sel;
        self.note = Some(format!("{} cells left selected", self.sel.cell_count(&layout)));
    }

    /// Select explicit byte ranges, as from a loaded file.
    pub fn select_ranges(&mut self, ranges: Vec<std::ops::Range<usize>>) {
        self.clear_selection();
        let mut loaded = Selection { mode: self.sel.mode, ..Selection::default() };
        loaded.add_cells(ranges);
        // Show it: a jump clears the selection, so put the loaded one back after.
        if let Some((lo, _)) = loaded.bounds(&self.layout()) {
            self.jump(lo);
        }
        self.sel = loaded;
    }

    pub(crate) fn last_cell(&self) -> usize {
        let w = self.view.mode.width();
        if self.image.len() < self.first_cell() + w {
            return self.first_cell();
        }
        self.align(self.image.len() - w)
    }

    /// Move the cursor to `target` (clamped and cell-aligned), optionally extending the selection.
    pub fn move_cursor(&mut self, target: i64, extend: bool) {
        self.hit_offset = None;
        let clamped = target.clamp(self.first_cell() as i64, self.last_cell() as i64) as usize;
        let aligned = self.align(clamped);
        if extend {
            if self.anchor.is_none() {
                self.anchor = Some(self.cursor);
            }
        } else {
            self.clear_selection();
        }
        if aligned != self.cursor {
            // A later edit somewhere else is its own undo step.
            self.changes.seal();
        }
        self.cursor = aligned;
        self.nibble = 0;
        self.ensure_cursor_visible();
    }

    pub fn ensure_cursor_visible(&mut self) {
        let row = self.row_of(self.cursor) as f64;
        let rh = self.row_h as f64;
        let top = row * rh;
        let bottom = top + rh;
        if top < self.scroll_px {
            self.scroll_px = top;
        } else if bottom > self.scroll_px + self.view_h as f64 {
            self.scroll_px = bottom - self.view_h as f64;
        }
    }
}
