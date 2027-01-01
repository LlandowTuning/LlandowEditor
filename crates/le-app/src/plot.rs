//! The 2D plot linked to the hex grid (SPEC3 HEX-6, spike subset).
//!
//! The plot draws a window of cells as a line, one value per cell. It shares the
//! grid's cursor, selection, data mode and edits:
//!
//! - click or drag in the plot moves the grid's cursor / selection (Shift+click
//!   extends, Ctrl+drag adds a block); every selection mode is drawn as it is;
//! - moving the cursor or scrolling the grid brings the same place into the plot;
//! - the wheel over the plot pans it and takes the grid along; Ctrl+wheel zooms
//!   around the pointer; a right- or middle-button drag pans too;
//! - the scrollbar along the bottom (as in WinOLS) shows where the window is in
//!   the whole file, with the overview colours, difference and search-hit ticks;
//!   drag its thumb or click beside it to move there;
//! - map data and axes have separate bands, boundaries and a shared label row.
//!   Double-click a map's band or name to open it in the map editor.
//!
//! A long window is reduced to one min/max pair per pixel column, so a spike of
//! one cell is still visible with the whole file on screen. The reduction is
//! cached and only redone when the window, the mode or the bytes change.

mod marks;

use std::ops::Range;

use eframe::egui::{Align2, Color32, FontId, Mesh, Painter, Pos2, Rect, Sense, Shape, Stroke, StrokeKind, Ui, Vec2, Visuals};
use le_core::overview::Class;
use le_core::{DataMode, min_max_buckets};
use std::sync::Arc;

use crate::grid::{self, HexGrid};

const MIN_SPAN: usize = 16;
const DEFAULT_SPAN: usize = 2048;
const HEADER_H: f32 = 18.0;
/// The scrollbar along the bottom.
const BAR_H: f32 = 14.0;

#[derive(PartialEq, Eq, Clone, Copy)]
struct CacheKey {
    /// Aligned to the grid's first cell, so a new alignment changes the key.
    start: usize,
    span: usize,
    buckets: usize,
    mode: DataMode,
    signed: bool,
    revision: u64,
    fit: bool,
}

struct Cache {
    key: CacheKey,
    /// Smallest and largest number per column.
    current: Vec<(f64, f64)>,
    /// Baseline values, only filled when the image has changes.
    baseline: Vec<(f64, f64)>,
    /// Unpadded extremes for this file and its baseline. Comparison changes
    /// can then rescale the plot without reducing the primary image again.
    bounds: (f64, f64),
    range: (f64, f64),
    /// Per bucket: does any byte in it differ from the baseline?
    changed: Vec<bool>,
}

struct OtherCache {
    key: (usize, usize, usize, DataMode, bool, i64, u64),
    // Revisions are local to a comparison. A replacement file can reuse one.
    bytes: std::sync::Weak<Vec<u8>>,
    values: Arc<[(f64, f64)]>,
    bounds: (f64, f64),
}

fn finite_bounds<'a>(values: impl Iterator<Item = &'a (f64, f64)>) -> (f64, f64) {
    values
        .flat_map(|&(lo, hi)| [lo, hi])
        .filter(|v| v.is_finite())
        .fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), v| (lo.min(v), hi.max(v)))
}

fn fitted_range((lo, hi): (f64, f64)) -> (f64, f64) {
    if lo > hi {
        return (0.0, 1.0);
    }
    // Keep a flat trace visible even for floats too large to add 1 to.
    let pad = if lo == hi { (lo.abs() * 0.04).max(1.0) } else { (hi - lo) * 0.04 };
    (lo - pad, hi + pad)
}

/// A second curve drawn with the trace (the compare workspace): another
/// file's bytes, lined up so that byte `o` here is byte `o + shift` there.
pub struct OtherCurve {
    pub bytes: std::sync::Arc<Vec<u8>>,
    pub shift: i64,
    /// Changes whenever `bytes` do.
    pub revision: u64,
    pub colour: Color32,
    /// Fill between the two curves where this one is higher, and lower.
    pub higher: Color32,
    pub lower: Color32,
    /// Also draw the grid's baseline (the side's reference) in full, faintly.
    pub reference: bool,
}

pub struct Plot2D {
    /// Cells shown across the plot.
    pub span_cells: usize,
    /// Byte offset of the first cell shown.
    pub start: usize,
    /// How many times the min/max reduction has been recomputed.
    pub cache_builds: u64,
    pan_accum: f64,
    dragging: bool,
    moved_by_plot: bool,
    last_cursor: usize,
    last_top: usize,
    /// Previous cell layout, used to preserve the byte window when it changes.
    last_width: usize,
    last_first: usize,
    cache: Option<Cache>,
    /// Data area from the last frame.
    area: Rect,
    /// Scrollbar from the last frame.
    bar_area: Rect,
    /// Scale the values to what is in the window rather than the type's range.
    pub fit: bool,
    /// Mark the visible hex range with a thin line above the plot.
    pub hex_area: bool,
    /// Write each map's name at the top of its band.
    pub map_names: bool,
    /// Dragging the scrollbar thumb: where in the thumb it was grabbed, in points.
    dragging_bar: Option<f32>,
    /// A right- or middle-button drag is panning.
    panning: bool,
    /// The scrollbar strip and what it was made for.
    strip: Option<((usize, (u64, bool, u64)), Vec<Option<Class>>, Vec<bool>, Vec<bool>)>,
    /// The selection's byte ranges, and the selection and layout they were made from.
    sel: Option<Arc<[Range<usize>]>>,
    /// Bumped when `sel` is rebuilt.
    sel_gen: u64,
    /// Which columns of the window are selected, for (window, buckets, sel_gen).
    sel_cols: Option<((usize, usize, usize, u64), Vec<bool>)>,
    /// A second curve, and its reduction with what it was made for.
    pub other: Option<OtherCurve>,
    other_cache: Option<OtherCache>,
    /// The baseline over the whole window, for `OtherCurve::reference`.
    reference_cache: Option<(CacheKey, Vec<(f64, f64)>)>,
}

impl Default for Plot2D {
    fn default() -> Self {
        Self {
            span_cells: DEFAULT_SPAN,
            start: 0,
            cache_builds: 0,
            pan_accum: 0.0,
            dragging: false,
            moved_by_plot: false,
            last_cursor: 0,
            last_top: 0,
            last_width: 0,
            last_first: 0,
            cache: None,
            area: Rect::NOTHING,
            bar_area: Rect::NOTHING,
            fit: false,
            hex_area: true,
            map_names: true,
            dragging_bar: None,
            panning: false,
            strip: None,
            sel: None,
            sel_gen: 0,
            sel_cols: None,
            other: None,
            other_cache: None,
            reference_cache: None,
        }
    }
}

impl Plot2D {
    fn total_cells(grid: &HexGrid) -> usize {
        grid.image.len().saturating_sub(grid.first_cell()) / grid.view.mode.width()
    }

    fn start_cell(&self, grid: &HexGrid) -> usize {
        self.start.saturating_sub(grid.first_cell()) / grid.view.mode.width()
    }

    /// Keep the span and start legal for the image and the current cell width.
    fn clamp(&mut self, grid: &HexGrid) {
        let w = grid.view.mode.width();
        let first = grid.first_cell();
        let total = Self::total_cells(grid);
        // Convert the old span before clamping it in the new width. A
        // whole-file view must still show every complete cell after a shift.
        if self.last_width != 0 && (self.last_width != w || self.last_first != first) {
            let previous = grid.image.len().saturating_sub(self.last_first) / self.last_width;
            self.span_cells = if self.span_cells >= previous { total } else { self.span_cells * self.last_width / w };
            if self.last_width != w {
                self.settle(grid);
            }
        }
        self.last_width = w;
        self.last_first = first;
        self.span_cells = self.span_cells.clamp(MIN_SPAN.min(total), total);
        let max_start = first.min(grid.image.len()) + (total - self.span_cells) * w;
        self.start = grid.align(self.start).min(max_start);
    }

    /// Byte offset one past the last cell shown.
    pub fn end(&self, grid: &HexGrid) -> usize {
        self.start + self.span_cells * grid.view.mode.width()
    }

    /// Change the span by `factor` (below 1 zooms in), keeping the cell at
    /// `anchor` (0 = left edge, 1 = right edge) where it is.
    pub fn zoom(&mut self, factor: f64, anchor: f64, grid: &HexGrid) {
        self.clamp(grid);
        let w = grid.view.mode.width();
        let anchor = anchor.clamp(0.0, 1.0);
        let anchor_cell = self.start_cell(grid) as f64 + anchor * self.span_cells as f64;
        let total = Self::total_cells(grid).max(1);
        let new_span = ((self.span_cells as f64 * factor).round() as usize).clamp(MIN_SPAN.min(total), total);
        let new_start = (anchor_cell - anchor * new_span as f64).round().max(0.0) as usize;
        self.span_cells = new_span;
        self.start = grid.first_cell() + new_start * w;
        self.clamp(grid);
    }

    /// Zoom by `factor` around the hex view's cursor when it is in the window,
    /// else around the middle (the ribbon's buttons).
    pub fn zoom_at_cursor(&mut self, factor: f64, grid: &HexGrid) {
        self.clamp(grid);
        let (start, end) = (self.start, self.end(grid));
        let anchor =
            if (start..end).contains(&grid.cursor) && end > start { (grid.cursor - start) as f64 / (end - start) as f64 } else { 0.5 };
        self.zoom(factor, anchor, grid);
    }

    /// True when the whole file is in the window.
    pub fn shows_all(&self, grid: &HexGrid) -> bool {
        self.span_cells >= Self::total_cells(grid)
    }

    /// Move the window by a (possibly fractional) number of cells and take the grid along.
    pub fn pan_cells(&mut self, cells: f64, grid: &mut HexGrid) {
        self.clamp(grid);
        if self.span_cells == 0 {
            return;
        }
        self.pan_accum += cells;
        let whole = self.pan_accum.trunc();
        self.pan_accum -= whole;
        if whole == 0.0 {
            return;
        }
        let last = Self::total_cells(grid) - self.span_cells;
        let cell = self.start_cell(grid).saturating_add_signed(whole as isize).min(last);
        self.start = grid.first_cell() + cell * grid.view.mode.width();
        grid.scroll_to_offset(self.start);
        self.moved_by_plot = true;
    }

    /// Bring `offset` into the window with the smallest move.
    fn reveal(&mut self, offset: usize, grid: &HexGrid) {
        let w = grid.view.mode.width();
        let span_bytes = self.span_cells * w;
        if offset < self.start {
            self.start = offset;
        } else if offset + w > self.start + span_bytes {
            self.start = offset + w - span_bytes;
        }
        self.clamp(grid);
    }

    /// Screen x of the middle of the cell at `offset`, from the last frame.
    #[cfg_attr(not(test), allow(dead_code))]
    pub fn x_of(&self, offset: usize, grid: &HexGrid) -> Option<f32> {
        let w = grid.view.mode.width();
        if offset < self.start || offset >= self.end(grid) {
            return None;
        }
        let cell = ((offset - self.start) / w) as f32 + 0.5;
        Some(self.area.left() + cell / self.span_cells as f32 * self.area.width())
    }

    /// Vertical middle of the data area, from the last frame.
    #[cfg_attr(not(test), allow(dead_code))]
    pub fn mid_y(&self) -> f32 {
        self.area.center().y
    }

    fn offset_at(&self, x: f32, area: Rect, grid: &HexGrid) -> usize {
        let frac = ((x - area.left()) / area.width().max(1.0)).clamp(0.0, 1.0) as f64;
        let cell = ((frac * self.span_cells as f64).floor() as usize).min(self.span_cells.saturating_sub(1));
        self.start + cell * grid.view.mode.width()
    }

    fn x_of_cursor_on_bar(&self, bar: Rect, grid: &HexGrid) -> Option<f32> {
        let total = Self::total_cells(grid);
        let cell = grid.cursor.saturating_sub(grid.first_cell()) / grid.view.mode.width();
        (cell < total).then(|| bar.left() + cell as f32 / total as f32 * bar.width())
    }

    /// The scrollbar's strip for `cols` columns, rebuilt only when it would change.
    fn strip(&mut self, grid: &mut HexGrid, cols: usize) -> (Vec<Option<Class>>, Vec<bool>, Vec<bool>) {
        let key = (cols, grid.overview_key());
        if self.strip.as_ref().is_none_or(|(k, ..)| *k != key) {
            let (c, d, h) = grid.overview_strip(cols);
            self.strip = Some((key, c, d, h));
        }
        let (_, c, d, h) = self.strip.as_ref().unwrap();
        (c.clone(), d.clone(), h.clone())
    }

    /// For each column of the current window, whether any selected byte falls in it.
    /// The selection's ranges are rebuilt only when the selection or layout changes;
    /// the columns only when those or the window change.
    fn selected_columns(&mut self, grid: &HexGrid) -> Vec<bool> {
        let ranges = grid.selected_ranges();
        if self.sel.as_ref().is_none_or(|s| !Arc::ptr_eq(s, &ranges)) {
            self.sel = Some(ranges.clone());
            self.sel_gen += 1;
        }
        let buckets = self.cache.as_ref().map_or(1, |c| c.current.len().max(1));
        let key = (self.start, self.span_cells, buckets, self.sel_gen);
        if self.sel_cols.as_ref().is_none_or(|(k, _)| *k != key) {
            let w = grid.view.mode.width();
            let (start, end) = (self.start, self.end(grid));
            let mut cols = vec![false; buckets];
            let first = ranges.partition_point(|r| r.end <= start);
            let col = |off: usize| ((off - start) / w * buckets / self.span_cells.max(1)).min(buckets - 1);
            for r in ranges[first..].iter().take_while(|r| r.start < end) {
                let (a, b) = (col(r.start.max(start)), col((r.end - 1).min(end - 1)));
                for c in &mut cols[a..=b] {
                    *c = true;
                }
            }
            self.sel_cols = Some((key, cols));
        }
        self.sel_cols.as_ref().unwrap().1.clone()
    }

    fn data_area(rect: Rect) -> Rect {
        Rect::from_min_max(Pos2::new(rect.left() + 6.0, rect.top() + HEADER_H), Pos2::new(rect.right() - 6.0, rect.bottom() - 6.0 - BAR_H))
    }

    fn bar_rect(rect: Rect) -> Rect {
        Rect::from_min_max(Pos2::new(rect.left() + 6.0, rect.bottom() - 2.0 - BAR_H), Pos2::new(rect.right() - 6.0, rect.bottom() - 2.0))
    }

    /// The thumb: where the window lies in the whole file.
    fn thumb(&self, bar: Rect, grid: &HexGrid) -> Rect {
        let total = Self::total_cells(grid).max(1) as f32;
        let first = self.start_cell(grid) as f32;
        let x0 = bar.left() + first / total * bar.width();
        let x1 = (x0 + self.span_cells as f32 / total * bar.width()).max(x0 + 6.0).min(bar.right());
        Rect::from_min_max(Pos2::new(x1 - (x1 - x0).max(6.0), bar.top()), Pos2::new(x1, bar.bottom()))
    }

    /// Move the window so its first cell is `cell` (taking the grid along).
    fn pan_to_cell(&mut self, cell: f64, grid: &mut HexGrid) {
        let now = self.start_cell(grid) as f64;
        self.pan_accum = 0.0;
        self.pan_cells(cell.round() - now, grid);
    }

    /// Scrollbar point `x` to the first cell of a window whose left edge sits there.
    fn bar_cell(&self, x: f32, bar: Rect, grid: &HexGrid) -> f64 {
        let total = Self::total_cells(grid) as f64;
        ((x - bar.left()) / bar.width().max(1.0)).clamp(0.0, 1.0) as f64 * total
    }

    /// Pointer handling. Call before the grid is painted, so a click in the plot
    /// moves the grid's cursor in the same frame.
    pub fn interact(&mut self, ui: &mut Ui, rect: Rect, grid: &mut HexGrid) {
        let response = ui.allocate_rect(rect, Sense::click_and_drag());
        let area = Self::data_area(rect);
        self.clamp(grid);
        self.moved_by_plot = false;
        if self.span_cells == 0 {
            self.dragging = false;
            self.dragging_bar = None;
            self.panning = false;
            return;
        }
        // A right-click that did not pan: the menu of the cell under the pointer, as in the hex view.
        let at = response
            .interact_pointer_pos()
            .or_else(|| ui.input(|i| i.pointer.hover_pos()))
            .filter(|p| area.contains(*p))
            .map(|p| self.offset_at(p.x, area, grid));
        grid.context_menu(&response, at);

        let bar = Self::bar_rect(rect);
        let (pressed, down, shift, ctrl, pointer, wheel, zoom) = ui.input(|i| {
            (
                i.pointer.primary_pressed(),
                i.pointer.primary_down(),
                i.modifiers.shift,
                i.modifiers.command || i.modifiers.ctrl,
                i.pointer.interact_pos(),
                i.smooth_scroll_delta(),
                i.zoom_delta(),
            )
        });
        let (pan_pressed, pan_down, delta) = ui.input(|i| {
            (
                i.pointer.button_pressed(eframe::egui::PointerButton::Secondary)
                    || i.pointer.button_pressed(eframe::egui::PointerButton::Middle),
                i.pointer.secondary_down() || i.pointer.middle_down(),
                i.pointer.delta(),
            )
        });

        // A right- or middle-button drag pans: the trace follows the pointer.
        if pan_pressed && response.contains_pointer() {
            self.panning = true;
        }
        if !pan_down {
            self.panning = false;
        }
        if self.panning && delta.x != 0.0 {
            self.pan_cells(-(delta.x / area.width().max(1.0)) as f64 * self.span_cells as f64, grid);
        }

        // The scrollbar: drag the thumb, or click beside it to put the window there.
        // Only when nothing (a dialog, a map window) covers the plot there.
        if pressed
            && response.contains_pointer()
            && let Some(p) = pointer.filter(|p| bar.expand(2.0).contains(*p))
        {
            let thumb = self.thumb(bar, grid);
            let grab = if thumb.contains(p) { p.x - thumb.left() } else { thumb.width() * 0.5 };
            self.dragging_bar = Some(grab);
        }
        if !down {
            self.dragging_bar = None;
        }
        if let (Some(grab), Some(p)) = (self.dragging_bar, pointer) {
            let cell = self.bar_cell(p.x - grab, bar, grid);
            self.pan_to_cell(cell, grid);
        }

        if response.hovered() {
            if zoom != 1.0 {
                let anchor = pointer.map_or(0.5, |p| ((p.x - area.left()) / area.width().max(1.0)) as f64);
                self.zoom(1.0 / zoom as f64, anchor, grid);
                self.moved_by_plot = true;
            } else if wheel != Vec2::ZERO {
                // Wheel down, or a swipe to the left, moves forward through the file.
                let px = -(wheel.y + wheel.x) as f64;
                self.pan_cells(px / area.width().max(1.0) as f64 * self.span_cells as f64, grid);
            }
        }

        if pressed && self.dragging_bar.is_none() && pointer.is_some_and(|p| response.contains_pointer() && p.y < bar.top() - 1.0) {
            self.dragging = true;
        }
        if !down {
            if self.dragging && grid.anchor == Some(grid.cursor) {
                grid.anchor = None;
            }
            self.dragging = false;
        }
        if let (true, Some(p)) = (self.dragging, pointer) {
            let target = self.offset_at(p.x, area, grid) as i64;
            if pressed {
                // As in the grid: Shift extends, Ctrl starts another block and keeps the rest.
                if ctrl && !shift {
                    grid.commit_block();
                    grid.move_cursor(target, true);
                } else {
                    grid.move_cursor(target, shift);
                }
                if !shift {
                    grid.anchor = Some(grid.cursor);
                }
            } else {
                grid.move_cursor(target, true);
            }
        }
        // Use the same map lookup and editor requests as a double-click in
        // the hex grid. The data area includes captions but excludes the scrollbar.
        if response.double_clicked()
            && !shift
            && !ctrl
            && let Some(offset) = at
            && let Some(map) = grid.map_at(offset)
        {
            let key = (map.pack_id.clone(), map.map_id.clone());
            grid.move_cursor(offset as i64, false);
            grid.clicked_map = Some(key.clone());
            grid.opened_map = Some(key);
        }
    }

    /// Take the grid's cursor and scroll position as seen: the plot was put
    /// where it should be, and is not to go looking for the cursor.
    pub fn settle(&mut self, grid: &HexGrid) {
        self.last_cursor = grid.cursor;
        self.last_top = grid.top_offset();
    }

    /// Follow the grid, then draw. Call after the grid is painted, so the plot
    /// shows this frame's cursor and scroll position.
    pub fn paint(&mut self, ui: &mut Ui, rect: Rect, grid: &mut HexGrid) {
        // Keep the annotation row inside the pointing area: its horizontal scale
        // is identical to the trace and clicking a name still positions the cursor.
        let pointer_area = Self::data_area(rect);
        let names = grid.map_locations && self.map_names && !grid.map_labels.is_empty() && pointer_area.height() >= 56.0;
        let mut area = pointer_area;
        if names {
            area.min.y += marks::ROW_HEIGHT;
        }
        self.area = area;
        self.bar_area = Self::bar_rect(rect);
        let w = grid.view.mode.width();
        self.clamp(grid);
        if self.span_cells == 0 {
            self.cache = None;
            ui.painter().text(
                rect.center(),
                Align2::CENTER_CENTER,
                "No complete cells",
                FontId::monospace(12.0),
                ui.visuals().weak_text_color(),
            );
            return;
        }
        let top = grid.top_offset();
        self.follow_grid(grid, top, w);
        let key = self.reduce(grid, area, w);
        let buckets_now = self.cache.as_ref().map_or(0, |c| c.current.len());
        let other_values = self.other_values(grid, buckets_now);
        let reference_values = self.reference_values(grid, key);
        if key.mode.is_float() || key.fit {
            let cache = self.cache.as_mut().expect("built by reduce");
            let (mut lo, mut hi) = cache.bounds;
            if let Some(other) = &self.other_cache {
                lo = lo.min(other.bounds.0);
                hi = hi.max(other.bounds.1);
            }
            cache.range = fitted_range((lo, hi));
        }
        // Owned, so the drawing below can borrow the plot freely.
        let sel_cols = if grid.has_selection() { Some(self.selected_columns(grid)) } else { None };
        let strip = self.strip(grid, Self::bar_rect(rect).width().max(1.0) as usize);

        let visuals = ui.visuals();
        let f = Frame {
            painter: ui.painter().with_clip_rect(rect),
            rect,
            area,
            pointer_area,
            start: self.start,
            span_cells: self.span_cells,
            w,
            end: self.end(grid),
            colours: grid.colours,
            weak: visuals.weak_text_color(),
        };
        f.painter.rect_filled(rect, 0.0, visuals.extreme_bg_color);
        self.paint_overlays(&f, grid, top, sel_cols.as_deref());
        self.paint_traces(&f, other_values.as_deref(), reference_values.as_deref());
        if names {
            marks::names(&f.painter, grid, area, self.start..f.end, |o| f.x_at(o), visuals);
        }
        self.paint_cursor_and_hits(&f, grid);
        self.paint_scale(&f, grid);
        self.paint_bar(&f, grid, visuals, strip);
        self.paint_header(ui, &f, grid, names);
    }

    /// Bring the grid's cursor or scroll position into the window, unless the
    /// plot itself moved them.
    fn follow_grid(&mut self, grid: &HexGrid, top: usize, w: usize) {
        if !self.dragging && !self.moved_by_plot {
            if grid.cursor != self.last_cursor {
                // A step keeps the trace still until the cursor reaches an edge; a jump
                // (a map picked in the list, a search hit, Go to) puts what was jumped to
                // in the middle: the selection if it fits, else the cursor.
                let span_bytes = self.span_cells * w;
                if grid.cursor.abs_diff(self.last_cursor) > span_bytes / 4 {
                    let (lo, hi) = grid
                        .sel
                        .bounds(&grid.layout())
                        .filter(|&(lo, hi)| lo <= grid.cursor && grid.cursor <= hi && hi - lo < span_bytes)
                        .unwrap_or((grid.cursor, grid.cursor + w - 1));
                    self.start = ((lo + hi) / 2).saturating_sub(span_bytes / 2);
                    self.clamp(grid);
                }
                self.reveal(grid.cursor, grid);
            } else if top != self.last_top {
                let visible = grid.visible_bytes();
                let span_bytes = self.span_cells * w;
                if visible >= span_bytes || top < self.start {
                    self.start = top;
                } else if top + visible > self.start + span_bytes {
                    self.start = top + visible - span_bytes;
                }
                self.clamp(grid);
            }
        }
        self.last_cursor = grid.cursor;
        self.last_top = top;
    }

    /// Reduce the window to one min/max pair per column, if anything changed.
    fn reduce(&mut self, grid: &HexGrid, area: Rect, w: usize) -> CacheKey {
        let buckets = (area.width().floor().max(1.0) as usize).min(self.span_cells);
        let key = CacheKey {
            start: self.start,
            span: self.span_cells,
            buckets,
            mode: grid.view.mode,
            signed: grid.view.signed,
            revision: grid.image.revision(),
            fit: self.fit,
        };
        if self.cache.as_ref().is_some_and(|c| c.key == key) {
            return key;
        }
        let (mode, signed) = (grid.view.mode, grid.view.signed);
        let numbers = |pairs: Vec<(u32, u32)>| -> Vec<(f64, f64)> {
            pairs.into_iter().map(|(lo, hi)| (mode.number(lo, signed), mode.number(hi, signed))).collect()
        };
        let current = numbers(min_max_buckets(grid.image.data(), self.start, self.span_cells, mode, signed, buckets));
        let (baseline, changed) = if grid.image.changed_bytes() > 0 {
            let n = current.len();
            let changed = (0..n)
                .map(|b| {
                    let from = self.start + b * self.span_cells / n * w;
                    let to = self.start + (b + 1) * self.span_cells / n * w;
                    grid.image.is_changed(from, to - from)
                })
                .collect();
            (numbers(min_max_buckets(grid.image.baseline(), self.start, self.span_cells, mode, signed, buckets)), changed)
        } else {
            (Vec::new(), Vec::new())
        };
        let bounds = if mode.is_float() || self.fit {
            // The full reference trace uses these same baseline values.
            finite_bounds(current.iter().chain(&baseline))
        } else {
            let (lo, hi) = mode.int_range(signed);
            (lo as f64, hi as f64)
        };
        self.cache = Some(Cache { key, current, baseline, bounds, range: bounds, changed });
        self.cache_builds += 1;
        key
    }

    /// Under the trace: the hex viewport rule, map bands, a map being defined,
    /// the other side's selection and this side's selection.
    fn paint_overlays(&self, f: &Frame, grid: &HexGrid, top: usize, sel_cols: Option<&[bool]>) {
        let (painter, area, colours, end) = (&f.painter, f.area, f.colours, f.end);
        // The hex viewport is a two-point rule above the data. A shaded
        // range across the trace is reserved for an actual selection.
        let (view_lo, view_hi) = (top.max(self.start), (top + grid.visible_bytes()).min(end));
        if self.hex_area && view_lo < view_hi {
            let x = f.x_at(view_lo).min(area.right() - 1.0);
            let width = (f.x_at(view_hi) - x).max(1.0);
            let rule = Rect::from_min_size(Pos2::new(x, f.pointer_area.top() - 2.0), Vec2::new(width, 2.0));
            painter.rect_filled(rule, 0.0, colours.selection);
        }

        if grid.map_locations {
            marks::bands(painter, grid, area, self.start..end, |o| f.x_at(o));
        }
        // A new or resized map under the pointer.
        if let Some((pr, line)) = &grid.map_preview
            && pr.start < end
            && pr.end > self.start
        {
            let (x0, x1) = (f.x_at(pr.start.max(self.start)), f.x_at(pr.end.min(end)));
            painter.rect_filled(
                Rect::from_min_max(Pos2::new(x0, area.top()), Pos2::new(x1.max(x0 + 1.0), area.bottom())),
                0.0,
                colours.map_preview.gamma_multiply(0.16),
            );
            let row_px = (*line / f.w) as f32 / self.span_cells as f32 * area.width();
            if *line > 0 && row_px >= 3.0 {
                let mut at = pr.start;
                while at < pr.end.min(end) {
                    if at >= self.start {
                        painter.vline(f.x_at(at), area.y_range(), Stroke::new(1.0, colours.map_preview.gamma_multiply(0.8)));
                    }
                    at += line;
                }
            }
            painter.rect_filled(
                Rect::from_min_max(Pos2::new(x0, area.bottom() - 4.0), Pos2::new(x1.max(x0 + 1.0), area.bottom())),
                0.0,
                colours.map_preview,
            );
        }
        // The other side's selection (the compare workspace), paler than this one's.
        if !grid.echo.is_empty() {
            let echo_fill = colours.selection.gamma_multiply(0.18);
            let first = grid.echo.partition_point(|r| r.end <= self.start);
            let mut last_x = f32::NEG_INFINITY;
            for r in grid.echo[first..].iter().take_while(|r| r.start < end) {
                let x0 = f.x_at(r.start.max(self.start));
                let x1 = f.x_at(r.end.min(end)).max(x0 + 1.0);
                // Thousands of short runs share a pixel: paint each pixel once.
                if x1 <= last_x {
                    continue;
                }
                let x0 = x0.max(last_x);
                painter.rect_filled(Rect::from_min_max(Pos2::new(x0, area.top()), Pos2::new(x1, area.bottom())), 0.0, echo_fill);
                last_x = x1;
            }
        }
        // The selection, in whatever mode it is: one shaded run per stretch of selected columns.
        // A complete map selection is already marked in red. Keep the normal
        // selection overlay for partial cells or several separate blocks.
        let whole_map = grid.map_locations && grid.active_map().is_some_and(|m| matches!(self.sel.as_deref(), Some([r]) if *r == m.range));
        if let Some(cols) = sel_cols
            && !whole_map
        {
            let n = cols.len().max(1) as f32;
            let sel_fill = colours.selection.gamma_multiply(0.45);
            let mut i = 0;
            while i < cols.len() {
                if !cols[i] {
                    i += 1;
                    continue;
                }
                let j = (i..cols.len()).find(|&j| !cols[j]).unwrap_or(cols.len());
                let x0 = area.left() + i as f32 / n * area.width();
                let x1 = area.left() + j as f32 / n * area.width();
                painter.rect_filled(
                    Rect::from_min_max(Pos2::new(x0, area.top()), Pos2::new(x1.max(x0 + 1.0), area.bottom())),
                    0.0,
                    sel_fill,
                );
                i = j;
            }
        }
    }

    /// The traces: the other side with the fill between, the reference or
    /// baseline, then this side's values with changes in their own colour.
    fn paint_traces(&self, f: &Frame, other_values: Option<&[(f64, f64)]>, reference_values: Option<&[(f64, f64)]>) {
        let (painter, area) = (&f.painter, f.area);
        let cache = self.cache.as_ref().expect("built by reduce");
        let base_col = f.weak.gamma_multiply(0.7);
        let (lo_v, hi_v) = cache.range;
        let y_at = |v: f64| area.bottom() - ((v - lo_v) / (hi_v - lo_v)) as f32 * area.height();
        let col_w = area.width() / cache.current.len().max(1) as f32;
        // One mesh for the whole trace: a few thousand vertices, one draw.
        let trace = |values: &[(f64, f64)], only_changed: bool, colour_for: &dyn Fn(usize) -> Color32| -> Mesh {
            let mut mesh = Mesh::default();
            let mut prev: Option<(f64, f64)> = None;
            for (i, &(lo, hi)) in values.iter().enumerate() {
                if !lo.is_finite() || !hi.is_finite() {
                    // NaN or infinite floats have no place on the scale.
                    prev = None;
                    continue;
                }
                if only_changed && !cache.changed.get(i).copied().unwrap_or(false) {
                    prev = Some((lo, hi));
                    continue;
                }
                // Where this column does not overlap the previous one, a riser joins them.
                let riser = match prev {
                    Some((plo, _)) if plo > hi => Some((hi, plo)),
                    Some((_, phi)) if phi < lo => Some((phi, lo)),
                    _ => None,
                };
                prev = Some((lo, hi));
                let x0 = area.left() + i as f32 * col_w;
                let colour = colour_for(i);
                // The value itself: full column width.
                let (yt, yb) = (y_at(hi), y_at(lo));
                let (yt, yb) = if yb - yt < 1.5 { (yt - 0.75, yt + 0.75) } else { (yt, yb) };
                mesh.add_colored_rect(Rect::from_min_max(Pos2::new(x0, yt), Pos2::new(x0 + col_w.max(1.0), yb)), colour);
                // The step from the previous column: a thin riser at the left edge.
                if let Some((from, to)) = riser {
                    let (jt, jb) = (y_at(to), y_at(from));
                    mesh.add_colored_rect(Rect::from_min_max(Pos2::new(x0, jt), Pos2::new(x0 + 1.0, jb)), colour);
                }
            }
            mesh
        };
        // The other side: fill between the curves, coloured by which is higher, then its line.
        if let (Some(other), Some(values)) = (&self.other, other_values) {
            let mut fill = Mesh::default();
            for (i, (&(lo, hi), &(olo, ohi))) in cache.current.iter().zip(values.iter()).enumerate() {
                let (mine, theirs) = ((lo + hi) * 0.5, (olo + ohi) * 0.5);
                if !mine.is_finite() || !theirs.is_finite() || mine == theirs {
                    continue;
                }
                let colour = if mine > theirs { other.higher } else { other.lower };
                let (y0, y1) = (y_at(mine), y_at(theirs));
                let x0 = area.left() + i as f32 * col_w;
                fill.add_colored_rect(
                    Rect::from_min_max(Pos2::new(x0, y0.min(y1)), Pos2::new(x0 + col_w.max(1.0), y0.max(y1))),
                    colour.gamma_multiply(0.45),
                );
            }
            painter.add(Shape::mesh(fill));
            painter.add(Shape::mesh(trace(values, false, &|_| other.colour)));
        }
        if let Some(values) = reference_values {
            painter.add(Shape::mesh(trace(values, false, &|_| base_col.gamma_multiply(0.6))));
        } else if !cache.baseline.is_empty() {
            painter.add(Shape::mesh(trace(&cache.baseline, true, &|_| base_col)));
        }
        let (changed_col, line_col) = (f.colours.changed, f.colours.trace);
        painter.add(Shape::mesh(trace(&cache.current, false, &|i| {
            if cache.changed.get(i).copied().unwrap_or(false) { changed_col } else { line_col }
        })));
    }

    /// The cursor, and a mark along the top for each column that holds a search hit.
    fn paint_cursor_and_hits(&self, f: &Frame, grid: &HexGrid) {
        let (painter, area, colours, end, w) = (&f.painter, f.area, f.colours, f.end, f.w);
        if grid.cursor >= self.start && grid.cursor < end {
            let x0 = f.x_at(grid.cursor);
            let x1 = f.x_at(grid.cursor + w).max(x0 + 1.0);
            let cursor = Rect::from_min_max(Pos2::new(x0, area.top()), Pos2::new(x1, area.bottom()));
            painter.rect_filled(cursor, 0.0, colours.cursor.gamma_multiply(0.6));
            painter.vline(x0, area.y_range(), Stroke::new(1.0, colours.cursor));
        }
        let hits = grid.hits();
        if hits.is_empty() {
            return;
        }
        let first = hits.partition_point(|&h| h < self.start);
        let n = self.cache.as_ref().map_or(0, |c| c.current.len()).max(1);
        let col_w = area.width() / n as f32;
        let mut last_col = usize::MAX;
        for &h in hits[first..].iter().take_while(|&&h| h < end) {
            let col = ((h - self.start) / w * n / self.span_cells.max(1)).min(n - 1);
            if col == last_col {
                continue;
            }
            last_col = col;
            let x = area.left() + col as f32 * col_w;
            painter.rect_filled(Rect::from_min_size(Pos2::new(x, area.top()), Vec2::new(col_w.max(2.0), 4.0)), 0.0, colours.hit);
        }
    }

    /// The scale: the shown value at the top and bottom edges.
    fn paint_scale(&self, f: &Frame, grid: &HexGrid) {
        let (lo_v, hi_v) = self.cache.as_ref().expect("built by reduce").range;
        let small = FontId::monospace(10.0);
        let view = &grid.view;
        let shown = |n: f64| {
            let v = if view.scaled() { n * view.factor + view.offset } else { n };
            let d = if view.mode.is_float() || view.scaled() { view.digits() } else { 0 };
            format!("{v:.d$} {}", view.unit).trim_end().to_string()
        };
        let area = f.area;
        f.painter.text(Pos2::new(area.left() + 2.0, area.top() + 5.0), Align2::LEFT_TOP, shown(hi_v), small.clone(), f.weak);
        f.painter.text(Pos2::new(area.left() + 2.0, area.bottom() - 1.0), Align2::LEFT_BOTTOM, shown(lo_v), small, f.weak);
    }

    /// The scrollbar along the bottom: overview colours, difference and hit ticks, the thumb.
    fn paint_bar(&self, f: &Frame, grid: &HexGrid, visuals: &Visuals, strip: (Vec<Option<Class>>, Vec<bool>, Vec<bool>)) {
        let (painter, colours) = (&f.painter, f.colours);
        let bar = Self::bar_rect(f.rect);
        painter.rect_filled(bar, 2.0, visuals.faint_bg_color);
        let (classes, diffs, hit_ticks) = strip;
        let cols = classes.len().max(1) as f32;
        let run = |colour_at: &dyn Fn(usize) -> Option<Color32>, y0: f32, y1: f32| {
            let mut i = 0;
            while i < classes.len() {
                let c = colour_at(i);
                let j = (i + 1..classes.len()).find(|&j| colour_at(j) != c).unwrap_or(classes.len());
                if let Some(c) = c {
                    let x0 = bar.left() + i as f32 / cols * bar.width();
                    let x1 = bar.left() + j as f32 / cols * bar.width();
                    painter.rect_filled(Rect::from_min_max(Pos2::new(x0, y0), Pos2::new(x1.max(x0 + 1.0), y1)), 0.0, c);
                }
                i = j;
            }
        };
        run(&|i| classes[i].and_then(|c| grid::class_colour(c, &colours)), bar.top() + 3.0, bar.bottom() - 3.0);
        run(&|i| diffs[i].then_some(colours.changed), bar.bottom() - 3.0, bar.bottom());
        run(&|i| hit_ticks[i].then_some(colours.hit), bar.top(), bar.top() + 3.0);
        let thumb = self.thumb(bar, grid);
        painter.rect_filled(thumb, 3.0, visuals.widgets.inactive.bg_fill.gamma_multiply(0.5));
        painter.rect_stroke(thumb, 3.0, Stroke::new(1.0, visuals.widgets.hovered.fg_stroke.color), StrokeKind::Inside);
        if let Some(x) = self.x_of_cursor_on_bar(bar, grid) {
            painter.vline(x, bar.y_range(), Stroke::new(1.0, colours.cursor));
        }
    }

    /// The header: window, zoom, the value under the pointer and the name of
    /// the map there (or the active one).
    fn paint_header(&self, ui: &Ui, f: &Frame, grid: &HexGrid, names: bool) {
        let (painter, area, rect, end) = (&f.painter, f.area, f.rect, f.end);
        let visuals = ui.visuals();
        let font = FontId::monospace(12.0);
        let per_px = self.span_cells as f32 / area.width().max(1.0);
        let zoom = if per_px >= 1.0 { format!("{per_px:.0} cells/pt") } else { format!("{:.0} pt/cell", 1.0 / per_px) };
        let header = painter.text(
            Pos2::new(area.left(), rect.top() + 2.0),
            Align2::LEFT_TOP,
            format_args!("{:08X}–{:08X}  ·  {} cells  ·  {zoom}", self.start, end.saturating_sub(1), self.span_cells),
            font.clone(),
            f.weak,
        );
        let covered = !ui.ctx().rect_contains_pointer(ui.layer_id(), f.pointer_area);
        let hover = ui.input(|i| i.pointer.hover_pos()).filter(|p| f.pointer_area.contains(*p) && !covered);
        let mut right = rect.right();
        if let Some(p) = hover {
            let offset = self.offset_at(p.x, area, grid);
            if let Some(v) = grid.image.read(offset, grid.view.mode) {
                right = painter
                    .text(
                        Pos2::new(area.right(), rect.top() + 2.0),
                        Align2::RIGHT_TOP,
                        format_args!("{offset:08X}  =  {} {}", grid.view.format_value(v), grid.view.unit),
                        font,
                        f.colours.trace,
                    )
                    .left();
            }
        }
        // Even a one-pixel map can be identified without zooming in.
        let room = right - header.right() - 20.0;
        if names
            && room > 30.0
            && let Some(m) = hover.and_then(|p| grid.map_at(self.offset_at(p.x, area, grid))).or_else(|| grid.active_map())
            && m.range.end > self.start
            && m.range.start < end
        {
            let mut job =
                eframe::egui::text::LayoutJob::simple_singleline(m.text.clone(), FontId::proportional(12.0), visuals.text_color());
            job.wrap = eframe::egui::text::TextWrapping::truncate_at_width(room);
            painter.galley(Pos2::new(header.right() + 10.0, header.top()), painter.layout_job(job), visuals.text_color());
        }
    }
}

/// What the parts of one frame of the plot are drawn with.
struct Frame {
    painter: Painter,
    rect: Rect,
    /// Where the trace is drawn (below the map-name row, if any).
    area: Rect,
    /// Where the pointer works: the trace and the map-name row.
    pointer_area: Rect,
    start: usize,
    span_cells: usize,
    /// Bytes per cell.
    w: usize,
    end: usize,
    colours: crate::theme::Colours,
    weak: Color32,
}

impl Frame {
    /// The x of a file offset in the window.
    fn x_at(&self, offset: usize) -> f32 {
        let cell = (offset.saturating_sub(self.start) / self.w) as f32;
        self.area.left() + (cell / self.span_cells as f32).min(1.0) * self.area.width()
    }
}

impl Plot2D {
    /// The other curve's min/max per column of the current window, lined up
    /// with this one's columns. Columns with no counterpart there are NaN.
    fn other_values(&mut self, grid: &HexGrid, buckets: usize) -> Option<Arc<[(f64, f64)]>> {
        let Some(other) = self.other.as_ref() else {
            self.other_cache = None;
            return None;
        };
        let (mode, signed) = (grid.view.mode, grid.view.signed);
        let key = (self.start, self.span_cells, buckets, mode, signed, other.shift, other.revision);
        let bytes = Arc::downgrade(&other.bytes);
        if self.other_cache.as_ref().is_none_or(|cached| cached.key != key || !cached.bytes.ptr_eq(&bytes)) {
            let w = mode.width();
            let n = buckets.max(1);
            let len = other.bytes.len() as i64;
            let values = (0..buckets)
                .map(|b| {
                    let (c0, c1) = (b * self.span_cells / n, (b + 1) * self.span_cells / n);
                    let from = self.start as i64 + (c0 * w) as i64 + other.shift;
                    let to = self.start as i64 + (c1 * w) as i64 + other.shift;
                    // Whole cells inside the other file.
                    let first = if from < 0 { from + (-from + w as i64 - 1) / w as i64 * w as i64 } else { from };
                    let end = to.min(len);
                    if end - first < w as i64 {
                        return (f64::NAN, f64::NAN);
                    }
                    let cells = ((end - first) / w as i64) as usize;
                    match min_max_buckets(&other.bytes, first as usize, cells, mode, signed, 1).first() {
                        Some(&(lo, hi)) => (mode.number(lo, signed), mode.number(hi, signed)),
                        None => (f64::NAN, f64::NAN),
                    }
                })
                .collect::<Arc<[_]>>();
            let bounds = finite_bounds(values.iter());
            self.other_cache = Some(OtherCache { key, bytes, values, bounds });
        }
        self.other_cache.as_ref().map(|cache| Arc::clone(&cache.values))
    }

    /// The baseline over the whole window, when the other curve asks for it
    /// and it differs from the bytes shown.
    fn reference_values(&mut self, grid: &HexGrid, key: CacheKey) -> Option<Vec<(f64, f64)>> {
        if !self.other.as_ref().is_some_and(|o| o.reference) || grid.image.changed_bytes() == 0 {
            return None;
        }
        if self.reference_cache.as_ref().is_none_or(|(k, _)| *k != key) {
            let (mode, signed) = (key.mode, key.signed);
            let values = min_max_buckets(grid.image.baseline(), self.start, self.span_cells, mode, signed, key.buckets)
                .into_iter()
                .map(|(lo, hi)| (mode.number(lo, signed), mode.number(hi, signed)))
                .collect();
            self.reference_cache = Some((key, values));
        }
        self.reference_cache.as_ref().map(|(_, v)| v.clone())
    }
}

/// Lay out the plot above the grid and run both, in the order that keeps them
/// in step within one frame: plot input, grid, plot drawing.
pub fn show_linked(ui: &mut Ui, grid: &mut HexGrid, plot: Option<&mut Plot2D>) {
    grid.handle_keys(ui);
    let full = ui.available_rect_before_wrap();
    match plot {
        Some(plot) => {
            let plot_h = (full.height() * 0.3).clamp(60.0, 320.0).min(full.height() * 0.5);
            let plot_rect = Rect::from_min_size(full.min, Vec2::new(full.width(), plot_h));
            let grid_rect = Rect::from_min_max(Pos2::new(full.left(), plot_rect.bottom() + 2.0), full.max);
            plot.interact(ui, plot_rect, grid);
            grid.show_in(ui, grid_rect);
            plot.paint(ui, plot_rect, grid);
        }
        None => grid.show_in(ui, full),
    }
}

#[cfg(test)]
mod tests;
