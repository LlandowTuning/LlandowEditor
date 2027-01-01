//! What every comparison shares: how the two sides are named, how offsets
//! are written, the higher/lower colours of a cell against the other side,
//! how one pane follows the other, and how a pane (hex view, 2D view, or a
//! 2D strip above the hex view) is drawn.
//!
//! The comparison itself is `link` (two sides lined up at an offset, with
//! the connect bar) shown in `link_window` (the compare window).

use eframe::egui::{self, Color32, CursorIcon, Pos2, Rect, Sense, Vec2};
use le_core::DataMode;
use le_core::compare::{self, Direction};
use le_core::project::Project;

use crate::app::settings::PaneView;
use crate::grid::HexGrid;
use crate::plot::Plot2D;

/// Bytes of A around the cursor that Find looks for in B.
pub const FIND_WINDOW: usize = 1024;
const HANDLE_H: f32 = 6.0;
const MIN_STRIP: f32 = 40.0;

/// One side of the comparison.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    A,
    B,
}

impl Side {
    fn index(self) -> usize {
        self as usize
    }
}

/// Where a pane was looking, to tell which pane moved.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct Seen {
    cursor: usize,
    scroll: f64,
    plot_start: usize,
    plot_span: usize,
    columns: usize,
    origin: usize,
    mode: Option<DataMode>,
    zoom: f32,
}

impl Seen {
    pub(crate) fn of(grid: &HexGrid, plot: &Plot2D) -> Seen {
        Seen {
            cursor: grid.cursor,
            scroll: grid.scroll_px,
            plot_start: plot.start,
            plot_span: plot.span_cells,
            columns: grid.columns,
            origin: grid.origin % grid.bytes_per_row().max(1),
            mode: Some(grid.view.mode),
            zoom: grid.zoom,
        }
    }
}

/// `+800` or `-1A0`.
pub fn fmt_offset(o: i64) -> String {
    if o < 0 { format!("-{:X}", o.unsigned_abs()) } else { format!("+{o:X}") }
}

/// A signed hex offset: `800`, `+0x800`, `-1A0`, `$1A0`, `1A0h`.
pub fn parse_offset(text: &str) -> Option<i64> {
    let t = text.trim().replace([' ', '_'], "");
    let (neg, rest) = match t.strip_prefix('-') {
        Some(r) => (true, r),
        None => (false, t.strip_prefix('+').unwrap_or(&t)),
    };
    let rest = rest.strip_prefix("0x").or_else(|| rest.strip_prefix("0X")).or_else(|| rest.strip_prefix('$')).unwrap_or(rest);
    let rest = rest.strip_suffix('h').or_else(|| rest.strip_suffix('H')).unwrap_or(rest);
    // Only one leading sign is valid, before the optional hex prefix.
    if rest.starts_with(['+', '-']) {
        return None;
    }
    let v = i64::from_str_radix(rest, 16).ok()?;
    Some(if neg { -v } else { v })
}

/// A higher/lower colour at a strength: faint for a small difference, strong
/// for a large one, never invisible.
pub fn shade_colour(c: Color32, strength: f32) -> Color32 {
    c.gamma_multiply(0.25 + 0.6 * strength.clamp(0.0, 1.0).sqrt())
}

/// The colour of the cell at `at` of `mine` against the other side's bytes,
/// lined up so that `at` there is `at + shift`. `None` when they agree or the
/// cell has no counterpart.
#[allow(clippy::too_many_arguments)]
pub fn cell_colour(
    mine: &[u8],
    theirs: &[u8],
    at: usize,
    shift: i64,
    mode: DataMode,
    signed: bool,
    higher: Color32,
    lower: Color32,
) -> Option<Color32> {
    let t = at as i64 + shift;
    if t < 0 {
        return None;
    }
    let a = le_core::decode(mine, at, mode)?;
    let b = le_core::decode(theirs, t as usize, mode)?;
    if a == b {
        return None;
    }
    let (x, y) = (mode.number(a, signed), mode.number(b, signed));
    let span = if mode.is_float() {
        (x.abs() + y.abs()).max(f64::MIN_POSITIVE)
    } else {
        let (lo, hi) = mode.int_range(signed);
        (hi - lo) as f64
    };
    let s = compare::shade(Some(x - y), span);
    match s.direction {
        Direction::Higher => Some(shade_colour(higher, s.strength)),
        Direction::Lower => Some(shade_colour(lower, s.strength)),
        // Not a number, or bit patterns that read as the same value.
        Direction::Same => None,
    }
}

/// `own`, with the bytes that have a counterpart in `other` (byte `i` of
/// `own` is `i + shift` there) taken from `other`.
pub(crate) fn lined_up(own: &[u8], other: &[u8], shift: i64) -> Vec<u8> {
    let mut out = own.to_vec();
    let m = compare::matched_range(shift, own.len(), other.len());
    if !m.is_empty() {
        let s = (m.start as i64 + shift) as usize;
        out[m.clone()].copy_from_slice(&other[s..s + m.len()]);
    }
    out
}

/// Move `to` so that it shows what `from` shows, `shift` bytes on.
pub(crate) fn follow(from: &HexGrid, from_plot: &Plot2D, to: &mut HexGrid, to_plot: &mut Plot2D, shift: i64) {
    if to.view != from.view {
        to.set_view(from.view.clone());
    }
    if to.columns != from.columns {
        to.set_columns(from.columns);
    }
    if to.zoom != from.zoom {
        to.set_zoom(from.zoom);
    }
    // Rows start at the same bytes on both sides.
    let bpr = from.bytes_per_row().max(1) as i64;
    let phase = (from.origin as i64 + shift).rem_euclid(bpr) as usize;
    if to.origin % bpr as usize != phase && phase < to.image.len() {
        to.set_origin(phase);
    }
    let w = to.view.mode.width();
    let t = from.cursor as i64 + shift;
    if t >= 0 && (t as usize) + w <= to.image.len() && !to.is_selecting() {
        let at = to.align(t as usize);
        if to.cursor != at {
            // A linked cursor move must not stretch a finished Shift-selection
            // and turn it into a new automatic copy in the opposite direction.
            to.commit_block();
            to.cursor = at;
        }
    }
    let rh = from.row_height().max(1.0) as f64;
    let rows = from.scroll_px / rh;
    let (row, frac) = (rows.floor(), rows - rows.floor());
    let byte = from.row_start(row as usize) + shift;
    let to_row = if byte >= 0 { to.row_of(byte as usize) as f64 } else { -((-byte) as f64 / bpr as f64).ceil() };
    to.scroll_px = ((to_row + frac) * to.row_height() as f64).max(0.0);
    to_plot.span_cells = from_plot.span_cells;
    to_plot.start = (from_plot.start as i64 + shift).max(0) as usize;
    // It is where the leader's 2D view is: its own cursor does not pull it back.
    to_plot.settle(to);
}

/// Keep a report's text in `project` as a linked file. Returns the file's
/// path in the project.
pub(crate) fn attach_report(project: &mut Project, file_name: &str, text: &str) -> Result<String, String> {
    let dir = std::env::temp_dir().join(format!("lt-import-report-{}", le_core::maps::new_id()));
    std::fs::create_dir_all(&dir).map_err(|e| format!("Could not save the report: {e}"))?;
    let path = dir.join(le_core::project::attachments::safe_file_name(file_name));
    let result = std::fs::write(&path, text.as_bytes())
        .map_err(|e| format!("Could not save the report: {e}"))
        .and_then(|()| project.attach_file(None, &path).map_err(|e| format!("Could not save the report: {e}")));
    let _ = std::fs::remove_dir_all(&dir);
    result.and_then(|a| a.relative_path())
}

/// One pane: the hex view, the 2D view, or a 2D strip above the hex view with
/// a handle to drag its height. Returns true when the strip was resized.
pub(crate) fn pane(
    ui: &mut egui::Ui,
    rect: Rect,
    grid: &mut HexGrid,
    plot: &mut Plot2D,
    view: PaneView,
    strip: &mut f32,
    side: Side,
) -> bool {
    match view {
        PaneView::Hex => {
            grid.show_in(ui, rect);
            false
        }
        PaneView::Plot => {
            plot.interact(ui, rect, grid);
            plot.paint(ui, rect, grid);
            false
        }
        PaneView::Both => {
            // The hex view keeps at least half of a short pane: the strip gives way first.
            let most = (rect.height() - 60.0).min(rect.height() * 0.5).max(MIN_STRIP);
            let h = strip.clamp(MIN_STRIP, most);
            let plot_rect = Rect::from_min_size(rect.min, Vec2::new(rect.width(), h));
            let handle = Rect::from_min_size(Pos2::new(rect.left(), plot_rect.bottom()), Vec2::new(rect.width(), HANDLE_H));
            let grid_rect = Rect::from_min_max(Pos2::new(rect.left(), handle.bottom()), rect.max);
            let resp = ui.interact(handle, ui.scope_id().with(("cmp-strip", side.index())), Sense::drag());
            ui.painter().hline(handle.x_range(), handle.center().y, ui.visuals().widgets.noninteractive.bg_stroke);
            if resp.hovered() || resp.dragged() {
                ui.ctx().set_cursor_icon(CursorIcon::ResizeVertical);
            }
            let mut moved = false;
            if resp.dragged() && resp.drag_delta().y != 0.0 {
                *strip = (h + resp.drag_delta().y).clamp(MIN_STRIP, most);
                moved = true;
            }
            plot.interact(ui, plot_rect, grid);
            grid.show_in(ui, grid_rect);
            plot.paint(ui, plot_rect, grid);
            moved
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The offset was nudged while the 2D views were scrolled away from the
    /// cursors: the follower stays with the leader, it does not go back to its cursor.
    #[test]
    fn a_follower_scrolled_away_from_its_cursor_stays_where_the_leader_is() {
        use egui_kittest::Harness;
        struct S {
            grids: [HexGrid; 2],
            plots: [Plot2D; 2],
        }
        let bytes: Vec<u8> = (0..0x8000u32).map(|i| (i * 7) as u8).collect();
        let state = S {
            grids: [HexGrid::new(le_core::Image::new(bytes.clone())), HexGrid::new(le_core::Image::new(bytes))],
            plots: [Plot2D::default(), Plot2D::default()],
        };
        let mut h = Harness::builder().with_size([900.0, 400.0]).build_ui_state(
            |ui, s: &mut S| {
                let full = ui.available_rect_before_wrap();
                let half = Vec2::new(full.width(), full.height() / 2.0);
                for i in 0..2 {
                    let rect = Rect::from_min_size(Pos2::new(full.left(), full.top() + half.y * i as f32), half);
                    let [ga, gb] = &mut s.grids;
                    let [pa, pb] = &mut s.plots;
                    let (g, p) = if i == 0 { (ga, pa) } else { (gb, pb) };
                    pane(ui, rect, g, p, PaneView::Plot, &mut 100.0, if i == 0 { Side::A } else { Side::B });
                }
            },
            state,
        );
        h.run();
        for p in &mut h.state_mut().plots {
            p.span_cells = 256;
            p.start = 0x3000;
        }
        h.run();
        assert_eq!(h.state().plots.each_ref().map(|p| p.start), [0x3000, 0x3000], "scrolling the 2D view leaves the cursor behind");
        // The offset goes up by two: B is put two bytes on, and its cursor with it.
        {
            let s = h.state_mut();
            let [ga, gb] = &mut s.grids;
            let [pa, pb] = &mut s.plots;
            follow(ga, pa, gb, pb, 2);
        }
        h.run();
        h.run();
        assert_eq!(h.state().grids[1].cursor, 2);
        assert_eq!(h.state().plots.each_ref().map(|p| p.start), [0x3000, 0x3002]);
    }

    #[test]
    fn offsets_parse_and_print() {
        assert_eq!(parse_offset("800"), Some(0x800));
        assert_eq!(parse_offset("+0x800"), Some(0x800));
        assert_eq!(parse_offset("-1A0"), Some(-0x1A0));
        assert_eq!(parse_offset(" $1a0 "), Some(0x1A0));
        assert_eq!(parse_offset("1A0h"), Some(0x1A0));
        assert_eq!(parse_offset("xyz"), None);
        assert_eq!(parse_offset("--8000000000000000"), None);
        assert_eq!(parse_offset("0x+123"), None);
        assert_eq!(fmt_offset(-0x1A0), "-1A0");
        assert_eq!(fmt_offset(0x800), "+800");
    }
}
