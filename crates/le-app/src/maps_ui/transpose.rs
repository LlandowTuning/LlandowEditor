//! Transpose in one click: a map window's rows become its columns.
//!
//! It is a change to the map's definition, saved as one step of the
//! definitions' history, as a change in Properties is. Properties has a
//! "transposed" box, which says only that the stored grid lies the other way
//! round than the size given beside it: ticked alone it does not turn a table
//! that is not square, it reads the same bytes in another order. Here the
//! size, the axes, their mirrors and their inputs change places with it, so
//! that every cell keeps its bytes and its value and is shown at (column, row)
//! of where it was.

use super::*;
use crate::theme::pal;

const NAME: &str = "Transpose";
const TIP: &str =
    "Swap rows and columns: the rows become the columns, with their axes. This changes the map's definition; Undo puts it back.";

/// `map` with the rows and columns of its display swapped. The stored cells stay where they are.
pub(super) fn transposed(map: &MapDef) -> MapDef {
    let mut turned = map.clone();
    turned.transpose = !map.transpose;
    (turned.columns, turned.rows) = (map.rows, map.columns);
    (turned.mirror_x, turned.mirror_y) = (map.mirror_y, map.mirror_x);
    std::mem::swap(&mut turned.x_axis, &mut turned.y_axis);
    std::mem::swap(&mut turned.inputs.x, &mut turned.inputs.y);
    turned
}

/// Why this window's map cannot be transposed, if it cannot.
fn refusal(map: &MapDef, win: &MapWindow) -> Option<&'static str> {
    if !win.writable {
        Some("Transpose changes the map's definition, which is read-only here")
    } else if map.cells() < 2 {
        Some("A single value has no rows and columns to swap")
    } else {
        None
    }
}

/// Rows turning into columns: a bar lying, a bar standing, and an arrow from the one to the other.
fn paint(painter: &egui::Painter, rect: Rect, colour: Color32) {
    let u = rect.width().min(rect.height()) / 16.0;
    let at = |x: f32, y: f32| Pos2::new(rect.left() + x * u, rect.top() + y * u);
    let pen = Stroke::new(1.3 * u, colour);
    painter.rect_stroke(Rect::from_min_max(at(2.0, 2.5), at(13.5, 6.0)), u, pen, StrokeKind::Middle);
    painter.rect_stroke(Rect::from_min_max(at(2.0, 2.5), at(5.5, 14.0)), u, pen, StrokeKind::Middle);
    let arc = (0..=6).map(|i| {
        let angle = (i as f32 * 15.0).to_radians();
        at(8.5 + 4.5 * angle.cos(), 8.5 + 4.5 * angle.sin())
    });
    painter.add(egui::Shape::line(arc.collect(), pen));
    painter.add(egui::Shape::line(vec![at(10.3, 11.2), at(8.5, 13.0), at(10.3, 14.8)], pen));
}

/// The toolbar's button: the size and look of the toolbar's icon buttons, with its own drawing.
pub(super) fn button(ui: &mut Ui, map: &MapDef, win: &mut MapWindow) -> bool {
    let refusal = refusal(map, win);
    let enabled = refusal.is_none();
    let (rect, r) = ui.allocate_exact_size(Vec2::splat(icons::BUTTON), if enabled { Sense::click() } else { Sense::hover() });
    r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, enabled, NAME));
    let p = pal();
    if enabled && r.is_pointer_button_down_on() {
        ui.painter().rect_filled(rect, 4.0, p.pressed_flat);
    } else if enabled && r.hovered() {
        ui.painter().rect_filled(rect, 4.0, p.hover_flat);
    }
    let colour = if enabled { p.ink } else { p.muted.gamma_multiply(0.45) };
    paint(ui.painter(), Rect::from_center_size(rect.center(), Vec2::splat(16.0)), colour);
    let clicked = r.on_hover_text(refusal.unwrap_or(TIP)).clicked();
    if clicked {
        win.requests.request(WindowRequest::Transpose);
    }
    clicked
}

/// The same command in the toolbar's "More" menu.
pub(super) fn menu_item(ui: &mut Ui, map: &MapDef, win: &mut MapWindow) -> bool {
    let refusal = refusal(map, win);
    let item = ui.add_enabled(refusal.is_none(), egui::Button::new(NAME));
    let clicked = item.on_hover_text(TIP).on_disabled_hover_text(refusal.unwrap_or_default()).clicked();
    if clicked {
        win.requests.request(WindowRequest::Transpose);
    }
    clicked
}

impl MapsUi {
    /// Carry out a window's Transpose: save the turned definition as one undo
    /// step, then show the window again, sized for the table as it now lies.
    pub(super) fn transpose_asked(&mut self, project: &mut Project, grid: &HexGrid) {
        let asked = self.windows.iter_mut().find_map(|w| {
            w.requests.take_if(|r| *r == WindowRequest::Transpose)?;
            Some((w.pack_id.clone(), w.map_id.clone(), w.serial))
        });
        let Some((pack_id, map_id, serial)) = asked else { return };
        let note = |maps: &mut MapsUi, text: String| {
            if let Some(win) = maps.windows.iter_mut().find(|w| w.serial == serial) {
                win.note = Some(text);
            }
        };
        let Some(pack) = project.pack(&pack_id) else { return };
        let Some(place) = pack.maps.iter().position(|m| m.map_id == map_id) else { return };
        let turned = transposed(&pack.maps[place]);
        if let Err(why) = turned.validate(grid.image.len()) {
            note(self, format!("Not transposed: {why}"));
            return;
        }
        let label = format!("transpose {}", turned.name);
        let mut after = pack.clone();
        after.maps[place] = turned;
        if !self.change_packs(project, &label, vec![(pack_id, Some(after))]) {
            let why = self.problem.clone().unwrap_or_else(|| "Not transposed.".into());
            note(self, why);
            return;
        }
        let Some(win) = self.windows.iter_mut().find(|w| w.serial == serial) else { return };
        // The selection turns with the table; what was typed or previewed for the old layout does not carry over.
        let (cursor, anchor, show) = (win.cursor, win.anchor, win.show_override);
        self.serial += 1;
        win.move_to(&map_id, self.serial, &self.cameras);
        win.cursor = (cursor.1, cursor.0);
        win.anchor = anchor.map(|(row, column)| (column, row));
        win.show_override = show;
        if self.focus == Some(serial) {
            self.focus = Some(self.serial);
        }
        if self.last_table == Some(serial) {
            self.last_table = Some(self.serial);
        }
        if self.follow.serial == Some(serial) {
            self.follow = Default::default();
        }
    }
}
