//! Signed hex spin box shared by the hex ribbon and Open projects.
use super::{focus_ring, pal};
use crate::compare::common::parse_offset;
use eframe::egui::{self, Key, Modifiers, Role, Sense, Stroke, Ui, WidgetInfo, vec2};

const ARROWS: i8 = 14;

fn display(value: i64) -> String {
    let sign = match value.cmp(&0) {
        std::cmp::Ordering::Less => "-",
        std::cmp::Ordering::Greater => "+",
        std::cmp::Ordering::Equal => "",
    };
    format!("{sign}0x{:X}", value.unsigned_abs())
}

/// Reserve the column inside the text margin so long values scroll under
/// the caret without the text or selection painting behind the arrows.
fn arrows(ui: &mut Ui, field: &egui::Response, value: Option<i64>) -> i64 {
    let p = pal();
    let inner = field.rect.shrink(1.);
    let (_, column) = inner.split_left_right_at_x(inner.right() - f32::from(ARROWS));
    let (up, down) = column.split_top_bottom_at_fraction(0.5);
    ui.painter().vline(column.left(), column.y_range(), Stroke::new(1., p.border));
    let mut step = 0;
    for (rect, direction, label) in [(up, 1, "Increase sync offset"), (down, -1, "Decrease sync offset")] {
        let enabled = ui.is_enabled() && value.is_some_and(|v| v != direction * i64::MAX);
        let button = ui.interact(rect, field.id.with(label), if enabled { Sense::click() } else { Sense::hover() });
        button.widget_info(|| WidgetInfo::labeled(Role::Button, enabled, label));
        let fill = if button.is_pointer_button_down_on() {
            p.pressed_flat
        } else if enabled && button.hovered() {
            p.hover_flat
        } else {
            p.face
        };
        ui.painter().rect_filled(rect.shrink(0.5), 1., fill);
        let c = rect.center();
        let dy = direction as f32 * 1.8;
        let triangle = vec![c + vec2(-3., dy), c + vec2(3., dy), c - vec2(0., dy)];
        ui.painter().add(egui::Shape::convex_polygon(triangle, if enabled { p.ink } else { p.muted }, Stroke::NONE));
        focus_ring(ui, &button);
        if button.on_hover_text(format!("{label} by one byte")).clicked() {
            step = direction;
        }
    }
    step
}

/// Only unfinished edits are local. Each step commits straight to the window,
/// so its other controls immediately pick up the same offset.
pub(crate) fn sync_offset_field(ui: &mut Ui, offset: i64) -> Option<i64> {
    let id = ui.make_persistent_id("global-editor-offset");
    let mut text = ui.data(|d| d.get_temp::<String>(id)).unwrap_or_else(|| display(offset));
    let keys = if ui.is_enabled() && ui.memory(|m| m.has_focus(id)) {
        ui.input_mut(|i| {
            i.count_and_consume_key(Modifiers::NONE, Key::ArrowUp) as i64 - i.count_and_consume_key(Modifiers::NONE, Key::ArrowDown) as i64
        })
    } else {
        0
    };
    // Small type beside small labels: it follows the Text size with them.
    let k = le_ui::ribbon::scale();
    let field = ui.add(
        egui::TextEdit::singleline(&mut text)
            .id(id)
            .font(egui::FontId::monospace(11.5 * k))
            .align(egui::Align2::LEFT_CENTER)
            .min_size(ui.spacing().interact_size)
            .desired_width(79. * k)
            .margin(egui::Margin { right: 4 + ARROWS, ..egui::Margin::symmetric(4, 2) })
            .char_limit(24),
    );
    field.widget_info(|| WidgetInfo::labeled(Role::TextInput, ui.is_enabled(), "Global sync offset (hex)"));
    let mut value = parse_offset(&text);
    let steps = keys + arrows(ui, &field, value);
    if steps != 0
        && let Some(current) = value
    {
        // The shared parser accepts a magnitude up to i64::MAX for either sign.
        let next = current.saturating_add(steps).max(-i64::MAX);
        value = Some(next);
        text = display(next);
        ui.ctx().request_repaint();
    }
    if field.has_focus() {
        ui.data_mut(|d| d.insert_temp(id, text));
        if value.is_none() {
            ui.painter().rect_stroke(field.rect, 3., Stroke::new(1., pal().warning()), egui::StrokeKind::Inside);
        }
    } else {
        ui.data_mut(|d| d.remove::<String>(id));
    }
    let commit = steps != 0 || (field.lost_focus() && !ui.input(|i| i.key_pressed(Key::Escape)));
    field.on_hover_text(format!(
        "Signed hex offset for this window ({}). Up and Down step one byte. Enter applies, Esc cancels.\n+0x100 shows 0x1100 at a global address of 0x1000.",
        display(offset)
    ));
    value.filter(|&v| commit && v != offset)
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui_kittest::{Harness, kittest::Queryable};

    fn harness(start: i64) -> Harness<'static, i64> {
        crate::test_harness().with_size([200., 60.]).build_ui_state(
            |ui, value: &mut i64| {
                if let Some(next) = sync_offset_field(ui, *value) {
                    *value = next;
                }
            },
            start,
        )
    }

    #[test]
    fn buttons_stay_inside_the_field_and_cross_zero() {
        let mut h = harness(-1);
        h.run();
        let field = h.get_by_role(Role::TextInput).rect();
        for (button, expected) in [("Increase sync offset", 0), ("Increase sync offset", 1), ("Decrease sync offset", 0)] {
            let arrow = h.get_by_role_and_label(Role::Button, button);
            assert!(field.contains_rect(arrow.rect()));
            arrow.click();
            h.run();
            assert_eq!(*h.state(), expected);
        }
    }

    #[test]
    fn focused_arrows_step_the_typed_value_without_wrapping_at_the_limits() {
        let mut h = harness(0);
        h.run();
        let width = h.get_by_role(Role::TextInput).rect().width();
        h.get_by_role(Role::TextInput).click();
        h.run();
        for (text, key, expected) in [
            ("-0x10", Key::ArrowUp, -15),
            ("+0x7FFFFFFFFFFFFFFF", Key::ArrowUp, i64::MAX),
            ("-0x7FFFFFFFFFFFFFFF", Key::ArrowDown, -i64::MAX),
            ("-0x8000000000000001", Key::ArrowUp, -i64::MAX),
        ] {
            h.key_press_modifiers(Modifiers::COMMAND, Key::A);
            h.get_by_role(Role::TextInput).type_text(text);
            h.run();
            h.key_press(key);
            h.run();
            assert_eq!(*h.state(), expected);
            assert_eq!(h.get_by_role(Role::TextInput).rect().width(), width);
        }
    }
}
