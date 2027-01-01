//! The map window's toolbar: its icons and its buttons.
//!
//! The icons are drawn with the painter rather than taken from the icon font:
//! Segoe MDL2 Assets has nothing for interpolating, smoothing or a 3D surface,
//! and a drawn icon is sharp at any scale, follows the theme and needs no
//! glyph in the bundled fallback font. Each is drawn on a 16 × 16 grid.

use eframe::egui::{self, Align2, Color32, FontFamily, FontId, Painter, Pos2, Rect, Response, Sense, Shape, Stroke, StrokeKind, Ui, Vec2};

use crate::theme::pal;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Icon {
    /// The values as a table.
    Table,
    /// The 2D graph.
    Curve,
    /// The 3D surface.
    Surface,
    /// The values now: a pencil.
    Now,
    /// The original's values: a clock run back.
    Original,
    /// Now minus original: a delta.
    Difference,
    Percent,
    Interpolate,
    Smooth,
    /// Put back to the original: an arrow turning back.
    Restore,
    Copy,
    Paste,
    /// How the cells are coloured.
    Colours,
    Properties,
    More,
    Previous,
    Next,
    Close,
    Minus,
    Plus,
}

impl Icon {
    #[cfg(test)]
    pub const ALL: [Icon; 20] = [
        Icon::Table,
        Icon::Curve,
        Icon::Surface,
        Icon::Now,
        Icon::Original,
        Icon::Difference,
        Icon::Percent,
        Icon::Interpolate,
        Icon::Smooth,
        Icon::Restore,
        Icon::Copy,
        Icon::Paste,
        Icon::Colours,
        Icon::Properties,
        Icon::More,
        Icon::Previous,
        Icon::Next,
        Icon::Close,
        Icon::Minus,
        Icon::Plus,
    ];
}

/// The side of a toolbar button.
pub const BUTTON: f32 = 24.0;

/// Points along a circle's arc, from `from` to `to` degrees (clockwise on
/// screen, 0 to the right).
fn arc(centre: Pos2, radius: f32, from: f32, to: f32) -> Vec<Pos2> {
    let steps = (((to - from).abs() / 12.0).ceil() as usize).max(2);
    (0..=steps)
        .map(|i| {
            let a = (from + (to - from) * i as f32 / steps as f32).to_radians();
            Pos2::new(centre.x + radius * a.cos(), centre.y + radius * a.sin())
        })
        .collect()
}

/// Draw `icon` in `rect` (a square; the icon's 16 × 16 grid is scaled to it).
pub fn paint(painter: &Painter, rect: Rect, icon: Icon, colour: Color32) {
    let u = rect.width().min(rect.height()) / 16.0;
    let o = rect.center() - Vec2::splat(8.0 * u);
    let at = |x: f32, y: f32| Pos2::new(o.x + x * u, o.y + y * u);
    let pen = Stroke::new(1.3 * u, colour);
    let line = |pts: &[(f32, f32)]| {
        painter.add(Shape::line(pts.iter().map(|&(x, y)| at(x, y)).collect(), pen));
    };
    let closed = |pts: &[(f32, f32)]| {
        painter.add(Shape::closed_line(pts.iter().map(|&(x, y)| at(x, y)).collect(), pen));
    };
    let frame = |a: (f32, f32), b: (f32, f32)| {
        painter.rect_stroke(Rect::from_min_max(at(a.0, a.1), at(b.0, b.1)), 1.0 * u, pen, StrokeKind::Middle);
    };
    match icon {
        Icon::Table => {
            frame((2.0, 3.0), (14.0, 13.0));
            line(&[(2.0, 6.4), (14.0, 6.4)]);
            line(&[(2.0, 9.7), (14.0, 9.7)]);
            line(&[(6.0, 3.0), (6.0, 13.0)]);
            line(&[(10.0, 3.0), (10.0, 13.0)]);
        }
        Icon::Curve => {
            line(&[(2.5, 2.5), (2.5, 13.5), (13.5, 13.5)]);
            line(&[(4.5, 11.0), (7.0, 7.5), (9.5, 9.0), (13.0, 4.0)]);
        }
        Icon::Surface => {
            // A cube seen from above its front corner.
            closed(&[(8.0, 2.0), (13.2, 5.0), (13.2, 11.0), (8.0, 14.0), (2.8, 11.0), (2.8, 5.0)]);
            line(&[(2.8, 5.0), (8.0, 8.0), (13.2, 5.0)]);
            line(&[(8.0, 8.0), (8.0, 14.0)]);
        }
        Icon::Now => {
            closed(&[(3.0, 13.0), (3.7, 10.3), (10.6, 3.4), (12.6, 5.4), (5.7, 12.3)]);
            line(&[(9.3, 4.7), (11.3, 6.7)]);
        }
        Icon::Original => {
            painter.add(Shape::line(arc(at(8.0, 8.0), 5.8 * u, 188.0, 520.0), pen));
            line(&[(2.3, 13.2), (2.3, 10.1), (5.4, 10.1)]);
            line(&[(8.0, 5.0), (8.0, 8.0), (10.0, 9.6)]);
        }
        Icon::Difference => closed(&[(8.0, 3.0), (13.5, 13.0), (2.5, 13.0)]),
        Icon::Percent => {
            line(&[(12.5, 3.5), (3.5, 12.5)]);
            painter.circle_stroke(at(4.6, 4.6), 1.9 * u, pen);
            painter.circle_stroke(at(11.4, 11.4), 1.9 * u, pen);
        }
        Icon::Interpolate => {
            line(&[(3.0, 12.5), (13.0, 3.5)]);
            painter.circle_filled(at(3.0, 12.5), 2.0 * u, colour);
            painter.circle_filled(at(13.0, 3.5), 2.0 * u, colour);
            painter.circle_filled(at(6.33, 9.5), 1.2 * u, colour);
            painter.circle_filled(at(9.67, 6.5), 1.2 * u, colour);
        }
        Icon::Smooth => {
            let wave: Vec<Pos2> = (0..=24)
                .map(|i| {
                    let x = 2.0 + i as f32 * 0.5;
                    at(x, 8.0 - 3.6 * ((x - 2.0) / 12.0 * std::f32::consts::TAU).sin())
                })
                .collect();
            painter.add(Shape::line(wave, pen));
        }
        Icon::Restore => {
            line(&[(6.0, 9.4), (3.2, 6.7), (6.0, 4.0)]);
            let mut path = vec![at(3.2, 6.7), at(10.6, 6.7)];
            path.extend(arc(at(10.6, 9.4), 2.7 * u, -90.0, 90.0));
            path.push(at(8.6, 12.1));
            painter.add(Shape::line(path, pen));
        }
        Icon::Copy => {
            frame((5.5, 5.5), (13.5, 13.5));
            line(&[(10.5, 5.5), (10.5, 2.5), (2.5, 2.5), (2.5, 10.5), (5.5, 10.5)]);
        }
        Icon::Paste => {
            frame((3.5, 3.5), (12.5, 14.0));
            painter.rect_filled(Rect::from_min_max(at(5.8, 2.0), at(10.2, 4.9)), 0.8 * u, colour);
        }
        Icon::Colours => {
            // Low, middle and high, as the cells are tinted.
            let fills = [Color32::from_rgb(55, 138, 221), Color32::from_rgb(239, 159, 39), Color32::from_rgb(226, 75, 74)];
            for (i, fill) in fills.into_iter().enumerate() {
                let x = 2.5 + i as f32 * 11.0 / 3.0;
                painter.rect_filled(Rect::from_min_max(at(x, 4.0), at(x + 11.0 / 3.0, 12.0)), 0.0, fill);
            }
            frame((2.5, 4.0), (13.5, 12.0));
        }
        Icon::Properties => {
            // The gear the ribbon uses, from the icon font.
            painter.text(rect.center(), Align2::CENTER_CENTER, '\u{E713}', FontId::new(14.0 * u, FontFamily::Name("icons".into())), colour);
        }
        Icon::More => {
            for x in [3.5, 8.0, 12.5] {
                painter.circle_filled(at(x, 8.0), 1.2 * u, colour);
            }
        }
        Icon::Previous => line(&[(4.0, 10.0), (8.0, 6.0), (12.0, 10.0)]),
        Icon::Next => line(&[(4.0, 6.0), (8.0, 10.0), (12.0, 6.0)]),
        Icon::Close => {
            line(&[(4.0, 4.0), (12.0, 12.0)]);
            line(&[(12.0, 4.0), (4.0, 12.0)]);
        }
        Icon::Minus => line(&[(3.5, 8.0), (12.5, 8.0)]),
        Icon::Plus => {
            line(&[(3.5, 8.0), (12.5, 8.0)]);
            line(&[(8.0, 3.5), (8.0, 12.5)]);
        }
    }
}

/// The backdrop of a flat toolbar button: lit while `on`, grey under the pointer.
fn backdrop(ui: &Ui, rect: Rect, r: &Response, on: bool) {
    let p = pal();
    if r.is_pointer_button_down_on() {
        ui.painter().rect_filled(rect, 4.0, p.pressed_flat);
    } else if on {
        ui.painter().rect_filled(rect, 4.0, p.checked);
        ui.painter().rect_stroke(rect, 4.0, Stroke::new(1.0, p.accent.gamma_multiply(0.5)), StrokeKind::Inside);
    } else if r.hovered() {
        ui.painter().rect_filled(rect, 4.0, p.hover_flat);
    }
}

/// An icon button for a command. `name` is what screen readers and the tests
/// call it; `tip` is its tooltip.
pub fn button(ui: &mut Ui, icon: Icon, name: &str, tip: &str) -> Response {
    button_if(ui, true, icon, name, tip)
}

/// An icon button that is greyed and takes no click unless `enabled`.
pub fn button_if(ui: &mut Ui, enabled: bool, icon: Icon, name: &str, tip: &str) -> Response {
    let (rect, r) = ui.allocate_exact_size(Vec2::splat(BUTTON), if enabled { Sense::click() } else { Sense::hover() });
    r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, enabled, name));
    if enabled {
        backdrop(ui, rect, &r, false);
    }
    let colour = if enabled { pal().ink } else { pal().muted.gamma_multiply(0.45) };
    paint(ui.painter(), Rect::from_center_size(rect.center(), Vec2::splat(16.0)), icon, colour);
    r.on_hover_text(tip)
}

/// An icon button that stays lit while `on`.
pub fn toggle(ui: &mut Ui, icon: Icon, name: &str, tip: &str, on: bool) -> Response {
    let (rect, r) = ui.allocate_exact_size(Vec2::splat(BUTTON), Sense::click());
    r.widget_info(|| egui::WidgetInfo::selected(egui::Role::CheckBox, true, on, name));
    backdrop(ui, rect, &r, on);
    let p = pal();
    paint(ui.painter(), Rect::from_center_size(rect.center(), Vec2::splat(16.0)), icon, if on { p.accent } else { p.ink });
    r.on_hover_text(tip)
}

/// A button of the same height showing a short text (an operator such as `=`
/// or `×`), lit while `on`.
pub fn text_toggle(ui: &mut Ui, text: &str, name: &str, tip: &str, on: bool) -> Response {
    let p = pal();
    let font = FontId::new(14.0, egui::FontFamily::Name("semibold".into()));
    let galley = ui.painter().layout_no_wrap(text.to_string(), font, if on { p.accent } else { p.ink });
    let (rect, r) = ui.allocate_exact_size(Vec2::new((galley.size().x + 10.0).max(BUTTON), BUTTON), Sense::click());
    r.widget_info(|| egui::WidgetInfo::selected(egui::Role::CheckBox, true, on, name));
    backdrop(ui, rect, &r, on);
    ui.painter().galley(rect.center() - galley.size() / 2.0, galley, p.ink);
    r.on_hover_text(tip)
}

/// A thin line between groups of buttons.
pub fn separator(ui: &mut Ui) {
    let (rect, _) = ui.allocate_exact_size(Vec2::new(7.0, BUTTON), Sense::hover());
    ui.painter().vline(rect.center().x, (rect.top() + 4.0)..=(rect.bottom() - 4.0), Stroke::new(1.0, pal().line));
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui_kittest::kittest::Queryable;

    #[test]
    fn every_icon_draws_and_its_button_is_found_by_name() {
        let mut clicked = Vec::new();
        let mut h = egui_kittest::Harness::builder().with_size([640.0, 80.0]).with_context_setup(crate::theme::apply).build_ui_state(
            |ui, clicked: &mut Vec<Icon>| {
                ui.horizontal(|ui| {
                    for icon in Icon::ALL {
                        if button(ui, icon, &format!("{icon:?}"), "tip").clicked() {
                            clicked.push(icon);
                        }
                    }
                    separator(ui);
                    toggle(ui, Icon::Table, "lit", "tip", true);
                    text_toggle(ui, "±%", "percent change", "tip", false);
                });
            },
            std::mem::take(&mut clicked),
        );
        h.run();
        h.get_by_label("Surface").click();
        h.run();
        assert_eq!(h.state().as_slice(), [Icon::Surface]);
        assert!(h.query_by_label("lit").is_some() && h.query_by_label("percent change").is_some());
    }
}
