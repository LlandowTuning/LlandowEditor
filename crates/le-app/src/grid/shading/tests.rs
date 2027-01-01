use super::*;
use eframe::egui::Shape;
use egui_kittest::Harness;

/// Pseudo-random bytes, which the classifier takes for program code.
fn noise(len: usize) -> Vec<u8> {
    let mut x = 12345u32;
    (0..len)
        .map(|_| {
            x = x.wrapping_mul(1_103_515_245).wrapping_add(12345);
            // Never 00 or FF, which are drawn pale anyway.
            ((x >> 16) as u8).clamp(1, 0xFE)
        })
        .collect()
}

/// A block of code, then a block that looks like a table.
fn code_then_table() -> HexGrid {
    let mut bytes = noise(overview::BLOCK);
    bytes.extend((0..overview::BLOCK).map(|i| 0x40 + (i / 8) as u8));
    HexGrid::new(Image::new(bytes))
}

fn shown(mut grid: HexGrid) -> Harness<'static, HexGrid> {
    grid.wait_for_classes();
    let mut h = crate::test_harness()
        .with_size([1000.0, 1600.0])
        .with_context_setup(crate::theme::apply)
        .build_ui_state(|ui, grid: &mut HexGrid| grid.show(ui), grid);
    h.run();
    h
}

/// The colour the value of the cell at `offset` is written in.
fn ink(h: &Harness<'static, HexGrid>, offset: usize) -> Color32 {
    // The value is below the lane for map names, where the row has one: how far
    // its ink reaches towards the middle of the row depends on the font.
    let at = h.state().cell_center(offset).expect("on screen") + eframe::egui::vec2(0.0, h.state().tag_lane * 0.5);
    h.output()
        .shapes
        .iter()
        .find_map(|s| match &s.shape {
            Shape::Text(t) if t.visual_bounding_rect().contains(at) => Some(t.galley.job.sections[0].format.color),
            _ => None,
        })
        .expect("a value is drawn there")
}

#[test]
fn only_plain_text_in_program_code_is_faded() {
    let mut grid = code_then_table();
    let len = grid.image.len();
    // One cell in every colour the hex view has, all of them in code.
    grid.image.write(0x20, &[0x11]);
    let changed = grid.image.is_changed(0x20, 1);
    assert!(changed);
    grid.set_hits(vec![0x30], 1);
    grid.map_labels.push(MapLabel {
        range: 0x40..0x44,
        layout: None,
        axes: Vec::new(),
        text: "Map".into(),
        pack_id: "p".into(),
        map_id: "m".into(),
        step: 1,
        potential: false,
    });
    grid.marks.notes.push(NoteMark { range: 0x50..0x51, title: "here".into(), marker: false, id: "n".into() });
    grid.select_ranges(vec![0x60..0x62]);
    grid.cursor = 0x70;
    let mut h = shown(grid);
    let v = h.ctx.global_style().visuals.clone();
    let (text, pale) = (v.text_color(), faded(v.text_color(), v.panel_fill));
    assert_ne!(text, pale);
    assert_eq!(ink(&h, 0x80), pale, "code");
    assert_eq!(ink(&h, overview::BLOCK + 8), text, "a table");
    assert_eq!(ink(&h, 0x20), h.state().colours.changed);
    for (at, what) in [(0x30, "hit"), (0x41, "map"), (0x50, "note"), (0x61, "selection"), (0x70, "cursor")] {
        assert_eq!(ink(&h, at), text, "{what}");
    }
    h.state_mut().shading.fade_code = false;
    h.run();
    assert!((0..len).step_by(16).filter(|o| *o != 0x20).all(|o| ink(&h, o + 1) == text), "nothing is faded with the switch off");
}

#[test]
fn faded_text_is_paler_and_still_readable_in_every_theme() {
    for kind in crate::theme::ThemeKind::ALL {
        let p = kind.palette();
        let pale = contrast(faded(p.text, p.face), p.face);
        assert!((3.0..contrast(p.text, p.face)).contains(&pale), "{kind:?}: {pale}");
    }
}

/// The WCAG contrast ratio of two opaque colours.
fn contrast(a: Color32, b: Color32) -> f32 {
    let light = |c: Color32| {
        let c = eframe::egui::Rgba::from(c);
        0.2126 * c.r() + 0.7152 * c.g() + 0.0722 * c.b()
    };
    let (a, b) = (light(a), light(b));
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}

/// The fills painted over exactly the cell at `offset`, bottom first.
fn fills(h: &Harness<'static, HexGrid>, offset: usize) -> Vec<Color32> {
    let at = h.state().cell_center(offset).expect("on screen");
    let g = h.state();
    let cell = Rect::from_center_size(at, Vec2::new(g.cell_w, g.row_h));
    let on = |r: Rect| (r.min - cell.min).length() < 0.5 && (r.max - cell.max).length() < 0.5;
    h.output()
        .shapes
        .iter()
        .filter_map(|s| match &s.shape {
            Shape::Rect(r) if on(r.rect) && r.fill != Color32::TRANSPARENT => Some(r.fill),
            _ => None,
        })
        .collect()
}

#[test]
fn values_are_tinted_from_the_smallest_to_the_largest_on_screen() {
    let mut bytes = vec![0x50u8; 64 * 1024];
    (bytes[0x20], bytes[0x21], bytes[0x22], bytes[0x23]) = (0x00, 0x90, 0x48, 0x00);
    // Off screen: these must not set the scale.
    (bytes[0x8000], bytes[0x8001]) = (0x01, 0xFE);
    let grid = HexGrid::new(Image::new(bytes));
    let mut h = shown(grid);
    assert!(fills(&h, 0x20).is_empty(), "off by default");
    let visuals = h.ctx.global_style().visuals.clone();
    assert_eq!(ink(&h, 0x23), visuals.weak_text_color());
    h.state_mut().shading.shade_values = true;
    h.run();
    let heat = |t| crate::maps_ui::heat(t, false);
    assert_eq!(fills(&h, 0x20), [heat(0.0)]);
    assert_eq!(fills(&h, 0x21), [heat(1.0)]);
    assert_eq!(fills(&h, 0x22), [heat(0.5)]);
    assert_eq!(ink(&h, 0x23), visuals.text_color(), "00 is not pale on a tint, where it would be hard to read");
    // Selection and hits are painted over the tint.
    h.state_mut().set_hits(vec![0x21], 1);
    h.state_mut().select_ranges(vec![0x20..0x21]);
    h.state_mut().cursor = 0x40;
    h.run();
    for at in [0x20, 0x21] {
        assert_eq!(fills(&h, at).len(), 2, "{at:X}");
    }
    assert_eq!(fills(&h, 0x21)[0], heat(1.0));
    // Scrolled there, the far values set the scale.
    h.state_mut().scroll_to_offset(0x8000);
    h.run();
    assert_eq!(fills(&h, 0x8001), [heat(1.0)]);
}

#[test]
fn the_value_scale_reads_cells_as_the_view_does() {
    // 0x0100, 0x00FF, 0xFFFE and 0x0000 in Motorola order.
    let mut g = HexGrid::new(Image::new(vec![0x01, 0x00, 0x00, 0xFF, 0xFF, 0xFE, 0x00, 0x00]));
    assert_eq!(g.value_scale(0, 1), None, "off");
    g.shading.shade_values = true;
    assert_eq!(g.value_scale(0, 1), Some((0.0, 255.0)));
    g.set_mode(DataMode::U16HiLo);
    assert_eq!(g.value_scale(0, 1), Some((0.0, 65534.0)));
    g.view.signed = true;
    assert_eq!(g.value_scale(0, 1), Some((-2.0, 256.0)));
    g.set_mode(DataMode::U16LoHi);
    assert_eq!(g.value_scale(0, 1), Some((-257.0, 1.0)));
    // A falling factor turns the scale round, as the values shown do.
    g.view.base = le_core::view::Base::Decimal;
    g.view.factor = -1.0;
    assert_eq!(g.value_scale(0, 1), Some((-1.0, 257.0)));
    // The original's values, when those are shown.
    let mut g = HexGrid::new(Image::new(vec![1, 2, 3, 4]));
    g.shading.shade_values = true;
    g.image.write(3, &[200]);
    assert_eq!(g.value_scale(0, 1), Some((1.0, 200.0)));
    g.view.show = Show::Original;
    assert_eq!(g.value_scale(0, 1), Some((1.0, 4.0)));
    // Nothing to tell apart, and values that are not numbers.
    let mut flat = HexGrid::new(Image::new(vec![7; 64]));
    flat.shading.shade_values = true;
    assert_eq!(flat.value_scale(0, 4), None);
    let mut nan = HexGrid::new(Image::new([f32::NAN, 1.0, 2.0, f32::INFINITY].iter().flat_map(|v| v.to_be_bytes()).collect()));
    nan.shading.shade_values = true;
    nan.set_mode(DataMode::F32HiLo);
    assert_eq!(nan.value_scale(0, 4), Some((1.0, 2.0)));
    let raw = nan.image.read(0, DataMode::F32HiLo).unwrap();
    assert_eq!(nan.value_tint(0, raw, (1.0, 2.0), false), None);
}

#[test]
fn text_reads_on_every_tint_in_every_theme() {
    for kind in crate::theme::ThemeKind::ALL {
        let p = kind.palette();
        // The theme's value colours, and those of the sets for colour-blind users.
        let base = crate::theme::Colours::for_theme(kind);
        for (name, set) in std::iter::once(("theme", base)).chain(crate::theme::READY_SETS.iter().map(|s| (s.name, (s.apply)(base)))) {
            for step in 0..=20 {
                let under = p.face.blend(set.value_tint(step as f32 / 20.0, kind.is_dark()));
                let ratio = contrast(p.text, under);
                assert!(ratio >= 4.5, "{kind:?} {name} at {step}: {ratio}");
            }
        }
        // On the shade of covered bytes.
        let shade = crate::theme::Colours::for_theme(kind).coverage.gamma_multiply(COVERED);
        let ratio = contrast(p.text, p.face.blend(shade));
        assert!(ratio >= 4.5, "{kind:?} covered: {ratio}");
    }
}

#[test]
fn covered_bytes_are_shaded_and_storage_is_outlined() {
    let mut h = shown(HexGrid::new(Image::new(vec![0x55; 4096])));
    let lines = |h: &Harness<'static, HexGrid>, offset: usize| {
        let g = h.state();
        let at = g.cell_center(offset).expect("on screen");
        let cell = Rect::from_center_size(at, Vec2::new(g.cell_w, g.row_h));
        let colour = g.colours.coverage;
        h.output()
            .shapes
            .iter()
            .filter(|s| matches!(&s.shape, Shape::LineSegment { points, stroke } if stroke.color == colour && points.iter().all(|p| cell.contains(*p))))
            .count()
    };
    let strip = |h: &Harness<'static, HexGrid>, width: f32| -> Vec<Rect> {
        let colour = h.state().colours.coverage;
        h.output()
            .shapes
            .iter()
            .filter_map(|s| match &s.shape {
                Shape::Rect(r) if r.fill == colour && (r.rect.width() - width).abs() < 0.1 => Some(r.rect),
                _ => None,
            })
            .collect()
    };
    assert!(fills(&h, 0x21).is_empty() && strip(&h, 2.0).is_empty());
    h.state_mut().coverage = le_core::checksum::Reach { covered: vec![0x20..0x40, 0x800..0x1000], storage: vec![0x50..0x52] };
    h.run();
    let shade = h.state().colours.coverage.gamma_multiply(COVERED);
    assert_eq!(fills(&h, 0x20), [shade]);
    assert_eq!(fills(&h, 0x3F), [shade]);
    assert!(fills(&h, 0x40).is_empty() && fills(&h, 0x1F).is_empty());
    assert_eq!([lines(&h, 0x4F), lines(&h, 0x50), lines(&h, 0x51), lines(&h, 0x52)], [0, 3, 3, 0], "closed at both ends");
    // The strip on the overview bar: the second half of the file, and one storage tick.
    let covered = strip(&h, 2.0);
    assert_eq!(covered.len(), 2);
    let (top, height) = (h.state().view_top, h.state().view_h);
    assert!((covered[1].top() - (top + height / 2.0)).abs() < 1.0 && (covered[1].bottom() - (top + height)).abs() < 1.0);
    assert_eq!(strip(&h, 4.0).len(), 1);
    // A wider cell is shaded when any of its bytes is covered.
    h.state_mut().coverage.covered = vec![0x23..0x24];
    h.state_mut().set_mode(DataMode::U16HiLo);
    h.run();
    assert_eq!(fills(&h, 0x22), [shade]);
    assert!(fills(&h, 0x24).is_empty());
    // Tinted by value, the cell keeps its tint and coverage is a line under it.
    h.state_mut().image.write(0x22, &[0x01]);
    h.state_mut().image.write(0x26, &[0x01]);
    h.state_mut().shading.shade_values = true;
    h.run();
    assert_eq!(fills(&h, 0x22), [crate::maps_ui::heat(0.0, false).gamma_multiply(UNDER_CHANGED)], "a changed cell, so fainter");
    assert_eq!([lines(&h, 0x22), lines(&h, 0x26)], [1, 0]);
}

#[test]
fn a_changed_value_reads_on_its_fainter_tint_in_every_theme() {
    for kind in crate::theme::ThemeKind::ALL {
        let p = kind.palette();
        let changed = crate::theme::Colours::for_theme(kind).changed;
        for step in 0..=20 {
            let tint = crate::maps_ui::heat(step as f32 / 20.0, kind.is_dark()).gamma_multiply(UNDER_CHANGED);
            let ratio = contrast(changed, p.face.blend(tint));
            assert!(ratio >= 4.5, "{kind:?} at {step}: {ratio}");
        }
    }
}

#[test]
fn cells_that_are_pale_already_are_not_faded_again() {
    let mut bytes = noise(overview::BLOCK);
    (bytes[0x80], bytes[0x81]) = (0x00, 0xFF);
    let h = shown(HexGrid::new(Image::new(bytes)));
    let v = h.ctx.global_style().visuals.clone();
    assert_eq!(ink(&h, 0x82), faded(v.text_color(), v.panel_fill), "code");
    for at in [0x80, 0x81] {
        assert_eq!(ink(&h, at), v.weak_text_color(), "{at:X}");
    }
}

#[test]
fn code_stays_pale_while_its_classes_are_worked_out_again() {
    let mut grid = code_then_table();
    grid.wait_for_classes();
    assert!(grid.fades(0x80) && !grid.fades(overview::BLOCK + 8));
    // As after an edit in another window, which a compare window follows by reading the image again.
    grid.compare_with(vec![0; grid.image.len()]);
    assert!(grid.classes.is_none(), "being worked out again");
    assert!(grid.fades(0x80) && !grid.fades(overview::BLOCK + 8));
    grid.wait_for_classes();
    assert!(grid.classes_before.is_none() && grid.fades(0x80));
}

#[test]
fn a_comparison_keeps_its_own_colours_and_has_no_value_tint() {
    let mut bytes = vec![0x50u8; 4096];
    (bytes[0x20], bytes[0x21]) = (0x00, 0x90);
    let mut grid = HexGrid::new(Image::new(bytes));
    grid.shading.shade_values = true;
    let mut h = shown(grid);
    assert_eq!(fills(&h, 0x21), [crate::maps_ui::heat(1.0, false)]);
    // Red for higher and blue for lower, as a comparison colours its cells.
    let higher = Color32::from_rgba_unmultiplied(200, 40, 40, 64);
    h.state_mut().cell_tint = Some(Box::new(move |at, _| (at == 0x21).then_some(higher)));
    h.run();
    assert_eq!(fills(&h, 0x21), [higher]);
    assert!(fills(&h, 0x20).is_empty() && fills(&h, 0x30).is_empty(), "an equal cell has no colour at all");
    assert_eq!(h.state().value_scale(0, 4), None);
}

#[test]
fn a_selection_is_outlined_over_every_shade_in_every_theme() {
    use crate::selection_look::{OUTLINE, probe};
    use crate::theme::{Colours, ThemeKind};
    for kind in ThemeKind::ALL {
        // Rows from cold to hot, each of one value, with code round them that is faded.
        let mut bytes = noise(overview::BLOCK * 2);
        for row in 0..8 {
            bytes[0x20 + row * 16..0x30 + row * 16].fill(1 + row as u8 * 36);
        }
        let mut grid = HexGrid::new(Image::new(bytes));
        grid.colours = Colours::for_theme(kind);
        let mut h = shown(grid);
        crate::theme::apply_look(&h.ctx, kind, crate::theme::BODY_SIZE);
        for look in ["plain", "values", "comparison"] {
            let g = h.state_mut();
            g.shading.shade_values = look == "values";
            g.cell_tint = (look == "comparison").then(|| {
                let c = Colours::for_theme(kind);
                // Red and blue by turns, from the faintest to the strongest.
                Box::new(move |at: usize, _: usize| {
                    let strength = (at / 16 % 8) as f32 / 7.0;
                    Some(crate::compare::common::shade_colour(if (at / 8).is_multiple_of(2) { c.higher } else { c.lower }, strength))
                }) as _
            });
            for first in [0x24, 0x54, 0x74] {
                h.state_mut().select_ranges(vec![first..first + 4, first + 16..first + 20]);
                h.state_mut().cursor = 0x100;
                h.run();
                let g = h.state();
                let cell = |at| Rect::from_center_size(g.cell_center(at).expect("on screen"), Vec2::new(g.cell_w, g.row_h));
                let area = cell(first).union(cell(first + 19));
                let shapes = &h.output().shapes;
                let found = probe::bar_colours(shapes, area, OUTLINE);
                assert_eq!(found.len(), 1, "{kind:?} {look} {first:X}: one line round the selection");
                let line = found[0];
                assert_eq!(
                    probe::bars(shapes, area, OUTLINE, line).len(),
                    12,
                    "{kind:?} {look} {first:X}: 4 above, 4 below, 2 on each side"
                );
                for beside in [first - 1, first + 4, first - 16, first + 32] {
                    let beneath = probe::under(shapes, cell(beside).center());
                    let ratio = contrast(line, beneath);
                    assert!(ratio >= 2.2, "{kind:?} {look} {beside:X}: {line:?} on {beneath:?} has a contrast of {ratio}");
                }
                // The cursor has a box of its own, away from the selection and in it.
                let boxed = |h: &Harness<'static, HexGrid>, at: usize| {
                    let g = h.state();
                    let cell = Rect::from_center_size(g.cell_center(at).expect("on screen"), Vec2::new(g.cell_w, g.row_h));
                    let shapes = &h.output().shapes;
                    let colours = probe::bar_colours(shapes, cell, OUTLINE);
                    colours.into_iter().any(|c| probe::bars(shapes, cell, OUTLINE, c).len() == 4)
                };
                assert!(boxed(&h, 0x100), "{kind:?} {look}");
                h.state_mut().cursor = first + 1;
                h.run();
                assert!(boxed(&h, first + 1), "{kind:?} {look}");
            }
        }
        #[cfg(feature = "render-tests")]
        if let Some(out) = std::env::var_os("LT_RENDER_DIR").map(std::path::PathBuf::from) {
            h.state_mut().shading.shade_values = true;
            for (name, tinted) in [("compare", true), ("values", false)] {
                if !tinted {
                    h.state_mut().cell_tint = None;
                }
                for zoom in [0.5, 1.0] {
                    for editing in [false, true] {
                        let g = h.state_mut();
                        g.image.write(0x84, &[0xEE, 0x12]);
                        g.set_zoom(zoom);
                        g.editing = editing;
                        h.run();
                        let edit = if editing { "-edit" } else { "" };
                        h.render().unwrap().save(out.join(format!("hex-{kind:?}-{name}-{zoom}{edit}.png"))).unwrap();
                    }
                }
            }
        }
    }
}

/// The cell at `at` on screen.
fn cell_at(h: &Harness<'static, HexGrid>, at: usize) -> Rect {
    let g = h.state();
    Rect::from_center_size(g.cell_center(at).expect("on screen"), Vec2::new(g.cell_w, g.row_h))
}

/// How many bars of the outline show inside `area`.
fn outline_bars(h: &Harness<'static, HexGrid>, area: Rect) -> usize {
    crate::selection_look::probe::bars(&h.output().shapes, area, crate::selection_look::OUTLINE, crate::theme::pal().accent).len()
}

#[test]
fn a_selection_is_outlined_beside_hidden_rows_and_at_the_ends_of_a_row() {
    let mut grid = HexGrid::new(Image::new(vec![0x50; 4096]));
    // From the last cell of one row to the first of the next: two separate cells on screen.
    grid.select_ranges(vec![0x2F..0x31]);
    grid.cursor = 0x100;
    let mut h = shown(grid);
    for at in [0x2F, 0x30] {
        assert_eq!(outline_bars(&h, cell_at(&h, at)), 4, "{at:X}");
    }
    // The row between two selected ones is hidden, so they are one block on screen.
    let g = h.state_mut();
    g.select_ranges(vec![0x24..0x28, 0x44..0x48]);
    g.set_row_filter(Some(vec![0x20..0x30, 0x40..0x50, 0x100..0x110]));
    g.cursor = 0x100;
    h.run();
    let (above, below) = (cell_at(&h, 0x24), cell_at(&h, 0x44));
    assert!((below.top() - above.bottom()).abs() < 0.5, "drawn one under the other");
    assert_eq!(outline_bars(&h, above.union(cell_at(&h, 0x47))), 12);
}

#[test]
fn the_last_whole_cell_of_a_file_with_an_odd_end_has_a_whole_outline() {
    let mut grid = HexGrid::new(Image::new(vec![0x50; 0x23]));
    grid.set_mode(DataMode::U16HiLo);
    grid.select_ranges(vec![0x20..0x23]);
    grid.cursor = 0;
    let h = shown(grid);
    assert_eq!(outline_bars(&h, cell_at(&h, 0x20)), 4);
}

#[test]
fn edit_mode_shows_on_the_cursor_in_a_selection_in_every_theme() {
    use crate::selection_look::{OUTLINE, distance, probe};
    use crate::theme::{Colours, ThemeKind};
    for kind in ThemeKind::ALL {
        let edit = Colours::for_theme(kind).edit;
        for selected in [0x24..0x25, 0x24..0x28] {
            let mut grid = HexGrid::new(Image::new(vec![0x50; 4096]));
            grid.colours = Colours::for_theme(kind);
            grid.select_ranges(vec![selected.clone()]);
            grid.cursor = 0x24;
            let mut h = shown(grid);
            crate::theme::apply_look(&h.ctx, kind, crate::theme::BODY_SIZE);
            h.run();
            let cell = cell_at(&h, 0x24);
            let boxes = probe::bar_colours(&h.output().shapes, cell, OUTLINE);
            assert!(!boxes.is_empty());
            for colour in boxes {
                assert!(distance(colour, edit) >= 60.0, "{kind:?}: {colour:?} looks like edit mode");
                assert_ne!(colour, h.ctx.global_style().visuals.text_color(), "{kind:?}: the box runs into the digits");
            }
            h.state_mut().editing = true;
            h.run();
            let shapes = &h.output().shapes;
            let ring = shapes.iter().position(|s| matches!(&s.shape, Shape::Rect(r) if r.stroke.color == edit && !r.stroke.is_empty()));
            let later = &shapes[ring.expect("the edit box") + 1..];
            let sides = [
                Rect::from_min_max(cell.left_top(), Pos2::new(cell.right(), cell.top() + 1.0)),
                Rect::from_min_max(Pos2::new(cell.left(), cell.bottom() - 1.0), cell.right_bottom()),
                Rect::from_min_max(cell.left_top(), Pos2::new(cell.left() + 1.0, cell.bottom())),
                Rect::from_min_max(Pos2::new(cell.right() - 1.0, cell.top()), cell.right_bottom()),
            ];
            for side in sides {
                assert!(!probe::covered(later, side.shrink(0.2), edit), "{kind:?} {selected:X?}: {side:?}");
            }
        }
    }
}

#[test]
fn the_lines_and_the_change_mark_keep_clear_of_each_other_and_of_the_digits() {
    use crate::selection_look::{OUTLINE, probe};
    for zoom in [0.5, 1.0, 1.5] {
        let mut grid = HexGrid::new(Image::new(vec![0x50; 4096]));
        grid.image.write(0x24, &[0xEE, 0xEE, 0xEE]);
        grid.select_ranges(vec![0x24..0x27]);
        grid.cursor = 0x25;
        grid.set_zoom(zoom);
        let h = shown(grid);
        let area = cell_at(&h, 0x24).union(cell_at(&h, 0x26));
        // The cursor's four sides, three for the cell at each end.
        assert_eq!(outline_bars(&h, area), 10, "zoom {zoom}");
        let changed = h.state().colours.changed;
        let marks = probe::bars(&h.output().shapes, area, 1.5, changed);
        assert_eq!(marks.len(), 3, "zoom {zoom}");
        for s in h.output().shapes.iter() {
            let Shape::Text(t) = &s.shape else { continue };
            let digits = t.visual_bounding_rect();
            if area.contains(digits.center()) {
                for bar in probe::bars(&h.output().shapes, area, OUTLINE, crate::theme::pal().accent) {
                    // The ink's bounds are rounded out to whole pixels, so up to half a pixel is not ink.
                    let beside = bar.right() <= digits.left() + 0.8 || bar.left() >= digits.right() - 0.8;
                    assert!(beside || bar.height() < bar.width(), "zoom {zoom}: {bar:?} runs under {digits:?}");
                }
            }
        }
    }
}
