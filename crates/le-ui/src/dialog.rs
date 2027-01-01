//! Shared Fluent dialog surfaces and actions. Keep egui's own windows, buttons,
//! keyboard activation, accessibility metadata and per-window positioning.

use egui::{Align, Button, Context, FontId, Frame, Id, InnerResponse, Layout, Margin, Response, RichText, Stroke, TextStyle, Ui, vec2};

use crate::{ribbon::semibold, theme::pal};

// Embedders can use the controls before installing Llandow's font definitions.
pub fn emphasis(ctx: &Context, size: f32) -> FontId {
    let font = semibold(size);
    if ctx.fonts(|fonts| fonts.definitions().families.contains_key(&font.family)) { font } else { FontId::proportional(size) }
}

fn surface(ctx: &Context) -> Frame {
    let inset = if ctx.content_rect().width() < 600.0 { 8 } else { 14 };
    Frame::window(&ctx.global_style()).inner_margin(Margin::symmetric(inset, 12))
}

/// Dialog titles retain their original text as the window ID, including
/// when a different font or theme is selected.
pub fn window<'a>(ctx: &Context, title: impl Into<String>) -> egui::Window<'a> {
    let frame = surface(ctx);
    let heading = TextStyle::Heading.resolve(&ctx.global_style());
    let title = RichText::new(title).font(emphasis(ctx, heading.size)).color(pal().ink);
    let band = frame.inner_margin(Margin::symmetric(12, 7)).stroke(Stroke::NONE).fill(pal().surface);
    egui::Window::new(title).frame(frame).title_frame(band)
}

pub fn modal(ctx: &Context, id: Id) -> egui::Modal {
    egui::Modal::new(id).frame(surface(ctx)).backdrop_color(egui::Color32::from_black_alpha(85))
}

/// A short heading for a group of related fields.
pub fn heading(ui: &mut Ui, title: &str) -> Response {
    let size = TextStyle::Body.resolve(ui.style()).size + 1.0;
    ui.label(RichText::new(title).font(emphasis(ui.ctx(), size)).color(pal().ink))
}

/// A single read-only preview, visually distinct from the editable fields above it.
pub fn preview<R>(ui: &mut Ui, contents: impl FnOnce(&mut Ui) -> R) -> InnerResponse<R> {
    let p = pal();
    Frame::new().inner_margin(Margin::symmetric(10, 8)).corner_radius(5.).fill(p.surface).stroke(Stroke::new(1., p.line)).show(ui, |ui| {
        ui.set_width(ui.available_width());
        contents(ui)
    })
}

fn action_height(ui: &Ui) -> f32 {
    (ui.text_style_height(&TextStyle::Button) + 10.0).max(30.0)
}

/// A trailing group of actions. Add the rightmost button first (usually
/// Cancel), then the main action. Long groups wrap rather than widen a form.
pub fn actions<R>(ui: &mut Ui, buttons: impl FnOnce(&mut Ui) -> R) -> InnerResponse<R> {
    ui.add_space(4.0);
    ui.separator();
    ui.add_space(3.0);
    let size = vec2(ui.available_width(), action_height(ui));
    ui.allocate_ui_with_layout(size, Layout::right_to_left(Align::Center).with_main_wrap(true), |ui| {
        ui.spacing_mut().item_spacing = vec2(8.0, 6.0);
        ui.spacing_mut().button_padding.x = 12.0;
        buttons(ui)
    })
}

#[derive(PartialEq)]
enum Action {
    Primary,
    Secondary,
    Danger,
}

fn button(ui: &mut Ui, label: &str, enabled: bool, action: Action) -> Response {
    let p = pal();
    let active = enabled && ui.is_enabled();
    let mut text = RichText::new(label);
    if action != Action::Secondary {
        text = text.font(emphasis(ui.ctx(), TextStyle::Button.resolve(ui.style()).size));
    }
    let error = ui.visuals().error_fg_color;
    let ink = match action {
        _ if !active => p.muted,
        Action::Primary => p.on_accent,
        Action::Secondary => p.ink,
        Action::Danger => error,
    };
    let mut button = Button::new(text.color(ink)).min_size(vec2(82.0, action_height(ui)));
    if active {
        match action {
            Action::Primary => {
                let state = ui.ctx().read_response(ui.next_auto_id());
                let amount = match state {
                    Some(r) if r.is_pointer_button_down_on() => 0.22,
                    Some(r) if r.hovered() => 0.11,
                    _ => 0.0,
                };
                let fill = p.accent.lerp_to_gamma(p.ink, amount);
                button = button.fill(fill).stroke(Stroke::new(1.0, fill));
            }
            Action::Danger => button = button.stroke(Stroke::new(1.0, error)),
            Action::Secondary => {}
        }
    }
    let response = ui.add_enabled(enabled, button);
    if response.has_focus() {
        ui.painter().rect_stroke(response.rect.shrink(2.), 3., Stroke::new(1.5, ink), egui::StrokeKind::Inside);
    }
    response
}

pub fn primary(ui: &mut Ui, label: &str, enabled: bool) -> Response {
    button(ui, label, enabled, Action::Primary)
}

pub fn secondary(ui: &mut Ui, label: &str, enabled: bool) -> Response {
    button(ui, label, enabled, Action::Secondary)
}

/// Keep irreversible actions distinct without implying a default action.
pub fn danger(ui: &mut Ui, label: &str, enabled: bool) -> Response {
    button(ui, label, enabled, Action::Danger)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::theme::{self, ThemeKind};
    use egui_kittest::{
        Harness,
        kittest::{NodeT, Queryable},
    };

    #[test]
    fn actions_wrap_and_retain_keyboard_activation_in_every_theme() {
        for kind in ThemeKind::ALL {
            let mut h = Harness::builder()
                .with_size([340., 260.])
                .with_context_setup(move |ctx| {
                    theme::apply(ctx);
                    theme::apply_look(ctx, kind, 20.);
                })
                .build_ui_state(
                    |ui, saved: &mut bool| {
                        actions(ui, |ui| {
                            secondary(ui, "Cancel", true);
                            danger(ui, "Delete version", false);
                            *saved |= primary(ui, "Save version", true).clicked();
                        });
                    },
                    false,
                );
            h.run();
            let save = h.get_by_label("Save version");
            let cancel = h.get_by_label("Cancel");
            let delete = h.get_by_label("Delete version");
            assert!(delete.accesskit_node().is_disabled());
            assert!(save.rect().top() > cancel.rect().bottom());
            for rect in [save.rect(), cancel.rect(), delete.rect()] {
                assert!(h.ctx.content_rect().contains_rect(rect), "{kind:?} {rect:?}");
            }
            save.focus();
            h.run();
            h.key_press(egui::Key::Enter);
            h.run();
            assert!(*h.state());
        }
    }
}
