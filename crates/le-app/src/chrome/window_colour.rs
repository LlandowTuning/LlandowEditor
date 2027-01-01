//! Window colours identify live editors, independently of file contents and
//! user-defined hex, selection, difference and map colours.
use crate::theme::{self, ThemeKind};
use eframe::egui::{self, Color32, Rect, Ui};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct WindowColour(pub usize);

impl WindowColour {
    // Start with contrasting neighbours for the common two- or three-window layout.
    // Keep the stronger colour for a narrow stripe and use a tint behind text.
    fn base(self) -> Color32 {
        const COLOURS: [[u8; 3]; 8] = [
            [29, 116, 207], // blue
            [218, 107, 23], // orange
            [0, 151, 110],  // green
            [134, 78, 210], // violet
            [204, 58, 121], // rose
            [0, 151, 183],  // cyan
            [197, 152, 5],  // gold
            [119, 148, 37], // olive
        ];
        if let Some(&[r, g, b]) = COLOURS.get(self.0) {
            return Color32::from_rgb(r, g, b);
        }
        // Spread further windows around the colour wheel instead of repeating the first eight.
        let hue = (self.0 as f32 * 0.618_034).fract();
        egui::ecolor::Hsva::new(hue, 0.96, 0.64, 1.).into()
    }

    pub(crate) fn accent(self) -> Color32 {
        match theme::kind() {
            ThemeKind::Light => self.base(),
            ThemeKind::Dark | ThemeKind::HighContrast => self.base().lerp_to_gamma(Color32::WHITE, 0.38),
        }
    }

    pub(crate) fn band(self) -> Color32 {
        match theme::kind() {
            ThemeKind::Light => Color32::WHITE.lerp_to_gamma(self.base(), 0.19),
            ThemeKind::Dark => Color32::from_gray(19).lerp_to_gamma(self.base(), 0.23),
            ThemeKind::HighContrast => Color32::BLACK,
        }
    }

    pub(crate) fn stripe(self, ui: &Ui, top: Rect) {
        ui.painter().rect_filled(Rect::from_min_size(top.min, egui::vec2(top.width(), 3.)), 0., self.accent());
    }
}

impl crate::EditorWindow {
    pub(crate) fn set_window_colour(&mut self, slot: usize) {
        self.shell.chrome.window_colour = WindowColour(slot);
    }
}
