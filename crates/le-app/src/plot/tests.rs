use super::*;
use eframe::egui::{Event, Key, Modifiers};
use egui_kittest::Harness;
use le_core::Image;
use le_core::selection::Block;

type App = (HexGrid, Plot2D);

fn harness(len: usize) -> Harness<'static, App> {
    let bytes: Vec<u8> = (0..len).map(|i| (i % 251) as u8).collect();
    let mut h = crate::test_harness().with_size([1000.0, 700.0]).build_ui_state(
        |ui, (grid, plot): &mut App| show_linked(ui, grid, Some(plot)),
        (HexGrid::new(Image::new(bytes)), Plot2D::default()),
    );
    h.run();
    h
}

fn click(h: &mut Harness<'static, App>, pos: Pos2) {
    h.hover_at(pos);
    h.run();
    h.drag_at(pos);
    h.run();
    h.drop_at(pos);
    h.run();
}

fn plot_pos(h: &Harness<'static, App>, offset: usize) -> Pos2 {
    let (grid, plot) = h.state();
    Pos2::new(plot.x_of(offset, grid).expect("offset is in the plot window"), plot.mid_y())
}

#[test]
fn hex_viewport_marks_only_the_top_edge() {
    let mut h = harness(100_000);
    let (grid, plot) = h.state();
    let top = plot.area.top();
    let colour = grid.colours.selection;
    let marked = |h: &Harness<'_, App>| {
        h.output().shapes.iter().any(|s| {
            matches!(&s.shape,
            Shape::Rect(r) if r.fill == colour && r.rect.bottom() == top && r.rect.height() == 2.0 && r.rect.width() > 1.0)
        })
    };
    assert!(marked(&h));
    assert!(!h.output().shapes.iter().any(|s| matches!(&s.shape,
            Shape::Rect(r) if r.fill == colour.gamma_multiply(0.14) && r.rect.height() >= plot.area.height())));
    h.state_mut().1.hex_area = false;
    h.run();
    assert!(!marked(&h));
}

#[test]
fn map_names_and_axes_share_a_row_clear_of_the_curve() {
    let mut h = harness(100_000);
    crate::theme::apply(&h.ctx);
    let grid = &mut h.state_mut().0;
    let label = |range, name: &str| grid::MapLabel {
        layout: None,
        range,
        axes: Vec::new(),
        text: format!("{name}  16×16"),
        pack_id: "p".into(),
        map_id: name.into(),
        step: 1,
        potential: false,
    };
    grid.map_bands = vec![(64..128, true), (128..192, true), (192..704, false), (704..960, false)];
    grid.map_labels = vec![label(192..704, "Torque limit"), label(192..704, "Duplicate"), label(704..960, "Fuel quantity")];
    grid.map_labels[0].axes = vec![(64..128, "X"), (128..192, "Y")];
    grid.select_ranges(vec![192..704]);
    h.run();
    let captions = |h: &Harness<'_, App>| {
        let top = h.state().1.area.top();
        h.output()
            .shapes
            .iter()
            .filter_map(|s| {
                let Shape::Text(t) = &s.shape else { return None };
                let rect = t.visual_bounding_rect();
                (rect.top() >= top - marks::ROW_HEIGHT && rect.bottom() <= top).then(|| (t.galley.text().to_owned(), rect))
            })
            .collect::<Vec<_>>()
    };
    let mut names = captions(&h);
    // The focused label is painted last, so check positions in reading order.
    names.sort_by(|a, b| a.1.left().total_cmp(&b.1.left()));
    assert_eq!(names.iter().map(|(name, _)| name.as_str()).collect::<Vec<_>>(), ["X", "Y", "Torque limit", "Fuel quantity"]);
    assert!(names.windows(2).all(|w| w[0].1.right() <= w[1].1.left()));
    #[cfg(feature = "render-tests")]
    if let Some(out) = std::env::var_os("LT_RENDER_DIR") {
        h.render().unwrap().save(std::path::Path::new(&out).join("map-plot.png")).unwrap();
    }
    h.state_mut().1.map_names = false;
    h.run();
    assert!(captions(&h).iter().all(|(name, _)| !["X", "Y", "Torque limit", "Fuel quantity"].contains(&name.as_str())));
}

#[test]
fn a_narrow_map_rotates_its_name_and_focus_moves_between_maps_without_showing_other_axes() {
    let mut h = harness(100_000);
    crate::theme::apply(&h.ctx);
    let grid = &mut h.state_mut().0;
    let label = |range, name: &str, axes| grid::MapLabel {
        layout: None,
        range,
        axes,
        text: format!("{name}  8×8"),
        pack_id: "p".into(),
        map_id: name.into(),
        step: 1,
        potential: false,
    };
    grid.map_labels = vec![
        label(192..704, "Torque limit", vec![(64..128, "X"), (128..192, "Y")]),
        label(768..832, "Fuel quantity", vec![(704..768, "X")]),
        label(832..896, "Boost target", Vec::new()),
        label(896..1152, "Driver request", Vec::new()),
    ];
    grid.select_ranges(vec![192..704]);
    h.run();
    let angles = |h: &Harness<'_, App>, name: &str| {
        h.output()
            .shapes
            .iter()
            .filter_map(|s| match &s.shape {
                Shape::Text(t) if t.galley.text() == name => Some(t.angle),
                _ => None,
            })
            .collect::<Vec<_>>()
    };
    let red = |h: &Harness<'_, App>| {
        h.output().shapes.iter().find_map(|s| match &s.shape {
            Shape::Mesh(m) => m.vertices.iter().find(|v| v.color == crate::theme::ACTIVE_MAP).map(|v| v.pos.x),
            _ => None,
        })
    };
    let start = red(&h).expect("selected map has red boundaries");
    assert!((start - plot_pos(&h, 192).x).abs() < 2.0);
    assert_eq!(angles(&h, "Fuel quantity"), [-std::f32::consts::FRAC_PI_2]);
    assert_eq!(angles(&h, "Driver request"), [0.0]);
    assert!(!angles(&h, "Y").is_empty());
    #[cfg(feature = "render-tests")]
    if let Some(out) = std::env::var_os("LT_RENDER_DIR") {
        h.render().unwrap().save(std::path::Path::new(&out).join("map-selection.png")).unwrap();
    }
    let pos = plot_pos(&h, 800);
    click(&mut h, pos);
    assert!(red(&h).unwrap() > start + 100.0);
    assert!(angles(&h, "Y").is_empty(), "previous map's axis disappeared");
    assert!(!angles(&h, "X").is_empty());
    let (grid, plot) = h.state_mut();
    plot.zoom_at_cursor(0.25, grid);
    h.run();
    assert_eq!(angles(&h, "Fuel quantity"), [0.0]);
    let pos = plot_pos(&h, 740);
    click(&mut h, pos);
    assert!(red(&h).is_none(), "axis bytes alone do not select a map");
    assert!(angles(&h, "X").is_empty());
}

#[test]
fn clicking_the_plot_moves_the_grid_cursor_and_scrolls_the_grid_there() {
    let mut h = harness(100_000);
    assert!(h.state().0.cell_center(1500).is_none(), "offset 1500 starts below the grid's view");
    let pos = plot_pos(&h, 1500);
    click(&mut h, pos);
    let (grid, plot) = h.state();
    assert_eq!(grid.cursor, 1500);
    assert_eq!(grid.anchor, None, "a click is not a selection");
    assert!(grid.cell_center(1500).is_some(), "the grid scrolled to show it");
    assert_eq!(plot.start, 0, "the plot did not move under the pointer");
}

#[test]
fn double_click_opens_the_map_under_the_trace_or_caption_only() {
    let mut grid = HexGrid::new(Image::new(vec![0; 4096]));
    grid.set_mode(DataMode::U16LoHi);
    grid.map_labels.push(grid::MapLabel {
        layout: None,
        range: 256..768,
        axes: vec![(192..256, "X")],
        text: "Torque limit".into(),
        pack_id: "pack".into(),
        map_id: "torque".into(),
        step: 2,
        potential: false,
    });
    let mut h = crate::test_harness()
        .with_size([1000., 700.])
        .with_step_dt(0.1)
        .with_context_setup(crate::theme::apply)
        .build_ui_state(|ui, (grid, plot): &mut App| show_linked(ui, grid, Some(plot)), (grid, Plot2D::default()));
    h.run();
    let trace = plot_pos(&h, 384);
    let caption = Pos2::new(trace.x, h.state().1.area.top() - marks::ROW_HEIGHT / 2.);
    let axis = plot_pos(&h, 224);
    let scrollbar = Pos2::new(trace.x, h.state().1.bar_area.center().y);
    for (pos, opens) in [(trace, true), (caption, true), (axis, false), (scrollbar, false)] {
        h.hover_at(pos);
        h.run();
        for second in [false, true] {
            h.drag_at(pos);
            h.event(Event::PointerButton { pos, button: eframe::egui::PointerButton::Primary, pressed: false, modifiers: Modifiers::NONE });
            h.step();
            let expected = (second && opens).then(|| ("pack".to_string(), "torque".to_string()));
            assert_eq!(h.state_mut().0.opened_map.take(), expected, "click at {pos:?}");
            assert_eq!(h.state_mut().0.clicked_map.take(), expected);
        }
    }
}

#[test]
fn dragging_in_the_plot_selects_in_the_grid() {
    let mut h = harness(100_000);
    let (a, b) = (plot_pos(&h, 400), plot_pos(&h, 900));
    h.hover_at(a);
    h.run();
    h.drag_at(a);
    h.run();
    h.hover_at(b);
    h.run();
    h.drop_at(b);
    h.run();
    assert_eq!(h.state().0.selection(), (400, 900));
    assert_eq!(h.state().1.start, 0);
}

#[test]
fn the_plot_follows_the_grid_cursor() {
    let mut h = harness(100_000);
    h.key_press_modifiers(Modifiers::CTRL, Key::End);
    h.run();
    let (grid, plot) = h.state();
    assert_eq!(grid.cursor, 99_999);
    assert!(plot.x_of(99_999, grid).is_some(), "the cursor is inside the plot window");
    assert_eq!(plot.end(grid), 100_000);
    h.key_press_modifiers(Modifiers::CTRL, Key::Home);
    h.run();
    assert_eq!(h.state().1.start, 0);
}

#[test]
fn the_plot_follows_a_grid_scroll_that_leaves_the_cursor_behind() {
    let mut h = harness(100_000);
    h.state_mut().0.scroll_to_offset(50_000);
    h.run();
    let (grid, plot) = h.state();
    assert_eq!(grid.cursor, 0);
    let top = grid.top_offset();
    assert!(plot.start <= top && top + grid.visible_bytes() <= plot.end(grid), "the grid's rows are inside the plot");
}

#[test]
fn panning_the_plot_takes_the_grid_along() {
    let mut h = harness(100_000);
    {
        let (grid, plot) = h.state_mut();
        plot.pan_cells(3200.4, grid);
    }
    h.run();
    let (grid, plot) = h.state();
    assert_eq!(plot.start, 3200);
    assert_eq!(grid.top_offset(), 3200, "the grid's top row is where the plot starts");
    assert_eq!(grid.cursor, 0, "panning does not move the cursor");
}

#[test]
fn ribbon_zoom_keeps_the_cursor_and_whole_file_shows_all() {
    let grid = &mut HexGrid::new(Image::new(vec![0u8; 1 << 16]));
    let mut plot = Plot2D::default();
    plot.zoom(1.0e9, 0.5, grid);
    assert!(plot.shows_all(grid));
    grid.cursor = 0x3000;
    plot.zoom_at_cursor(1.0 / 64.0, grid);
    assert!(!plot.shows_all(grid));
    assert!((plot.start..plot.end(grid)).contains(&0x3000), "the cursor stays in the window");
    plot.zoom_at_cursor(1.0e9, grid);
    assert!(plot.shows_all(grid));
}

#[test]
fn zoom_keeps_the_cell_under_the_pointer() {
    let mut h = harness(100_000);
    let pos = plot_pos(&h, 1000);
    h.hover_at(pos);
    h.run();
    h.event(Event::Zoom(2.0));
    h.run();
    let (grid, plot) = h.state();
    assert_eq!(plot.span_cells, 1024);
    let x = plot.x_of(1000, grid).expect("still visible");
    assert!((x - pos.x).abs() < 2.0, "cell 1000 moved from {} to {x}", pos.x);
    // Zooming out cannot go past the whole file, zooming in not past the minimum.
    let (grid, plot) = h.state_mut();
    plot.zoom(1.0e9, 0.5, grid);
    assert_eq!((plot.start, plot.span_cells), (0, 100_000));
    plot.zoom(1.0e-9, 0.5, grid);
    assert_eq!(plot.span_cells, MIN_SPAN);
}

#[test]
fn the_reduction_is_cached_until_something_changes() {
    let mut h = harness(100_000);
    let builds = h.state().1.cache_builds;
    h.run_steps(5);
    assert_eq!(h.state().1.cache_builds, builds, "idle frames reuse the cache");
    // Moving the cursor inside the window changes nothing the trace depends on.
    h.key_press(Key::ArrowRight);
    h.run();
    assert_eq!(h.state().1.cache_builds, builds);
    // An edit does.
    h.key_press(Key::Enter);
    h.run();
    h.event(Event::Text("f".into()));
    h.run();
    let (grid, plot) = h.state();
    assert_eq!(grid.image.data()[1], 0xF1);
    assert_eq!(plot.cache_builds, builds + 1);
    let cache = plot.cache.as_ref().unwrap();
    let flagged: Vec<usize> = (0..cache.changed.len()).filter(|&i| cache.changed[i]).collect();
    assert_eq!(flagged, vec![0], "only the column holding byte 1 is marked changed");
    assert_eq!(cache.baseline[0], (0.0, 1.0), "the baseline trace keeps the old values");
    assert_eq!(cache.current[0].1, 241.0);
}

#[test]
fn the_mode_is_shared() {
    let mut h = harness(100_000);
    {
        let (grid, plot) = h.state_mut();
        plot.pan_cells(1001.0, grid);
    }
    h.run();
    h.event(Event::Text("#".into()));
    h.run();
    let (grid, plot) = h.state();
    assert_eq!(grid.view.mode, DataMode::U16HiLo);
    assert_eq!(plot.start % 2, 0, "the window is realigned to 16-bit cells");
    assert_eq!(plot.cache.as_ref().unwrap().key.mode, DataMode::U16HiLo);
    assert!(plot.end(grid) <= grid.image.len());
}

#[test]
fn a_whole_64_mib_file_draws_in_bounded_shapes() {
    let mut h = harness(64 << 20);
    {
        let (grid, plot) = h.state_mut();
        plot.zoom(1.0e9, 0.0, grid);
    }
    h.run();
    let (_, plot) = h.state();
    assert_eq!(plot.span_cells, 64 << 20);
    assert!(plot.cache.as_ref().unwrap().current.len() <= 1000, "one column per point of width at most");
}

fn press_drag_release(h: &mut Harness<'static, App>, from: Pos2, to: Pos2, button: eframe::egui::PointerButton, mods: Modifiers) {
    h.hover_at(from);
    h.run();
    h.event_modifiers(Event::PointerButton { pos: from, button, pressed: true, modifiers: mods }, mods);
    h.run();
    for k in 1..=4 {
        let p = from + (to - from) * (k as f32 / 4.0);
        h.event_modifiers(Event::PointerMoved(p), mods);
        h.run();
    }
    h.event_modifiers(Event::PointerButton { pos: to, button, pressed: false, modifiers: mods }, mods);
    h.run();
}

#[test]
fn the_bottom_scrollbar_moves_the_window_and_the_grid() {
    let mut h = harness(1 << 20);
    let bar = h.state().1.bar_area;
    assert!(bar.width() > 100.0 && bar.bottom() <= h.state().1.area.bottom() + 30.0, "the bar is under the plot");
    // Click at 3/4 along: the window jumps there, centred, and the grid follows.
    let p = Pos2::new(bar.left() + bar.width() * 0.75, bar.center().y);
    press_drag_release(&mut h, p, p, eframe::egui::PointerButton::Primary, Modifiers::NONE);
    let (grid, plot) = h.state();
    let mid = plot.start + plot.span_cells / 2;
    let want = (1 << 20) * 3 / 4;
    assert!(mid.abs_diff(want) < 4096, "window middle {mid:X} near {want:X}");
    // The grid's top row holds the window's first cell (rows start on row boundaries).
    let top = grid.top_offset();
    assert!(top <= plot.start && top + grid.bytes_per_row() > plot.start, "the grid came along: top {top:X}, window from {:X}", plot.start);
    assert!(!grid.has_selection(), "the bar does not select");
    // Drag the thumb back to the start.
    let thumb = h.state().1.thumb(bar, &h.state().0);
    press_drag_release(
        &mut h,
        thumb.center(),
        Pos2::new(bar.left() - 50.0, bar.center().y),
        eframe::egui::PointerButton::Primary,
        Modifiers::NONE,
    );
    assert_eq!(h.state().1.start, 0);
}

#[test]
fn right_drag_pans_like_grabbing_the_trace() {
    let mut h = harness(1 << 20);
    h.state_mut().1.start = 100_000;
    h.run();
    let area = h.state().1.area;
    let before = h.state().1.start;
    let span = h.state().1.span_cells;
    // Drag left by half the plot: the window moves forward by half a span.
    let (a, b) = (
        Pos2::new(area.center().x + area.width() / 4.0, area.center().y),
        Pos2::new(area.center().x - area.width() / 4.0, area.center().y),
    );
    press_drag_release(&mut h, a, b, eframe::egui::PointerButton::Secondary, Modifiers::NONE);
    let moved = h.state().1.start as i64 - before as i64;
    assert!((moved - span as i64 / 2).abs() < 8, "moved {moved}, span {span}");
    assert!(!h.state().0.has_selection());
    assert_eq!(h.state().0.cursor, 0, "panning moves no cursor");
}

#[test]
fn ctrl_drag_adds_blocks_and_rectangles_show_as_separate_stretches() {
    let mut h = harness(100_000);
    let (a, b) = (plot_pos(&h, 100), plot_pos(&h, 140));
    press_drag_release(&mut h, a, b, eframe::egui::PointerButton::Primary, Modifiers::NONE);
    let (c, d) = (plot_pos(&h, 400), plot_pos(&h, 420));
    press_drag_release(&mut h, c, d, eframe::egui::PointerButton::Primary, Modifiers::CTRL);
    let ranges = |h: &Harness<'static, App>| h.state().0.full_selection().ranges(&h.state().0.layout());
    assert_eq!(ranges(&h), vec![100..141, 400..421], "plot selections land in the grid");
    // A rectangle: cells 2..=4 of rows 0..=3 (16 columns) is four short stretches.
    let g = &mut h.state_mut().0;
    g.clear_selection();
    g.sel.mode = le_core::selection::Mode::Rectangle;
    g.sel.blocks.push(Block { a: 2, b: 48 + 4 });
    h.state_mut().1.span_cells = 64;
    h.run();
    let (grid, plot) = &mut *h.state_mut();
    let cols = plot.selected_columns(grid);
    let per_cell = cols.len() / 64;
    let selected_cells: Vec<usize> = (0..64).filter(|c| cols[c * per_cell + per_cell / 2]).collect();
    assert_eq!(selected_cells, vec![2, 3, 4, 18, 19, 20, 34, 35, 36, 50, 51, 52]);
    grid.set_row_filter(Some(vec![0..1, 48..49]));
    let cols = plot.selected_columns(grid);
    let selected_cells: Vec<usize> = (0..64).filter(|c| cols[c * per_cell + per_cell / 2]).collect();
    assert_eq!(selected_cells, vec![2, 3, 4, 50, 51, 52]);
}

fn comparison(bytes: Vec<u8>) -> OtherCurve {
    OtherCurve {
        bytes: Arc::new(bytes),
        shift: 0,
        revision: 1,
        colour: Color32::BLUE,
        higher: Color32::RED,
        lower: Color32::GREEN,
        reference: false,
    }
}

#[test]
fn fit_tracks_the_visible_comparison_even_when_only_its_position_or_file_changes() {
    let mut h = harness(32);
    let range = |h: &Harness<'static, App>| h.state().1.cache.as_ref().unwrap().range;
    h.state_mut().1.fit = true;
    h.run();
    let primary = range(&h);
    let builds = h.state().1.cache_builds;
    h.state_mut().1.other = Some(comparison(vec![200; 32]));
    h.run();
    assert!(range(&h).0 < 0.0 && range(&h).1 > 200.0);
    h.state_mut().1.other.as_mut().unwrap().shift = 32;
    h.run();
    assert_eq!(range(&h), primary, "the ranges no longer overlap");
    h.state_mut().1.other.as_mut().unwrap().shift = -31;
    h.run();
    assert!(range(&h).1 > 200.0, "even a single visible counterpart counts");
    h.state_mut().1.other.as_mut().unwrap().bytes = Arc::new(vec![100; 32]);
    h.run();
    assert!(range(&h).1 > 100.0 && range(&h).1 < 110.0);
    h.state_mut().1.other = None;
    h.run();
    assert_eq!(range(&h), primary);
    assert_eq!(h.state().1.cache_builds, builds);
    h.state_mut().1.fit = false;
    h.state_mut().1.other = Some(comparison(vec![150; 32]));
    h.run();
    assert_eq!(range(&h), (0.0, 255.0));
}

#[test]
fn floating_traces_include_finite_peaks_beside_gaps_without_fit() {
    let bytes = |xs: &[f32]| xs.iter().flat_map(|n| n.to_le_bytes()).collect::<Vec<_>>();
    let mut h = harness(64);
    let (g, p) = h.state_mut();
    *g = HexGrid::new(Image::new(bytes(&[2.0; 16])));
    g.set_mode(DataMode::F32LoHi);
    assert!(!p.fit);
    p.other = Some(comparison(bytes(&[f32::NAN, -50., 100., f32::INFINITY])));
    h.run();
    let (lo, hi) = h.state().1.cache.as_ref().unwrap().range;
    assert!(lo.is_finite() && lo < -50.0 && hi.is_finite() && hi > 100.0);
    for mode in [DataMode::F32LoHi, DataMode::F32HiLo] {
        let mut mixed = vec![0; 24];
        let values = [f32::NEG_INFINITY, -50., 100., f32::NAN, f32::INFINITY, f32::NAN];
        for (cell, value) in mixed.as_chunks_mut::<4>().0.iter_mut().zip(values) {
            mode.encode(value.to_bits(), cell);
        }
        let pairs = min_max_buckets(&mixed, 0, 6, mode, false, 2);
        assert_eq!(pairs[0], ((-50f32).to_bits(), 100f32.to_bits()));
        assert!(mode.number(pairs[1].0, false).is_nan() && mode.number(pairs[1].1, false).is_nan());
        let gaps = min_max_buckets(&mixed, 12, 3, mode, false, 1);
        assert!(mode.number(gaps[0].0, false).is_nan() && mode.number(gaps[0].1, false).is_nan());
    }
}

#[test]
fn fit_scales_to_the_values_in_the_window() {
    let mut h = harness(100_000);
    h.state_mut().1.span_cells = 64;
    h.run();
    assert_eq!(h.state().1.cache.as_ref().unwrap().range, (0.0, 255.0), "the type's range by default");
    h.state_mut().1.fit = true;
    h.run();
    let (lo, hi) = h.state().1.cache.as_ref().unwrap().range;
    // The harness bytes are i % 251, so cells 0..64 hold 0..63.
    assert!(lo < 0.0 && lo > -5.0 && hi > 63.0 && hi < 68.0, "fitted to 0..63 with a margin: {lo}..{hi}");
}

#[test]
fn a_window_over_the_scrollbar_keeps_its_drags_to_itself() {
    // A window lying over the plot's scrollbar, as the define dialog did on 10 Dec.
    let bytes: Vec<u8> = (0..1usize << 20).map(|i| (i % 251) as u8).collect();
    let mut h = crate::test_harness().with_size([1000.0, 700.0]).build_ui_state(
        |ui, (grid, plot): &mut App| {
            show_linked(ui, grid, Some(plot));
            let bar = plot.bar_area;
            eframe::egui::Window::new("cover")
                .fixed_pos(Pos2::new(bar.center().x - 100.0, bar.center().y - 40.0))
                .fixed_size([200.0, 80.0])
                .show(ui.ctx(), |ui| ui.label("over the bar"));
        },
        (HexGrid::new(Image::new(bytes)), Plot2D::default()),
    );
    h.run();
    h.run();
    let bar = h.state().1.bar_area;
    let p = Pos2::new(bar.center().x, bar.center().y);
    press_drag_release(&mut h, p, p + Vec2::new(80.0, 0.0), eframe::egui::PointerButton::Primary, Modifiers::NONE);
    assert_eq!(h.state().1.start, 0, "the plot did not move");
    assert_eq!(h.state().0.top_offset(), 0, "nor the hex view");
}

#[test]
fn a_width_change_keeps_the_cursor_in_place_on_the_plot() {
    let bytes: Vec<u8> = (0..1usize << 20).map(|i| (i % 251) as u8).collect();
    let mut h = crate::test_harness().with_size([1000.0, 700.0]).build_ui_state(
        |ui, (grid, plot): &mut App| show_linked(ui, grid, Some(plot)),
        (HexGrid::new(Image::new(bytes)), Plot2D::default()),
    );
    h.state_mut().0.set_mode(DataMode::U16LoHi);
    h.run();
    h.state_mut().0.jump(0x8_0000);
    h.run();
    h.run();
    let (x, start, span) = {
        let (g, p) = h.state();
        (
            p.x_of(0x8_0000, g).unwrap_or_else(|| panic!("shown: start {:X} span {} cursor {:X}", p.start, p.span_cells, g.cursor)),
            p.start,
            p.span_cells,
        )
    };
    h.state_mut().0.set_mode(DataMode::U8);
    h.run();
    h.run();
    let (g, p) = h.state();
    let x8 = p.x_of(0x8_0000, g).expect("still shown in 8-bit");
    assert!((x8 - x).abs() < 2.0, "{x8} vs {x}");
    // The same bytes are in view: twice the cells in 8-bit.
    let (start16, span16) = (start, span);
    assert_eq!((p.start, p.span_cells), (start16, span16 * 2));
}

#[test]
fn a_jump_puts_the_selection_in_the_middle() {
    let bytes: Vec<u8> = (0..1usize << 20).map(|i| (i % 251) as u8).collect();
    let mut h = crate::test_harness().with_size([1000.0, 700.0]).build_ui_state(
        |ui, (grid, plot): &mut App| show_linked(ui, grid, Some(plot)),
        (HexGrid::new(Image::new(bytes)), Plot2D::default()),
    );
    h.run();
    // As a map picked in the list does: select its bytes, which jumps there.
    h.state_mut().0.select_ranges(vec![0x8_0000..0x8_0200]);
    h.run();
    h.run();
    let (grid, plot) = h.state();
    let (a, b) = (plot.x_of(0x8_0000, grid).expect("start shown"), plot.x_of(0x8_01FE, grid).expect("end shown"));
    let mid = (a + b) / 2.0;
    let area = plot.area;
    assert!((mid - area.center().x).abs() < area.width() * 0.05, "map centred: {mid} vs {}", area.center().x);
    // A step to the next cell does not move the trace.
    let start = plot.start;
    h.key_press(eframe::egui::Key::ArrowRight);
    h.run();
    assert_eq!(h.state().1.start, start);
}

#[test]
fn shifted_origin_trace_and_clicks_match_the_grid_including_the_last_complete_cell() {
    for (mode, first, len) in [(DataMode::U16LoHi, 1, 129), (DataMode::U32HiLo, 3, 131), (DataMode::U32LoHi, 2, 129)] {
        let mut h = harness(len);
        let w = mode.width();
        h.state_mut().0.set_mode(mode);
        h.run();
        let builds = h.state().1.cache_builds;
        h.state_mut().0.set_origin(first + 4 * w);
        h.run_steps(3);
        let (g, p) = h.state();
        let count = (len - first) / w;
        assert_eq!(p.cache_builds, builds + 1, "only the alignment changed");
        assert_eq!((p.start, p.span_cells, p.end(g)), (first, count, first + count * w));
        assert!(p.shows_all(g));
        assert!(p.x_of(first - 1, g).is_none() && p.x_of(p.end(g), g).is_none());
        let cache = p.cache.as_ref().unwrap();
        assert_eq!(cache.current.len(), count);
        for (i, pair) in cache.current.iter().enumerate() {
            let offset = first + i * w;
            let value = mode.number(g.image.read(offset, mode).unwrap(), g.view.signed);
            assert_eq!(*pair, (value, value));
            let x = p.x_of(offset + w - 1, g).unwrap();
            assert_eq!(p.offset_at(x, p.area, g), offset);
        }
        for offset in [first, first + (count - 1) * w] {
            let pos = plot_pos(&h, offset + w - 1);
            click(&mut h, pos);
            assert_eq!(h.state().0.cursor, offset);
        }
        h.state_mut().0.set_origin(0);
        h.run();
        let (grid, plot) = h.state();
        assert_eq!((plot.start, plot.end(grid)), (0, len / w * w));
    }
}

#[test]
fn shifted_origin_stays_aligned_through_scroll_zoom_and_pan() {
    let mut h = harness(65_539);
    let (grid, _) = h.state_mut();
    grid.set_mode(DataMode::U32LoHi);
    grid.set_origin(3);
    h.run();
    let (grid, plot) = h.state_mut();
    plot.pan_to_cell(1024., grid);
    assert_eq!(plot.start, 3 + 4 * 1024);
    assert_eq!(grid.top_offset(), plot.start);
    let x = plot.area.center().x;
    let centre = plot.offset_at(x, plot.area, grid);
    plot.zoom(0.5, 0.5, grid);
    assert_eq!(plot.offset_at(x, plot.area, grid), centre);
    plot.pan_cells(1e8, grid);
    assert_eq!(plot.end(grid), grid.image.len());
    plot.pan_cells(-1e8, grid);
    assert_eq!(plot.start, 3);
    grid.scroll_to_offset(40_003);
    h.run();
    let (grid, plot) = h.state();
    assert_eq!(plot.start % 4, 3);
    assert!(plot.x_of(grid.top_offset(), grid).is_some());
    h.state_mut().0.jump(0x5003);
    h.run();
    let (grid, plot) = h.state();
    assert_eq!(plot.start % 4, 3);
    assert!(plot.x_of(grid.cursor, grid).is_some());
}

#[test]
fn shifted_origin_without_a_complete_cell_has_no_plot_target() {
    let mut h = harness(4);
    h.state_mut().0.set_mode(DataMode::U32HiLo);
    h.state_mut().0.set_origin(1);
    h.run();
    let (grid, plot) = h.state();
    assert_eq!(plot.span_cells, 0);
    assert!(plot.cache.is_none() && plot.x_of(1, grid).is_none());
    let cursor = grid.cursor;
    let pos = plot.area.center();
    click(&mut h, pos);
    assert_eq!(h.state().0.cursor, cursor);
    h.state_mut().0.set_origin(0);
    h.run();
    let (grid, plot) = h.state();
    assert_eq!((plot.start, plot.span_cells, plot.end(grid)), (0, 1, 4));
}
