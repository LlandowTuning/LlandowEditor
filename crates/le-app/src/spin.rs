//! A number box that works like a Windows spin box: the value (typed, or dragged
//! as egui allows) with up and down arrows beside it, held to repeat; the mouse
//! wheel over it and the Up/Down keys while it has focus step it too. Ctrl makes
//! a step ten times bigger.
//!
//! Use it in place of `egui::DragValue`: `ui.add(Spin::new(&mut v).range(1..=64))`.
//! The response is the number's own, so `labelled_by` and `changed` work as before.

use std::ops::RangeInclusive;

use eframe::egui::{
    self, Event, Key, Modifiers, Pos2, Rect, Response, Role, Sense, Shape, Stroke, Ui, Vec2, Widget, WidgetInfo, emath::Numeric,
};

/// First repeat after this long held, then one per `REPEAT`.
const DELAY: f64 = 0.4;
const REPEAT: f64 = 0.06;
const ARROWS_W: f32 = 14.0;

pub struct Spin<'a, N: Numeric> {
    value: &'a mut N,
    range: RangeInclusive<f64>,
    step: f64,
    decimals: Option<usize>,
}

impl<'a, N: Numeric> Spin<'a, N> {
    pub fn new(value: &'a mut N) -> Self {
        let step = if N::INTEGRAL { 1.0 } else { 0.1 };
        Spin { value, range: N::MIN.to_f64()..=N::MAX.to_f64(), step, decimals: None }
    }

    pub fn range(mut self, range: RangeInclusive<N>) -> Self {
        self.range = range.start().to_f64()..=range.end().to_f64();
        self
    }

    /// How much an arrow, a wheel notch or a key changes the value.
    pub fn step(mut self, step: f64) -> Self {
        self.step = step;
        self
    }

    pub fn max_decimals(mut self, decimals: usize) -> Self {
        self.decimals = Some(decimals);
        self
    }
}

/// A short label above the two-digit count, shared by both editor ribbons.
/// Keep the native editing, mouse wheel and repeating arrows of Spin.
pub fn columns(ui: &mut Ui, value: &mut usize) -> Response {
    ui.scope(|ui| {
        // On a ribbon: the label and the box follow the Text size, as its commands do.
        let k = le_ui::ribbon::scale();
        ui.set_min_width(48.0 * k);
        ui.spacing_mut().item_spacing.y = 1.0;
        ui.spacing_mut().interact_size = Vec2::new(27.0, 17.0) * k;
        ui.spacing_mut().button_padding = Vec2::new(3.0, 1.0);
        ui.style_mut().drag_value_text_style = egui::TextStyle::Small;
        let label = ui.add(egui::Label::new(egui::RichText::new("Columns").size(10.5 * k)).extend());
        ui.add(Spin::new(value).range(1..=64)).labelled_by(label.id)
    })
    .inner
}

impl<N: Numeric> Widget for Spin<'_, N> {
    fn ui(self, ui: &mut Ui) -> Response {
        let Spin { value, range, step, decimals } = self;
        let (lo, hi) = (*range.start(), *range.end());
        let ctrl = ui.input(|i| i.modifiers.command || i.modifiers.ctrl);
        let step_now = if ctrl { step * 10.0 } else { step };

        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 1.0;
            // The box's own Up/Down steps by 1 × its drag speed; take the keys first so
            // they step by `step`, like the arrows and the wheel.
            let id = ui.next_auto_id();
            let mut steps = 0.0;
            if ui.memory(|m| m.has_focus(id)) {
                ui.input_mut(|i| {
                    steps += i.count_and_consume_key(Modifiers::NONE, Key::ArrowUp) as f64
                        - i.count_and_consume_key(Modifiers::NONE, Key::ArrowDown) as f64;
                    steps += 10.0
                        * (i.count_and_consume_key(Modifiers::COMMAND, Key::ArrowUp) as f64
                            - i.count_and_consume_key(Modifiers::COMMAND, Key::ArrowDown) as f64);
                });
            }
            let mut drag = egui::DragValue::new(value).range(range.clone()).speed(step * 0.25);
            if let Some(d) = decimals {
                drag = drag.max_decimals(d);
            }
            let mut response = ui.add(drag);
            let h = response.rect.height();

            // The arrows: two halves of one narrow column, as Windows draws them.
            let (col, _) = ui.allocate_exact_size(Vec2::new(ARROWS_W, h), Sense::hover());
            let up_rect = Rect::from_min_max(col.min, Pos2::new(col.right(), col.center().y));
            let down_rect = Rect::from_min_max(Pos2::new(col.left(), col.center().y), col.max);
            for (rect, dir, name) in [(up_rect, 1.0, "increase"), (down_rect, -1.0, "decrease")] {
                let r = ui.interact(rect, id.with(name), Sense::click());
                r.widget_info(|| WidgetInfo::labeled(Role::Button, true, name));
                let visuals = ui.style().interact(&r);
                ui.painter().rect_filled(rect.shrink(0.5), 1.0, visuals.bg_fill);
                let c = rect.center();
                let (dx, dy) = (3.5, 2.5 * dir as f32);
                let tri = vec![Pos2::new(c.x - dx, c.y + dy), Pos2::new(c.x + dx, c.y + dy), Pos2::new(c.x, c.y - dy)];
                ui.painter().add(Shape::convex_polygon(tri, visuals.fg_stroke.color, Stroke::NONE));
                // One step on the press, then repeats while held.
                if r.is_pointer_button_down_on() {
                    let (now, pressed) = ui.input(|i| (i.time, i.pointer.primary_pressed()));
                    let key = id.with((name, "held"));
                    if pressed {
                        steps += dir;
                        ui.data_mut(|d| d.insert_temp(key, now + DELAY));
                    } else if let Some(next) = ui.data(|d| d.get_temp::<f64>(key))
                        && now >= next
                    {
                        steps += dir;
                        ui.data_mut(|d| d.insert_temp(key, now + REPEAT));
                    }
                    ui.ctx().request_repaint();
                } else if r.clicked() {
                    // The press already stepped, unless it was too quick to be seen
                    // held (a click arriving in one frame).
                    let key = id.with((name, "held"));
                    if ui.data_mut(|d| d.remove_temp::<f64>(key)).is_none() {
                        steps += dir;
                    }
                }
            }

            // The wheel over the box or its arrows, a notch a step. The scroll is taken,
            // so the dialog around it does not move as well.
            if ui.rect_contains_pointer(response.rect.union(col)) {
                let notches: f32 = ui.input(|i| {
                    i.events
                        .iter()
                        .filter_map(|e| match e {
                            Event::MouseWheel { unit: egui::MouseWheelUnit::Point, delta, .. } => Some(delta.y / 50.0),
                            Event::MouseWheel { delta, .. } => Some(delta.y),
                            _ => None,
                        })
                        .sum()
                });
                if notches != 0.0 {
                    steps += notches.signum() as f64 * notches.abs().round().max(1.0) as f64;
                    ui.input_mut(|i| {
                        i.smooth_scroll_delta = Vec2::ZERO;
                    });
                }
            }

            if steps != 0.0 {
                let now = value.to_f64();
                let mut next = (now + steps * step_now).clamp(lo, hi);
                if N::INTEGRAL {
                    next = next.round();
                } else {
                    // Keep the step's own digits: 1.000 + 0.001 is 1.001, not 1.0009999.
                    let digits = (-step_now.log10().floor()).max(0.0) as i32 + 1;
                    let p = 10f64.powi(digits.min(12));
                    next = (next * p).round() / p;
                }
                if next != now {
                    *value = N::from_f64(next);
                    response.mark_changed();
                }
            }
            response
        })
        .inner
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui_kittest::Harness;
    use egui_kittest::kittest::Queryable;

    fn harness(start: u32) -> Harness<'static, u32> {
        crate::test_harness().with_size([300.0, 100.0]).build_ui_state(
            |ui, v: &mut u32| {
                let l = ui.label("Rows");
                ui.add(Spin::new(v).range(1..=10)).labelled_by(l.id);
            },
            start,
        )
    }

    #[test]
    fn the_arrows_step_and_stop_at_the_ends() {
        let mut h = harness(5);
        h.run();
        h.get_by_label("increase").click();
        h.run();
        assert_eq!(*h.state(), 6);
        h.get_by_label("decrease").click();
        h.run();
        h.get_by_label("decrease").click();
        h.run();
        assert_eq!(*h.state(), 4);
        *h.state_mut() = 10;
        h.run();
        h.get_by_label("increase").click();
        h.run();
        assert_eq!(*h.state(), 10, "not past the top");
    }

    #[test]
    fn the_wheel_steps_it() {
        let mut h = harness(5);
        h.run();
        let at = h.get_by_label("Rows").rect().center();
        let at = Pos2::new(at.x, at.y);
        h.event(Event::PointerMoved(at));
        h.run();
        for _ in 0..2 {
            h.event(Event::MouseWheel {
                unit: egui::MouseWheelUnit::Line,
                delta: Vec2::new(0.0, 1.0),
                modifiers: Modifiers::NONE,
                phase: egui::TouchPhase::Move,
                source: egui::MouseWheelSource::Wheel,
            });
            h.run();
        }
        assert_eq!(*h.state(), 7);
        h.event(Event::MouseWheel {
            unit: egui::MouseWheelUnit::Line,
            delta: Vec2::new(0.0, -1.0),
            modifiers: Modifiers::NONE,
            phase: egui::TouchPhase::Move,
            source: egui::MouseWheelSource::Wheel,
        });
        h.run();
        assert_eq!(*h.state(), 6);
    }

    #[test]
    fn a_fraction_steps_cleanly() {
        let mut h = crate::test_harness().with_size([300.0, 100.0]).build_ui_state(
            |ui, v: &mut f64| {
                let l = ui.label("Factor");
                ui.add(Spin::new(v).step(0.001)).labelled_by(l.id);
            },
            1.0f64,
        );
        h.run();
        for _ in 0..3 {
            h.get_by_label("increase").click();
            h.run();
        }
        assert_eq!(*h.state(), 1.003);
    }
}
