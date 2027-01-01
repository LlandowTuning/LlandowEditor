//! How a selection of cells is drawn: a solid fill, an outline round its outer
//! edge, and text that reads on the fill. The map window's table and the hex
//! view share it, so that a selection never rests on a wash over cells that
//! have colours of their own.

use eframe::egui::{Color32, Painter, Pos2, Rect, Rgba, Vec2};

/// Width of the outline round a selected block, at the normal zoom.
pub(crate) const OUTLINE: f32 = 2.0;

/// Which sides of a cell lie on the edge of what is selected.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Sides {
    pub top: bool,
    pub right: bool,
    pub bottom: bool,
    pub left: bool,
}

impl Sides {
    pub const ALL: Sides = Sides { top: true, right: true, bottom: true, left: true };

    /// `cell` without a band of `width` along these sides.
    pub fn inside(self, cell: Rect, width: f32) -> Rect {
        let on = |side: bool| if side { width } else { 0.0 };
        Rect::from_min_max(cell.min + Vec2::new(on(self.left), on(self.top)), cell.max - Vec2::new(on(self.right), on(self.bottom)))
    }

    /// A line of `width` along these sides, inside `cell`: a neighbour painted later never covers it.
    pub fn paint(self, painter: &Painter, cell: Rect, width: f32, colour: Color32) {
        let (min, max) = (cell.min, cell.max);
        for (on, bar) in [
            (self.top, Rect::from_min_max(min, Pos2::new(max.x, min.y + width))),
            (self.right, Rect::from_min_max(Pos2::new(max.x - width, min.y), max)),
            (self.bottom, Rect::from_min_max(Pos2::new(min.x, max.y - width), max)),
            (self.left, Rect::from_min_max(min, Pos2::new(min.x + width, max.y))),
        ] {
            if on {
                painter.rect_filled(bar, 0.0, colour);
            }
        }
    }
}

/// The WCAG contrast ratio of two opaque colours, from 1 to 21.
pub(crate) fn contrast(a: Color32, b: Color32) -> f32 {
    let light = |c: Color32| {
        let c = Rgba::from(c);
        0.2126 * c.r() + 0.7152 * c.g() + 0.0722 * c.b()
    };
    let (a, b) = (light(a), light(b));
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}

/// How far apart two opaque colours are: the distance in sRGB, 0 to 441.
pub(crate) fn distance(a: Color32, b: Color32) -> f32 {
    let d = |a: u8, b: u8| f32::from(a) - f32::from(b);
    (d(a.r(), b.r()).powi(2) + d(a.g(), b.g()).powi(2) + d(a.b(), b.b()).powi(2)).sqrt()
}

/// The least contrast for text (WCAG AA).
const READABLE: f32 = 4.5;

/// Black or white, whichever reads better on `fill`.
fn black_or_white(fill: Color32) -> Color32 {
    if contrast(Color32::BLACK, fill) >= contrast(Color32::WHITE, fill) { Color32::BLACK } else { Color32::WHITE }
}

/// `text` where it reads on `fill`, else black or white.
pub(crate) fn ink_on(text: Color32, fill: Color32) -> Color32 {
    if contrast(text, fill) >= READABLE { text } else { black_or_white(fill) }
}

/// `mark`, a line or dot, where it can be told from `fill`, else black or white.
pub(crate) fn mark_on(mark: Color32, fill: Color32) -> Color32 {
    if contrast(mark, fill) >= 2.0 { mark } else { black_or_white(fill) }
}

/// A colour with a meaning, such as that of a changed value, made just dark or
/// light enough to read on `fill`, so that its hue still tells.
pub(crate) fn hue_on(colour: Color32, fill: Color32) -> Color32 {
    let end = black_or_white(fill);
    (0..=10).map(|i| colour.lerp_to_gamma(end, i as f32 / 10.0)).find(|c| contrast(*c, fill) >= READABLE).unwrap_or(end)
}

#[cfg(test)]
pub(crate) mod probe {
    //! What a test sees on the painted output.
    use super::*;
    use eframe::egui::{Shape, epaint::ClippedShape};

    /// The least distance between a selected cell's fill and its neighbour's.
    /// The wash this look replaced lay as little as 7 from the tint beside it
    /// in the light theme, and could not be told from it. Every
    /// value tint is now 70 or more away. The nearest colour, the strongest blue
    /// of a lowered value, is 47 away, and there the outline tells most.
    pub(crate) const APART: f32 = 45.0;

    /// The colour at `at` once every filled rectangle over it is painted.
    pub(crate) fn under(shapes: &[ClippedShape], at: Pos2) -> Color32 {
        shapes.iter().filter(|s| s.clip_rect.contains(at)).fold(crate::theme::pal().face, |below, s| match &s.shape {
            Shape::Rect(r) if r.rect.contains(at) => below.blend(r.fill),
            _ => below,
        })
    }

    /// The straight bars of `colour` no more than `width` thick inside `area`
    /// that nothing of another colour is painted over.
    pub(crate) fn bars(shapes: &[ClippedShape], area: Rect, width: f32, colour: Color32) -> Vec<Rect> {
        let area = area.expand(0.5);
        let bar = |(i, s): (usize, &ClippedShape)| match &s.shape {
            Shape::Rect(r) if r.fill == colour && area.contains_rect(r.rect) => {
                (r.rect.width().min(r.rect.height()) <= width + 0.1 && !covered(&shapes[i + 1..], r.rect, colour)).then_some(r.rect)
            }
            _ => None,
        };
        shapes.iter().enumerate().filter_map(bar).collect()
    }

    /// Whether one of `later` paints over a part of `rect` in a colour other than `colour`.
    pub(crate) fn covered(later: &[ClippedShape], rect: Rect, colour: Color32) -> bool {
        let rect = rect.shrink(0.1);
        later.iter().any(|s| match &s.shape {
            Shape::Rect(r) => {
                let filled = r.fill.a() > 0 && r.fill != colour && r.rect.intersects(rect);
                let ringed = !r.stroke.is_empty()
                    && r.stroke.color != colour
                    && r.rect.intersects(rect)
                    && !r.rect.shrink(r.stroke.width).contains_rect(rect);
                filled || ringed
            }
            // The box of a text has a little room round its glyphs.
            Shape::Text(t) => t.visual_bounding_rect().shrink(1.0).intersects(rect),
            _ => false,
        })
    }

    /// The colours of the bars no more than `width` thick inside `area`.
    pub(crate) fn bar_colours(shapes: &[ClippedShape], area: Rect, width: f32) -> Vec<Color32> {
        let mut found: Vec<Color32> = Vec::new();
        for s in shapes {
            if let Shape::Rect(r) = &s.shape
                && area.expand(0.5).contains_rect(r.rect)
                && r.rect.width().min(r.rect.height()) <= width + 0.1
                && !found.contains(&r.fill)
            {
                found.push(r.fill);
            }
        }
        found
    }
}

#[test]
fn text_and_change_colours_read_on_the_selection_in_every_theme() {
    for kind in crate::theme::ThemeKind::ALL {
        let (p, c) = (kind.palette(), crate::theme::Colours::for_theme(kind));
        for fill in [c.selection, p.accent, Color32::BLACK, Color32::WHITE, Color32::from_gray(118)] {
            for ink in [ink_on(p.text, fill), hue_on(c.changed, fill)] {
                assert!(contrast(ink, fill) >= READABLE, "{kind:?} {ink:?} on {fill:?}");
            }
        }
    }
}
