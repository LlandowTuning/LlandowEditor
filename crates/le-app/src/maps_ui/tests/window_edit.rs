use super::*;

#[test]
#[ignore = "Set LE_PERCENT_PROJECT to an imported project whose Original contains a 12 by 6 percentage table"]
fn offline_percent_project_displays_the_unchanged_baseline() {
    let path = std::path::PathBuf::from(std::env::var_os("LE_PERCENT_PROJECT").unwrap());
    let p = Project::open_read_only(&path).unwrap();
    let (pack, map) = p
        .pack_list()
        .filter(|(pack, enabled)| *enabled && pack.is_source())
        .find_map(|(pack, _)| {
            pack.maps.iter().find(|m| m.initial_show == Show::Percent && (m.columns, m.rows) == (12, 6)).map(|m| (pack, m))
        })
        .expect("missing saved percentage table");
    let pack_id = pack.pack_id.clone();
    let map = map.clone();
    assert_eq!(map.storage, DataMode::U16LoHi);
    assert_eq!(map.unit, "-");
    let mut h = harness();
    let s = h.state_mut();
    s.grid = crate::app::session::project_grid(&p, 1.0);
    std::mem::replace(&mut s.project, p).close();
    s.maps.open_window(&pack_id, &map.map_id);
    h.run();
    h.run();
    let cells = |h: &egui_kittest::Harness<'static, State>| {
        h.output().shapes.iter().filter(|s| matches!(&s.shape, egui::Shape::Text(t) if t.galley.text() == "0%")).count()
    };
    assert_eq!(cells(&h), 72);
    assert!(!h.state().maps.windows[0].writable);
    h.get_by_label("Current").click();
    h.run();
    let raw = map.raw_at(&h.state().grid.image, 0, 0).unwrap();
    assert_ne!(raw, 0);
    assert_eq!(cells(&h), 0);
    assert!(h.output().shapes.iter().any(|s| matches!(&s.shape, egui::Shape::Text(t) if t.galley.text() == map.format_value(raw))));
    h.get_by_label("Percent").click();
    h.run();
    assert_eq!(cells(&h), 72);
    assert!(!h.state().project.has_unsaved_edits());
}

#[test]
fn defining_a_map_saves_it_shades_its_bytes_and_opens_it() {
    let mut h = harness();
    define_three_rows(&mut h);
    let s = h.state();
    let (pack, on) = s.project.pack_list().next().expect("a pack was made");
    assert!(on && pack.name == NEW_PACK_NAME && pack.origin == Origin::User);
    let m = &pack.maps[0];
    assert_eq!((m.columns, m.rows, m.address, m.storage), (16, 3, 0x200, DataMode::U8));
    assert!(s.grid.map_bands.iter().any(|(r, axis)| *r == (0x200..0x230) && !axis), "shaded in the hex view");
    assert_eq!(s.grid.map_band_at(0x22F), Some(false));
    assert_eq!(s.grid.map_band_at(0x230), None);
    assert_eq!(s.maps.windows.len(), 1, "the new map opens");
    assert!(s.grid.keys_elsewhere, "and has the keyboard");
    // It is on disk.
    let root = s.project.root().to_path_buf();
    let id = pack.pack_id.clone();
    let reopened = std::fs::read_to_string(root.join(le_core::project::pack_file(&id))).unwrap();
    assert!(reopened.contains("Map at 200"));
}

#[test]
fn native_map_dialog_renders_refocuses_and_closes_independently() {
    use egui::{RawInput, ViewportCommand, ViewportEvent, ViewportId};

    // egui's immediate renderer is thread-local and has no uninstall hook.
    std::thread::spawn(|| {
        let mut h = harness();
        let s = h.state_mut();
        let mut pack = Pack::new("Maps", Origin::User);
        let map = MapDef::new("Torque limit", &element_of(&s.project), 0x200, 16, 3, DataMode::U8);
        let (pid, mid) = (pack.pack_id.clone(), map.map_id.clone());
        pack.maps.push(map);
        s.project.save_pack(pack).unwrap();
        s.maps.open_window(&pid, &mid);

        let ctx = egui::Context::default();
        crate::theme::apply(&ctx);
        ctx.set_embed_viewports(false);
        egui::Context::set_immediate_viewport_renderer(|ctx, child| {
            let mut input = ctx.input(|i| i.raw.clone());
            input.viewport_id = child.ids.this;
            input.screen_rect = Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(900., 600.)));
            let info = input.viewports.entry(child.ids.this).or_default();
            info.parent = Some(child.ids.parent);
            input.focused = info.focused.unwrap_or(true);
            let closing = info.close_requested();
            let mut out = ctx.run_ui(input, child.viewport_ui_cb);
            out.textures_delta.clear();
            if !closing {
                assert!(out.shapes.iter().any(|s| matches!(&s.shape, egui::Shape::Text(t) if t.galley.text() == "Torque limit")));
            }
        });
        let frame = |s: &mut State, input| {
            let mut out = ctx.run_ui(input, |ui| s.maps.windows(ui.ctx(), Some(&mut s.project), &mut s.grid));
            out.textures_delta.clear();
            out.viewport_output
        };
        let windows = frame(s, RawInput::default());
        let id = s.maps.windows[0].native.expect("map has its own viewport");
        assert_ne!(id, ViewportId::ROOT);
        assert_eq!(windows[&id].parent, ViewportId::ROOT);
        let title = windows[&id].builder.title.as_deref().unwrap();
        let version = s.project.version(&s.project.versions().working_base_version_id).unwrap();
        assert!(title.contains("Torque limit") && title.contains(&s.project.manifest().name) && title.contains(&version.name));
        assert_eq!(s.maps.focus, Some(s.maps.windows[0].serial));
        assert!(!s.grid.keys_elsewhere, "the native map has independent keyboard input");

        let mut input = RawInput::default();
        let info = input.viewports.entry(id).or_default();
        info.focused = Some(false);
        info.minimized = Some(true);
        s.maps.open_window(&pid, &mid);
        let windows = frame(s, input);
        assert_eq!(s.maps.windows.len(), 1);
        assert_eq!(s.maps.focus, None, "wait for the OS to grant focus");
        assert!(windows[&id].commands.contains(&ViewportCommand::Minimized(false)));
        assert!(windows[&id].commands.contains(&ViewportCommand::Focus));

        let mut input = RawInput::default();
        input.viewports.entry(id).or_default().events.push(ViewportEvent::Close);
        let windows = frame(s, input);
        assert!(s.maps.windows.is_empty());
        assert!(!windows[&ViewportId::ROOT].commands.contains(&ViewportCommand::Close));
    })
    .join()
    .unwrap();
}

#[test]
fn typing_a_value_sets_the_selected_cells_only_and_undo_puts_them_back() {
    let mut h = harness();
    define_three_rows(&mut h);
    let before = h.state().grid.image.data().to_vec();
    // Select the second row: cursor to (1,0), Shift+End is not a key here, so Shift+Right ×15.
    h.key_press(Key::ArrowDown);
    h.run();
    for _ in 0..15 {
        h.key_press_modifiers(egui::Modifiers::SHIFT, Key::ArrowRight);
    }
    h.run();
    h.event(egui::Event::Text("7".into()));
    h.run();
    h.run();
    h.event(egui::Event::Text("7".into()));
    h.run();
    assert_eq!(h.state().maps.windows[0].entry, "77");
    h.key_press(Key::Enter);
    h.run();
    let after = h.state().grid.image.data().to_vec();
    for (i, (a, b)) in before.iter().zip(&after).enumerate() {
        if (0x210..0x220).contains(&i) {
            assert_eq!(*b, 77, "cell {i:X} set");
        } else {
            assert_eq!(a, b, "byte {i:X} untouched (MAP-7)");
        }
    }
    assert_eq!(h.state().project.working(0).unwrap()[0x215], 77, "and passed to the project");
    // The keyboard is back on the table: + steps, Ctrl+Z undoes, all in the one history.
    h.event(egui::Event::Text("+".into()));
    h.run();
    assert_eq!(h.state().grid.image.data()[0x210], 78);
    h.key_press_modifiers(egui::Modifiers::COMMAND, Key::Z);
    h.run();
    h.key_press_modifiers(egui::Modifiers::COMMAND, Key::Z);
    h.run();
    assert_eq!(h.state().grid.image.data(), &before[..], "undone");
}

#[test]
fn ctrl_plus_takes_a_coarse_step_and_a_read_only_map_refuses_keys() {
    let mut h = harness();
    define_three_rows(&mut h);
    assert_eq!(h.state().maps.windows[0].cursor, (0, 0));
    let off = 0x200;
    let before = h.state().grid.image.data().to_vec();
    h.key_press_modifiers(egui::Modifiers::COMMAND, Key::Plus);
    h.run();
    assert_eq!(h.state().grid.image.data()[off], before[off].wrapping_add(10), "ten counts, the map's default");
    h.key_press_modifiers(egui::Modifiers::COMMAND, Key::Minus);
    h.run();
    assert_eq!(h.state().grid.image.data()[off], before[off]);
    // Read-only: + is refused and says why.
    let s = h.state_mut();
    let id = s.maps.windows[0].map_id.clone();
    let mut pack = s.project.pack_list().map(|(p, _)| p).find(|p| p.maps.iter().any(|m| m.map_id == id)).unwrap().clone();
    pack.maps.iter_mut().filter(|m| m.map_id == id).for_each(|m| m.read_only = true);
    s.project.save_pack(pack).unwrap();
    h.run();
    h.event(egui::Event::Text("+".into()));
    h.run();
    assert_eq!(h.state().grid.image.data()[off], before[off]);
    assert!(h.state().maps.windows[0].note.as_deref().is_some_and(|n| n.contains("read-only")));
}

#[test]
fn properties_rename_a_map_and_keep_its_id() {
    let mut h = harness();
    define_three_rows(&mut h);
    let (pack_id, map) = {
        let (p, _) = h.state().project.pack_list().next().unwrap();
        (p.pack_id.clone(), p.maps[0].clone())
    };
    // The Properties button in the map window, then type over the name.
    h.get_by_label("Properties…").click();
    h.run();
    h.run();
    assert!(h.state().maps.form.as_ref().is_some_and(|f| f.editing.as_deref() == Some(map.map_id.as_str())));
    {
        let f = h.state_mut().maps.form.as_mut().unwrap();
        f.name = "Injection table".into();
        f.symbol = "KFTI".into();
        f.description = "start of injection".into();
    }
    h.run();
    h.get_by_label("Save").click();
    h.run();
    h.run();
    let s = h.state();
    assert!(s.maps.form.is_none(), "closed on save");
    let saved = s.project.pack(&pack_id).unwrap();
    assert_eq!(saved.maps.len(), 1, "changed, not added");
    let m = &saved.maps[0];
    assert_eq!(
        (m.map_id.as_str(), m.name.as_str(), m.symbol.as_str(), m.description.as_str()),
        (map.map_id.as_str(), "Injection table", "KFTI", "start of injection")
    );
    assert_eq!(m.extent(), map.extent());
}

/// Press, move in steps, release: enough for egui to see a drag.
fn drag<S>(h: &mut egui_kittest::Harness<'static, S>, from: Pos2, to: Pos2) {
    let m = egui::Modifiers::NONE;
    let b = egui::PointerButton::Primary;
    h.event(egui::Event::PointerMoved(from));
    crate::tests::settled(h);
    h.event(egui::Event::PointerButton { pos: from, button: b, pressed: true, modifiers: m });
    crate::tests::settled(h);
    for k in 1..=5 {
        h.event(egui::Event::PointerMoved(from + (to - from) * (k as f32 / 5.0)));
        crate::tests::settled(h);
    }
    h.event(egui::Event::PointerButton { pos: to, button: b, pressed: false, modifiers: m });
    crate::tests::settled(h);
}

#[test]
fn paste_then_interpolate_then_undo_each_as_one_step() {
    let mut h = harness();
    define_three_rows(&mut h);
    let before = h.state().grid.image.data().to_vec();
    // Paste a row from a spreadsheet at the cursor cell (0, 0).
    let row: Vec<String> = (0..16)
        .map(|i| {
            if i == 0 {
                "10".into()
            } else if i == 15 {
                "160".into()
            } else {
                "0".into()
            }
        })
        .collect();
    h.event(egui::Event::Paste(row.join("\t")));
    h.run();
    assert_eq!(&h.state().grid.image.data()[0x200..0x203], &[10, 0, 0]);
    assert_eq!(h.state().grid.image.data()[0x20F], 160);
    // Select the row and interpolate: 10 … 160 in 15 steps of 10.
    for _ in 0..15 {
        h.key_press_modifiers(egui::Modifiers::SHIFT, Key::ArrowRight);
    }
    h.run();
    h.event(egui::Event::Text("i".into()));
    h.run();
    let got: Vec<u8> = h.state().grid.image.data()[0x200..0x210].to_vec();
    assert_eq!(got, (0..16).map(|i| 10 + 10 * i as u8).collect::<Vec<u8>>());
    // Nothing outside the map changed, and two undos take it all back.
    assert_eq!(&h.state().grid.image.data()[..0x200], &before[..0x200]);
    h.key_press_modifiers(egui::Modifiers::COMMAND, Key::Z);
    h.run();
    assert_eq!(h.state().grid.image.data()[0x201], 0, "undoing the interpolation leaves the paste");
    h.key_press_modifiers(egui::Modifiers::COMMAND, Key::Z);
    h.run();
    assert_eq!(h.state().grid.image.data(), &before[..]);
    // A paste that does not fit is refused with the reason.
    h.key_press(Key::Escape);
    h.run();
    h.event(egui::Event::Paste("1 2\n3 4\n5 6\n7 8".into()));
    h.run();
    assert!(h.state().maps.windows[0].note.as_deref().unwrap().contains("past the map's edge"));
}

#[test]
fn interpolation_menu_chooses_the_direction_and_undo_restores_every_byte() {
    let mut h = harness_seeded(|bytes| {
        bytes[0x200..0x203].copy_from_slice(&[10, 4, 30]);
        bytes[0x210..0x213].copy_from_slice(&[12, 5, 38]);
        bytes[0x220..0x223].copy_from_slice(&[50, 100, 110]);
    });
    define_three_rows(&mut h);
    let win = &mut h.state_mut().maps.windows[0];
    win.anchor = Some((0, 0));
    win.cursor = (2, 2);
    h.run();
    let before = h.state().grid.image.data().to_vec();
    for (direction, top, middle, bottom) in
        [("Horizontal I", 20, [12, 25, 38], 80), ("Vertical", 4, [30, 52, 70], 100), ("Both directions", 20, [30, 50, 70], 80)]
    {
        h.get_by_label("Interpolate").click();
        h.run();
        #[cfg(feature = "render-tests")]
        if direction == "Both directions"
            && let Some(folder) = std::env::var_os("LT_RENDER_DIR")
        {
            h.render().expect("renderer").save(std::path::Path::new(&folder).join("interpolation-menu.png")).unwrap();
        }
        h.get_by_label(direction).click();
        h.run();
        let mut expected = before.clone();
        expected[0x201] = top;
        expected[0x210..0x213].copy_from_slice(&middle);
        expected[0x221] = bottom;
        assert_eq!(h.state().grid.image.data(), expected, "{direction}");
        assert_eq!(h.state().project.working(0).unwrap(), expected);
        h.key_press_modifiers(egui::Modifiers::COMMAND, Key::Z);
        h.run();
        assert_eq!(h.state().grid.image.data(), before, "undo {direction}");
    }

    // Opening the context menu inside the block must preserve the selection.
    let inside = h.state().maps.rects[0].min + Vec2::new(85.0, 115.0);
    right_click(&mut h, inside);
    assert_eq!(h.state().maps.windows[0].corners(), maps::Corners::new(maps::CellPos::new(0, 0), maps::CellPos::new(2, 2)));
    h.get_all_by_label("Interpolate").last().unwrap().click();
    h.run();
    h.get_by_label("Vertical").click();
    h.run();
    assert_eq!(&h.state().grid.image.data()[0x210..0x213], &[30, 52, 70]);
}

#[test]
fn the_table_shows_with_a_2d_or_3d_graph_that_reacts() {
    let mut h = harness();
    define_three_rows(&mut h);
    // A new window shows the table with the 2D graph.
    let layout = |h: &egui_kittest::Harness<'static, State>| (h.state().maps.windows[0].table, h.state().maps.windows[0].view);
    assert_eq!(layout(&h), (true, MapView::Curve));
    h.get_by_label("3D").click();
    h.run();
    assert_eq!(layout(&h), (true, MapView::Surface));
    // The graph is under this three-row table: drag in the lower part.
    let yaw = h.state().maps.windows[0].camera.yaw;
    let r = h.state().maps.rects[0];
    let from = Pos2::new(r.center().x, r.bottom() - 90.0);
    drag(&mut h, from, from + Vec2::new(60.0, 0.0));
    assert!(h.state().maps.windows[0].camera.yaw > yaw, "dragging turns the surface");
    assert!(h.state().grid.image.data() == h.state().project.working(0).unwrap(), "turning changes nothing");
    // The table button hides and shows the table beside the graph.
    h.get_by_label("Table").click();
    h.run();
    assert_eq!(layout(&h), (false, MapView::Surface), "the graph alone");
    h.get_by_label("Table").click();
    h.run();
    assert_eq!(layout(&h), (true, MapView::Surface));
    // The lit graph button turns the graph off; the table then always shows.
    h.get_by_label("3D").click();
    h.run();
    assert_eq!(layout(&h), (true, MapView::Table));
    h.get_by_label("Table").click();
    h.run();
    assert_eq!(layout(&h), (true, MapView::Table), "the only pane stays");
    h.get_by_label("2D").click();
    h.run();
    assert_eq!(layout(&h), (true, MapView::Curve));
}

#[test]
fn reversed_storage_uses_the_same_cells_in_the_table_graphs_and_undo() {
    let mut h = harness_seeded(|bytes| {
        bytes[0x10..0x16].copy_from_slice(&[0x03, 0xE8, 0x07, 0xD0, 0x0B, 0xB8]);
        bytes[0x20..0x2C].copy_from_slice(&[0, 50, 0, 51, 0, 30, 0, 31, 0, 10, 0, 11]);
    });
    let s = h.state_mut();
    let before = s.grid.image.data().to_vec();
    let element = &s.project.manifest().elements[0].element_id;
    let mut m = MapDef::new("Reversed", element, 0x20, 2, 3, DataMode::U16HiLo);
    m.rows_reversed = true;
    m.y_axis.source =
        maps::AxisSource::Memory { address: 0x10, storage: DataMode::U16HiLo, signed: false, factor: 1.0, offset: 0.0, formula: None };
    let mut pack = Pack::new("Synthetic", Origin::User);
    pack.maps.push(m.clone());
    let id = pack.pack_id.clone();
    assert!(s.maps.change_packs(&mut s.project, "new pack", vec![(id.clone(), Some(pack))]));
    settle(s);
    s.maps.open_window(&id, &m.map_id);
    h.run();
    h.run();

    assert_eq!(h.state().maps.windows[0].view, MapView::Curve);
    assert!(h.query_by_label_contains("Y 1000   \u{b7}   10").is_some());
    h.get_by_label("3D").click();
    h.run();
    assert_eq!(h.state().maps.windows[0].view, MapView::Surface);
    h.key_press(Key::ArrowRight);
    h.run();
    h.run();
    assert!(h.query_by_label_contains("Y 1000   \u{b7}   11").is_some());
    type_op(&mut h, "1", "2");
    let mut expected = before.clone();
    expected[0x2A..0x2C].copy_from_slice(&[0, 12]);
    assert_eq!(h.state().grid.image.data(), expected);
    assert_eq!(h.state().project.working(0).unwrap(), expected);
    h.key_press_modifiers(egui::Modifiers::COMMAND, Key::Z);
    h.run();
    assert_eq!(h.state().grid.image.data(), before);
    assert_eq!(h.state().project.working(0).unwrap(), before);

    let s = h.state_mut();
    let mut win = MapWindow::new(&id, &m.map_id);
    start_axis_edit(&m, &mut win, &s.grid, &[], maps::AxisDir::Y, 0);
    let edit = win.axis_edit.as_mut().unwrap();
    assert_eq!(edit.text, "1000");
    edit.text = "1001".into();
    apply_axis_value(&m, edit, &mut s.grid).unwrap();
    settle(s);
    assert_eq!(&s.project.working(0).unwrap()[0x10..0x16], [0x03, 0xE9, 0x07, 0xD0, 0x0B, 0xB8]);
    s.grid.undo();
    settle(s);
    assert_eq!(s.grid.image.data(), before);
    s.grid.undo();
    settle(s);
    assert!(s.project.pack(&id).is_none());
    s.grid.redo();
    settle(s);
    assert_eq!(s.project.pack(&id).unwrap().maps[0], m);
}

/// Choose a command from the map window's "More" menu.
fn more(h: &mut egui_kittest::Harness<'static, State>, item: &str) {
    h.get_by_label("More").click();
    crate::tests::settled(h);
    h.get_by_label(item).click();
    crate::tests::settled(h);
}

/// A pack with a constant at 0x301 (169), a 4 × 2 table at 0x400 and a
/// 4 × 1 curve at 0x500; returns the pack's ID and the maps' IDs.
fn pack_of_three(h: &mut egui_kittest::Harness<'static, State>) -> (String, [String; 3]) {
    let s = h.state_mut();
    let element = s.project.manifest().elements[0].element_id.clone();
    let mut limit = MapDef::new("Spark limit", &element, 0x301, 1, 1, DataMode::U8);
    limit.unit = "deg".into();
    let table = MapDef::new("Spark table", &element, 0x400, 4, 2, DataMode::U8);
    let curve = MapDef::new("Idle curve", &element, 0x500, 4, 1, DataMode::U8);
    let ids = [limit.map_id.clone(), table.map_id.clone(), curve.map_id.clone()];
    let mut pack = Pack::new("Editable definitions", Origin::User);
    pack.maps = vec![limit, table, curve];
    let id = pack.pack_id.clone();
    s.maps.change_packs(&mut s.project, "new pack", vec![(id.clone(), Some(pack))]);
    settle(s);
    (id, ids)
}

#[test]
fn saved_percent_view_follows_the_map_and_preserves_manual_switches_until_close() {
    let mut h = harness_seeded(|bytes| {
        for cell in bytes[0x100..0x190].as_chunks_mut::<2>().0 {
            cell.copy_from_slice(&100_u16.to_le_bytes());
        }
    });
    let s = h.state_mut();
    let mut pack = Pack::new("Source", Origin::Imported);
    let element = element_of(&s.project);
    let mut map = MapDef::new("Relative", &element, 0x100, 12, 6, DataMode::U16LoHi);
    map.unit = "-".into();
    map.initial_show = Show::Percent;
    let ordinary = MapDef::new("Ordinary", &element, 0x200, 4, 3, DataMode::U8);
    pack.maps = vec![map.clone(), ordinary.clone()];
    s.project.save_pack(pack.clone()).unwrap();
    s.maps.open_window(&pack.pack_id, &map.map_id);
    h.run();
    h.run();
    let text_count = |h: &egui_kittest::Harness<'static, State>, text: &str| {
        h.output().shapes.iter().filter(|s| matches!(&s.shape, egui::Shape::Text(t) if t.galley.text() == text)).count()
    };
    assert_eq!(text_count(&h, "0%"), 72);
    assert!(!h.state().maps.windows[0].writable);
    assert!(map.check_percentage().is_err(), "displaying an imported ratio does not authorise percentage edits");
    let s = h.state_mut();
    s.grid.commit(Proposal::bytes(&s.grid.image, 0x100, &[125, 0], "hex edit").unwrap());
    settle(s);
    h.run();
    assert_eq!(text_count(&h, "0%"), 71);
    assert_eq!(text_count(&h, "+25.0%"), 1);

    h.get_by_label("Current").click();
    h.run();
    h.state_mut().maps.open_window(&pack.pack_id, &map.map_id);
    h.run();
    assert_eq!(h.state().maps.windows[0].show(&map), Show::Current);
    assert_eq!(text_count(&h, "0%"), 0);
    h.get_by_label("Percent").click();
    h.run();
    assert_eq!(text_count(&h, "+25.0%"), 1);
    h.key_press(Key::PageDown);
    h.run();
    h.run();
    assert_eq!(h.state().maps.windows[0].map_id, ordinary.map_id);
    assert_eq!(h.state().maps.windows[0].show(&ordinary), Show::Current);
    h.key_press(Key::PageUp);
    h.run();
    h.run();
    assert_eq!(text_count(&h, "+25.0%"), 1);
    h.get_by_label("Current").click();
    h.run();
    h.get_by_label("Close map").click();
    h.run();
    assert!(h.state().maps.windows.is_empty());
    h.state_mut().maps.open_window(&pack.pack_id, &map.map_id);
    h.run();
    h.run();
    assert_eq!(text_count(&h, "+25.0%"), 1);
    assert_eq!(h.state().project.pack(&pack.pack_id), Some(&pack));
}

#[test]
fn saved_percent_card_uses_baseline_and_disallows_incompatible_scales() {
    let mut h = harness();
    let s = h.state_mut();
    let mut pack = Pack::new("Source", Origin::Imported);
    let mut card = MapDef::new("Single", &element_of(&s.project), 0x200, 1, 1, DataMode::U8);
    card.unit = "-".into();
    card.initial_show = Show::Percent;
    let mut signed = MapDef::new("Signed", &element_of(&s.project), 0x300, 2, 2, DataMode::U8);
    signed.signed = true;
    signed.initial_show = Show::Percent;
    pack.maps = vec![card.clone(), signed.clone()];
    s.project.save_pack(pack.clone()).unwrap();
    s.maps.open_window(&pack.pack_id, &card.map_id);
    h.run();
    h.run();
    h.get_by_label("0%");
    h.get_by_label("Current").click();
    h.run();
    assert_eq!(h.state().maps.windows[0].show(&card), Show::Current);
    h.key_press(Key::PageDown);
    h.run();
    h.run();
    assert_eq!(h.state().maps.windows[0].map_id, signed.map_id);
    assert_eq!(h.state().maps.windows[0].show(&signed), Show::Difference);
}

#[test]
fn source_window_keeps_navigation_and_inspection_but_refuses_edits_and_stale_input() {
    let mut h = harness();
    let s = h.state_mut();
    let element = element_of(&s.project);
    let mut pack = Pack::new("Imported", Origin::Imported);
    let table = MapDef::new("Driver demand", &element, 0x100, 4, 2, DataMode::U8);
    let single = MapDef::new("Torque limit", &element, 0x200, 1, 1, DataMode::U8);
    pack.maps = vec![table.clone(), single.clone()];
    s.project.save_pack(pack.clone()).unwrap();
    s.maps.open_window(&pack.pack_id, &table.map_id);
    let before = s.grid.image.data().to_vec();
    h.run();
    h.run();
    assert!(!h.state().maps.windows[0].writable);
    for label in ["Copy", "Map properties…", "Hide map", "Properties…", "2D", "3D"] {
        assert!(h.query_by_label(label).is_some(), "missing {label}");
    }
    for label in ["Copy to…", "Restore", "Paste", "Map entry", "Checkpoint", "Interpolate", "Smooth"] {
        assert!(h.query_by_label(label).is_none(), "unexpected {label}");
    }
    h.key_press(Key::ArrowRight);
    h.run();
    assert_eq!(h.state().maps.windows[0].cursor, (0, 1));
    h.event(egui::Event::Text("+7".into()));
    h.event(egui::Event::Paste("88".into()));
    h.key_press(Key::Enter);
    h.run();
    h.run();
    assert!(h.state().maps.windows[0].entry.is_empty());
    h.key_press(Key::PageDown);
    h.run();
    h.run();
    assert_eq!(h.state().maps.windows[0].map_id, single.map_id);
    for label in ["Constant value", "Step up", "Step down", "Map entry"] {
        assert!(h.query_by_label(label).is_none(), "unexpected {label}");
    }
    let s = h.state_mut();
    let win = &mut s.maps.windows[0];
    table_edit::run(&single, win, &mut s.grid, Op::Step(1));
    table_edit::paste(&single, win, &mut s.grid, "12");
    assert_eq!(s.grid.image.data(), before.as_slice());
    assert!(s.grid.edits.is_empty());
    assert_eq!(s.project.pack(&pack.pack_id), Some(&pack));

    // Source definitions do not lock the corresponding bytes in the hex editor.
    s.grid.commit(Proposal::bytes(&s.grid.image, 0x200, &[17], "hex edit").unwrap());
    settle(s);
    assert_eq!(s.project.working(0).unwrap()[0x200], 17);
}

#[test]
fn source_window_opens_properties_and_can_hide_an_unmodified_definition() {
    let mut h = harness();
    let s = h.state_mut();
    let mut pack = Pack::new("Imported", Origin::Imported);
    let map = MapDef::new("Torque", &element_of(&s.project), 0x100, 4, 2, DataMode::U8);
    pack.maps.push(map.clone());
    s.project.save_pack(pack.clone()).unwrap();
    s.maps.open_window(&pack.pack_id, &map.map_id);
    h.run();
    h.run();
    h.get_by_label("Map properties…").click();
    h.run();
    h.run();
    assert_eq!(h.state().maps.form.as_ref().unwrap().editing.as_ref(), Some(&map.map_id));
    h.get_by_label("Cancel").click();
    h.run();
    h.run();
    assert_eq!(h.state().project.pack(&pack.pack_id), Some(&pack));
    h.get_by_label("Hide map").click();
    h.run();
    h.run();
    assert!(h.state().maps.windows.is_empty());
    assert!(h.state().grid.map_at(0x100).is_none());
    assert_eq!(h.state().project.pack(&pack.pack_id).unwrap().dismissed[0].map, map);
}

#[test]
fn a_constant_opens_as_a_card_with_steps_and_no_table_tools() {
    let mut h = harness();
    let (pack, [limit, ..]) = pack_of_three(&mut h);
    h.state_mut().maps.open_window(&pack, &limit);
    h.run();
    h.run();
    assert!(h.query_by_label("Constant value").is_some(), "the slider");
    for tool in ["Interpolate", "Smooth", "2D", "Table", "More"] {
        assert!(h.query_by_label(tool).is_none(), "{tool} is for tables");
    }
    assert_eq!(h.state().grid.image.data()[0x301], 169);
    h.get_by_label("Step up").click();
    h.run();
    assert_eq!(h.state().grid.image.data()[0x301], 170);
    h.get_by_label("Step down").click();
    h.run();
    h.get_by_label("Step down").click();
    h.run();
    assert_eq!(h.state().grid.image.data()[0x301], 168);
    h.get_by_label("Restore").click();
    h.run();
    assert_eq!(h.state().grid.image.data()[0x301], 169, "back to the original");
    // Typing a number goes to the card's entry line.
    h.event(egui::Event::Text("4".into()));
    h.run();
    h.run();
    h.event(egui::Event::Text("2".into()));
    h.run();
    h.key_press(Key::Enter);
    h.run();
    assert_eq!(h.state().grid.image.data()[0x301], 42);
}

#[test]
fn the_header_arrows_and_page_keys_move_a_window_through_its_pack() {
    let mut h = harness();
    let (pack, [limit, table, curve]) = pack_of_three(&mut h);
    h.state_mut().maps.open_window(&pack, &table);
    h.run();
    h.run();
    h.get_by_label("Next map").click();
    h.run();
    h.run();
    let s = h.state();
    assert_eq!(s.maps.windows.len(), 1, "the same window");
    assert_eq!(s.maps.windows[0].map_id, curve);
    assert_eq!(s.maps.picked().map(|(_, m)| m.to_string()), Some(curve.clone()), "the list follows");
    assert!(s.grid.keys_elsewhere, "and it keeps the keyboard");
    // The curve is the pack's last map: the arrow is greyed and takes no click.
    h.get_by_label("Next map").click();
    h.run();
    assert_eq!(h.state().maps.windows[0].map_id, curve);
    h.key_press(Key::PageUp);
    h.run();
    h.run();
    assert_eq!(h.state().maps.windows[0].map_id, table);
    h.key_press(Key::PageUp);
    h.run();
    h.run();
    assert_eq!(h.state().maps.windows[0].map_id, limit, "on to the constant, as a card");
    assert!(h.query_by_label("Constant value").is_some());
    // A map that has its own window is brought forward, not shown twice.
    h.state_mut().maps.open_window(&pack, &table);
    h.run();
    h.state_mut().maps.focus = Some(h.state().maps.windows[0].serial);
    h.run();
    h.key_press(Key::PageDown);
    h.run();
    h.run();
    let s = h.state();
    assert_eq!(s.maps.windows.len(), 2);
    assert_eq!(s.maps.windows[0].map_id, limit, "the card stays on its map");
    assert_eq!(s.maps.focus, Some(s.maps.windows[1].serial));
}

#[test]
fn the_status_bar_reads_the_cursor_and_sums_up_the_selection() {
    let mut h = harness();
    define_three_rows(&mut h); // row 1 holds 112, 113, 114, …
    assert!(h.query_by_label_contains("cells   min").is_none(), "one cell has no summary");
    h.key_press_modifiers(egui::Modifiers::SHIFT, Key::ArrowRight);
    h.key_press_modifiers(egui::Modifiers::SHIFT, Key::ArrowRight);
    h.run();
    h.run();
    assert!(h.query_by_label_contains("3 cells   min 112, max 114, mean 113").is_some());
    assert!(h.query_by_label_contains(", sum 339").is_some(), "the sum, as the hex view's status bar gives it");
    // A changed cell is read against its original.
    h.key_press(Key::Escape);
    h.event(egui::Event::Text("+".into()));
    h.run();
    h.run();
    assert!(h.query_by_label_contains("original 114").is_some());
    // While a value is typed, the bar says what it would store.
    h.event(egui::Event::Text("9".into()));
    h.run();
    h.run();
    assert!(h.query_by_label_contains("gives 9").is_some());
}

#[test]
fn the_bar_between_table_and_graph_drags_and_resets() {
    let mut h = harness();
    define_three_rows(&mut h);
    assert_eq!(h.state().maps.windows[0].split, None, "the table takes what it needs");
    let bar = h.get_by_label("Table and graph divider").rect();
    drag(&mut h, bar.center(), bar.center() + Vec2::new(0.0, 60.0));
    let share = h.state().maps.windows[0].split.expect("dragged");
    assert!((0.12..=0.88).contains(&share));
    let before = h.get_by_label("Table and graph divider").rect();
    assert!(before.center().y > bar.center().y + 30.0, "the bar went down with the pointer");
    // The values are still there to edit: the drag changed nothing.
    assert!(h.state().grid.image.data() == h.state().project.working(0).unwrap());
    h.state_mut().maps.windows[0].split = None;
    h.run();
    assert!((h.get_by_label("Table and graph divider").rect().center().y - bar.center().y).abs() < 1.0, "back to fitting the table");
}

/// Turn the wheel `notches` up (or down, negative) with the pointer at `at`.
fn wheel(h: &mut egui_kittest::Harness<'static, State>, at: Pos2, notches: f32, modifiers: egui::Modifiers) {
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

#[test]
fn shift_wheel_steps_the_selection_and_alt_wheel_zooms_the_table() {
    let mut h = harness();
    define_three_rows(&mut h); // the cursor is on the first cell: 112 at 0x200
    let before = h.state().grid.image.data().to_vec();
    let at = h.state().maps.rects[0].center();
    h.key_press_modifiers(egui::Modifiers::SHIFT, Key::ArrowRight);
    h.run();
    wheel(&mut h, at, 1.0, egui::Modifiers::SHIFT);
    assert_eq!(&h.state().grid.image.data()[0x200..0x203], &[113, 114, 114], "a notch up, the two selected cells a step up");
    wheel(&mut h, at, 2.0, egui::Modifiers::SHIFT);
    wheel(&mut h, at, -1.0, egui::Modifiers::SHIFT);
    assert_eq!(&h.state().grid.image.data()[0x200..0x203], &[114, 115, 114]);
    assert_eq!(h.state().project.working(0).unwrap()[0x200], 114, "and the project follows");
    // The turns are one undo step, as held `+` is.
    h.key_press_modifiers(egui::Modifiers::COMMAND, Key::Z);
    h.run();
    assert_eq!(h.state().grid.image.data(), &before[..]);

    assert_eq!(h.state().maps.windows[0].zoom, 1.0);
    wheel(&mut h, at, 2.0, egui::Modifiers::ALT);
    let zoom = h.state().maps.windows[0].zoom;
    assert!(zoom > 1.15, "Alt+wheel up is larger text");
    wheel(&mut h, at, -5.0, egui::Modifiers::ALT);
    assert!(h.state().maps.windows[0].zoom < 1.0);
    assert_eq!(h.state().grid.image.data(), &before[..], "zooming changes no value");
    more(&mut h, "Normal text size");
    assert_eq!(h.state().maps.windows[0].zoom, 1.0);

    // Away from the window (over the map list), Shift+wheel is not the map's.
    wheel(&mut h, Pos2::new(60.0, 760.0), 1.0, egui::Modifiers::SHIFT);
    assert_eq!(&h.state().grid.image.data()[0x200..0x203], &before[0x200..0x203]);
}

#[test]
fn shift_wheel_steps_a_constant_on_its_card() {
    let mut h = harness();
    let (pack, [limit, ..]) = pack_of_three(&mut h);
    h.state_mut().maps.open_window(&pack, &limit);
    h.run();
    h.run();
    let at = h.state().maps.rects[0].center();
    wheel(&mut h, at, 3.0, egui::Modifiers::SHIFT);
    assert_eq!(h.state().grid.image.data()[0x301], 172);
    wheel(&mut h, at, -1.0, egui::Modifiers::SHIFT);
    assert_eq!(h.state().grid.image.data()[0x301], 171);
}

#[test]
fn a_map_window_opens_where_it_last_stood() {
    let mut h = harness();
    let (pack, [_, table, curve]) = pack_of_three(&mut h);
    h.state_mut().maps.open_window(&pack, &table);
    h.run();
    h.run();
    let first = h.state().maps.rects[0];
    // Move it by its header, then close it.
    // (A window being dragged repaints every frame, so step rather than settle.)
    let grip = Pos2::new(first.center().x, first.top() + 12.0);
    let (to, button) = (grip + Vec2::new(180.0, 140.0), egui::PointerButton::Primary);
    h.event(egui::Event::PointerMoved(grip));
    h.step();
    h.event(egui::Event::PointerButton { pos: grip, button, pressed: true, modifiers: egui::Modifiers::NONE });
    h.step();
    for k in 1..=5 {
        h.event(egui::Event::PointerMoved(grip + (to - grip) * (k as f32 / 5.0)));
        h.step();
    }
    h.event(egui::Event::PointerButton { pos: to, button, pressed: false, modifiers: egui::Modifiers::NONE });
    h.step();
    h.run();
    let moved = h.state().maps.rects[0];
    assert!((moved.min - first.min - Vec2::new(180.0, 140.0)).length() < 2.0, "{first:?} -> {moved:?}");
    assert_eq!(h.state().maps.window_pos, Some([moved.left().round(), moved.top().round()]), "kept for the settings");
    h.get_by_label("Close map").click();
    h.run();
    h.run();
    assert!(h.state().maps.windows.is_empty());
    // The same map opens there again, at the same size.
    h.state_mut().maps.open_window(&pack, &table);
    h.run();
    h.run();
    let again = h.state().maps.rects[0];
    assert!((again.min - moved.min).length() < 1.0 && (again.size() - moved.size()).length() < 1.0, "{moved:?} -> {again:?}");
    // A map that was not open before opens there too, clear of the one that is.
    h.state_mut().maps.open_window(&pack, &curve);
    h.run();
    h.run();
    let other = h.state().maps.rects[1];
    assert!((other.min - moved.min - Vec2::splat(26.0)).length() < 1.0, "{moved:?} -> {other:?}");
}

#[test]
fn cell_colours_and_layout_carry_over_to_the_next_window() {
    let mut h = harness();
    let (pack, [_, table, curve]) = pack_of_three(&mut h);
    h.state_mut().maps.open_window(&pack, &table);
    h.run();
    h.run();
    h.get_by_label("Cell colours").click();
    h.run();
    h.get_by_label("By change from the original").click();
    h.run();
    h.get_by_label("2D").click();
    h.run();
    h.run();
    assert_eq!(h.state().maps.windows[0].colours, window::CellColours::Change);
    assert_eq!(h.state().maps.windows[0].view, MapView::Table, "the graph is off");
    h.state_mut().maps.open_window(&pack, &curve);
    h.run();
    h.run();
    let w = &h.state().maps.windows[1];
    assert_eq!((w.colours, w.view, w.table), (window::CellColours::Change, MapView::Table, true));
    // A curve has no surface: its window offers the 2D graph only.
    h.state_mut().maps.windows.remove(0);
    h.run();
    assert!(h.query_by_label("3D").is_none());
}

#[test]
fn dragging_a_physical_3d_point_changes_one_value_on_release_and_undo_restores_it() {
    struct S {
        map: MapDef,
        grid: HexGrid,
        win: MapWindow,
    }
    let mut map = MapDef::new("Surface", "e", 0, 3, 3, DataMode::U8);
    map.x_axis.source = maps::AxisSource::Fixed { values: vec![0., 10., 100.] };
    let mut win = MapWindow::new("p", &map.map_id);
    win.cursor = (1, 1);
    let before = vec![10, 20, 30, 40, 50, 60, 70, 80, 90];
    let grid = HexGrid::new(Image::new(before.clone()));
    let mut h = egui_kittest::Harness::builder().with_size([460.0, 400.0]).build_ui_state(
        |ui, s: &mut S| {
            views::edit_surface(ui, &s.map, &mut s.win, &mut s.grid, None);
        },
        S { map, grid, win },
    );
    h.run();
    let indexed = h.state().win.surface.cursor_point.unwrap();
    h.get_by_label("Physical").click();
    h.run();
    let physical = h.state().win.surface.cursor_point.unwrap();
    assert!(physical.distance(indexed) > 20.);
    h.get_by_label("Edit point").click();
    h.run();
    let yaw = h.state().win.camera.yaw;
    let start = h.state().win.surface.cursor_point.unwrap();
    let end = start - Vec2::new(0., 20.);
    let button =
        |pos, pressed| egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE };
    h.event(egui::Event::PointerMoved(start));
    h.event(button(start, true));
    h.run();
    h.event(egui::Event::PointerMoved(start.lerp(end, 0.5)));
    h.run();
    h.event(egui::Event::PointerMoved(end));
    h.run();
    assert_eq!(h.state().grid.image.data(), before);
    h.event(button(end, false));
    h.run();
    assert_eq!(h.state().win.camera.yaw, yaw);
    assert!(h.state().grid.image.data()[4] > before[4]);
    assert_eq!(h.state().grid.image.changed_bytes(), 1);
    h.state_mut().grid.undo();
    assert_eq!(h.state().grid.image.data(), before);
    assert!(h.state().grid.changes.undo_label().is_none());
}

#[test]
fn dragging_a_point_in_2d_follows_the_pointer() {
    use crate::maps_ui::views::{Action, curve};
    struct S {
        map: MapDef,
        image: Image,
        dragging: Option<(usize, usize)>,
        last: Vec<Action>,
        rect: Rect,
    }
    let mut map = MapDef::new("c", "e", 0, 3, 1, DataMode::U8);
    map.factor = 1.0;
    let image = Image::new(vec![100, 50, 150, 0]);
    let mut h = egui_kittest::Harness::builder().with_size([400.0, 300.0]).build_ui_state(
        |ui, s: &mut S| {
            s.rect = ui.available_rect_before_wrap();
            let a = curve(ui, &s.map, &s.image, Along::Rows, (0, 0), &|_, _| false, &mut s.dragging);
            if a != Action::None {
                s.last.push(a);
            }
        },
        S { map, image, dragging: None, last: Vec::new(), rect: Rect::NOTHING },
    );
    h.run();
    // The middle point: x halfway, value 50 on a 50…150 scale padded by 6%.
    let r = h.state().rect;
    let (lo, hi) = (50.0 - 6.0, 150.0 + 6.0);
    let (top, bottom) = (r.top() + 10.0, r.bottom() - 22.0);
    let x = (r.left() + 58.0 + r.right() - 12.0) / 2.0;
    let y = bottom - ((50.0 - lo) / (hi - lo)) as f32 * (bottom - top);
    let p = Pos2::new(x, y);
    drag(&mut h, p, p - Vec2::new(0.0, 80.0));
    let last = &h.state().last;
    assert!(matches!(last.first(), Some(Action::Drag { cell: (0, 1), start: true, .. })), "{last:?}");
    match last.iter().rev().find(|a| matches!(a, Action::Drag { start: false, .. })) {
        Some(Action::Drag { value, .. }) => {
            let want = 50.0 + 80.0 / (bottom - top) as f64 * (hi - lo);
            assert!((value - want).abs() < 1.0, "dragged up 80 points from 50: {value}, expected about {want}");
        }
        other => panic!("no drag: {other:?}"),
    }
}

#[test]
fn the_two_point_wizard_shows_a_test_value_before_it_is_used() {
    struct S {
        fields: [String; 5],
        taken: Option<(f64, f64)>,
    }
    let mut h = egui_kittest::Harness::builder().with_size([500.0, 300.0]).build_ui_state(
        |ui, s: &mut S| {
            if let Some(t) = crate::maps_ui::props::two_point_fields(ui, &mut s.fields, "°C") {
                s.taken = Some(t);
            }
        },
        S { fields: ["0".into(), "-40".into(), "200".into(), "60".into(), String::new()], taken: None },
    );
    h.run();
    assert!(h.query_by_label("Use this factor and offset").is_none(), "not offered before a test value");
    h.state_mut().fields[4] = "100".into();
    h.run();
    assert!(h.query_by_label_contains("stored 100 shows 10 °C").is_some());
    h.get_by_label("Use this factor and offset").click();
    h.run();
    assert_eq!(h.state().taken, Some((0.5, -40.0)));
}

#[test]
fn clipping_is_reported_before_anything_is_written() {
    let mut grid = HexGrid::new(Image::new(vec![10; 64]));
    let map = MapDef::new("m", "e", 0, 4, 1, DataMode::U8);
    let mut win = MapWindow::new("p", &map.map_id);
    win.anchor = Some((0, 0));
    win.cursor = (0, 3);
    win.entry = "300".into();
    apply_entry(&map, &mut win, &mut grid);
    assert!(win.note.as_deref().unwrap().contains("4 of 4 cells would be clipped"));
    assert_eq!(grid.image.data()[0], 10, "nothing written yet");
    apply_entry(&map, &mut win, &mut grid);
    assert_eq!(&grid.image.data()[..5], &[255, 255, 255, 255, 10]);
    // A scaled map: 12.5 with factor 0.5 stores 25; 12.25 is a tie and rounds to even (24).
    let mut scaled = MapDef::new("s", "e", 8, 2, 1, DataMode::U8);
    scaled.factor = 0.5;
    let mut win = MapWindow::new("p", &scaled.map_id);
    win.entry = "12.25".into();
    apply_entry(&scaled, &mut win, &mut grid);
    assert_eq!(grid.image.data()[8], 24);
}

// --- MAP-5 round/limit/restore, MAP-3 overlay, MAP-9 resample, MAP-2 copy to next, §5.3 marks ---

#[test]
fn entry_ops_for_round_and_limit() {
    assert!(matches!(entry_op(EntryOp::Round, "1"), Ok(Op::Round(1))));
    assert!(entry_op(EntryOp::Round, "9").is_err() && entry_op(EntryOp::Round, "x").is_err());
    assert_eq!(entry_op(EntryOp::Limit, "10..90"), Ok(Op::Limit { min: Some(10.0), max: Some(90.0) }));
    assert_eq!(entry_op(EntryOp::Limit, "..2,5"), Ok(Op::Limit { min: None, max: Some(2.5) }));
    assert_eq!(entry_op(EntryOp::Limit, "-5 5"), Ok(Op::Limit { min: Some(-5.0), max: Some(5.0) }));
    assert!(
        entry_op(EntryOp::Limit, "90..10").is_err() && entry_op(EntryOp::Limit, "..").is_err() && entry_op(EntryOp::Limit, "7").is_err()
    );
    assert_eq!(entry_op(EntryOp::Shift, "2"), Ok(Op::Shift { by: 2, wrap: false }));
    assert_eq!(entry_op(EntryOp::Shift, "-1 w"), Ok(Op::Shift { by: -1, wrap: true }));
    assert_eq!(entry_op(EntryOp::Shift, "+3W"), Ok(Op::Shift { by: 3, wrap: true }));
    assert!(entry_op(EntryOp::Shift, "0").is_err() && entry_op(EntryOp::Shift, "1.5").is_err() && entry_op(EntryOp::Shift, "w").is_err());
}

/// Type into the map window's entry after a key that opens it with an op.
fn type_op(h: &mut egui_kittest::Harness<'static, State>, key: &str, text: &str) {
    h.event(egui::Event::Text(key.into()));
    crate::tests::settled(h);
    h.event(egui::Event::Text(text.into()));
    crate::tests::settled(h);
    h.key_press(Key::Enter);
    crate::tests::settled(h);
}

#[test]
fn limit_round_and_restore_work_from_the_map_window_each_as_one_step() {
    let mut h = harness();
    define_three_rows(&mut h);
    let before = h.state().grid.image.data().to_vec(); // 0x200.. holds 112 … 159
    h.key_press_modifiers(egui::Modifiers::COMMAND, Key::A);
    h.run();
    type_op(&mut h, "l", "120..150");
    assert_eq!(h.state().maps.windows[0].op, EntryOp::Limit);
    let limited: Vec<u8> = before[0x200..0x230].iter().map(|b| (*b).clamp(120, 150)).collect();
    assert_eq!(&h.state().grid.image.data()[0x200..0x230], &limited[..]);
    assert_eq!(&h.state().grid.image.data()[..0x200], &before[..0x200], "nothing outside the map");
    // Round, through the button and the entry: whole numbers stay as they are.
    more(&mut h, "Round…");
    assert_eq!(h.state().maps.windows[0].op, EntryOp::Round);
    // F11 restores the selection: here the cursor cell alone.
    h.key_press(Key::Escape);
    h.run();
    h.key_press(Key::F11);
    h.run();
    assert_eq!(h.state().grid.image.data()[0x22F], before[0x22F], "the cursor cell is back");
    assert_eq!(h.state().grid.image.data()[0x22E], 150, "its neighbour is still limited");
    // Restore map puts every cell back, as one step.
    more(&mut h, "Restore map");
    assert_eq!(h.state().grid.image.data(), &before[..]);
    assert!(h.state().grid.changes.undo_label().is_some_and(|l| l.starts_with("restore")));
    h.key_press_modifiers(egui::Modifiers::COMMAND, Key::Z);
    h.run();
    assert_eq!(h.state().grid.image.data()[0x22E], 150, "one undo brings the limited map back");
    assert_eq!(h.state().project.working(0).unwrap()[0x22E], 150, "and the project follows");
    more(&mut h, "Restore map");
    more(&mut h, "Restore map");
    assert!(h.state().maps.windows[0].note.as_deref().unwrap().contains("already"));
}

/// Change the first map's definition in the project, as Properties would.
fn change_map(h: &mut egui_kittest::Harness<'static, State>, f: impl FnOnce(&mut MapDef)) {
    let s = h.state_mut();
    let mut pack = s.project.pack_list().next().unwrap().0.clone();
    f(&mut pack.maps[0]);
    s.project.save_pack(pack).unwrap();
    s.maps.generation += 1;
    crate::tests::settled(h);
}

#[test]
fn bounds_and_named_numbers_hold_in_the_map_window() {
    let mut h = harness();
    define_three_rows(&mut h);
    change_map(&mut h, |m| {
        m.bounds = maps::Bounds { min: None, max: Some(150.0) };
        m.value_texts = maps::parse_value_texts("200 = Full").unwrap();
    });
    let before = h.state().grid.image.data().to_vec();
    // Setting 160 is past the bound: refused, nothing written.
    type_op(&mut h, "=", "160");
    assert!(h.state().maps.windows[0].note.as_deref().unwrap().contains("bounds"), "{:?}", h.state().maps.windows[0].note);
    assert_eq!(h.state().grid.image.data(), &before[..]);
    // A name types its number, past the bound or not: here it is refused too.
    h.state_mut().maps.windows[0].entry.clear();
    type_op(&mut h, "=", "full");
    assert!(h.state().maps.windows[0].note.as_deref().unwrap().contains("bounds"));
    change_map(&mut h, |m| m.bounds = maps::Bounds::default());
    h.state_mut().maps.windows[0].entry.clear();
    type_op(&mut h, "=", "full");
    assert_eq!(h.state().grid.image.data()[0x200], 200, "typed by its name");
    // The table shows the name.
    let map = h.state().project.pack_list().next().unwrap().0.maps[0].clone();
    assert_eq!(map.format_value(200), "Full");
}

#[test]
fn a_shared_value_table_names_numbers_in_the_map_window_and_types_back() {
    let mut h = harness();
    define_three_rows(&mut h);
    {
        let s = h.state_mut();
        let mut pack = s.project.pack_list().next().unwrap().0.clone();
        pack.value_tables.push(maps::ValueTable {
            entries: vec![maps::ValueEntry::new(0, Some(99), "Low {value}"), maps::ValueEntry::new(200, None, "Full")],
            default: Some("Other".into()),
            ..maps::ValueTable::new("level", "Level")
        });
        pack.maps[0].value_table = Some("level".into());
        s.project.save_pack(pack).unwrap();
        s.maps.generation += 1;
    }
    h.run();
    // The map the project hands out has its table, so the table and the cursor cell show names.
    let map = h.state().project.pack_list().next().unwrap().0.maps[0].clone();
    assert_eq!(map.format_value(200), "Full");
    assert_eq!(map.format_value(42), "Low 42");
    assert_eq!(map.format_value(150), "Other");
    let before = h.state().grid.image.data().to_vec();
    assert_eq!(before[0x200], 112);
    // Typed by its text, and by a text with its number in it.
    type_op(&mut h, "=", "full");
    assert_eq!(h.state().grid.image.data()[0x200], 200);
    h.state_mut().maps.windows[0].entry.clear();
    type_op(&mut h, "=", "low 7");
    assert_eq!(h.state().grid.image.data()[0x200], 7);
    // A text that names no number is read as a number, which is past what a cell holds.
    h.state_mut().maps.windows[0].entry.clear();
    type_op(&mut h, "=", "no such text");
    assert_eq!(h.state().grid.image.data()[0x200], 7);
    assert!(h.state().maps.windows[0].note.is_some());
}

#[test]
fn a_formula_map_is_edited_through_its_formula_and_one_with_no_way_back_refuses_with_a_reason() {
    let mut h = harness();
    define_three_rows(&mut h);
    change_map(&mut h, |m| m.set_formula(Some(maps::Formula::new("x * x / 10", None))));
    // Steady, so editable by search: 90 is stored as 30, and the cell then shows 90.
    type_op(&mut h, "=", "90");
    assert_eq!(h.state().grid.image.data()[0x200], 30);
    let map = h.state().project.pack_list().next().unwrap().0.maps[0].clone();
    assert_eq!(map.value_of(30), 90.0);
    assert!(h.query_by_label_contains("no way back").is_none());
    // Past the top of the cell: held for the user to say, not wrapped and not written.
    h.state_mut().maps.windows[0].entry.clear();
    type_op(&mut h, "=", "999999");
    assert_eq!(h.state().grid.image.data()[0x200], 30);
    assert!(h.state().maps.windows[0].note.as_deref().is_some_and(|n| n.contains("clipped")));
    // A formula that dips has no way back: every edit is refused, with the reason, and the strip says so.
    change_map(&mut h, |m| m.set_formula(Some(maps::Formula::new("(x - 100) * (x - 100)", None))));
    let before = h.state().grid.image.data().to_vec();
    h.state_mut().maps.windows[0].entry.clear();
    type_op(&mut h, "=", "4");
    assert_eq!(h.state().grid.image.data(), &before[..]);
    let note = h.state().maps.windows[0].note.clone().unwrap();
    assert!(note.contains("read-only") && note.contains("to stored"), "{note}");
    assert!(h.query_by_label_contains("no way back to a stored number").is_some());
    // The + key is refused too: it is an edit.
    h.event(egui::Event::Text("+".into()));
    h.run();
    assert_eq!(h.state().grid.image.data(), &before[..]);
    // With a way back stated it is editable again.
    change_map(&mut h, |m| m.set_formula(Some(maps::Formula::new("(x - 100) * (x - 100)", Some("100 + sqrt(y)".into())))));
    h.state_mut().maps.windows[0].entry.clear();
    type_op(&mut h, "=", "4");
    assert_eq!(h.state().grid.image.data()[0x200], 102);
}

#[test]
fn the_2d_overlay_shows_the_selected_rows_and_pins_one() {
    let mut h = harness();
    define_three_rows(&mut h);
    h.get_by_label("Overlay").click();
    h.run();
    assert!(h.state().maps.windows[0].overlay);
    // Select rows 1 and 2 (the cursor starts on row 1).
    h.key_press_modifiers(egui::Modifiers::SHIFT, Key::ArrowDown);
    h.run();
    h.get_by_label("Pin row 2").click();
    h.run();
    assert_eq!(h.state().maps.windows[0].reference, Some(1));
    h.get_by_label("Unpin").click();
    h.run();
    assert_eq!(h.state().maps.windows[0].reference, None);
    // Switching to columns forgets the pin; the view still draws.
    h.get_by_label("Pin row 2").click();
    h.run();
    h.get_by_label("rows").click();
    h.run();
    assert_eq!((h.state().maps.windows[0].along, h.state().maps.windows[0].reference), (Along::Columns, None));
    assert!(h.state().grid.image.data() == h.state().project.working(0).unwrap(), "looking changes nothing");
}

#[test]
fn moving_a_ranked_descending_breakpoint_previews_both_surfaces() {
    let mut h = harness();
    define_three_rows(&mut h);
    change_map(&mut h, |m| {
        m.x_axis.source =
            maps::AxisSource::Memory { address: 0x100, storage: DataMode::U8, signed: false, factor: 1.0, offset: 0.0, formula: None };
        m.x_axis.backwards = true;
    });
    let before = h.state().grid.image.data().to_vec();
    more(&mut h, "Resample…");
    h.get_by_label("Rank breakpoints by reconstruction error").click();
    h.run();
    h.get_by_label("Move X 2").click();
    h.run();
    let form = h.state_mut().maps.windows[0].resample.as_mut().unwrap();
    let (_, index, text) = form.move_point.as_mut().unwrap();
    assert_eq!((*index, text.as_str()), (1, "70"));
    *text = "55".into();
    h.get_by_label("Preview move").click();
    h.run();
    h.get_by_label_contains("Old and new values");
    assert_eq!(h.state().grid.image.data(), before);
    let form = h.state().maps.windows[0].resample.as_ref().unwrap();
    assert_eq!(form.x, "71 69 68 67 66 65 64 63 62 61 60 59 58 57 56 55");
    h.get_by_label("Rank breakpoints by reconstruction error").click();
    h.run();
    h.get_by_label("Apply").click();
    h.run();
    let after = h.state().grid.image.data();
    assert_eq!(&after[0x100..0x103], &[55, 56, 57]);
    assert_eq!(&after[0x10e..0x110], &[69, 71]);
    h.key_press_modifiers(egui::Modifiers::COMMAND, Key::Z);
    h.run();
    assert_eq!(h.state().grid.image.data(), before);
}

#[test]
fn resampling_previews_then_writes_values_and_breakpoints_as_one_step() {
    let mut h = harness();
    define_three_rows(&mut h);
    // The X axis is read from 0x100: 56, 57, … 71, rising.
    change_map(&mut h, |m| {
        m.x_axis.source =
            maps::AxisSource::Memory { address: 0x100, storage: DataMode::U8, signed: false, factor: 1.0, offset: 0.0, formula: None };
    });
    let before = h.state().grid.image.data().to_vec();
    more(&mut h, "Resample…");
    assert!(h.state().maps.windows[0].resample.as_ref().unwrap().x.starts_with("56 57 58"));
    // Unchanged breakpoints: nothing to do yet.
    assert!(h.query_by_label_contains("change the breakpoints").is_some());
    // Every breakpoint one further on: 57 … 72. Each value follows; past 71 the end is held.
    let shifted: Vec<String> = (0..16).map(|i| format!("{}", 57 + i)).collect();
    h.state_mut().maps.windows[0].resample.as_mut().unwrap().x = shifted.join(" ");
    crate::tests::settled(&mut h);
    assert!(h.query_by_label_contains("linear interpolation; 1 breakpoint(s) past the old ends").is_some());
    h.get_by_label("Apply").click();
    crate::tests::settled(&mut h);
    let data = h.state().grid.image.data().to_vec();
    assert_eq!(&data[0x100..0x103], &[57, 58, 59], "the breakpoints are written");
    // Row 1 was 112, 113, … over 56, 57, …: at 57 it reads 113, and 72 holds 127.
    assert_eq!(&data[0x200..0x203], &[113, 114, 115]);
    assert_eq!(data[0x20F], 127);
    assert!(h.state().maps.windows[0].resample.is_none(), "applied and closed");
    h.key_press_modifiers(egui::Modifiers::COMMAND, Key::Z);
    crate::tests::settled(&mut h);
    assert_eq!(h.state().grid.image.data(), &before[..], "one undo takes back values and breakpoints");
    // An axis not in the file cannot be resampled: the Y axis counts.
    more(&mut h, "Resample…");
    h.state_mut().maps.windows[0].resample.as_mut().unwrap().y = "0 1 3".into();
    crate::tests::settled(&mut h);
    assert!(h.query_by_label_contains("not stored in the file").is_some());
}

fn right_click(h: &mut egui_kittest::Harness<'static, State>, p: Pos2) {
    let (m, b) = (egui::Modifiers::NONE, egui::PointerButton::Secondary);
    h.event(egui::Event::PointerMoved(p));
    crate::tests::settled(h);
    h.event(egui::Event::PointerButton { pos: p, button: b, pressed: true, modifiers: m });
    crate::tests::settled(h);
    h.event(egui::Event::PointerButton { pos: p, button: b, pressed: false, modifiers: m });
    crate::tests::settled(h);
}

#[test]
fn hex_menu_hides_provider_maps_and_deletes_personal_maps() {
    use crate::grid::{MapCmd, Request};
    for (origin, command) in [(Origin::Scan, MapCmd::Dismiss), (Origin::User, MapCmd::Delete)] {
        let mut h = harness();
        let s = h.state_mut();
        let mut pack = Pack::new("Maps", origin);
        let mut map = MapDef::new("Torque", &element_of(&s.project), 0x20, 4, 2, DataMode::U8);
        map.potential = pack.is_source();
        pack.maps.push(map);
        s.project.save_pack(pack.clone()).unwrap();
        h.run();
        let pos = h.state().grid.cell_center(0x21).unwrap();
        right_click(&mut h, pos);
        h.get_by_label("Map properties…");
        assert!(h.query_by_label("Copy to…").is_none());
        if pack.is_source() {
            assert!(h.query_by_label_contains("Delete map").is_none());
            h.get_by_label("Hide map").click();
        } else {
            assert!(h.query_by_label("Hide map").is_none());
            h.get_by_label_contains("Delete map").click();
        }
        h.run();
        let s = h.state_mut();
        assert_eq!(s.grid.request.take(), Some(Request::Map(command, 0x21)));
        s.maps.map_command(command, &s.project, &pack.pack_id, &pack.maps[0].map_id);
        h.run();
        if pack.is_source() {
            assert!(h.state().grid.map_at(0x21).is_none());
            assert_eq!(h.state().project.pack(&pack.pack_id).unwrap().dismissed[0].map, pack.maps[0]);
        } else {
            assert!(h.state().maps.confirm_delete.is_some());
            assert_eq!(h.state().project.pack(&pack.pack_id), Some(&pack));
        }
    }
}

#[test]
fn copy_to_next_address_defines_the_same_layout_after_the_map() {
    let mut h = harness();
    define_three_rows(&mut h);
    h.key_press(Key::Escape);
    h.run();
    settle(h.state_mut());
    h.state_mut().maps.windows.clear();
    h.run();
    let row = h.get_by_label("Map at 200").rect().center();
    right_click(&mut h, Pos2::new(row.x, row.y));
    h.get_by_label("Copy to next address").click();
    h.run();
    settle(h.state_mut());
    h.run();
    assert_eq!(sizes(h.state()), vec![(16, 3, 0x200), (16, 3, 0x230)]);
    let pack = h.state().project.pack_list().next().unwrap().0.clone();
    assert_eq!(pack.maps[1].name, "Map at 230");
    assert_ne!(pack.maps[0].map_id, pack.maps[1].map_id);
    assert_eq!(h.state().maps.picked.as_ref().map(|p| p.1.clone()), Some(pack.maps[1].map_id.clone()));
    h.get_by_label("Map at 230");
    // One undo removes it.
    h.state_mut().grid.undo();
    settle(h.state_mut());
    h.run();
    assert_eq!(sizes(h.state()), vec![(16, 3, 0x200)]);
    // At the end of the file there is no room: it says so and adds nothing.
    change_map(&mut h, |m| m.address = 4096 - 0x30);
    let row = h.get_by_label("Map at 200").rect().center();
    right_click(&mut h, Pos2::new(row.x, row.y));
    h.get_by_label("Copy to next address").click();
    h.run();
    assert!(h.state().maps.problem.as_deref().unwrap().contains("No room"));
    assert_eq!(h.state().project.pack_list().next().unwrap().0.maps.len(), 1);
}

#[test]
fn the_list_marks_maps_that_are_open_changed_or_commented() {
    let mut h = harness();
    define_three_rows(&mut h);
    // Defining opens the window.
    assert!(h.query_by_label("Map at 200: open").is_some());
    type_op(&mut h, "=", "7");
    assert_eq!(h.state().grid.image.data()[0x200], 7);
    assert!(h.query_by_label("Map at 200: open, changed").is_some());
    // Closed, it is still changed; with a comment it says so too.
    h.key_press(Key::Escape);
    h.run();
    h.state_mut().maps.windows.clear();
    h.run();
    assert!(h.query_by_label("Map at 200: changed").is_some());
    change_map(&mut h, |m| m.comment = "from the dyno day".into());
    assert!(h.query_by_label("Map at 200: changed, comment").is_some());
    // Back to the original: only the comment is left.
    h.state_mut().grid.undo();
    h.run();
    assert!(h.query_by_label("Map at 200: comment").is_some());
    // The marks do not take the row's click.
    h.state_mut().maps.picked = None;
    let marks = h.get_by_label("Map at 200: comment").rect().center();
    h.event(egui::Event::PointerMoved(Pos2::new(marks.x, marks.y)));
    h.run();
    h.get_by_label("Map at 200").click();
    h.run();
    assert!(h.state().maps.picked.is_some(), "the row still picks the map");
    // No marks, no label.
    change_map(&mut h, |m| m.comment.clear());
    assert!(h.query_by_label_contains("Map at 200:").is_none());
}

#[test]
fn review_clipped_paste_is_cancelled_when_properties_move_the_map() {
    let mut h = harness();
    define_three_rows(&mut h);
    let before = h.state().grid.image.data().to_vec();
    let (pid, map) = {
        let (p, _) = h.state().project.pack_list().next().unwrap();
        (p.pack_id.clone(), p.maps[0].clone())
    };
    let s = h.state_mut();
    crate::maps_ui::table_edit::paste(&map, &mut s.maps.windows[0], &mut s.grid, "300");
    h.run();
    h.run();
    assert!(h.state().maps.windows[0].pending.is_some());
    h.get_by_label("Properties…").click();
    h.run();
    h.run();
    h.state_mut().maps.form.as_mut().unwrap().address = "300".into();
    h.run();
    h.get_by_label("Save").click();
    h.run();
    h.run();
    assert_eq!(h.state().project.pack(&pid).unwrap().maps[0].address, 0x300);
    let depth = h.state().grid.changes.len();
    if h.query_by_label("Apply anyway").is_some() {
        h.get_by_label("Apply anyway").click();
        h.run();
        h.run();
    }
    let g = &h.state().grid;
    assert_eq!(g.image.data()[0x200], before[0x200], "old address was written");
    assert_eq!(g.image.data(), before);
    assert_eq!(g.changes.len(), depth, "stale paste must not enter undo history");
}

#[test]
fn clipped_entry_checks_the_target_operation_and_current_bytes_on_second_enter() {
    let mut grid = HexGrid::new(Image::new(vec![10; 16]));
    let mut m = MapDef::new("Edit", "e", 0, 2, 1, DataMode::U8);
    let mut win = MapWindow::new("pack", &m.map_id);
    win.entry = "300".into();
    apply_entry(&m, &mut win, &mut grid);
    m.address = 4;
    apply_entry(&m, &mut win, &mut grid);
    assert_eq!(grid.image.data(), &[10; 16]);
    apply_entry(&m, &mut win, &mut grid);
    win.entry = "301".into();
    apply_entry(&m, &mut win, &mut grid);
    assert_eq!(grid.changes.len(), 0, "a different input needs a new confirmation");
    apply_entry(&m, &mut win, &mut grid);
    win.cursor = (0, 1);
    apply_entry(&m, &mut win, &mut grid);
    assert_eq!(grid.changes.len(), 0);
    apply_entry(&m, &mut win, &mut grid);
    grid.commit(Proposal::bytes(&grid.image, 12, &[50], "unrelated edit").unwrap());
    apply_entry(&m, &mut win, &mut grid);
    assert_eq!(grid.changes.len(), 1);
    assert_eq!(grid.image.data()[5], 10);
    apply_entry(&m, &mut win, &mut grid);
    apply_entry(&m, &mut win, &mut grid);
    assert_eq!(grid.image.data()[5], 255);
    assert_eq!(grid.changes.len(), 2);
}

#[test]
fn a_held_paste_needs_the_same_image_permissions_and_selection() {
    let mut grid = HexGrid::new(Image::new(vec![1; 4]));
    let mut map = MapDef::new("Paste", "e", 0, 2, 1, DataMode::U8);
    let mut win = MapWindow::new("pack", &map.map_id);
    table_edit::paste(&map, &mut win, &mut grid, "300");
    grid = HexGrid::new(Image::new(vec![1; 4]));
    table_edit::accept_pending(&map, &mut win, &mut grid);
    assert_eq!(grid.changes.len(), 0);
    table_edit::paste(&map, &mut win, &mut grid, "300");
    map.read_only = true;
    table_edit::accept_pending(&map, &mut win, &mut grid);
    map.read_only = false;
    table_edit::paste(&map, &mut win, &mut grid, "300");
    win.cursor = (0, 1);
    table_edit::accept_pending(&map, &mut win, &mut grid);
    assert_eq!(grid.changes.len(), 0);
    table_edit::paste(&map, &mut win, &mut grid, "300");
    table_edit::accept_pending(&map, &mut win, &mut grid);
    assert_eq!(grid.image.data(), &[1, 255, 1, 1]);
    assert_eq!(grid.changes.len(), 1);
}

#[test]
fn paste_previews_shared_breakpoints_and_holes_then_undoes_all_writes() {
    let mut h = harness();
    let s = h.state_mut();
    let element = element_of(&s.project);
    let mut source = MapDef::new("Fuel", &element, 0x100, 2, 2, DataMode::U8);
    source.x_axis.source =
        maps::AxisSource::Memory { address: 0x20, storage: DataMode::U8, signed: false, factor: 1., offset: 0., formula: None };
    source.y_axis.source = maps::AxisSource::Fixed { values: vec![4., 3.] };
    let mut shared = MapDef::new("Pressure", &element, 0x200, 2, 2, DataMode::U8);
    shared.y_axis = source.x_axis.clone();
    let mut p = Pack::new("Primary", Origin::User);
    let id = p.pack_id.clone();
    p.maps = vec![source.clone(), shared];
    assert!(s.maps.change_packs(&mut s.project, "pack", vec![(id.clone(), Some(p))]));
    settle(s);
    s.maps.open_window(&id, &source.map_id);
    h.run();
    let before = h.state().grid.image.data().to_vec();
    let text = "\t32\t36\n4\t9\tX\n3\t\t7";
    h.event(egui::Event::Paste(text.into()));
    h.run();
    h.get_by_label("Primary · Pressure (Y axis)");
    h.get_by_label("Paste values only");
    assert_eq!(h.state().grid.image.data(), before);
    h.get_by_label("Paste values and axes").click();
    h.run();
    assert_eq!(&h.state().grid.image.data()[0x20..0x22], &[32, 36]);
    assert_eq!(&h.state().grid.image.data()[0x100..0x104], &[9, before[0x101], before[0x102], 7]);
    h.key_press_modifiers(egui::Modifiers::COMMAND, Key::Z);
    h.run();
    assert_eq!(h.state().grid.image.data(), before);
    h.event(egui::Event::Paste(text.replace("36", "33")));
    h.run();
    h.get_by_label("Paste with matching axes");
    h.key_press(Key::ArrowRight);
    h.run();
    assert!(h.state().maps.windows[0].paste_review.is_none());
    assert_eq!(h.state().grid.image.data(), before);
}

#[test]
fn resample_lists_only_axes_reading_changed_breakpoint_bytes_before_apply() {
    let mut h = harness();
    let s = h.state_mut();
    let element = element_of(&s.project);
    let axis = |address| maps::AxisSource::Memory { address, storage: DataMode::U8, signed: false, factor: 1., offset: 0., formula: None };
    let mut source = MapDef::new("Fuel", &element, 0x100, 4, 2, DataMode::U8);
    source.x_axis.source = axis(0x20);
    let mut shared = MapDef::new("Pressure", &element, 0x200, 2, 2, DataMode::U8);
    shared.x_axis.source = axis(0x20);
    shared.y_axis.source = axis(0x22);
    let mut p = Pack::new("Primary", Origin::User);
    let id = p.pack_id.clone();
    p.maps = vec![source.clone(), shared];
    assert!(s.maps.change_packs(&mut s.project, "pack", vec![(id.clone(), Some(p))]));
    settle(s);
    s.maps.open_window(&id, &source.map_id);
    h.run();
    let before = h.state().grid.image.data().to_vec();
    more(&mut h, "Resample…");
    h.state_mut().maps.windows[0].resample.as_mut().unwrap().x = "32 33 35 36".into();
    h.run();
    assert_eq!(h.get_all_by_label("Primary · Pressure (Y axis)").count(), 1);
    assert!(h.query_by_label("Primary · Pressure (X axis)").is_none());
    assert_eq!(h.state().grid.image.data(), before);
    h.get_by_label("Apply").click();
    h.run();
    assert_eq!(&h.state().grid.image.data()[0x20..0x24], &[32, 33, 35, 36]);
    h.key_press_modifiers(egui::Modifiers::COMMAND, Key::Z);
    h.run();
    assert_eq!(h.state().grid.image.data(), before);
}

#[test]
fn map_restore_keys_keep_the_marked_original_distinct_from_the_reference() {
    let mut h = harness();
    define_three_rows(&mut h);
    let len = h.state().grid.image.len();
    h.state_mut().grid.set_sources(&vec![80; len], vec![90; len], true);
    h.key_press_modifiers(egui::Modifiers::SHIFT, Key::F11);
    h.run();
    assert_eq!(h.state().grid.image.data()[0x200], 90);
    h.key_press(Key::F11);
    h.run();
    assert_eq!(h.state().grid.image.data()[0x200], 80);
    h.state_mut().grid.set_sources(&vec![80; len], vec![90; len], false);
    h.key_press_modifiers(egui::Modifiers::SHIFT, Key::F11);
    h.run();
    assert_eq!(h.state().grid.image.data()[0x200], 80);
    assert_eq!(h.state().grid.image.data()[0x201], 113);
}

#[test]
fn neighbour_repair_and_formula_fill_only_change_the_selected_cells() {
    let mut h = harness_seeded(|bytes| bytes[0x200..0x203].copy_from_slice(&[10, 99, 30]));
    define_three_rows(&mut h);
    h.state_mut().maps.windows[0].cursor = (0, 1);
    h.run();
    h.get_by_label("Interpolate").click();
    h.run();
    h.get_by_label("Linear along X").click();
    h.run();
    assert_eq!(&h.state().grid.image.data()[0x200..0x203], &[10, 20, 30]);
    let win = &mut h.state_mut().maps.windows[0];
    win.anchor = Some((0, 0));
    win.cursor = (1, 1);
    h.run();
    more(&mut h, "Fill selection…");
    h.get_by_label("Fill formula").click();
    h.run();
    h.get_by_label("Fill formula").type_text("X + Y");
    h.run();
    h.get_by_label("Preview fill").click();
    h.run();
    assert_eq!(&h.state().grid.image.data()[0x200..0x203], &[10, 20, 30]);
    h.get_by_label("Apply fill").click();
    h.run();
    assert_eq!(&h.state().grid.image.data()[0x200..0x203], &[0, 1, 30]);
    assert_eq!(&h.state().grid.image.data()[0x210..0x212], &[1, 2]);
    h.state_mut().grid.undo();
    assert_eq!(&h.state().grid.image.data()[0x200..0x203], &[10, 20, 30]);
}

#[test]
fn reciprocal_wizard_checks_the_inverse_before_acceptance() {
    struct S {
        fields: [String; 7],
        taken: Option<maps::Scaling>,
    }
    let mut h = egui_kittest::Harness::builder().with_size([500.0, 410.0]).build_ui_state(
        |ui, s: &mut S| {
            if let Some(scale) = crate::maps_ui::props::reciprocal_fields(ui, &mut s.fields, "rpm") {
                s.taken = Some(scale);
            }
        },
        S { fields: ["0", "55", "2", "30", "8", "15", "-2"].map(str::to_owned), taken: None },
    );
    h.run();
    h.get_by_label("Reciprocal from three points").click();
    h.run();
    assert!(h.query_by_label("Use reciprocal scale").is_none());
    h.state_mut().fields[6] = "18".into();
    h.run();
    assert!(h.query_by_label_contains("stored 18 → 10 rpm → 18").is_some());
    h.get_by_label("Use reciprocal scale").click();
    h.run();
    let scale = h.state().taken.as_ref().unwrap();
    assert_eq!((scale.factor, scale.pre_offset, scale.offset), (100., 2., 5.));
}

#[test]
fn revealing_strided_map_selects_only_real_cells_and_ignores_padding() {
    let mut h = harness();
    let s = h.state_mut();
    let mut pack = Pack::new("Interleaved", Origin::User);
    let mut map = MapDef::new("Strided", &element_of(&s.project), 0x200, 3, 1, DataMode::U8);
    map.cell_stride = 1;
    let (pid, mid) = (pack.pack_id.clone(), map.map_id.clone());
    pack.maps.push(map);
    assert!(s.maps.change_packs(&mut s.project, "new pack", vec![(pid.clone(), Some(pack))]));
    h.run();
    let s = h.state_mut();
    s.maps.reveal_map(&s.project, &pid, &mid, &mut s.grid);
    assert_eq!(s.grid.full_selection().ranges(&s.grid.layout()), vec![0x200..0x201, 0x202..0x203, 0x204..0x205]);
    assert!(s.grid.map_at(0x202).is_some());
    assert!(s.grid.map_at(0x201).is_none());
    assert_eq!(s.grid.map_band_at(0x203), None);
}

#[test]
fn surface_shape_cancel_commit_and_invalidation_preserve_the_review_target() {
    struct S {
        map: MapDef,
        grid: HexGrid,
        win: MapWindow,
    }
    let map = MapDef::new("Surface", "e", 0, 3, 3, DataMode::U8);
    let mut win = MapWindow::new("p", &map.map_id);
    win.anchor = Some((2, 2));
    let grid = HexGrid::new(Image::new(vec![100; 9]));
    let mut h = egui_kittest::Harness::builder().with_size([800.0, 500.0]).build_ui_state(
        |ui, s: &mut S| {
            views::edit_surface(ui, &s.map, &mut s.win, &mut s.grid, None);
        },
        S { map, grid, win },
    );
    h.run();
    h.get_by_label("Shape selection").click();
    h.run();
    h.get_by_label("Cancel shape");
    h.key_press(egui::Key::Escape);
    h.run();
    assert!(h.query_by_label("Cancel shape").is_none());
    assert_eq!(h.state().grid.image.changed_bytes(), 0);
    h.get_by_label("Shape selection").click();
    h.run();
    h.state_mut().win.cursor = (1, 1);
    h.run();
    assert!(h.query_by_label("Cancel shape").is_none());
    assert_eq!(h.state().grid.image.changed_bytes(), 0);
    h.state_mut().win.cursor = (0, 0);
    h.run();
    h.get_by_label("Shape selection").click();
    h.run();
    h.get_by_label("Lift").click();
    h.run();
    h.get_by_label("Lift").type_text("5");
    h.key_press(egui::Key::Enter);
    h.run();
    assert_eq!(h.state().grid.image.changed_bytes(), 0);
    h.get_by_label("Apply shape").click();
    h.run();
    assert_eq!(h.state().grid.image.data(), &[105; 9]);
    h.state_mut().grid.undo();
    assert_eq!(h.state().grid.image.changed_bytes(), 0);
}
#[test]
fn next_map_only_reuses_a_window_from_the_same_pack() {
    let mut h = harness();
    let (p, [_, table, curve]) = pack_of_three(&mut h);
    let s = h.state_mut();
    let mut b = Pack::new("Second", Origin::User);
    b.maps.push(s.project.pack(&p).unwrap().maps.iter().find(|m| m.map_id == curve).unwrap().clone());
    s.project.save_pack(b.clone()).unwrap();
    s.maps.open_window(&b.pack_id, &curve);
    s.maps.open_window(&p, &table);
    s.maps.windows[1].step = 1;
    h.run();
    let m = &h.state().maps;

    assert!(m.windows.iter().all(|w| w.map_id == curve));
    assert!(m.windows.iter().any(|w| w.pack_id == p && m.focus == Some(w.serial)));
    assert!(m.picked().is_some_and(|(a, c)| a == p && c == curve));
    h.run();
}
#[test]
fn one_paste_goes_only_to_the_focused_window_across_duplicate_ids() {
    let mut h = harness();
    let s = h.state_mut();
    let element = element_of(&s.project);
    let a = MapDef::new("A", &element, 0x100, 2, 2, DataMode::U8);
    let mut b = a.clone();
    b.name = "B".into();
    b.address = 0x200;
    for m in [a, b] {
        let mut p = Pack::new(&m.name, Origin::User);
        p.maps.push(m.clone());
        s.project.save_pack(p.clone()).unwrap();
        s.maps.open_window(&p.pack_id, &m.map_id);
    }
    h.run();
    let before = h.state().grid.image.data().to_vec();
    h.event(egui::Event::Paste("88".into()));
    h.run();
    let s = h.state_mut();
    assert_eq!(s.grid.image.data()[0x200], 88);
    assert_eq!(s.grid.image.data()[0x100], before[0x100]);
    assert_eq!(s.maps.agent_selection().unwrap()["pack"], s.maps.windows[1].pack_id);
    s.grid.undo();
    assert_eq!(s.grid.image.data(), before);
}

/// The shipped app gives each map a window of its own, where the wheel
/// shortcuts must work as they do in an embedded one.
#[test]
fn shift_wheel_and_alt_wheel_work_in_a_native_map_window() {
    use egui::{Event, Modifiers, RawInput};

    // egui's immediate renderer is thread-local and has no uninstall hook.
    std::thread::spawn(|| {
        let mut h = harness();
        let s = h.state_mut();
        let mut pack = Pack::new("Maps", Origin::User);
        let map = MapDef::new("Torque limit", &element_of(&s.project), 0x200, 16, 3, DataMode::U8);
        let (pid, mid) = (pack.pack_id.clone(), map.map_id.clone());
        pack.maps.push(map);
        s.project.save_pack(pack).unwrap();
        s.maps.open_window(&pid, &mid);

        let ctx = egui::Context::default();
        crate::theme::apply(&ctx);
        ctx.set_embed_viewports(false);
        egui::Context::set_immediate_viewport_renderer(|ctx, child| {
            let mut input = ctx.input(|i| i.raw.clone());
            input.viewport_id = child.ids.this;
            input.screen_rect = Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(900., 600.)));
            input.viewports.entry(child.ids.this).or_default().parent = Some(child.ids.parent);
            input.focused = true;
            let mut out = ctx.run_ui(input, child.viewport_ui_cb);
            out.textures_delta.clear();
        });
        let frame = |s: &mut State, events| {
            let input = RawInput { events, ..Default::default() };
            let mut out = ctx.run_ui(input, |ui| s.maps.windows(ui.ctx(), Some(&mut s.project), &mut s.grid));
            out.textures_delta.clear();
        };
        let wheel = |s: &mut State, notches: f32, modifiers: Modifiers| {
            frame(s, vec![Event::PointerMoved(Pos2::new(450.0, 300.0))]);
            frame(
                s,
                vec![Event::MouseWheel {
                    unit: egui::MouseWheelUnit::Line,
                    delta: Vec2::new(0.0, notches),
                    phase: egui::TouchPhase::Move,
                    source: egui::MouseWheelSource::Unknown,
                    modifiers,
                }],
            );
            frame(s, Vec::new());
        };
        frame(s, Vec::new());
        frame(s, Vec::new());
        assert!(s.maps.windows[0].native.is_some(), "map has its own viewport");
        let before = s.grid.image.data()[0x200];
        wheel(s, 1.0, Modifiers::SHIFT);
        assert_eq!(s.grid.image.data()[0x200], before + 1, "a notch up is a step up");
        wheel(s, 2.0, Modifiers::ALT);
        assert!(s.maps.windows[0].zoom > 1.15, "Alt+wheel up is larger text");
        assert_eq!(s.maps.window_pos, None, "a window's own coordinates are no screen position");
    })
    .join()
    .unwrap();
}

#[test]
fn confirming_a_cell_without_typing_leaves_its_bytes() {
    let mut grid = HexGrid::new(Image::new(vec![6; 8]));
    let mut map = MapDef::new("m", "e", 0, 4, 1, DataMode::U8);
    (map.factor, map.precision) = (0.25, Some(0));
    let mut win = MapWindow::new("p", &map.map_id);
    // What a double-click fills in: 6 is 1.5, shown as "2".
    win.entry = map.format_value(6);
    apply_entry(&map, &mut win, &mut grid);
    assert_eq!(grid.image.data(), [6; 8]);
    assert!(!grid.changes.can_undo(), "no edit was made");
}

/// Apply `text` to the cells of a one-row map, with the cursor on the first, and give the bytes afterwards.
fn entered(map: &MapDef, bytes: &[u8], text: &str) -> Vec<u8> {
    let mut grid = HexGrid::new(Image::new(bytes.to_vec()));
    let mut win = MapWindow::new("p", &map.map_id);
    win.cursor = (0, 0);
    win.entry = text.into();
    apply_entry(map, &mut win, &mut grid);
    grid.image.data().to_vec()
}

fn quarters(columns: u32) -> MapDef {
    let mut map = MapDef::new("m", "e", 0, columns, 1, DataMode::U8);
    (map.factor, map.precision) = (0.25, Some(0));
    map
}

#[test]
fn a_shown_value_typed_back_keeps_the_bytes() {
    let one = |storage| MapDef::new("m", "e", 0, 1, 1, storage);
    let mut reciprocal = one(DataMode::U16HiLo);
    (reciprocal.factor, reciprocal.reciprocal) = (1000.0, true);
    let mut wide = one(DataMode::U32HiLo);
    wide.factor = 2.0;
    let table: [(MapDef, &[u8], &str); 4] = [
        (reciprocal, &[0x75, 0x30], "0.033"),
        (quarters(1), &[6], "2"),
        (wide, &[0xB2, 0xD0, 0x5E, 0x01], "6.00e9"),
        // The largest cell shows a number past what it can hold.
        (quarters(1), &[255], "64"),
    ];
    for (map, bytes, shown) in table {
        let raw = map.raw_at(&Image::new(bytes.to_vec()), 0, 0).unwrap();
        assert_eq!(map.format_value(raw), shown);
        assert_eq!(entered(&map, bytes, shown), bytes, "{shown}");
        assert_eq!(entered(&map, bytes, &format!(" {shown} ")), bytes, "{shown}");
    }
}

#[test]
fn a_number_written_differently_from_the_shown_text_is_stored_exactly() {
    assert_eq!(entered(&quarters(1), &[6], "2.0"), [8], "the cell shows 2 and holds 1.5");
}
