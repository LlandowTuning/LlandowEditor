use super::super::units::view;
use super::*;

#[test]
fn named_and_raw_views_compare_and_copy_in_the_selected_scale() {
    let mut h = harness_seeded(|bytes| bytes[0x80..0x84].copy_from_slice(&[4, 5, 6, 7]));
    let s = h.state_mut();
    let mut map = MapDef::new("Test scale", &element_of(&s.project), 0x80, 2, 2, DataMode::U8);
    map.factor = 2.;
    map.unit = "kPa".into();
    map.scales.push(maps::NamedScale {
        name: "Triple".into(),
        unit: "bar".into(),
        formula: maps::Formula::new("x * 3 + 1", Some("(y - 1) / 3".into())),
        precision: Some(0),
        bounds: Default::default(),
        read_only: false,
    });
    map.scales.push(maps::NamedScale {
        name: "Folded".into(),
        formula: maps::Formula::new("(x - 10) * (x - 10)", None),
        ..map.scales[0].clone()
    });
    let mut pack = Pack::new("Pack", Origin::User);
    let id = pack.pack_id.clone();
    pack.maps.push(map.clone());
    assert!(s.maps.change_packs(&mut s.project, "new pack", vec![(id.clone(), Some(pack))]));
    settle(s);
    s.maps.open_window(&id, &map.map_id);
    h.run();
    h.run();
    h.get_by_label("Units").click();
    h.run();
    h.get_by_label("Raw").click();
    h.run();
    let shown = |s: &mut State| view(&mut s.maps.windows[0], &map, s.project.pack_generation()).unwrap();
    let s = h.state_mut();
    let raw = shown(s);
    assert_eq!(raw.value_of(4), 4.);
    let win = &mut s.maps.windows[0];
    win.entry = "8".into();
    super::super::table_edit::paste(&raw, win, &mut s.grid, "300");
    assert!(win.pending.is_some() || win.paste_review.is_some());
    h.get_by_label("Scale · Raw").click();
    h.run();
    h.get_by_label("Triple").click();
    h.run();
    let s = h.state_mut();
    let triple = shown(s);
    let win = &s.maps.windows[0];
    assert!(win.entry.is_empty() && win.pending.is_none() && win.paste_review.is_none());
    assert_eq!(
        maps::to_text(&triple, &s.grid.image, maps::Corners::new(maps::CellPos::new(0, 0), maps::CellPos::new(0, 1)), false),
        "13\t16\n"
    );
    assert_eq!(triple.shown(Show::Difference, 5, 4), Some(3.));
    assert_eq!(triple.shown(Show::Original, 5, 4), Some(13.));
    h.event(egui::Event::Copy);
    h.run();
    assert!(h.state().maps.windows[0].note.as_deref().unwrap().contains("Triple scale"));
    h.get_by_label("Scale · Triple").click();
    h.run();
    h.get_by_label("kPa").click();
    h.run();
    assert_eq!(shown(h.state_mut()).value_of(4), 1300.);
    h.get_by_label("Units · kPa").click();
    h.run();
    h.get_by_label("Folded").click();
    h.run();
    assert!(shown(h.state_mut()).locked().is_some());
    h.event(egui::Event::Paste("16".into()));
    h.run();
    assert_eq!(h.state().grid.image.changed_bytes(), 0);
    assert_eq!(h.state().project.pack(&id).unwrap().maps[0], map);
}

#[test]
fn switching_units_on_a_single_value_preserves_outliers() {
    let mut h = harness_seeded(|bytes| bytes[0x40] = 230);
    let s = h.state_mut();
    let mut m = MapDef::new("Pressure limit", &element_of(&s.project), 0x40, 1, 1, DataMode::U8);
    m.unit = "kPa".into();
    m.bounds.max = Some(200.);
    let mut pack = Pack::new("Pack", Origin::User);
    let id = pack.pack_id.clone();
    pack.maps.push(m.clone());
    assert!(s.maps.change_packs(&mut s.project, "new pack", vec![(id.clone(), Some(pack))]));
    settle(s);
    s.maps.open_window(&id, &m.map_id);
    h.run();
    h.run();
    h.get_by_label("Units").click();
    h.run();
    h.get_by_label("bar").click();
    h.run();
    h.run();
    assert!(h.query_by_label("2.30 bar").is_some());
    assert_eq!(h.state().grid.image.changed_bytes(), 0);
    assert_eq!(h.state().project.working(0).unwrap()[0x40], 230);
}

#[test]
fn display_units_are_window_local_and_entry_and_paste_use_the_shown_unit() {
    let mut h = harness_seeded(|bytes| bytes[0x80..0x84].copy_from_slice(&[100, 120, 140, 160]));
    let s = h.state_mut();
    let mut map = MapDef::new("Boost target", &element_of(&s.project), 0x80, 2, 2, DataMode::U8);
    map.unit = "bar".into();
    map.factor = 0.01;
    map.x_axis.unit = "km/h".into();
    map.x_axis.source = maps::AxisSource::Fixed { values: vec![0., 160.9344] };
    map.y_axis.unit = "kPa".into(); // an index has no physical units
    let mut pack = Pack::new("Pack", Origin::User);
    let id = pack.pack_id.clone();
    pack.maps.push(map.clone());
    assert!(s.maps.change_packs(&mut s.project, "new pack", vec![(id.clone(), Some(pack))]));
    settle(s);
    let before = s.grid.image.data().to_vec();
    s.maps.open_window(&id, &map.map_id);
    h.run();
    h.run();
    h.get_by_label("Units").click();
    h.run();
    assert!(h.query_by_label("Y axis").is_none());
    #[cfg(feature = "render-tests")]
    if let Some(folder) = std::env::var_os("LT_RENDER_DIR") {
        h.render().expect("renderer").save(std::path::Path::new(&folder).join("display-units.png")).unwrap();
    }
    h.get_by_label("PSI").click();
    h.run();
    let shown = |s: &mut State| view(&mut s.maps.windows[0], &map, s.project.pack_generation()).unwrap();
    assert!((shown(h.state_mut()).value_of(100) - 14.50377).abs() < 0.00001);
    h.get_by_label("Units · PSI").click();
    h.run();
    h.get_by_label("mph").click();
    h.run();
    let s = h.state_mut();
    assert!((shown(s).axis_values(maps::AxisDir::X, &s.grid.image)[1] - 100.).abs() < 1e-9);
    assert_eq!(s.grid.image.data(), before);
    assert_eq!(s.project.pack(&id).unwrap().maps[0], map);
    // A checkpoint taken with a converted fixed axis must still match the
    // layout held by the project after changing the window's units again.
    h.get_by_label("Checkpoint").click();
    h.run();
    h.get_by_label("Set checkpoint").click();
    h.run();
    assert!(h.state().maps.checkpoints[&(id.clone(), map.map_id.clone())].fits(&map));
    h.get_by_label("Units · PSI").click();
    h.run();
    h.get_by_label("kPa").click();
    h.run();
    let s = h.state_mut();
    assert_eq!(shown(s).format_number(120), "120");
    assert_eq!(shown(s).x_axis.unit, "mph");
    h.event(egui::Event::Paste("170 190".into()));
    h.run();
    assert_eq!(&h.state().grid.image.data()[0x80..0x84], &[170, 190, 140, 160]);
    h.get_by_label("Checkpoint ✔").click();
    h.run();
    h.get_by_label("Restore checkpoint").click();
    h.run();
    assert_eq!(h.state().grid.image.data(), before);
    h.key_press_modifiers(egui::Modifiers::COMMAND, Key::Z);
    h.run();
    assert_eq!(&h.state().grid.image.data()[0x80..0x84], &[170, 190, 140, 160]);
    h.key_press_modifiers(egui::Modifiers::COMMAND, Key::Z);
    h.run();
    assert_eq!(h.state().grid.image.data(), before);
    h.get_by_label("Units · kPa").click();
    h.run();
    h.get_by_label("Use definition units").click();
    h.run();
    let s = h.state_mut();
    assert!(view(&mut s.maps.windows[0], &map, s.project.pack_generation()).is_none());
    assert_eq!(s.project.pack(&id).unwrap().maps[0], map);
    assert_eq!(s.project.original(0).unwrap(), before);
}
