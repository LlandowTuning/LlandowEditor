//! Annotations share the trace's byte scale. Only the active map owns
//! axis decorations, even when several maps share stored breakpoints.

use std::ops::Range;

use eframe::egui::{
    Color32, FontId, Mesh, Painter, Pos2, Rect, Shape, Visuals,
    epaint::TextShape,
    text::{LayoutJob, TextWrapping},
};

use crate::grid::{HexGrid, MapLabel};

pub(super) const ROW_HEIGHT: f32 = 16.0;
use crate::theme::ACTIVE_MAP as ACTIVE;

// Include bands which start off screen. A map can contain 65,536 cells;
// allow extra space for layouts with gaps between rows.
const LOOK_BEHIND: usize = 1 << 20;

fn visible(grid: &HexGrid, view: Range<usize>) -> impl Iterator<Item = &MapLabel> {
    let first = grid.map_labels.partition_point(|m| m.range.start < view.start.saturating_sub(LOOK_BEHIND));
    grid.map_labels[first..]
        .iter()
        .take_while(move |m| m.range.start < view.end)
        .filter(move |m| m.range.end > view.start && !m.range.is_empty())
}

/// Combine faint background maps in a single mesh, without stacking
/// translucent fills where two packs describe the same bytes.
pub(super) fn bands(painter: &Painter, grid: &HexGrid, area: Rect, view: Range<usize>, x_at: impl Fn(usize) -> f32) {
    let mut mesh = Mesh::default();
    let active = grid.active_map();
    let mut drawn_to = area.left();
    let mut last_left = f32::NEG_INFINITY;
    let mut band = |r: &Range<usize>, colour: Color32, emphasis: bool, strip: f32| {
        if r.end <= view.start || r.start >= view.end || r.is_empty() {
            return;
        }
        let left = x_at(r.start).floor().max(area.left());
        let right = x_at(r.end.min(view.end)).ceil().max(left + 1.0).min(area.right());
        let rect = |x0, x1, y| Rect::from_min_max(Pos2::new(x0, y), Pos2::new(x1, area.bottom()));
        let x = if emphasis { left } else { left.max(drawn_to) };
        if right > x {
            mesh.add_colored_rect(rect(x, right, area.top()), colour.gamma_multiply(if emphasis { 0.19 } else { 0.045 }));
            mesh.add_colored_rect(rect(x, right, area.bottom() - strip), colour.gamma_multiply(if emphasis { 1.0 } else { 0.53 }));
        }
        // Very small maps reduce to the strip instead of a fence of lines.
        if emphasis || right - left >= 6.0 {
            let line = colour.gamma_multiply(if emphasis { 1.0 } else { 0.47 });
            let width = (right - left).min(if emphasis { 1.5 } else { 1.0 });
            if r.start >= view.start && (emphasis || left >= last_left + 2.0) {
                mesh.add_colored_rect(rect(left, left + width, area.top()), line);
                last_left = left;
            }
            if r.end <= view.end && (emphasis || right > drawn_to) {
                mesh.add_colored_rect(rect(right - width, right, area.top()), line);
            }
        }
        drawn_to = drawn_to.max(right);
    };
    for m in visible(grid, view.clone()) {
        if active.is_none_or(|a| a.range != m.range) {
            band(&m.range, grid.colours.map, false, 2.0);
        }
    }
    if let Some(m) = active {
        for (range, _) in &m.axes {
            band(range, grid.colours.map_axis, true, 5.0);
        }
        band(&m.range, ACTIVE, true, 3.0);
    }
    if !mesh.is_empty() {
        painter.add(Shape::mesh(mesh));
    }
}

/// Wide maps use the caption row. A narrow map gets a rotated label
/// confined to its own band. Pixel-wide maps keep their name in the header.
pub(super) fn names(painter: &Painter, grid: &HexGrid, area: Rect, view: Range<usize>, x_at: impl Fn(usize) -> f32, visuals: &Visuals) {
    let active = grid.active_map();
    let top = area.top() - ROW_HEIGHT;
    let draw = |range: &Range<usize>, label: &str, accent: Color32, axis: bool, selected: bool| {
        if range.end <= view.start || range.start >= view.end || range.is_empty() {
            return;
        }
        let left = x_at(range.start);
        let right = x_at(range.end.min(view.end));
        let room = right - left - 4.0;
        if room < if axis { 7.0 } else { 12.0 } {
            return;
        }
        let name = label.split("  ").next().unwrap_or_default().trim();
        if name.is_empty() {
            return;
        }
        let ink = if selected { Color32::WHITE } else { visuals.text_color() };
        let mut job = LayoutJob::simple_singleline(name.to_owned(), FontId::proportional(11.0), ink);
        job.wrap = TextWrapping::truncate_at_width(room);
        let mut text = painter.layout_job(job.clone());
        let height = area.bottom() - top - 10.0;
        let vertical = !axis && text.elided && height > room;
        if vertical {
            job.wrap = TextWrapping::truncate_at_width(height);
            text = painter.layout_job(job);
        }
        let size = text.size();
        let tint = if selected { ACTIVE } else { visuals.extreme_bg_color.lerp_to_gamma(accent, if axis { 0.26 } else { 0.12 }) };
        let clip = Rect::from_min_max(Pos2::new(left, top), Pos2::new(right, area.bottom()));
        let p = painter.with_clip_rect(clip);
        if vertical {
            let x = left + (right - left - size.y) * 0.5;
            let pos = Pos2::new(x, top + 2.0 + size.x);
            let label = Rect::from_min_max(Pos2::new(x - 1.0, top), Pos2::new(x + size.y + 1.0, pos.y + 2.0));
            p.rect_filled(label, 1.0, tint.gamma_multiply(0.91));
            p.add(TextShape::new(pos, text, ink).with_angle(-std::f32::consts::FRAC_PI_2));
        } else {
            let x = if axis { (left + right - size.x) * 0.5 } else { left + 2.0 };
            let y = top + (ROW_HEIGHT - size.y) * 0.5;
            p.rect_filled(Rect::from_min_max(clip.min, Pos2::new(right, area.top())), 0.0, tint);
            p.galley(Pos2::new(x, y), text, ink);
        }
    };
    let mut free = area.left();
    for m in visible(grid, view.clone()) {
        let overlaps = |r: &Range<usize>| r.start < m.range.end && m.range.start < r.end;
        if x_at(m.range.start) < free || active.is_some_and(|a| overlaps(&a.range) || a.axes.iter().any(|(r, _)| overlaps(r))) {
            continue;
        }
        draw(&m.range, &m.text, grid.colours.map, false, false);
        free = x_at(m.range.end);
    }
    if let Some(m) = active {
        for (r, name) in &m.axes {
            draw(r, name, grid.colours.map_axis, true, false);
        }
        draw(&m.range, &m.text, ACTIVE, false, true);
    }
}
