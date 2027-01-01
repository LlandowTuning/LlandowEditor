//! "By percent change from the original" among the cell colours: red raised,
//! blue lowered, as "By change from the original", but a cell is the stronger
//! the larger its change is as a share of its own original value. A small
//! value that doubled then stands out more than a large one that moved by the
//! same amount, whatever the table shows (current values, the difference…).
//!
//! (With the colours "By value", the Percent view already runs its scale over
//! the percentages, but only while percentages are what the table shows, and
//! with no colour of its own for "unchanged".)

use super::*;

impl CellColours {
    /// The choice as `map` can show it. A percentage of a value that has no
    /// true zero (a temperature in °C, a scale with an offset) means nothing,
    /// so there the cells are coloured by their plain change.
    pub(super) fn on(self, map: &MapDef) -> CellColours {
        if self == CellColours::Percent && map.check_percentage_display().is_err() { CellColours::Change } else { self }
    }
}

/// The largest percent change from the original over the whole map: the tints are as strong as their share of it.
pub(super) fn largest_percent(map: &MapDef, image: &le_core::Image) -> f64 {
    let mut most = 0.0f64;
    for r in 0..map.rows as usize {
        for c in 0..map.columns as usize {
            let Some(raw) = map.raw_at(image, r, c) else { continue };
            let original = map.original_raw_at(image, r, c).unwrap_or(raw);
            if let Some(percent) = map.shown(Show::Percent, raw, original) {
                most = most.max(percent.abs());
            }
        }
    }
    most
}

/// A cell's tint by its percent change, `most` being the map's largest; none for an unchanged cell.
pub(super) fn percent_tint(map: &MapDef, raw: u32, original: u32, most: f64) -> Option<Color32> {
    let change = map.value_of(raw) - map.value_of(original);
    if raw == original || change == 0.0 || change.is_nan() {
        return None;
    }
    let share = match map.shown(Show::Percent, raw, original) {
        Some(percent) if most > 0.0 => (percent.abs() / most).min(1.0) as f32,
        // Changed from zero: no percentage says by how much, so as strong as the strongest.
        _ => 1.0,
    };
    Some(change_colour(change > 0.0).gamma_multiply(0.14 + 0.3 * share))
}

/// The choices in the toolbar's "Cell colours" menu.
pub(super) fn menu(ui: &mut Ui, map: &MapDef, win: &mut MapWindow) -> bool {
    let mut took = false;
    let no_percent = map.check_percentage_display().err();
    for choice in [CellColours::Value, CellColours::Change, CellColours::Percent, CellColours::Off] {
        let refused = no_percent.as_deref().filter(|_| choice == CellColours::Percent);
        let mut radio = ui.add_enabled(refused.is_none(), egui::RadioButton::new(win.colours == choice, choice.label()));
        if choice == CellColours::Percent {
            radio = radio
                .on_hover_text("Red raised, blue lowered: the stronger, the larger the change as a share of the cell's original value")
                .on_disabled_hover_text(refused.unwrap_or_default());
        }
        if radio.clicked() {
            win.colours = choice;
            took = true;
        }
    }
    took
}
