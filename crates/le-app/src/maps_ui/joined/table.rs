//! The joined table on screen: the values under their column breakpoints and
//! beside their row breakpoints, with a line where one part ends and the next
//! begins. Only the cells in sight are laid out.

use eframe::egui::{self, Align2, Color32, FontId, Pos2, Rect, Sense, Stroke, Ui, Vec2};
use le_core::maps::join::Kind;
use le_core::maps::{AxisDir, Edges};
use le_core::view::Show;

use super::Table;
use crate::selection_look::{OUTLINE, Sides, hue_on, ink_on};
use crate::theme::pal;

/// What is drawn, and how the window's selection lies on it.
pub(super) struct Look<'a> {
    pub table: &'a Table,
    pub show: Show,
    pub cursor: (usize, usize),
    /// The selected block.
    pub area: Edges,
    /// The window has the keyboard.
    pub focused: bool,
    /// The colour of a value that differs from the baseline.
    pub changed: Color32,
    pub selection: Color32,
    /// Bring the cursor cell into sight.
    pub reveal: bool,
}

/// What the pointer did in the table.
#[derive(Default)]
pub(super) struct Hit {
    /// A cell was pressed or dragged over: the cell, whether the press began
    /// there, and whether Shift was held.
    pub select: Option<((usize, usize), bool, bool)>,
    /// A cell was double-clicked, to type over its value.
    pub edit: Option<(usize, usize)>,
}

pub(super) fn show(ui: &mut Ui, look: &Look<'_>) -> Hit {
    let Look { table, show, cursor, area, .. } = *look;
    let def = table.joined.def();
    let (rows, cols) = (def.rows as usize, def.columns as usize);
    let font = FontId::monospace(12.0);
    let char_w = ui.ctx().fonts_mut(|f| f.glyph_width(&font, '0'));
    let (row_h, pad) = (18.0, 2.0);
    let cell_w = (def.cell_chars(show).max(table.x_chars).max(3) as f32 + 1.5) * char_w;
    let head_w = (table.y_chars.max(3) as f32 + 1.5) * char_w;
    let total = Vec2::new(head_w + cols as f32 * cell_w, row_h * (rows as f32 + 1.0));
    let (xd, yd) = (def.x_axis.digits(), def.y_axis.digits());
    let mut hit = Hit::default();
    egui::ScrollArea::both().auto_shrink(false).show_viewport(ui, |ui, viewport| {
        let (rect, response) = ui.allocate_exact_size(total, Sense::click_and_drag());
        let origin = rect.min;
        let place = |r: usize, c: usize| {
            Rect::from_min_size(
                Pos2::new(origin.x + head_w + c as f32 * cell_w, origin.y + (r as f32 + 1.0) * row_h),
                Vec2::new(cell_w, row_h),
            )
        };
        if look.reveal {
            ui.scroll_to_rect(place(cursor.0, cursor.1), None);
        }
        let visuals = ui.visuals().clone();
        let painter = ui.painter_at(rect.intersect(ui.clip_rect()));
        let first_row = ((viewport.min.y / row_h).floor() as usize).saturating_sub(1);
        let last_row = ((viewport.max.y / row_h).ceil() as usize).min(rows);
        let first_col = (((viewport.min.x - head_w) / cell_w).floor().max(0.0) as usize).min(cols);
        let last_col = (((viewport.max.x - head_w) / cell_w).ceil().max(0.0) as usize + 1).min(cols);
        let sel_fill = visuals.panel_fill.blend(look.selection);
        let sel_line = if look.focused { pal().accent } else { pal().muted };
        let several = (area.top, area.left) != (area.bottom, area.right);
        let selected = |r: usize, c: usize| (area.top..=area.bottom).contains(&r) && (area.left..=area.right).contains(&c);
        let head = |at: usize, now: usize| if at == now { visuals.text_color() } else { visuals.weak_text_color() };

        painter.rect_filled(Rect::from_min_size(origin, Vec2::new(total.x, row_h)), 0.0, visuals.faint_bg_color);
        painter.rect_filled(Rect::from_min_size(origin, Vec2::new(head_w, total.y)), 0.0, visuals.faint_bg_color);
        for c in first_col..last_col {
            let at = Pos2::new(origin.x + head_w + (c as f32 + 1.0) * cell_w - char_w * 0.75, origin.y + pad);
            painter.text(at, Align2::RIGHT_TOP, def.axis_text(AxisDir::X, c, table.x[c], xd), font.clone(), head(c, cursor.1));
        }
        let mut text = String::new();
        for r in first_row..last_row {
            let at = Pos2::new(origin.x + head_w - char_w * 0.75, origin.y + (r as f32 + 1.0) * row_h + pad);
            painter.text(at, Align2::RIGHT_TOP, def.axis_text(AxisDir::Y, r, table.y[r], yd), font.clone(), head(r, cursor.0));
            for c in first_col..last_col {
                let cell = place(r, c);
                let Some(raw) = def.raw_at(&table.image, r, c) else { continue };
                let original = def.original_raw_at(&table.image, r, c).unwrap_or(raw);
                let chosen = selected(r, c);
                if chosen {
                    painter.rect_filled(cell, 0.0, sel_fill);
                    let sides = Sides { top: r == area.top, right: c == area.right, bottom: r == area.bottom, left: c == area.left };
                    sides.paint(&painter, cell, OUTLINE, sel_line);
                    // The outline alone marks a lone cell; among others the cursor has its own box.
                    if several && (r, c) == cursor {
                        Sides::ALL.paint(&painter, sides.inside(cell, OUTLINE), 1.0, ink_on(pal().ink, sel_fill));
                    }
                }
                def.shown_cell(show, raw, original, &mut text);
                let colour = match (raw != original, chosen) {
                    (true, true) => hue_on(look.changed, sel_fill),
                    (true, false) => look.changed,
                    (false, true) => ink_on(visuals.text_color(), sel_fill),
                    (false, false) => visuals.text_color(),
                };
                painter.text(Pos2::new(cell.right() - char_w * 0.75, cell.top() + pad), Align2::RIGHT_TOP, &text, font.clone(), colour);
            }
        }
        // Where one part ends and the next begins.
        let line = Stroke::new(1.0, pal().muted);
        for &start in table.joined.boundaries() {
            let _ = match table.joined.kind() {
                Kind::Rows => painter.hline(origin.x..=origin.x + total.x, origin.y + (start as f32 + 1.0) * row_h, line),
                Kind::Columns => painter.vline(origin.x + head_w + start as f32 * cell_w, origin.y..=origin.y + total.y, line),
                Kind::Bytes => continue,
            };
        }

        let cell_at = |at: Pos2| {
            let pos = at - origin;
            (pos.x >= head_w && pos.y >= row_h)
                .then(|| ((((pos.y - row_h) / row_h) as usize).min(rows - 1), (((pos.x - head_w) / cell_w) as usize).min(cols - 1)))
        };
        if let Some(cell) = response.interact_pointer_pos().and_then(cell_at) {
            if response.double_clicked() {
                hit.edit = Some(cell);
            }
            if response.clicked() || (response.is_pointer_button_down_on() && ui.input(|i| i.pointer.primary_down())) {
                hit.select = Some((cell, response.drag_started() || response.clicked(), ui.input(|i| i.modifiers.shift)));
            }
        }
    });
    hit
}
