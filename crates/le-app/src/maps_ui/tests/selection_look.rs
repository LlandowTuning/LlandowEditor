//! A selection can be told from the cells round it, whatever colours those
//! have, in the table, the 2D view and the 3D view, in every theme.
use super::*;
use crate::selection_look::{contrast, distance, hue_on, ink_on, probe};
use crate::theme::{Colours, ThemeKind, pal};
use window::CellColours;

type Ui = egui_kittest::Harness<'static, State>;

const SIZE: usize = 6;

/// A 6 × 6 map of 100 to 135, rising along the rows, in its window.
fn open(kind: ThemeKind) -> Ui {
    let mut h = harness_seeded(|b| {
        for (i, b) in b[0x200..0x224].iter_mut().enumerate() {
            *b = 100 + i as u8;
        }
    });
    crate::theme::apply_look(&h.ctx, kind, crate::theme::BODY_SIZE);
    let s = h.state_mut();
    s.grid.colours = Colours::for_theme(kind);
    let mut pack = Pack::new("Set", Origin::User);
    let mut map = MapDef::new("Heat", &element_of(&s.project), 0x200, SIZE as u32, SIZE as u32, DataMode::U8);
    map.value_table = Some("states".into());
    let ids = (pack.pack_id.clone(), map.map_id.clone());
    pack.maps.push(map);
    pack.value_tables.push(maps::ValueTable::new("states", "States"));
    s.project.save_pack(pack).unwrap();
    s.maps.open_window(&ids.0, &ids.1);
    h.run();
    h.run();
    h
}

fn select(h: &mut Ui, from: (usize, usize), to: (usize, usize)) {
    let win = &mut h.state_mut().maps.windows[0];
    (win.anchor, win.cursor) = (Some(from), to);
    h.run();
}

/// The table's cells, found from the values in the first ones.
fn table(h: &mut Ui) -> impl Fn(usize, usize) -> Rect + use<> {
    // Out of the way: the entry line repeats the cursor's value.
    select(h, (5, 5), (5, 5));
    let at = |text: &str| {
        let found: Vec<Rect> = h
            .output()
            .shapes
            .iter()
            .filter_map(|s| match &s.shape {
                egui::Shape::Text(t) if t.galley.text() == text => Some(t.visual_bounding_rect()),
                _ => None,
            })
            .collect();
        assert_eq!(found.len(), 1, "{text}");
        found[0].center()
    };
    let (first, step) = (at("100"), Vec2::new(at("101").x - at("100").x, at("106").y - at("100").y));
    // The bars round the selected cell say where its edges are.
    let last = first + step * 5.0;
    let line = [pal().accent, pal().muted].map(|c| probe::bars(&h.output().shapes, Rect::from_center_size(last, step * 1.5), 2.0, c));
    let cell = line.iter().flatten().fold(Rect::NOTHING, |all, r| all.union(*r));
    assert!((cell.size() - step).length() < 0.5, "a lone cell has an outline: {cell:?} {step:?}");
    move |r, c| cell.translate(Vec2::new(step.x * (c as f32 - 5.0), step.y * (r as f32 - 5.0)))
}

/// Blocks over the coldest, the middle and the hottest cells.
const BLOCKS: [((usize, usize), (usize, usize)); 3] = [((0, 0), (1, 2)), ((2, 2), (3, 3)), ((4, 3), (5, 5))];

/// Checks each block with the window in use, and with another one in use.
fn check(h: &mut Ui, cell: &impl Fn(usize, usize) -> Rect, what: &str) {
    for focused in [true, false] {
        h.state_mut().maps.focus = focused.then_some(h.state().maps.windows[0].serial);
        check_blocks(h, cell, if focused { pal().accent } else { pal().muted }, &format!("{what}, focused {focused}"));
    }
}

fn check_blocks(h: &mut Ui, cell: &impl Fn(usize, usize) -> Rect, line: Color32, what: &str) {
    for (from, to) in BLOCKS {
        select(h, from, to);
        let shapes = &h.output().shapes;
        let inside = |r: usize, c: usize| (from.0..=to.0).contains(&r) && (from.1..=to.1).contains(&c);
        let area = cell(from.0, from.1).union(cell(to.0, to.1));
        let sample = |r, c| probe::under(shapes, cell(r, c).center());
        for r in 0..SIZE {
            for c in 0..SIZE {
                if !inside(r, c) {
                    continue;
                }
                let own = sample(r, c);
                let near = [(r.wrapping_sub(1), c), (r + 1, c), (r, c.wrapping_sub(1)), (r, c + 1)];
                for (y, x) in near.into_iter().filter(|&(y, x)| y < SIZE && x < SIZE && !inside(y, x)) {
                    let other = sample(y, x);
                    let apart = distance(own, other);
                    let ratio = contrast(line, other);
                    // A value table can have any colour, also one like the outline: then the fill is far from it.
                    assert!(
                        ratio >= 2.2 || apart >= 2.0 * probe::APART,
                        "{what}: the outline {line:?} has a contrast of {ratio} with {other:?} at {y},{x}"
                    );
                    assert!(apart >= probe::APART, "{what}: {own:?} at {r},{c} is {apart} from {other:?} at {y},{x}");
                }
                // The value is written in ink that reads on the fill.
                let text = shapes
                    .iter()
                    .filter_map(|s| match &s.shape {
                        egui::Shape::Text(t) if cell(r, c).contains(t.visual_bounding_rect().center()) => Some(t),
                        _ => None,
                    })
                    .next_back()
                    .expect("a value");
                let ink = text.galley.job.sections[0].format.color;
                let ends = text.visual_bounding_rect().shrink2(Vec2::new(2.0, 0.0));
                for end in [ends.left_center(), ends.right_center()] {
                    assert_eq!(probe::under(shapes, end), own, "{what}: the whole value is on the fill");
                }
                assert!(contrast(ink, own) >= 4.5, "{what}: {ink:?} on {own:?}");
            }
        }
        // One bar for each cell side on the outer edge, and none inside.
        let (rows, columns) = (to.0 - from.0 + 1, to.1 - from.1 + 1);
        let bars = probe::bars(shapes, area, 2.0, line);
        assert_eq!(bars.len(), 2 * (rows + columns), "{what}: {bars:?}");
        assert!((bars.iter().fold(Rect::NOTHING, |all, r| all.union(*r)).size() - area.size()).length() < 0.5, "{what}");
        for bar in bars {
            let edge = area.shrink(2.5);
            assert!(!edge.contains(bar.center()), "{what}: {bar:?} is not on the edge");
        }
        // The cursor's own box, in ink that stands out from the selection.
        let ring = ink_on(pal().ink, sample(to.0, to.1));
        assert_eq!(probe::bars(shapes, cell(to.0, to.1), 1.0, ring).len(), 4, "{what}: the cursor");
        assert_eq!(probe::bars(shapes, area, 1.0, ring).len(), 4, "{what}: only the cursor");
    }
}

#[test]
fn a_selection_stands_out_on_every_value_colour_in_every_theme() {
    for kind in ThemeKind::ALL {
        let mut h = open(kind);
        let cell = table(&mut h);
        check(&mut h, &cell, &format!("{kind:?} by value"));
        h.state_mut().maps.windows[0].colours = CellColours::Off;
        check(&mut h, &cell, &format!("{kind:?} without colours"));
        // Every cell changed, from much lower to much higher.
        let mut changed: Vec<u8> = (0..36).map(|i| 100 + i).collect();
        for (i, v) in changed.iter_mut().enumerate() {
            *v = v.wrapping_add_signed(if i % 2 == 0 { 20 + i as i8 } else { -20 - i as i8 });
        }
        h.state_mut().grid.image.write(0x200, &changed);
        // The strongest tints there can be, which the cells above need not reach.
        let fill = pal().face.blend(Colours::for_theme(kind).selection);
        let change = [true, false].map(|raised| window::change_colour(raised).gamma_multiply(0.44));
        for tint in (0..=20).map(|i| heat(i as f32 / 20.0, kind.is_dark())).chain(change) {
            let apart = distance(fill, pal().face.blend(tint));
            assert!(apart >= probe::APART, "{kind:?}: {tint:?} is {apart} from the selection");
            for line in [pal().accent, pal().muted] {
                let ratio = contrast(line, pal().face.blend(tint));
                assert!(ratio >= 2.2 || apart >= 2.0 * probe::APART, "{kind:?}: {line:?} has a contrast of {ratio} with {tint:?}");
            }
        }
        for colours in [CellColours::Change, CellColours::Value] {
            h.state_mut().maps.windows[0].colours = colours;
            check(&mut h, &cell, &format!("{kind:?} changed, {colours:?}"));
        }
    }
}

#[test]
fn a_selection_stands_out_on_value_table_colours_in_every_theme() {
    for kind in ThemeKind::ALL {
        let mut h = open(kind);
        let cell = table(&mut h);
        let s = h.state_mut();
        let mut pack = s.project.pack_list().find(|(p, _)| p.name == "Set").unwrap().0.clone();
        let lines: String = (0..36)
            .map(|i| format!("{} {} = {}\n", 100 + i, ["#FF8800", "#2050D8", "#30A040", "#F8F8F8", "#181818"][i % 5], 100 + i))
            .collect();
        pack.value_tables[0].entries = le_core::valuetable::parse_entries(&lines).unwrap();
        s.project.save_pack(pack).unwrap();
        h.run();
        h.run();
        check(&mut h, &cell, &format!("{kind:?} value table"));
    }
}

/// Every mark a cell can have lies inside the outline and the cursor's box, and still shows.
#[test]
fn the_marks_of_a_selected_cell_leave_its_lines_free() {
    for kind in ThemeKind::ALL {
        let mut h = open(kind);
        let cell = table(&mut h);
        h.state_mut().grid.image.write(0x200, &[200; 36]);
        let ((top, left), (bottom, right)) = BLOCKS[1];
        let win = &mut h.state_mut().maps.windows[0];
        win.colours = CellColours::Change;
        win.copy_marks.extend([(bottom, right), (top, left)]);
        win.analysis.overlay_for_test(vec![1.0; 36], (top as f64, right as f64));
        let focus = win.serial;
        h.state_mut().maps.focus = Some(focus);
        select(&mut h, (top, left), (bottom, right));
        let shapes = &h.output().shapes;
        let area = cell(top, left).union(cell(bottom, right));
        // The dwell bars can have the outline's colour, but lie further in.
        let outline = probe::bars(shapes, area, 2.0, pal().accent).into_iter().filter(|b| !area.shrink(2.5).contains(b.center()));
        assert_eq!(outline.count(), 8, "{kind:?}: the outline");
        let fill = pal().face.blend(Colours::for_theme(kind).selection);
        let ring = ink_on(pal().ink, fill);
        let boxed = probe::bars(shapes, cell(bottom, right), 1.0, ring);
        assert!(boxed.len() >= 4, "{kind:?}: the cursor's box: {boxed:?}");
        // The dwell bar and the underline of all four cells.
        let changed = hue_on(Colours::for_theme(kind).changed, fill);
        let thin = |colour| {
            let marks = shapes.iter().filter(
                |s| matches!(&s.shape, egui::Shape::Rect(r) if r.fill == colour && area.contains_rect(r.rect) && r.rect.height() < 1.6),
            );
            marks.count()
        };
        assert_eq!(thin(changed), 4, "{kind:?}: a changed cell is underlined, coloured by change too");
        assert!(thin(crate::selection_look::mark_on(pal().measurement(), fill)) >= 4, "{kind:?}: the dwell bars");
        let point = |s: &&egui::epaint::ClippedShape| matches!(&s.shape, egui::Shape::Rect(r) if r.stroke.color == pal().warning() && area.contains_rect(r.rect));
        assert_eq!(shapes.iter().filter(point).count(), 1, "{kind:?}: the operating point");
    }
}

/// How much of a selected cell's own colour shows, at the middle of its height.
#[test]
fn a_selected_cell_shows_a_strip_of_its_colour_beside_every_line() {
    for (zoom, least) in [(1.0, 1.8), (0.6, 0.9)] {
        let mut h = open(ThemeKind::Light);
        h.state_mut().maps.windows[0].zoom = zoom;
        h.run();
        let cell = table(&mut h);
        select(&mut h, (0, 0), (0, 0));
        let own = probe::under(&h.output().shapes, cell(5, 5).center());
        // Alone, and as the cursor at the right-hand edge of a block.
        for from in [(5, 5), (4, 4)] {
            select(&mut h, from, (5, 5));
            let at = cell(5, 5);
            let shapes = &h.output().shapes;
            let seen = (0..200).filter(|i| probe::under(shapes, Pos2::new(at.right() - *i as f32 * 0.05, at.center().y)) == own).count();
            assert!(seen as f32 * 0.05 >= least, "zoom {zoom}, from {from:?}: {} points", seen as f32 * 0.05);
        }
    }
}

#[test]
fn a_changed_value_keeps_its_hue_in_a_selection() {
    for kind in ThemeKind::ALL {
        let c = Colours::for_theme(kind);
        let ink = hue_on(c.changed, c.selection);
        assert!(ink.r() > ink.g() && ink.r() > ink.b() && contrast(ink, c.selection) >= 4.5, "{kind:?}: {ink:?}");
    }
}

/// Circles as (radius, fill, ring).
fn circles(h: &Ui) -> Vec<(f32, Color32, Color32)> {
    let shapes = h.output().shapes.iter();
    shapes.filter_map(|s| if let egui::Shape::Circle(c) = &s.shape { Some((c.radius, c.fill, c.stroke.color)) } else { None }).collect()
}

#[test]
fn the_graphs_mark_every_selected_cell_in_every_theme() {
    for kind in ThemeKind::ALL {
        let mut h = open(kind);
        select(&mut h, (1, 1), (2, 3));
        let p = pal();
        assert!(contrast(p.accent, p.field) >= 3.0, "{kind:?}: marks on the plot");
        assert!(contrast(p.accent, p.on_accent) >= 4.5, "{kind:?}: a mark in its ring shows on any colour");
        h.state_mut().maps.windows[0].view = MapView::Curve;
        h.run();
        let marked = |radius: f32, h: &Ui| circles(h).iter().filter(|c| c.0 == radius && c.1 == p.accent).count();
        assert_eq!((marked(5.0, &h), marked(3.0, &h)), (3, 3), "{kind:?}: the cursor's line, and the other one");
        assert!(circles(&h).iter().any(|c| c.0 == 8.0 && c.2 == p.accent), "{kind:?}: the cursor");
        h.state_mut().maps.windows[0].view = MapView::Surface;
        h.run();
        assert_eq!(circles(&h).iter().filter(|c| c.0 == 3.0 && c.1 == p.accent && c.2 == p.on_accent).count(), 6, "{kind:?}");
        assert_eq!(circles(&h).iter().filter(|c| c.0 == 6.0 && c.1 == p.accent && c.2 == p.on_accent).count(), 1, "{kind:?}");
        // A lone cell is the cursor's only.
        select(&mut h, (2, 3), (2, 3));
        assert_eq!(circles(&h).iter().filter(|c| c.0 == 3.0 && c.1 == p.accent).count(), 0, "{kind:?}");
    }
}

/// A large selection is not marked point by point: the dots would hide the graph.
#[test]
fn the_graphs_do_not_dot_a_whole_large_map() {
    let mut h = open(ThemeKind::Light);
    let mut pack = h.state().project.pack_list().find(|(p, _)| p.name == "Set").unwrap().0.clone();
    (pack.maps[0].rows, pack.maps[0].columns) = (40, 40);
    h.state_mut().project.save_pack(pack).unwrap();
    h.run();
    for (to, dots) in [((19, 19), true), ((39, 39), false)] {
        for view in [MapView::Curve, MapView::Surface] {
            h.state_mut().maps.windows[0].view = view;
            select(&mut h, (0, 0), to);
            let found = circles(&h).iter().filter(|c| c.0 == 3.0 && c.1 == pal().accent).count();
            assert_eq!(found > 0, dots, "{view:?} to {to:?}: {found} dots");
        }
    }
}

/// Draws the map window with a selection in every theme and view to PNGs in `LT_RENDER_DIR`.
#[cfg(feature = "render-tests")]
#[test]
fn render_a_selection_in_the_map_window() {
    let Some(out) = std::env::var_os("LT_RENDER_DIR").map(std::path::PathBuf::from) else { return };
    for kind in ThemeKind::ALL {
        let mut h = open(kind);
        h.state_mut().grid.image.write(0x207, &[90, 131]);
        for (zoom, colours) in
            [(0.6, CellColours::Value), (0.6, CellColours::Change), (1.0, CellColours::Change), (1.0, CellColours::Value)]
        {
            let win = &mut h.state_mut().maps.windows[0];
            (win.zoom, win.colours) = (zoom, colours);
            win.copy_marks.extend([(3, 2), (0, 5)]);
            win.analysis.overlay_for_test((0..36).map(|i| (i % 3) as f64).collect(), (5.0, 4.0));
            for (i, (from, to)) in BLOCKS.into_iter().enumerate() {
                select(&mut h, from, to);
                h.render().unwrap().save(out.join(format!("selection-{kind:?}-{colours:?}-{zoom}-{i}.png"))).unwrap();
            }
        }
        for view in [MapView::Curve, MapView::Surface] {
            h.state_mut().maps.windows[0].view = view;
            h.run();
            h.render().unwrap().save(out.join(format!("selection-{kind:?}-{view:?}.png"))).unwrap();
        }
    }
}
