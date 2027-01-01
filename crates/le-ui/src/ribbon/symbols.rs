//! Workspace pictograms on a 24-unit grid. All paint uses the caller's ink,
//! including disabled colours and reversed icons on accent-coloured buttons.
use super::icon;
use egui::{Color32, Painter, Pos2, Rect, Shape, Stroke, StrokeKind, Vec2};

mod vehicle;

type Point = (f32, f32);

struct Canvas<'a> {
    p: &'a Painter,
    origin: Pos2,
    scale: f32,
    stroke: Stroke,
    tint: Color32,
    tiny: bool,
}

impl Canvas<'_> {
    fn at(&self, x: f32, y: f32) -> Pos2 {
        self.origin + Vec2::new(x, y) * self.scale
    }

    fn points(&self, points: &[Point]) -> Vec<Pos2> {
        points.iter().map(|&(x, y)| self.at(x, y)).collect()
    }

    fn line(&self, points: &[Point]) {
        self.p.add(Shape::line(self.points(points), self.stroke));
    }

    fn outline(&self, points: &[Point]) {
        self.p.add(Shape::closed_line(self.points(points), self.stroke));
    }

    fn area(&self, points: &[Point]) {
        self.p.add(Shape::convex_polygon(self.points(points), self.tint, Stroke::NONE));
    }

    fn rect(&self, x: f32, y: f32, w: f32, h: f32, radius: f32) {
        let rect = Rect::from_min_max(self.at(x, y), self.at(x + w, y + h));
        self.p.rect(rect, radius * self.scale, self.tint, self.stroke, StrokeKind::Middle);
    }

    fn bar(&self, x: f32, y: f32, w: f32, h: f32, radius: f32) {
        let rect = Rect::from_min_max(self.at(x, y), self.at(x + w, y + h));
        self.p.rect_filled(rect, radius * self.scale, self.stroke.color);
    }

    fn circle(&self, x: f32, y: f32, r: f32) {
        self.p.circle(self.at(x, y), r * self.scale, self.tint, self.stroke);
    }

    fn dot(&self, x: f32, y: f32, r: f32) {
        self.p.circle_filled(self.at(x, y), r * self.scale, self.stroke.color);
    }
}

pub(super) fn paint(p: &Painter, centre: Pos2, symbol: char, size: f32, ink: Color32) -> bool {
    // Use the same visible bounds as the existing font glyphs. Keep fine lines
    // legible at 1x without inflating them at fractional display scales.
    let scale = size / 21.;
    let c = Canvas {
        p,
        origin: centre - Vec2::splat(12. * scale),
        scale,
        stroke: Stroke::new((1.8 * scale).max(1.15), ink),
        tint: ink.gamma_multiply(0.14),
        tiny: size < 15.,
    };

    match symbol {
        icon::FOLDER | icon::PROJECT | icon::NEW_PROJECT | icon::IMPORT_PROJECT => folder(&c, symbol),
        icon::FOLDER_OPEN | icon::OPEN => {
            c.line(&[(2.5, 19.), (2.5, 5.), (3.5, 4.), (9., 4.), (11.5, 6.5), (18., 6.5), (19., 7.5), (19., 10.)]);
            let flap = [(2.5, 19.5), (6., 10.), (22., 10.), (19., 19.5)];
            c.area(&flap);
            c.outline(&flap);
        }
        icon::DUAL_CHIP => {
            for y in [5., 14.] {
                c.rect(4.5, y, 15., 5., 1.);
                for x in [7., 12., 17.] {
                    c.line(&[(x, y - 2.), (x, y)]);
                    c.line(&[(x, y + 5.), (x, y + 7.)]);
                }
            }
        }
        icon::WINDOWS => {
            c.line(&[(2.5, 16.), (2.5, 4.5), (3.5, 3.5), (17., 3.5)]);
            c.rect(6.5, 7.5, 15., 13., 1.5);
            c.line(&[(6.5, 11.5), (21.5, 11.5)]);
        }
        icon::NEW_WINDOW => {
            c.line(&[(11., 4.), (4., 4.), (3., 5.), (3., 20.), (4., 21.), (19., 21.), (20., 20.), (20., 13.)]);
            c.line(&[(9., 15.), (21., 3.)]);
            c.line(&[(13., 3.), (21., 3.), (21., 11.)]);
        }
        icon::VERSIONS => {
            c.line(&[(6., 7.), (6., 17.)]);
            c.line(&[(6., 15.), (9., 12.), (14., 12.), (18., 8.), (18., 7.)]);
            for (x, y) in [(6., 5.), (6., 19.), (18., 5.)] {
                c.circle(x, y, 2.6);
            }
        }
        icon::DIFF => {
            c.rect(2.5, 4., 7., 16., 1.);
            c.rect(14.5, 4., 7., 16., 1.);
            c.bar(2.5, 8., 7., 3., 0.);
            c.bar(14.5, 13., 7., 3., 0.);
        }
        icon::SYNC => {
            c.line(&[(2., 7.5), (21., 7.5)]);
            c.line(&[(16.5, 3.), (21., 7.5), (16.5, 12.)]);
            c.line(&[(22., 16.5), (3., 16.5)]);
            c.line(&[(7.5, 12.), (3., 16.5), (7.5, 21.)]);
        }
        icon::SWITCH => {
            // Two arrows that pass each other, with solid heads to tell them from SYNC.
            c.line(&[(3.5, 8.), (16., 8.)]);
            c.line(&[(20.5, 16.), (8., 16.)]);
            for head in [[(15.5, 3.5), (21.5, 8.), (15.5, 12.5)], [(8.5, 11.5), (2.5, 16.), (8.5, 20.5)]] {
                c.p.add(Shape::convex_polygon(c.points(&head), c.stroke.color, Stroke::NONE));
            }
        }
        icon::PLUGINS => {
            for x in [9., 15.] {
                c.line(&[(x, 2.), (x, 8.)]);
            }
            c.line(&[(3.5, 8.), (20.5, 8.)]);
            let plug = [(6., 8.), (18., 8.), (18., 13.), (14.5, 17.), (9.5, 17.), (6., 13.)];
            c.area(&plug);
            c.outline(&plug);
            c.line(&[(12., 17.), (12., 22.)]);
        }
        icon::SETTINGS => {
            for (y, x) in [(5., 9.), (12., 16.), (19., 8.)] {
                c.line(&[(2., y), (x - 2.5, y)]);
                c.line(&[(x + 2.5, y), (22., y)]);
                c.circle(x, y, 2.5);
            }
        }
        icon::INFO => {
            c.circle(12., 12., 9.5);
            c.dot(12., 7.5, 1.35);
            c.bar(10.85, 10.5, 2.3, 7., 1.);
        }
        icon::MAP | icon::FIND_MAPS => folded_map(&c, symbol == icon::FIND_MAPS),
        icon::FIND => {
            c.circle(10., 10., 7.);
            c.line(&[(15., 15.), (21.5, 21.5)]);
        }
        icon::REFRESH => {
            let mut path = Vec::with_capacity(27);
            for i in 0..=26 {
                let angle = (i as f32 * 12. + 18.).to_radians();
                path.push(c.at(12. + 8.7 * angle.cos(), 12. + 8.7 * angle.sin()));
            }
            c.p.add(Shape::line(path, c.stroke));
            c.line(&[(13., 7.65), (19.55, 7.65), (19.55, 1.5)]);
        }
        icon::CALENDAR => {
            c.rect(3., 5., 18., 16., 2.);
            c.line(&[(3., 10.), (21., 10.)]);
            for x in [8., 16.] {
                c.line(&[(x, 2.), (x, 7.5)]);
            }
            c.bar(7., 13., 4., 4., 0.5);
        }
        icon::IMPORT => {
            c.line(&[(3., 14.), (3., 20.), (21., 20.), (21., 14.)]);
            c.line(&[(12., 2.), (12., 14.5)]);
            c.line(&[(6.5, 9.), (12., 14.5), (17.5, 9.)]);
        }
        icon::COLUMNS => {
            c.rect(2.5, 4., 19., 16., 1.5);
            c.line(&[(8.7, 4.6), (8.7, 19.4)]);
            c.line(&[(15.3, 4.6), (15.3, 19.4)]);
            c.area(&[(8.7, 4.), (15.3, 4.), (15.3, 20.), (8.7, 20.)]);
        }
        icon::EDIT => {
            let pencil = [(3., 21.), (4.5, 15.), (16.7, 2.8), (21.2, 7.3), (9., 19.5)];
            c.area(&pencil);
            c.outline(&pencil);
            c.line(&[(13.5, 6.), (18., 10.5)]);
        }
        icon::DELETE => {
            c.line(&[(2.5, 6.), (21.5, 6.)]);
            c.line(&[(9., 6.), (9., 3.), (15., 3.), (15., 6.)]);
            let bin = [(5., 6.), (19., 6.), (18., 20.), (17., 21.), (7., 21.), (6., 20.)];
            c.area(&bin);
            c.outline(&bin);
            for x in [10., 14.] {
                c.line(&[(x, 10.), (x, 17.)]);
            }
        }
        icon::DOCUMENT => {
            let paper = [(5., 2.5), (14., 2.5), (19., 7.5), (19., 21.5), (5., 21.5)];
            c.area(&paper);
            c.outline(&paper);
            c.line(&[(13., 2.5), (13., 8.5), (19., 8.5)]);
            if !c.tiny {
                c.line(&[(8., 13.), (16., 13.)]);
                c.line(&[(8., 17.), (14., 17.)]);
            }
        }
        icon::SAVE => {
            let disk = [(3., 3.), (17., 3.), (21., 7.), (21., 21.), (3., 21.)];
            c.area(&disk);
            c.outline(&disk);
            c.line(&[(7., 3.), (7., 9.), (16., 9.), (16., 3.)]);
            c.line(&[(7., 21.), (7., 14.), (17., 14.), (17., 21.)]);
        }
        _ => return vehicle::paint(&c, symbol),
    }
    true
}

/// Cut the folds short around the lens to keep it clear on any button colour.
fn folded_map(c: &Canvas<'_>, search: bool) {
    c.area(&[(2., 6.), (8.5, 3.), (8.5, 18.), (2., 21.)]);
    c.line(&[(8.5, 18.), (2., 21.), (2., 6.), (8.5, 3.), (15., 6.), (21.5, 3.)]);
    c.line(&[(8.5, 3.), (8.5, 18.)]);
    if search {
        c.line(&[(15., 6.), (15., 8.5)]);
        c.line(&[(21.5, 3.), (21.5, 10.5)]);
        c.circle(15.5, 15.5, 4.7);
        c.line(&[(18.8, 18.8), (23., 23.)]);
    } else {
        c.area(&[(15., 6.), (21.5, 3.), (21.5, 18.), (15., 21.)]);
        c.line(&[(21.5, 3.), (21.5, 18.), (15., 21.), (8.5, 18.)]);
        c.line(&[(15., 6.), (15., 21.)]);
    }
}

fn folder(c: &Canvas<'_>, symbol: char) {
    c.area(&[(2., 7.), (22., 7.), (22., 20.), (2., 20.)]);
    c.outline(&[(2., 19.), (2., 5.), (3., 4.), (9., 4.), (12., 7.), (21., 7.), (22., 8.), (22., 19.), (21., 20.), (3., 20.)]);
    match symbol {
        icon::PROJECT => {
            // Echo the trace in the LlandowEditor mark.
            c.line(&[(4.5, 14.), (8., 14.), (10.5, 10.), (13.5, 17.), (16., 13.), (19.5, 13.)]);
        }
        icon::NEW_PROJECT => {
            c.line(&[(7.5, 13.5), (16.5, 13.5)]);
            c.line(&[(12., 9.), (12., 18.)]);
        }
        icon::IMPORT_PROJECT => {
            c.line(&[(12., 9.), (12., 17.)]);
            c.line(&[(7.5, 12.5), (12., 17.), (16.5, 12.5)]);
        }
        _ => {}
    }
}
