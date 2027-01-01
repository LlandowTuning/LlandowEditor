//! Where the editor's windows stand: dialogs clear of the title bar and ribbon,
//! and the main window where it was left.

mod native;

pub(crate) use native::show_native;

use eframe::egui::{self, AreaState, Order, Pos2};

use crate::app::settings::WindowPlace;

/// Widget data is shared by Workspace and all its native editors.
fn chrome_bottom_id(ctx: &egui::Context) -> egui::Id {
    egui::Id::unique(("chrome-bottom", ctx.viewport_id()))
}

fn chrome_bottom(ctx: &egui::Context) -> Option<f32> {
    let id = chrome_bottom_id(ctx);
    ctx.data(|d| d.get_temp(id))
}

/// Note where the title bar and ribbon end, for [`clear_of_chrome`].
pub fn set_chrome_bottom(ctx: &egui::Context, bottom: f32) {
    let id = chrome_bottom_id(ctx);
    ctx.data_mut(|d| d.insert_temp(id, bottom));
}

/// Anchored tools ignore the normal window-placement pass. Leave the ribbon
/// usable where there is room, including when its groups are collapsed.
pub fn tool_top(ctx: &egui::Context) -> f32 {
    let bottom = chrome_bottom(ctx).unwrap_or(56.);
    (bottom + 8.).min(ctx.content_rect().height() * 0.22)
}

/// Move each dialog that has just opened under the title bar and ribbon down, clear
/// of them. A dialog with no place of its own opens at the top left of the window,
/// which is where the title bar is. One the user has since dragged is left alone.
pub fn clear_of_chrome(ctx: &egui::Context) {
    let Some(bottom) = chrome_bottom(ctx) else { return };
    // egui tracks visibility per viewport, even for identically named dialogs.
    let opening = ctx.memory(|m| {
        let areas = m.areas();
        let mut layers = areas.visible_layer_ids();
        layers.retain(|layer| layer.order == Order::Middle && !areas.visible_last_frame(layer));
        layers
    });
    for layer in opening {
        let Some(mut state) = AreaState::load(ctx, layer.id) else { continue };
        if state.pivot_pos.is_none() || state.size.is_none() {
            continue;
        }
        if let Some(to) = below(state.left_top_pos(), bottom) {
            state.set_left_top_pos(to);
            ctx.memory_mut(|m| m.areas_mut().set_state(layer, state));
            ctx.request_repaint();
        }
    }
}

/// Where a dialog at `at` should go to be clear of chrome ending at `bottom`, if it is not.
fn below(at: Pos2, bottom: f32) -> Option<Pos2> {
    (at.y < bottom).then(|| Pos2::new(at.x, bottom + 8.0))
}

/// The main window's place this frame, to keep for the next start: `None` while it is
/// minimised or not yet known. Maximised, the place it would return to is kept from `last`.
pub fn window_place(ctx: &egui::Context, last: Option<WindowPlace>) -> Option<WindowPlace> {
    ctx.input(|i| {
        let v = i.viewport();
        if v.minimized == Some(true) || v.fullscreen == Some(true) {
            return None;
        }
        let scale = v.native_pixels_per_point.unwrap_or(1.0);
        if v.maximized == Some(true) {
            return Some(WindowPlace { maximized: true, scale, ..last.unwrap_or_default() });
        }
        let (outer, inner) = (v.outer_rect?, v.inner_rect?);
        Some(WindowPlace {
            pos: Some([outer.min.x.round(), outer.min.y.round()]),
            size: [inner.width().round(), inner.height().round()],
            maximized: false,
            scale,
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_dialog_under_the_ribbon_is_moved_below_it_and_others_are_left() {
        assert_eq!(below(Pos2::new(16.0, 16.0), 128.0), Some(Pos2::new(16.0, 136.0)));
        assert_eq!(below(Pos2::new(400.0, 300.0), 128.0), None);
    }

    #[test]
    fn a_dialog_that_opens_at_the_top_left_ends_up_clear_of_the_chrome() {
        let mut h = egui_kittest::Harness::builder().with_size(egui::vec2(1000.0, 700.0)).build_ui_state(
            |ui, top: &mut f32| {
                set_chrome_bottom(ui.ctx(), 128.0);
                if let Some(r) = egui::Window::new("Versions").show(ui.ctx(), |ui| ui.label("here")) {
                    *top = r.response.rect.top();
                }
                clear_of_chrome(ui.ctx());
            },
            f32::NAN,
        );
        h.run();
        h.run();
        assert_eq!(*h.state(), 136.0);
    }

    #[test]
    fn workspace_and_editor_place_the_same_dialog_against_their_own_ribbons_only_on_open() {
        let ctx = egui::Context::default();
        let editor = egui::ViewportId::from_hash_of("editor");
        let layer = egui::LayerId::new(Order::Middle, egui::Id::unique("shared-dialog-name"));
        let place = || {
            let state = AreaState { pivot_pos: Some(Pos2::new(16., 16.)), size: Some(egui::vec2(300., 160.)), ..Default::default() };
            ctx.memory_mut(|m| m.areas_mut().set_state(layer, state));
            clear_of_chrome(&ctx);
            AreaState::load(&ctx, layer.id).unwrap().left_top_pos().y
        };
        let mut input = egui::RawInput::default();
        input.viewports.entry(editor).or_default().parent = Some(egui::ViewportId::ROOT);
        ctx.begin_pass(input.clone());
        set_chrome_bottom(&ctx, 60.);
        let mut child = input.clone();
        child.viewport_id = editor;
        ctx.begin_pass(child);
        set_chrome_bottom(&ctx, 128.);
        assert_eq!(place(), 136.);
        ctx.end_pass().drop_without_applying_deltas();
        assert_eq!(place(), 68.);
        ctx.end_pass().drop_without_applying_deltas();

        // A move under the ribbon sticks until the dialog closes and reopens.
        ctx.begin_pass(input.clone());
        assert_eq!(place(), 16.);
        ctx.end_pass().drop_without_applying_deltas();
        ctx.begin_pass(input.clone());
        clear_of_chrome(&ctx);
        ctx.end_pass().drop_without_applying_deltas();
        ctx.begin_pass(input);
        assert_eq!(place(), 68.);
        ctx.end_pass().drop_without_applying_deltas();
    }
}
