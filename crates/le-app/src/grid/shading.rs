//! What the hex view shades in its cells beyond the bytes themselves: paler
//! text in program code, a tint by value, and the bytes the checksum blocks
//! cover. The user switches it in the view settings, and the
//! app hands the choice to every grid it draws.

use super::*;
use eframe::egui::Painter;
use serde::{Deserialize, Serialize};

/// The switches, kept in the settings file.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase", default)]
pub struct HexShading {
    /// Draw cells in likely program code paler, so tables stand out.
    pub fade_code: bool,
    /// Tint each cell by its value, between the smallest and largest on screen.
    pub shade_values: bool,
    /// Shade the bytes checksum blocks cover, and outline where checksums are stored.
    pub checksum_coverage: bool,
}

impl Default for HexShading {
    fn default() -> Self {
        Self { fade_code: true, shade_values: false, checksum_coverage: false }
    }
}

/// Text in likely program code: part of the way to the background, still readable.
pub(super) fn faded(text: Color32, background: Color32) -> Color32 {
    text.lerp_to_gamma(background, 0.45)
}

/// How strongly covered bytes are shaded: faint, so every mark shows over it.
const COVERED: f32 = 0.14;

/// How much of the value tint a changed cell keeps, so that its own colour still reads on it.
pub(super) const UNDER_CHANGED: f32 = 0.3;

impl HexGrid {
    /// Whether the cell at `offset` is drawn pale. The class is a guess about
    /// a whole block, so this only ever changes how plain text looks.
    pub(super) fn fades(&self, offset: usize) -> bool {
        // While the classes are worked out again after an edit elsewhere, the last ones still tell code apart.
        let classes = self.classes.as_ref().or(self.classes_before.as_ref());
        self.shading.fade_code && classes.and_then(|c| c.get(offset / overview::BLOCK)) == Some(&Class::Code)
    }

    /// The value a cell is shaded by: the bytes shown, through the view's
    /// sign, byte order and factor. The difference views shade by the current value.
    fn shade_value(&self, offset: usize, raw: u32) -> f64 {
        let raw = if self.view.show == Show::Original { self.image.read_baseline(offset, self.view.mode).unwrap_or(raw) } else { raw };
        self.view.value(raw)
    }

    /// The smallest and largest value in `rows` rows from `first_row`: the
    /// scale of the value shading. `None` when it is off or has nothing to tell apart.
    /// A comparison colours its cells red and blue by their difference, which a
    /// tint of the same colours under them would make unreadable, so it has none.
    pub(super) fn value_scale(&self, first_row: usize, rows: usize) -> Option<(f64, f64)> {
        if !self.shading.shade_values || self.cell_tint.is_some() {
            return None;
        }
        let w = self.view.mode.width();
        let (mut lo, mut hi) = (f64::MAX, f64::MIN);
        for row in first_row..first_row + rows {
            let start = self.row_start(row);
            if start >= self.image.len() as i64 {
                break;
            }
            for offset in (0..self.columns).map(|c| start + (c * w) as i64).filter(|o| *o >= 0) {
                let Some(raw) = self.image.read(offset as usize, self.view.mode) else { break };
                let v = self.shade_value(offset as usize, raw);
                if v.is_finite() {
                    lo = lo.min(v);
                    hi = hi.max(v);
                }
            }
        }
        (lo < hi).then_some((lo, hi))
    }

    /// The tint of the cell at `offset` on that scale: the map window's cell colours.
    pub(super) fn value_tint(&self, offset: usize, raw: u32, (lo, hi): (f64, f64), dark: bool) -> Option<Color32> {
        let v = self.shade_value(offset, raw);
        v.is_finite().then(|| crate::maps_ui::heat(((v - lo) / (hi - lo)) as f32, dark))
    }

    /// The shade of a cell that holds a covered byte. On a cell tinted by
    /// value it is a line along the bottom: a second shade would leave the
    /// value hard to read and the tint's colour wrong.
    pub(super) fn paint_covered(&self, painter: &Painter, cell: Rect, bytes: std::ops::Range<usize>, tinted: bool) {
        if !self.coverage.covers(bytes) {
            return;
        }
        if tinted {
            painter.hline(cell.x_range(), cell.bottom() - 0.5, Stroke::new(1.0, self.colours.coverage));
        } else {
            painter.rect_filled(cell, 0.0, self.colours.coverage.gamma_multiply(COVERED));
        }
    }

    /// The outline round a checksum's storage place, closed at its first and
    /// last cell. It sits inside the bars at a map's edges. Whether the cell is in one.
    pub(super) fn paint_storage(&self, painter: &Painter, cell: Rect, bytes: std::ops::Range<usize>) -> bool {
        let Some(place) = self.coverage.storage_at(bytes.clone()) else { return false };
        let line = Stroke::new(1.5, self.colours.coverage);
        let (top, bottom) = (cell.top() + 1.5, cell.bottom() - 3.0);
        let (first, last) = (place.start >= bytes.start, place.end <= bytes.end);
        let left = if first { cell.left() + 2.5 } else { cell.left() };
        let right = if last { cell.right() - 2.5 } else { cell.right() };
        painter.hline(left..=right, top, line);
        painter.hline(left..=right, bottom, line);
        if first {
            painter.vline(left, top..=bottom, line);
        }
        if last {
            painter.vline(right, top..=bottom, line);
        }
        true
    }

    /// The coverage strip on the overview bar, between the map ticks and the
    /// note ticks: a thin line along covered bytes. Where a checksum is stored
    /// it is wider, towards the map ticks, so that a note's tick stays whole.
    pub(super) fn paint_coverage_strip(&self, painter: &Painter, track: Rect) {
        let len = self.image.len();
        if len == 0 {
            return;
        }
        let right = track.left() + 10.0;
        let strip = |spans: &[std::ops::Range<usize>], width: f32, least: f32, colour: Color32| {
            let left = right - width;
            let y = |offset: usize| track.top() + (offset as f64 / len as f64 * track.height() as f64) as f32;
            let mut drawn = f32::MIN;
            for r in spans {
                let (top, bottom) = (y(r.start), y(r.end.min(len)).max(y(r.start) + least));
                // Many small ranges in one row of pixels are drawn once.
                if bottom >= drawn + 0.5 {
                    painter.rect_filled(Rect::from_min_max(Pos2::new(left, top), Pos2::new(right, bottom)), 0.0, colour);
                    drawn = bottom;
                }
            }
        };
        strip(&self.coverage.covered, 2.0, 1.0, self.colours.coverage);
        strip(&self.coverage.storage, 4.0, 2.0, self.colours.coverage);
    }
}

#[cfg(test)]
mod tests;
