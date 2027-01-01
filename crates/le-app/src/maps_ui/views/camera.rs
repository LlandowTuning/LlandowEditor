//! How a 3D view is looked at: turned and tilted by dragging, zoomed by the
//! wheel toward the pointer, and drawn flatter or taller with Ctrl+wheel or
//! the Height slider. "Reset view" puts all of it back.
//!
//! A map window's camera becomes its map's own once the user has changed it:
//! [`Cameras`] keeps it for as long as the program runs, so that the map is
//! shown that way again in whichever window it comes up. Nothing is written
//! to disk.

use std::collections::HashMap;
use std::f32::consts::SQRT_2;

use eframe::egui::{self, Event, MouseWheelUnit, Pos2, Rect, Ui, Vec2};

/// The zoom is 1.0 at the fitted size: how far the wheel takes it, and by
/// how much a notch.
const ZOOM_MIN: f32 = 0.5;
const ZOOM_MAX: f32 = 8.0;
const ZOOM_STEP: f32 = 1.15;
/// The height is 1.0 as the view draws it at first and 0 flat: the tallest,
/// and the step of a notch.
const HEIGHT_MAX: f32 = 3.0;
const HEIGHT_STEP: f32 = 0.1;
/// The value range against the side of the floor, at height 1.0.
const RISE: f32 = 0.6;

#[derive(Clone, Copy, PartialEq, Debug)]
pub(crate) struct Camera {
    /// Turn and tilt, in radians.
    pub(crate) yaw: f32,
    pub(crate) pitch: f32,
    /// 1.0 fits the whole map in the view however it is turned.
    pub(crate) zoom: f32,
    /// How tall the value range is drawn: 0 flat, 1 as at first, more exaggerated.
    pub(crate) height: f32,
    /// Where zooming toward the pointer has moved the map's middle, in halves
    /// of the view. Held within what the zoom allows, so the map cannot be lost.
    pan: Vec2,
}

impl Default for Camera {
    fn default() -> Self {
        Camera::turned(0.6, 0.9)
    }
}

/// `to`, or `usual` when the step from `from` reaches or passes it: the usual
/// value is then found again by the wheel alone.
fn detent(from: f32, to: f32, usual: f32) -> f32 {
    if (from - usual) * (to - usual) < 0.0 || (to - usual).abs() < 1e-3 { usual } else { to }
}

/// The map's middle before any zoom: a little under the view's.
fn rest(rect: Rect) -> Pos2 {
    rect.center() + Vec2::new(0.0, rect.height() * 0.05)
}

impl Camera {
    /// Turned and tilted so, at the fitted size and the usual height.
    pub(crate) const fn turned(yaw: f32, pitch: f32) -> Camera {
        Camera { yaw, pitch, zoom: 1.0, height: 1.0, pan: Vec2::ZERO }
    }

    /// For a map not set up yet that takes this one's window: turned, tilted
    /// and as tall as this one, at the fitted size.
    pub(crate) fn carried(self) -> Camera {
        Camera { zoom: 1.0, pan: Vec2::ZERO, ..self }
    }

    /// A drag across the view turns it; up or down tilts it.
    pub(super) fn turn(&mut self, drag: Vec2) {
        self.yaw += drag.x * 0.01;
        self.pitch = (self.pitch + drag.y * 0.01).clamp(0.15, 1.45);
    }

    /// Zoom by so many wheel notches toward `at`: the pointer from the map's
    /// resting middle, in halves of the view.
    fn zoom_at(&mut self, notches: f32, at: Vec2) {
        let was = self.zoom;
        self.zoom = detent(was, (was * ZOOM_STEP.powf(notches)).clamp(ZOOM_MIN, ZOOM_MAX), 1.0);
        // What is under the pointer stays there as far as the map may move:
        // zoomed in, its middle may leave the view's by as much as it grew;
        // at the fitted size or smaller it is in the middle.
        let room = Vec2::splat((self.zoom - 1.0).max(0.0));
        self.pan = (at - (at - self.pan) * (self.zoom / was)).clamp(-room, room);
    }

    /// Draw the surface taller (or flatter) by so many wheel notches.
    fn stretch(&mut self, notches: f32) {
        self.height = detent(self.height, (self.height + notches * HEIGHT_STEP).clamp(0.0, HEIGHT_MAX), 1.0);
    }

    /// The wheel over the view, a notch a step: it zooms toward the pointer,
    /// and with Ctrl draws the surface taller or flatter. Shift+wheel and
    /// Alt+wheel stay the window's. The turn is taken either way, so nothing
    /// around the view scrolls as well. True when the view changed.
    pub(super) fn wheel(&mut self, ui: &Ui, rect: Rect) -> bool {
        let (zoom, height, pointer) = ui.input(|i| {
            let (mut zoom, mut height) = (0.0f32, 0.0f32);
            for e in &i.events {
                if let Event::MouseWheel { unit, delta, modifiers, .. } = e {
                    if modifiers.alt || modifiers.shift || i.modifiers.alt || i.modifiers.shift {
                        continue;
                    }
                    let notches = match unit {
                        MouseWheelUnit::Point => delta.y / 50.0,
                        _ => delta.y,
                    };
                    if modifiers.ctrl || modifiers.command || i.modifiers.ctrl || i.modifiers.command {
                        height += notches;
                    } else {
                        zoom += notches;
                    }
                }
            }
            (zoom, height, i.pointer.hover_pos())
        });
        // egui spreads a notch over a few frames: all of it is the view's.
        ui.input_mut(|i| i.smooth_scroll_delta = Vec2::ZERO);
        if zoom != 0.0 {
            let at = pointer.map_or(Vec2::ZERO, |p| (p - rest(rect)) / (rect.size() * 0.5));
            self.zoom_at(zoom, at);
        }
        if height != 0.0 {
            self.stretch(height);
        }
        zoom != 0.0 || height != 0.0
    }

    /// The Height slider and "Reset view", for the row over a 3D view. `home`
    /// is what Reset goes back to. True when one of them was used.
    pub(crate) fn controls(&mut self, ui: &mut Ui, home: Camera) -> bool {
        let mut used = false;
        let label = ui.label("Height");
        // Without its number box, so that the row stays as short as the view is wide.
        ui.spacing_mut().slider_width = 64.0;
        let mut percent = self.height * 100.0;
        let slider = ui
            .add(egui::Slider::new(&mut percent, 0.0..=HEIGHT_MAX * 100.0).step_by(10.0).show_value(false))
            .labelled_by(label.id)
            .on_hover_text(format!(
                "How tall the values are drawn, from flat to exaggerated: now {percent:.0} %  (Ctrl+wheel over the view)"
            ));
        if slider.changed() {
            self.height = percent / 100.0;
            used = true;
        }
        let reset = ui
            .add_enabled(*self != home, egui::Button::new("Reset view"))
            .on_hover_text("Turn, tilt, zoom and height as they were at first");
        if reset.clicked() {
            *self = home;
            used = true;
        }
        used
    }

    /// Where this camera puts the map in a view that takes up `rect`.
    pub(super) fn lens(&self, rect: Rect) -> Lens {
        let (sin_tilt, cos_tilt) = self.pitch.sin_cos();
        let rise = RISE * self.height;
        // Sized so that the map stays inside the view however it is turned: half
        // its floor's diagonal across, and that tilted plus half its height upward,
        // with room around for the axis numbers.
        let across = (rect.width() - 84.0) / SQRT_2;
        let upward = (rect.height() - 56.0) / (SQRT_2 * sin_tilt + rise * cos_tilt);
        Lens {
            centre: rest(rect) + self.pan * rect.size() * 0.5,
            scale: across.min(upward).max(40.0) * self.zoom,
            rise,
            turn: self.yaw.sin_cos(),
            tilt: (sin_tilt, cos_tilt),
        }
    }
}

/// A camera's projection into one view.
pub(super) struct Lens {
    centre: Pos2,
    /// Pixels to a side of the floor.
    scale: f32,
    rise: f32,
    /// Sine and cosine.
    turn: (f32, f32),
    tilt: (f32, f32),
}

impl Lens {
    /// Where a point of the model is on screen, and how far behind the
    /// middle it lies. `u` runs across the columns, `v` down the rows and
    /// `t` up the value range, each from 0 to 1.
    pub(super) fn point(&self, u: f32, v: f32, t: f32) -> (Pos2, f32) {
        let ((sin_turn, cos_turn), (sin_tilt, cos_tilt)) = (self.turn, self.tilt);
        let (x, y, z) = (u - 0.5, v - 0.5, (t - 0.5) * self.rise);
        let (x1, y1) = (x * cos_turn - y * sin_turn, x * sin_turn + y * cos_turn);
        let up = z * cos_tilt + y1 * sin_tilt;
        let depth = y1 * cos_tilt - z * sin_tilt;
        (Pos2::new(self.centre.x + x1 * self.scale, self.centre.y - up * self.scale), depth)
    }

    /// How many pixels the whole value range is tall on screen.
    pub(super) fn rise_px(&self) -> f32 {
        self.rise * self.tilt.1 * self.scale
    }
}

/// How the 3D view of each map was left, by pack and map ID, for as long as
/// the program runs.
#[derive(Default)]
pub(crate) struct Cameras(HashMap<(String, String), Camera>);

impl Cameras {
    pub(crate) fn of(&self, pack_id: &str, map_id: &str) -> Option<Camera> {
        self.0.get(&(pack_id.to_owned(), map_id.to_owned())).copied()
    }

    pub(crate) fn keep(&mut self, pack_id: &str, map_id: &str, camera: Camera) {
        self.0.insert((pack_id.to_owned(), map_id.to_owned()), camera);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn view() -> Rect {
        Rect::from_min_size(Pos2::new(100.0, 50.0), Vec2::new(400.0, 300.0))
    }

    #[test]
    fn zoom_and_height_move_a_point_as_expected_and_keep_their_limits() {
        let rect = view();
        let mut camera = Camera::default();
        let at = |camera: &Camera, u, v, t| camera.lens(rect).point(u, v, t).0;
        // The middle of the model is the middle of the map on screen, whatever the zoom or height.
        let middle = at(&camera, 0.5, 0.5, 0.5);
        assert_eq!(middle, rest(rect));
        let (corner, top) = (at(&camera, 1.0, 1.0, 0.5), at(&camera, 0.5, 0.5, 1.0));
        assert!(top.y < middle.y && top.x == middle.x, "a higher value is drawn straight above");

        // Two notches in, with the pointer on the map's middle: everything is 1.15² as far from it.
        camera.zoom_at(2.0, Vec2::ZERO);
        assert!((camera.zoom - 1.15 * 1.15).abs() < 1e-4);
        assert_eq!(at(&camera, 0.5, 0.5, 0.5), middle);
        let grown = (at(&camera, 1.0, 1.0, 0.5) - middle).length() / (corner - middle).length();
        assert!((grown - camera.zoom).abs() < 1e-3, "{grown}");
        // The same notches back come to the fitted size exactly.
        camera.zoom_at(-2.0, Vec2::ZERO);
        assert_eq!(camera, Camera::default());
        camera.zoom_at(100.0, Vec2::ZERO);
        assert_eq!(camera.zoom, ZOOM_MAX);
        camera.zoom_at(-100.0, Vec2::ZERO);
        assert_eq!(camera.zoom, 1.0, "passing the fitted size stops on it");
        camera.zoom_at(-100.0, Vec2::ZERO);
        assert_eq!((camera.zoom, camera.pan), (ZOOM_MIN, Vec2::ZERO));

        // Height: flat puts every value on one plane, and taller lifts the top further.
        let mut camera = Camera::default();
        let rise = |camera: &Camera| at(camera, 0.5, 0.5, 0.0).y - at(camera, 0.5, 0.5, 1.0).y;
        let usual = rise(&camera);
        assert!((usual - camera.lens(rect).rise_px()).abs() < 1e-3);
        camera.stretch(-100.0);
        assert_eq!(camera.height, 0.0);
        assert_eq!(rise(&camera), 0.0);
        assert_eq!(at(&camera, 0.2, 0.7, 0.0), at(&camera, 0.2, 0.7, 1.0));
        camera.stretch(100.0);
        assert_eq!(camera.height, 1.0, "passing the usual height stops on it");
        camera.stretch(100.0);
        assert_eq!(camera.height, HEIGHT_MAX);
        assert!(rise(&camera) > usual * 1.5);
        // However tall, the fitted size keeps the whole map inside the view.
        for (u, v, t) in [(0.0, 0.0, 1.0), (1.0, 0.0, 1.0), (1.0, 1.0, 0.0), (0.0, 1.0, 0.0), (0.0, 0.0, 0.0), (1.0, 1.0, 1.0)] {
            assert!(rect.contains(at(&camera, u, v, t)), "{u} {v} {t}");
        }
    }

    #[test]
    fn the_wheel_zooms_toward_the_pointer_and_zooming_out_centres_the_map_again() {
        let rect = view();
        let mut camera = Camera::default();
        // A point of the map right of and above the middle, and the pointer on it.
        let (u, v, t) = (0.8, 0.3, 0.9);
        let before = camera.lens(rect).point(u, v, t).0;
        let pointer = (before - rest(rect)) / (rect.size() * 0.5);
        camera.zoom_at(3.0, pointer);
        let after = camera.lens(rect).point(u, v, t).0;
        assert!(after.distance(before) < 0.01, "{before:?} {after:?}");
        assert_ne!(camera.pan, Vec2::ZERO);
        // The map's middle never moves further than the zoom made the map larger.
        let mut far = Camera::default();
        far.zoom_at(1.0, Vec2::new(5.0, -5.0));
        let room = far.zoom - 1.0;
        assert_eq!(far.pan, Vec2::new(-room, room));
        // Back at the fitted size it is centred, wherever the pointer is.
        camera.zoom_at(-3.0, Vec2::new(0.9, 0.9));
        assert_eq!(camera, Camera::default());
    }
}
