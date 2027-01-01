//! Each overview is in its own file's coordinates. The existing connection
//! applies the comparison offset once, when the other pane follows a jump.
use eframe::egui::{self, Align2, FontId, Mesh, Pos2, Rect, Sense, Shape, Stroke, Ui};

use crate::grid::{HexGrid, MapLabel};
use crate::theme::{ACTIVE_MAP, pal};

pub(super) fn split_title(mut title: Rect, grid: &HexGrid) -> (Rect, Option<Rect>) {
    let k = le_ui::ribbon::scale();
    if !grid.map_locations || grid.map_labels.is_empty() || title.width() < 310.0 * k {
        return (title, None);
    }
    let mut overview = title;
    // A common start keeps the two tracks aligned even for long project names.
    title.max.x = title.left() + (title.width() * 0.26).clamp(146.0 * k, 248.0 * k);
    overview.min.x = title.right() + 8.0;
    (title, Some(overview))
}

fn address(m: &MapLabel) -> String {
    format!("{:06X}–{:06X}", m.range.start, m.range.end.saturating_sub(1))
}

pub(super) fn strip(ui: &mut Ui, rect: Rect, side: usize, grid: &mut HexGrid) {
    let p = pal();
    let k = le_ui::ribbon::scale();
    let painter = ui.painter().with_clip_rect(rect);
    let centre = rect.center().y;
    let count = grid.map_labels.len();
    let label = if count == 1 { "1 map".to_owned() } else { format!("{count} maps") };
    painter.text(Pos2::new(rect.left(), centre), Align2::LEFT_CENTER, label, FontId::proportional(11.0 * k), p.muted);

    let address_room = if rect.width() >= 320.0 * k { 122.0 * k } else { 0.0 };
    let track =
        Rect::from_min_max(Pos2::new(rect.left() + 72.0 * k, centre - 4.0), Pos2::new(rect.right() - address_room - 6.0, centre + 4.0));
    let response = ui.interact(track.expand2(egui::vec2(0.0, 5.0)), ui.scope_id().with(("map-locations", side)), Sense::click());
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, format!("Map locations in {}", ["A", "B"][side])));
    let bytes = grid.image.len().max(1);
    let scale = track.width() / bytes as f32;
    let x = |at: usize| track.left() + at.min(bytes) as f32 * scale;
    let marker = |m: &MapLabel| {
        let left = x(m.range.start).min(track.right() - 2.0);
        Rect::from_min_max(Pos2::new(left, track.top()), Pos2::new(x(m.range.end).max(left + 2.0), track.bottom()))
    };
    painter.rect_filled(track, 2.0, p.line);
    // Merge adjacent sub-pixel definitions. This keeps a dense pack to at
    // most one rectangle per screen column, without a widget per map.
    let mut mesh = Mesh::default();
    let mut merged: Option<Rect> = None;
    let mut hovered = None;
    let mut distance = 4.0;
    let pointer = response.hover_pos().or_else(|| response.interact_pointer_pos());
    for m in &grid.map_labels {
        if m.range.is_empty() || m.range.start >= bytes {
            continue;
        }
        let r = marker(m);
        if let Some(pos) = pointer {
            let d = (pos.x - pos.x.clamp(x(m.range.start), x(m.range.end))).abs();
            if d < distance {
                distance = d;
                hovered = Some(m);
            }
        }
        if let Some(run) = merged.as_mut() {
            if r.left() <= run.right() + 0.5 {
                run.max.x = run.right().max(r.right());
                continue;
            }
            mesh.add_colored_rect(*run, grid.colours.map);
        }
        merged = Some(r);
    }
    if let Some(run) = merged {
        mesh.add_colored_rect(run, grid.colours.map);
        painter.add(Shape::mesh(mesh));
    }

    let active = grid.active_map();
    if let Some(m) = active {
        painter.rect_filled(marker(m).expand(1.5), 1.0, ACTIVE_MAP);
    } else {
        painter.vline(x(grid.cursor), centre - 6.0..=centre + 6.0, Stroke::new(1.5, p.ink));
    }
    if address_room > 0.0 {
        let text = hovered.or(active).map(address).unwrap_or_else(|| format!("{:06X}", grid.cursor));
        painter.text(Pos2::new(rect.right() - 3.0, centre), Align2::RIGHT_CENTER, text, FontId::monospace(11.0 * k), p.ink);
    }
    if let Some(m) = hovered {
        let start = m.range.start;
        painter.rect_stroke(marker(m).expand(1.0), 1.0, Stroke::new(1.0, p.ink), egui::StrokeKind::Outside);
        let clicked = response.clicked();
        response.on_hover_cursor(egui::CursorIcon::PointingHand).on_hover_ui(|ui| {
            if grid.map_names {
                ui.label(&m.text);
            }
            ui.monospace(address(m));
            ui.weak("Click to go to this map");
        });
        if clicked {
            grid.jump(start);
            ui.ctx().request_repaint();
        }
    }
}
