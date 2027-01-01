//! How a map window's 3D view is looked at: what the wheel does over it, what
//! "Reset view" puts back, and that each map keeps its own view while a
//! window moves from map to map.
use super::*;

type Ui = egui_kittest::Harness<'static, State>;

/// Turn the wheel `notches` up (or down, negative) with the pointer at `at`.
fn wheel(h: &mut Ui, at: Pos2, notches: f32, modifiers: egui::Modifiers) {
    h.hover_at(at);
    crate::tests::settled(h);
    h.event(egui::Event::MouseWheel {
        unit: egui::MouseWheelUnit::Line,
        delta: Vec2::new(0.0, notches),
        phase: egui::TouchPhase::Move,
        source: egui::MouseWheelSource::Unknown,
        modifiers,
    });
    crate::tests::settled(h);
}

fn win(h: &mut Ui) -> &mut MapWindow {
    &mut h.state_mut().maps.windows[0]
}

/// The header's arrows: on to the previous (-1) or next (1) map of the pack.
fn step(h: &mut Ui, by: i8) {
    win(h).step = by;
    crate::tests::settled(h);
}

#[test]
fn the_wheel_zooms_ctrl_wheel_changes_the_height_and_reset_view_puts_all_back() {
    let mut h = harness();
    define_three_rows(&mut h);
    h.get_by_label("3D").click();
    h.run();
    let home = views::Camera::default();
    assert_eq!(win(&mut h).camera, home);
    // The graph is under this three-row table, with its row of controls in sight over it.
    let r = h.state().maps.rects[0];
    assert!(r.contains_rect(h.get_by_label("Reset view").rect()));
    let at = Pos2::new(r.center().x, r.bottom() - 90.0);
    let (bytes, top) = (h.state().grid.image.data().to_vec(), h.state().grid.top_offset());

    wheel(&mut h, at, 2.0, egui::Modifiers::NONE);
    let zoomed = win(&mut h).camera;
    assert!(zoomed.zoom > 1.3 && zoomed.height == 1.0, "{zoomed:?}");
    wheel(&mut h, at, 3.0, egui::Modifiers::CTRL);
    let taller = win(&mut h).camera;
    assert!((taller.height - 1.3).abs() < 1e-3 && taller.zoom == zoomed.zoom, "{taller:?}");
    // Alt+wheel stays the window's: it sizes the table's text and leaves the view alone.
    wheel(&mut h, at, 1.0, egui::Modifiers::ALT);
    assert_eq!(win(&mut h).camera, taller);
    assert!(win(&mut h).zoom > 1.0);
    // Nothing behind the window scrolled, and no value changed.
    assert_eq!(h.state().grid.top_offset(), top);
    assert_eq!(h.state().grid.image.data(), bytes);

    // The view may have been turned as well: all of it goes back at once.
    win(&mut h).camera.yaw += 1.0;
    h.run();
    h.get_by_label("Reset view").click();
    h.run();
    assert_eq!(win(&mut h).camera, home);
}

#[test]
fn each_map_keeps_its_own_3d_view_while_a_window_moves_between_maps() {
    let mut h = harness();
    let s = h.state_mut();
    let element = element_of(&s.project);
    let mut pack = Pack::new("Maps", Origin::User);
    let a = MapDef::new("First", &element, 0x200, 8, 4, DataMode::U8);
    let b = MapDef::new("Second", &element, 0x300, 8, 4, DataMode::U8);
    let (pack_id, a_id, b_id) = (pack.pack_id.clone(), a.map_id.clone(), b.map_id.clone());
    pack.maps = vec![a, b];
    s.project.save_pack(pack).unwrap();
    s.maps.open_window(&pack_id, &a_id);
    crate::tests::settled(&mut h);

    // The first map is turned, zoomed in and drawn flatter by hand.
    let mut first = views::Camera::turned(1.4, 0.5);
    (first.zoom, first.height) = (2.0, 0.3);
    win(&mut h).view = MapView::Surface;
    win(&mut h).camera = first;
    crate::tests::settled(&mut h);
    // The next map was not set up yet: turned, tilted and as tall as the first, at the fitted size.
    step(&mut h, 1);
    assert_eq!(win(&mut h).map_id, b_id);
    assert_eq!(win(&mut h).camera, first.carried());
    let second = views::Camera::turned(-0.8, 1.2);
    win(&mut h).camera = second;
    crate::tests::settled(&mut h);
    // Back and on again: each map has its own view.
    step(&mut h, -1);
    assert_eq!(win(&mut h).map_id, a_id);
    assert_eq!(win(&mut h).camera, first);
    step(&mut h, 1);
    assert_eq!(win(&mut h).camera, second);

    // A window opened later shows the map as it was left, also after another version was loaded.
    let s = h.state_mut();
    s.maps.windows.clear();
    s.maps.reset();
    s.maps.open_window(&pack_id, &a_id);
    assert_eq!(s.maps.windows[0].camera, first);
    s.maps.open_window(&pack_id, &b_id);
    assert_eq!(s.maps.windows[1].camera, second);
}
