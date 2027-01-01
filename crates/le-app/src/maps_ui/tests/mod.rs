use super::import_ui::{definition_text, write_definition};
use super::table_edit::apply_axis_value;
use super::*;
use egui_kittest::kittest::Queryable;
use le_core::{DataMode, Image, maps};

mod batch;
mod check_next;
mod checkpoint;
mod converters;
mod copied_properties;
mod description;
mod favourites;
mod join_dialog;
mod joined;
mod joined_clipboard;
mod keep_in_step;
mod key_input;
mod map_drag;
mod naming_rules;
mod ols;
mod personal_pack;
mod preview;
mod resize;
mod run_of_maps;
mod selection_look;
mod sorting;
mod surface_view;
mod symbols_and_manager;
mod transpose;
mod units;
mod value_colours;
mod value_editing;
mod values_csv;
mod window_edit;

#[test]
fn table_edits_cannot_change_another_maps_breakpoints_without_axis_review() {
    let mut h = harness_seeded(|bytes| bytes[0x100..0x103].copy_from_slice(&[10, 20, 40]));
    let s = h.state_mut();
    let element = element_of(&s.project);
    let values = MapDef::new("Values", &element, 0x100, 3, 1, DataMode::U8);
    let mut table = Pack::new("Table", Origin::User);
    table.maps.push(values.clone());
    s.project.save_pack(table.clone()).unwrap();
    s.maps.open_window(&table.pack_id, &values.map_id);
    h.run();

    // A sibling adds a definition after the table opens. Protect axes even in a hidden pack.
    let s = h.state_mut();
    let mut boost = MapDef::new("Boost", &element, 0x200, 2, 2, DataMode::U8);
    boost.x_axis.source =
        maps::AxisSource::Memory { address: 0x100, storage: DataMode::U8, signed: false, factor: 1., offset: 0., formula: None };
    let mut other = Pack::new("Reference", Origin::User);
    other.maps.push(boost.clone());
    s.project.save_pack(other.clone()).unwrap();
    s.project.set_pack_enabled(&other.pack_id, false).unwrap();
    h.run();
    let s = h.state_mut();
    let win = &mut s.maps.windows[0];
    table_edit::paste(&values, win, &mut s.grid, "30");
    assert!(win.note.as_deref().is_some_and(|n| n.contains("Reference · Boost (X axis)") && n.contains("review")), "{:?}", win.note);
    win.note = None;
    table_edit::run(&values, win, &mut s.grid, Op::Step(1));
    assert!(win.note.as_deref().is_some_and(|n| n.contains("Boost")));
    table_edit::paste(&values, win, &mut s.grid, "30\t20\t50");
    assert_eq!(&s.grid.image.data()[0x100..0x103], &[10, 20, 40], "refuse the entire mixed paste");
    assert!(!s.grid.changes.can_undo());

    // Unchanged axis bytes are safe, and an intentional breakpoint edit remains possible.
    table_edit::paste(&values, win, &mut s.grid, "10\t20\t50");
    assert_eq!(&s.grid.image.data()[0x100..0x103], &[10, 20, 50]);
    let mut axis_win = MapWindow::new(&other.pack_id, &boost.map_id);
    table_edit::start_axis_edit(&boost, &mut axis_win, &s.grid, &[("Reference", &boost)], maps::AxisDir::X, 0);
    let edit = axis_win.axis_edit.as_mut().unwrap();
    edit.text = "15".into();
    apply_axis_value(&boost, edit, &mut s.grid).unwrap();
    assert_eq!(boost.axis_values(maps::AxisDir::X, &s.grid.image), [15., 20.]);
}

#[cfg(feature = "render-tests")]
#[test]
fn render_map_dialogs() {
    let Some(out) = std::env::var_os("LT_RENDER_DIR").map(std::path::PathBuf::from) else { return };
    let mut h = harness();
    let s = h.state_mut();
    s.grid.sel.add_cells(vec![0x200..0x230]);
    s.maps.define_from(&s.grid, Some(&s.project));
    h.run();
    h.run();
    h.render().unwrap().save(out.join("define-map.png")).unwrap();
    h.key_press(Key::Escape);
    h.run();
    let s = h.state_mut();
    let path = write_native(&s.dir);
    review_native(&mut s.maps, &s.project, &path);
    h.run();
    h.run();
    h.render().unwrap().save(out.join("import-map-list.png")).unwrap();
}

#[test]
fn filter_words() {
    let mut m = MapDef::new("Boost target", "e", 0x4000, 16, 12, DataMode::U16HiLo);
    m.unit = "mbar".into();
    assert!(matches_filter(&m, "boost"));
    assert!(matches_filter(&m, "16x12 table"));
    assert!(matches_filter(&m, "0x4010") && matches_filter(&m, "$4000"));
    assert!(!matches_filter(&m, "0x4180"), "past its end");
    assert!(!matches_filter(&m, "-boost"));
    assert!(matches_filter(&m, "mbar -lambda"));
    assert!(!matches_filter(&m, "curve"));
    m.folder = "Boost/Targets".into();
    assert!(matches_filter(&m, "folder:targets"));
    m.symbol = "LDRXN".into();
    assert!(matches_filter(&m, "ldrxn"));
}

#[test]
fn filter_words_for_the_id_or_the_name_alone() {
    let mut m = MapDef::new("Boost target", "e", 0x4000, 16, 12, DataMode::U16HiLo);
    m.symbol = "KFLDRL".into();
    m.description = "limit".into();
    // A plain word looks at both.
    assert!(matches_filter(&m, "kfld") && matches_filter(&m, "boost"));
    assert!(matches_filter(&m, "id:kfld") && matches_filter(&m, "ID:KFLD"));
    assert!(!matches_filter(&m, "id:boost"), "the name is not the ID");
    assert!(!matches_filter(&m, "id:limit"), "nor is the description");
    assert!(matches_filter(&m, "name:boost"));
    assert!(!matches_filter(&m, "name:kfld"), "the ID is not the name");
    assert!(matches_filter(&m, "-id:boost -name:kfld"));
    assert!(!matches_filter(&m, "-id:kfld"));
    assert!(matches_filter(&m, "name:target id:ldr limit"), "every word, each where it says");
    // Nothing typed after the colon yet: as folder:, it hides nothing.
    assert!(matches_filter(&m, "id:") && matches_filter(&m, "name:"));
    m.symbol.clear();
    assert!(!matches_filter(&m, "id:kfld"), "a map without an ID");
}

#[test]
fn entry_ops() {
    assert!(matches!(entry_op(EntryOp::Set, "12,5"), Ok(Op::Set(v)) if v == 12.5));
    assert!(matches!(entry_op(EntryOp::Multiply, "1.1"), Ok(Op::Percent(p)) if (p - 10.0).abs() < 1e-9));
    assert!(entry_op(EntryOp::Add, "abc").is_err());
}

// --- driven through the UI, with a real project on disk ----------------------

struct State {
    grid: HexGrid,
    maps: MapsUi,
    prefs: MapPreferences,
    project: Project,
    dir: std::path::PathBuf,
}

impl Drop for State {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn harness() -> egui_kittest::Harness<'static, State> {
    harness_seeded(|_| {})
}

fn harness_seeded(seed: impl FnOnce(&mut [u8])) -> egui_kittest::Harness<'static, State> {
    let dir = std::env::temp_dir().join(format!("lt-maps-ui-{}", maps::new_id()));
    std::fs::create_dir_all(&dir).unwrap();
    let mut bytes: Vec<u8> = (0..4096u32).map(|i| (i % 200) as u8).collect();
    seed(&mut bytes);
    let project = Project::create(&dir.join("M.ltproj"), "M", bytes.clone()).unwrap();
    let state = State { grid: HexGrid::new(Image::new(bytes)), maps: MapsUi::new(), prefs: MapPreferences::default(), project, dir };
    let mut h = egui_kittest::Harness::builder().with_size([1200.0, 800.0]).with_context_setup(crate::theme::apply).build_ui_state(
        |ui, s: &mut State| {
            // The desktop supplies this from command availability before painting the grid.
            s.grid.can_edit_maps = s.project.is_writable();
            s.maps.list_panel(ui, Some(&mut s.project), &mut s.grid, &mut s.prefs, |_| {});
            egui::CentralPanel::default().show(ui, |ui| crate::plot::show_linked(ui, &mut s.grid, None));
            s.maps.windows(ui.ctx(), Some(&mut s.project), &mut s.grid);
            s.grid.submit_edits(Some(&mut s.project), &mut s.maps).unwrap();
        },
        state,
    );
    crate::tests::settled(&mut h);
    h
}

/// The single-file importer creates one element. Build a second memory in
/// the fixture with the same bytes and offsets but its own identity.
pub(crate) fn two_elements(path: &std::path::Path, bytes: &[u8]) -> Project {
    use le_core::project::{MANIFEST, VERSIONS};
    let project = Project::create(path, "Two memories", bytes.to_vec()).unwrap();
    let mut manifest = project.manifest().clone();
    let mut versions = project.versions().clone();
    drop(project);
    let mut second = manifest.elements[0].clone();
    second.element_id = "second".into();
    second.name = "EEPROM".into();
    second.regions[0].region_id = maps::new_id();
    let elements = &mut versions.versions[0].elements;
    elements.insert(second.element_id.clone(), elements[&manifest.elements[0].element_id].clone());
    manifest.elements.push(second);
    std::fs::write(path.join("elements/second.bin"), bytes).unwrap();
    std::fs::write(path.join(VERSIONS), serde_json::to_vec(&versions).unwrap()).unwrap();
    std::fs::write(path.join(MANIFEST), serde_json::to_vec(&manifest).unwrap()).unwrap();
    Project::open(path).unwrap()
}

#[test]
fn other_elements_maps_are_absent_from_the_grid_list_summary_and_navigation() {
    let mut h = harness();
    let s = h.state_mut();
    s.project = two_elements(&s.dir.join("mixed.ltproj"), s.grid.image.data());
    let element = element_of(&s.project);
    let mut pack = Pack::new("Mixed", Origin::User);
    let a = MapDef::new("First table", &element, 0x100, 4, 2, DataMode::U8);
    let mut foreign = MapDef::new("Foreign table", "second", 0x200, 4, 2, DataMode::U8);
    foreign.potential = true;
    let b = MapDef::new("Last table", &element, 0x300, 4, 2, DataMode::U8);
    pack.maps = vec![a.clone(), foreign.clone(), b.clone()];
    let id = pack.pack_id.clone();
    assert_eq!(neighbour(&pack.maps, 0, 1), Some(&b));
    assert_eq!(neighbour(&pack.maps, 2, -1), Some(&a));
    assert!(s.maps.change_packs(&mut s.project, "new pack", vec![(id.clone(), Some(pack))]));
    s.maps.summary_open = true;
    h.run();
    h.run();
    assert!(h.query_by_label_contains("Foreign table").is_none());
    assert!(h.get_all_by_label("First table").count() >= 2, "list and item summary");
    let s = h.state_mut();
    assert_eq!(s.grid.map_labels.iter().map(|l| l.range.start).collect::<Vec<_>>(), [0x100, 0x300]);
    assert!(s.grid.potential_bands.is_empty());
    assert!(s.grid.map_bands.iter().all(|(r, _)| !r.contains(&0x200)));
    let selection = s.grid.selection();
    s.maps.reveal_map(&s.project, &id, &foreign.map_id, &mut s.grid);
    s.maps.properties(&s.project, &id, &foreign.map_id);
    assert_eq!(s.grid.selection(), selection);
    assert!(s.maps.windows.is_empty() && s.maps.form.is_none() && s.maps.picked().is_none());
    s.maps.open_window(&id, &foreign.map_id);
    h.run();
    assert!(h.state().maps.windows.is_empty());
    assert!(h.state().maps.problem.as_deref().is_some_and(|e| e.contains("another element")));
}

#[test]
fn bookmarks_are_loaded_for_the_visible_element_and_preserve_other_slots() {
    use le_core::project::Bookmark;
    let dir = crate::services::extensions::tests::TempDir::new("bookmarks");
    let path = dir.0.join("multi.ltproj");
    let mut project = two_elements(&path, &[0; 64]);
    let first = element_of(&project);
    let foreign = Bookmark::in_file(3, "second", 14);
    project.set_bookmarks(vec![Bookmark::in_file(1, &first, 8), foreign.clone()]).unwrap();
    let mut app = crate::tests::app(&egui::Context::default());
    app.project = Some(project);
    app.reload_image();
    assert_eq!(app.grid.bookmarks.get(1), Some(8));
    assert_eq!(app.grid.bookmarks.get(3), None);
    app.grid.bookmarks.toggle(1, 8);
    app.grid.bookmarks.toggle(2, 10);
    app.save_bookmarks();
    let kept = Bookmark::in_file(2, &first, 10);
    assert_eq!(Project::open_read_only(&path).unwrap().bookmarks(), &[kept.clone(), foreign]);
    // An explicit assignment to the same slot replaces the foreign mark.
    app.grid.bookmarks.toggle(3, 18);
    app.save_bookmarks();
    assert_eq!(Project::open_read_only(&path).unwrap().bookmarks(), &[kept, Bookmark::in_file(3, &first, 18)]);
}

/// The dialog can take as many frames as the harness allows by itself; a background
/// answer arriving on a slow PC is then one too many, so these wait it out.
fn define_three_rows(h: &mut egui_kittest::Harness<'static, State>) {
    let s = h.state_mut();
    s.grid.sel.add_cells(vec![0x200..0x230]);
    let (grid, project) = (&s.grid, &s.project);
    s.maps.define_from(grid, Some(project));
    crate::tests::settled(h);
    h.key_press(Key::Enter);
    crate::tests::settled(h);
    crate::tests::settled(h);
}

#[test]
fn unfinished_entry_needs_review_when_another_editor_moves_the_map() {
    let mut h = harness();
    define_three_rows(&mut h);
    h.key_press(Key::ArrowDown);
    h.run();
    h.input_mut().events.push(egui::Event::Text("123".into()));
    h.step();
    h.run();
    let s = h.state_mut();
    let mut expected = s.grid.image.data().to_vec();
    let mut pack = s.project.pack_list().next().unwrap().0.clone();
    pack.maps[0].address = 0x300;
    s.project.save_pack(pack).unwrap();
    s.maps.shared_packs_changed(&s.project);
    h.run();
    h.key_press(Key::Enter);
    h.run();
    assert_eq!(h.state().maps.windows[0].entry, "123");
    assert_eq!(h.state().grid.image.data(), &expected);
    assert_eq!(h.state().project.working(0).unwrap(), &expected);
    assert!(h.query_by_label_contains("Entered for 0x210").is_some());
    assert!(h.query_by_label_contains("Now 0x310").is_some());
    h.get_by_label("Use current selection").click();
    h.run();
    assert_eq!(h.state().grid.image.data(), &expected, "review must not write");
    h.key_press(Key::Enter);
    h.run();
    expected[0x310] = 123;
    assert_eq!(h.state().project.working(0).unwrap(), &expected);
    assert!(h.state().maps.windows[0].entry_target.is_none());
}

#[test]
fn unfinished_entry_in_the_field_keeps_its_conversion_until_discarded() {
    let mut h = harness();
    define_three_rows(&mut h);
    h.get_by_label("Map entry").focus();
    h.run();
    h.event(egui::Event::Text("12".into()));
    h.run();
    let s = h.state_mut();
    let mut expected = s.grid.image.data().to_vec();
    let mut pack = s.project.pack_list().next().unwrap().0.clone();
    pack.maps[0].factor = 2.0;
    s.project.save_pack(pack).unwrap();
    s.maps.shared_packs_changed(&s.project);
    h.run();
    // Typing one more digit in the field must not silently accept the new factor.
    h.event(egui::Event::Text("0".into()));
    h.run();
    h.key_press(Key::Enter);
    h.run();
    assert_eq!(h.state().maps.windows[0].entry, "120");
    assert_eq!(h.state().project.working(0).unwrap(), &expected);
    h.get_by_label("Discard entry").click();
    h.run();
    assert!(h.state().maps.windows[0].entry.is_empty());
    h.event(egui::Event::Text("120".into()));
    h.run();
    h.key_press(Key::Enter);
    h.run();
    expected[0x200] = 60;
    assert_eq!(h.state().project.working(0).unwrap(), &expected);
}

#[test]
fn unfinished_entry_checks_the_whole_selection_but_allows_unrelated_pack_edits() {
    let mut h = harness();
    define_three_rows(&mut h);
    h.event(egui::Event::Text("87".into()));
    h.run();
    let s = h.state_mut();
    let mut expected = s.grid.image.data().to_vec();
    let mut pack = s.project.pack_list().next().unwrap().0.clone();
    pack.name.push_str(" renamed");
    s.project.save_pack(pack).unwrap();
    s.maps.shared_packs_changed(&s.project);
    h.run();
    assert!(h.query_by_label("Use current selection").is_none());
    h.state_mut().maps.windows[0].anchor = Some((0, 1));
    h.run();
    h.key_press(Key::Enter);
    h.run();
    assert_eq!(h.state().project.working(0).unwrap(), &expected);
    h.get_by_label("Use current selection").click();
    h.run();
    h.key_press(Key::Enter);
    h.run();
    expected[0x200..0x202].fill(87);
    assert_eq!(h.state().project.working(0).unwrap(), &expected);
}

#[test]
fn unfinished_entry_cannot_follow_a_remapped_value_name() {
    let mut grid = HexGrid::new(Image::new(vec![0; 4]));
    let mut pack = Pack::new("Modes", Origin::User);
    let mut map = MapDef::new("Mode", "e", 0, 1, 1, DataMode::U8);
    map.value_table = Some("modes".into());
    pack.value_tables
        .push(maps::ValueTable { entries: vec![maps::ValueEntry::new(1, None, "Active")], ..maps::ValueTable::new("modes", "Modes") });
    let mut win = MapWindow::new(&pack.pack_id, &map.map_id);
    win.entry = "Active".into();
    win.bind_entry(&pack.with_table(&map), &grid);
    pack.value_tables[0].entries[0].from = 2;
    let changed = pack.with_table(&map);
    assert_eq!(changed.raw_for_text(&win.entry), Some(2));
    apply_entry(&changed, &mut win, &mut grid);
    assert_eq!(grid.image.data(), &[0; 4]);
    assert_eq!(win.entry, "Active");
}

#[test]
fn unfinished_entry_survives_a_scale_switch_for_review() {
    let mut h = harness();
    define_three_rows(&mut h);
    h.event(egui::Event::Text("87".into()));
    h.run();
    let before = h.state().grid.image.data().to_vec();
    h.get_by_label("Scale").click();
    h.run();
    h.get_by_label("Raw").click();
    h.run();
    assert_eq!(h.state().maps.windows[0].entry, "87");
    assert!(h.query_by_label("Use current selection").is_some());
    h.key_press(Key::Enter);
    h.run();
    assert_eq!(h.state().project.working(0).unwrap(), &before);
}

#[test]
fn grouped_table_input_keeps_the_operation_and_all_characters_until_enter() {
    for (parts, op, text, expected) in [
        (&["123"][..], EntryOp::Set, "123", 123),
        (&["1", "2", "3"], EntryOp::Set, "123", 123),
        (&["%10"], EntryOp::Percent, "10", 110),
        (&["%", "-", "1", "0"], EntryOp::Percent, "-10", 90),
        (&["*", "1,25"], EntryOp::Multiply, "1,25", 125),
        (&["-", "12"], EntryOp::Set, "-12", 244),
        (&["=+12"], EntryOp::Set, "+12", 12),
        (&["l20..80"], EntryOp::Limit, "20..80", 80),
    ] {
        let mut h = harness_seeded(|bytes| bytes[0x210] = 100);
        define_three_rows(&mut h);
        let s = h.state_mut();
        let mut pack = s.project.pack_list().next().unwrap().0.clone();
        pack.maps[0].unit = "Nm".into();
        pack.maps[0].signed = text == "-12";
        s.project.save_pack(pack).unwrap();
        s.maps.generation += 1;
        h.key_press(Key::ArrowDown);
        h.run();
        let before = h.state().grid.image.data().to_vec();
        // Harness::event gives each queued event its own frame. Send them together.
        h.input_mut().events.extend(parts.iter().map(|part| egui::Event::Text((*part).into())));
        h.step();
        h.run();
        let win = &h.state().maps.windows[0];
        assert_eq!((win.op, win.entry.as_str()), (op, text), "{parts:?}");
        assert_eq!(h.state().grid.image.data(), &before, "no early step for {parts:?}");
        h.key_press(Key::Enter);
        h.run();
        let mut after = before.clone();
        after[0x210] = expected;
        assert_eq!(h.state().project.working(0).unwrap(), &after, "{parts:?}");
        h.key_press_modifiers(egui::Modifiers::COMMAND, Key::Z);
        h.run();
        assert_eq!(h.state().project.working(0).unwrap(), &before);
    }
}

#[test]
fn table_entry_accepts_digits_and_enter_in_adjacent_frames_without_replaying_text() {
    let mut h = harness();
    define_three_rows(&mut h);
    h.input_mut().events.push(egui::Event::Text("7".into()));
    h.key_press(Key::Enter);
    h.run();
    assert_eq!(h.state().grid.image.data()[0x200], 7);
    h.input_mut().events.push(egui::Event::Text("12".into()));
    h.step();
    h.input_mut().events.push(egui::Event::Text("3".into()));
    h.key_press(Key::Enter);
    h.run();
    assert_eq!(h.state().grid.image.data()[0x200], 123);
    h.event(egui::Event::Text("-".into()));
    h.run();
    assert_eq!(h.state().project.working(0).unwrap()[0x200], 122, "a lone minus still steps");
}

#[test]
fn dragging_a_maps_end_makes_it_longer_in_whole_rows() {
    let mut h = harness();
    define_three_rows(&mut h); // 16 × 3 at 0x200, 8-bit
    h.key_press(Key::Escape);
    h.run();
    h.state_mut().maps.windows.clear();
    h.state_mut().grid.keys_elsewhere = false;
    h.state_mut().grid.clear_selection();
    h.run();
    // Right-click the map, choose Drag end.
    h.state_mut().grid.scroll_to_offset(0x1F0);
    h.run();
    let p = h.state().grid.cell_center(0x210).expect("in view");
    let (b, m) = (egui::PointerButton::Secondary, egui::Modifiers::NONE);
    h.event(egui::Event::PointerMoved(p));
    h.run();
    h.event(egui::Event::PointerButton { pos: p, button: b, pressed: true, modifiers: m });
    h.run();
    h.event(egui::Event::PointerButton { pos: p, button: b, pressed: false, modifiers: m });
    h.run();
    h.get_by_label("Drag end").click();
    h.run();
    assert!(h.state().grid.edge_drag.is_some());
    // Move over a cell two rows past the end, part-way along: the end snaps to whole rows.
    let to = h.state().grid.cell_center(0x254).expect("in view");
    h.event(egui::Event::PointerMoved(to));
    h.run();
    assert_eq!(h.state().grid.edge_drag.as_ref().unwrap().proposed, 0x200..0x250);
    assert_eq!(h.state().grid.map_preview, Some((0x200..0x250, 16)));
    h.event(egui::Event::PointerButton { pos: to, button: egui::PointerButton::Primary, pressed: true, modifiers: m });
    h.run();
    h.event(egui::Event::PointerButton { pos: to, button: egui::PointerButton::Primary, pressed: false, modifiers: m });
    h.run();
    let req = h.state_mut().grid.request.take();
    assert_eq!(req, Some(crate::grid::Request::MapResize { from: 0x200, start: 0x200, end: 0x250 }));
    {
        let s = h.state_mut();
        let l = s.grid.map_at(0x200).cloned().unwrap();
        s.maps.resize_map(&mut s.project, &l.pack_id, &l.map_id, 0x200, 0x250);
    }
    h.run();
    let m = &h.state().project.pack_list().next().unwrap().0.maps[0];
    assert_eq!((m.columns, m.rows, m.address), (16, 5, 0x200));
    // Esc leaves a drag without changing anything.
    let mut d = crate::grid::EdgeDrag { start: true, from: 0x200..0x250, step: 16, proposed: 0x200..0x250 };
    d.follow(0x1E5, 1);
    assert_eq!(d.proposed, 0x1E0..0x250, "the start moves in whole rows, taking in the row under the mouse");
    d.follow(0x260, 1);
    assert_eq!(d.proposed, 0x240..0x250, "never shorter than one row");
}

/// What `main.rs` does each frame: saved definition changes join the history,
/// and what undo or redo put back is saved.
fn settle(s: &mut State) {
    for (label, changes, order) in s.maps.undo_steps.drain(..) {
        s.grid.changes.record_definitions(label, changes, order);
    }
    s.grid.submit_edits(Some(&mut s.project), &mut s.maps).unwrap();
}

fn sizes(s: &State) -> Vec<(u32, u32, u64)> {
    s.project.pack_list().flat_map(|(p, _)| p.maps.iter().map(|m| (m.columns, m.rows, m.address))).collect()
}

#[test]
fn map_definition_changes_undo_and_redo_with_the_bytes() {
    let mut h = harness();
    define_three_rows(&mut h); // 16 × 3 at 0x200
    h.key_press(Key::Escape);
    h.run();
    let s = h.state_mut();
    settle(s);
    assert!(s.grid.changes.undo_label().is_some_and(|l| l.starts_with("define")), "{:?}", s.grid.changes.undo_label());
    let l = s.grid.map_at(0x200).cloned().unwrap();
    s.maps.resize_map(&mut s.project, &l.pack_id, &l.map_id, 0x200, 0x250);
    settle(s);
    assert_eq!(sizes(s), vec![(16, 5, 0x200)]);
    assert!(s.grid.changes.undo_label().is_some_and(|l| l.starts_with("resize")));
    s.grid.undo();
    settle(s);
    assert_eq!(sizes(s), vec![(16, 3, 0x200)], "undo puts the old size back");
    s.grid.redo();
    settle(s);
    assert_eq!(sizes(s), vec![(16, 5, 0x200)], "redo the new one");
    // Undo the resize and the definition: the map, and the pack made for it, go.
    s.grid.undo();
    s.grid.undo();
    settle(s);
    assert!(sizes(s).is_empty());
    assert!(s.maps.windows.is_empty(), "its window closed with it");
    // And the definition comes back on redo, saved to disk.
    s.grid.redo();
    settle(s);
    assert_eq!(sizes(s), vec![(16, 3, 0x200)]);
    let reopened = Project::open(s.project.root()).unwrap();
    assert_eq!(reopened.pack_list().count(), 1);
}

#[test]
fn the_list_makes_packs_and_folders_and_moves_maps_with_undo() {
    let mut h = harness();
    define_three_rows(&mut h);
    h.key_press(Key::Escape);
    h.run();
    settle(h.state_mut());
    h.state_mut().maps.windows.clear();
    h.run();
    // A new pack opens with its name ready to type over.
    h.get_by_label("Add to maps").click();
    h.run();
    h.get_by_label("New map set").click();
    h.run();
    settle(h.state_mut());
    assert_eq!(h.state().project.pack_list().count(), 2);
    assert!(h.state().maps.renaming.is_some());
    {
        let s = h.state_mut();
        s.maps.renaming.as_mut().unwrap().text = "Spark".into();
        let p = &mut s.project;
        s.maps.list_action(ListAction::CommitRename, p, &mut s.grid);
        settle(s);
    }
    let names = |s: &State| s.project.pack_list().map(|(p, _)| p.name.clone()).collect::<Vec<_>>();
    assert!(names(h.state()).contains(&"Spark".to_string()));
    let spark = h.state().project.pack_list().find(|(p, _)| p.name == "Spark").unwrap().0.pack_id.clone();
    let mine = h.state().project.pack_list().find(|(p, _)| p.name != "Spark").unwrap().0.clone();
    {
        let s = h.state_mut();
        let p = &mut s.project;
        s.maps.list_action(ListAction::NewFolder(spark.clone(), String::new()), p, &mut s.grid);
        s.maps.renaming = None;
        let p = &mut s.project;
        s.maps.list_action(
            ListAction::Move {
                from: mine.pack_id.clone(),
                map: mine.maps[0].map_id.clone(),
                to: spark.clone(),
                folder: "New folder".into(),
            },
            p,
            &mut s.grid,
        );
        settle(s);
    }
    h.run();
    let spark_pack = h.state().project.pack(&spark).unwrap().clone();
    assert_eq!(spark_pack.maps.len(), 1);
    assert_eq!(spark_pack.maps[0].folder, "New folder");
    assert!(h.state().project.pack(&mine.pack_id).unwrap().maps.is_empty());
    // The tree draws it in its folder.
    h.get_by_label("New folder");
    h.get_by_label(&mine.maps[0].name);
    // Undo the move: the map is back where it was.
    let s = h.state_mut();
    assert!(s.grid.changes.undo_label().is_some_and(|l| l.starts_with("move")));
    s.grid.undo();
    settle(s);
    assert_eq!(s.project.pack(&mine.pack_id).unwrap().maps.len(), 1);
    assert!(s.project.pack(&spark).unwrap().maps.is_empty());
    // Delete the new pack, then undo brings it back.
    s.maps.change_packs(&mut s.project, "delete pack", vec![(spark.clone(), None)]);
    settle(s);
    assert!(s.project.pack(&spark).is_none());
    s.grid.undo();
    settle(s);
    assert_eq!(s.project.pack(&spark).map(|p| p.name.as_str()), Some("Spark"));
}

#[test]
fn a_move_and_its_undo_and_redo_refuse_conflicts_without_saving_only_one_pack() {
    let mut h = harness();
    let s = h.state_mut();
    let mut source = Pack::new("Source", Origin::User);
    let dest = Pack::new("Destination", Origin::User);
    let map = MapDef::new("Map", &element_of(&s.project), 16, 2, 2, DataMode::U8);
    let action =
        || ListAction::Move { from: source.pack_id.clone(), map: map.map_id.clone(), to: dest.pack_id.clone(), folder: String::new() };
    source.maps.push(map.clone());
    s.project.save_pack(source.clone()).unwrap();
    s.project.save_pack(dest.clone()).unwrap();
    let root = s.project.root().to_owned();
    let file = |id: &str| root.join(format!("packs/{id}.json"));
    let counts = || {
        let saved = Project::open_read_only(&root).unwrap();
        (saved.pack(&source.pack_id).unwrap().maps.len(), saved.pack(&dest.pack_id).unwrap().maps.len())
    };
    let conflict = |id: &str| {
        let bytes = std::fs::read(file(id)).unwrap();
        let mut changed = bytes.clone();
        changed.push(b' ');
        std::fs::write(file(id), changed).unwrap();
        bytes
    };

    let saved = conflict(&dest.pack_id);
    s.maps.list_action(action(), &mut s.project, &mut s.grid);
    assert_eq!(counts(), (1, 0));
    assert!(s.maps.problem.is_some() && s.maps.undo_steps.is_empty());
    std::fs::write(file(&dest.pack_id), saved).unwrap();
    s.maps.list_action(action(), &mut s.project, &mut s.grid);
    settle(s);
    assert_eq!(counts(), (0, 1));

    let saved = conflict(&source.pack_id);
    s.grid.undo();
    assert!(s.grid.submit_edits(Some(&mut s.project), &mut s.maps).is_err());
    assert_eq!(counts(), (0, 1));
    std::fs::write(file(&source.pack_id), saved).unwrap();
    s.grid.undo();
    settle(s);
    assert_eq!(counts(), (1, 0));

    let saved = conflict(&dest.pack_id);
    s.grid.redo();
    assert!(s.grid.submit_edits(Some(&mut s.project), &mut s.maps).is_err());
    assert_eq!(counts(), (1, 0));
    std::fs::write(file(&dest.pack_id), saved).unwrap();
    s.grid.redo();
    settle(s);
    assert_eq!(counts(), (0, 1));
}

#[test]
fn merging_packs_goes_through_the_preview_and_undoes_as_one_step() {
    let mut h = harness();
    define_three_rows(&mut h);
    h.key_press(Key::Escape);
    h.run();
    let (mine, theirs) = {
        let s = h.state_mut();
        settle(s);
        s.maps.windows.clear();
        let mine = s.project.pack_list().next().unwrap().0.clone();
        // Another pack holding the same map and one more.
        let mut theirs = Pack::new("Theirs", Origin::User);
        let mut same = mine.maps[0].clone();
        same.map_id = maps::new_id();
        same.name = "Same, other name".into();
        theirs.maps = vec![same, MapDef::new("Extra", &mine.maps[0].element_id, 0x800, 4, 1, le_core::DataMode::U8)];
        s.maps.change_packs(&mut s.project, "new pack", vec![(theirs.pack_id.clone(), Some(theirs.clone()))]);
        settle(s);
        let p = &mut s.project;
        s.maps.list_action(ListAction::Merge(theirs.pack_id.clone(), mine.pack_id.clone()), p, &mut s.grid);
        (mine, theirs)
    };
    h.run();
    h.run();
    assert!(h.state().maps.merging.is_some());
    h.get_by_label("Merge").click();
    h.run();
    let s = h.state_mut();
    settle(s);
    assert!(s.maps.merging.is_none());
    assert!(s.project.pack(&theirs.pack_id).is_none(), "the source pack is gone");
    let names: Vec<String> = s.project.pack(&mine.pack_id).unwrap().maps.iter().map(|m| m.name.clone()).collect();
    assert_eq!(names, [mine.maps[0].name.clone(), "Extra".to_string()], "the same map was left out by default");
    assert!(s.grid.changes.undo_label().is_some_and(|l| l.starts_with("merge")));
    s.grid.undo();
    settle(s);
    assert_eq!(s.project.pack(&theirs.pack_id).map(|p| p.maps.len()), Some(2), "undo brings the source back");
    assert_eq!(s.project.pack(&mine.pack_id).map(|p| p.maps.len()), Some(1));
}

#[test]
fn potential_maps_confirm_dismiss_and_restore_with_undo() {
    let mut h = harness();
    let s = h.state_mut();
    let element = s.project.manifest().elements[0].element_id.clone();
    let mut pack = Pack::new("Found maps", Origin::User);
    for (i, at) in [0x100u64, 0x180, 0x200].into_iter().enumerate() {
        let mut m = MapDef::new(&format!("KF {i}"), &element, at, 4, 2, le_core::DataMode::U8);
        m.potential = true;
        pack.maps.push(m);
    }
    let id = pack.pack_id.clone();
    let ids: Vec<String> = pack.maps.iter().map(|m| m.map_id.clone()).collect();
    s.maps.change_packs(&mut s.project, "new pack", vec![(id.clone(), Some(pack.clone()))]);
    settle(s);
    h.run();
    // Potential maps get their own colour in the hex view, and a mark in the list.
    let s = h.state_mut();
    assert!(s.grid.potential_at(0x100) && s.grid.potential_at(0x207) && !s.grid.potential_at(0x208));
    assert_eq!(s.project.pack(&id).unwrap().potential_count(), 3);
    assert!(s.maps.marks((0, 0), &pack, &s.grid, s.project.pack_generation()).potential);

    // Confirm one: back to the normal colours.
    s.maps.list_action(ListAction::Confirm(id.clone(), vec![ids[0].clone()]), &mut s.project, &mut s.grid);
    settle(s);
    assert_eq!(s.grid.changes.undo_label(), Some("confirm KF 0"));
    h.run();
    let s = h.state_mut();
    assert!(!s.grid.potential_at(0x100) && s.grid.map_band_at(0x100) == Some(false));

    // Dismiss the other two in one step: out of the list, kept in the pack.
    s.maps.list_action(ListAction::Dismiss(id.clone(), ids[1..].to_vec()), &mut s.project, &mut s.grid);
    settle(s);
    assert_eq!(s.grid.changes.undo_label(), Some("dismiss 2 maps"));
    let p = s.project.pack(&id).unwrap();
    assert_eq!((p.maps.len(), p.dismissed.len()), (1, 2));
    h.run();
    let s = h.state_mut();
    assert_eq!(s.grid.map_band_at(0x180), None, "a dismissed map is not shaded");

    // Undo brings them back; redo dismisses them again.
    s.grid.undo();
    settle(s);
    assert_eq!(s.project.pack(&id).unwrap().maps.len(), 3);
    s.grid.redo();
    settle(s);
    assert_eq!(s.project.pack(&id).unwrap().dismissed.len(), 2);

    // Restore one from the dismissed list: back, still potential.
    s.maps.list_action(ListAction::Restore(id.clone(), vec![ids[2].clone()]), &mut s.project, &mut s.grid);
    settle(s);
    let p = s.project.pack(&id).unwrap();
    assert_eq!((p.maps.len(), p.dismissed.len(), p.potential_count()), (2, 1, 1));
    assert_eq!(s.grid.changes.undo_label(), Some("restore KF 2"));

    // Delete on a potential map dismisses it.
    s.maps.confirm_delete = Some((id.clone(), ids[2].clone()));
    h.run();
    h.get_by_label("Dismiss").click();
    h.run();
    let s = h.state_mut();
    settle(s);
    let p = s.project.pack(&id).unwrap();
    assert_eq!((p.maps.len(), p.dismissed.len()), (1, 2));
    assert_eq!(s.grid.changes.undo_label(), Some("dismiss KF 2"));
}

#[test]
fn f_steps_through_potential_maps_and_they_are_checked_from_the_hex_view_and_their_window() {
    use egui::{Event, Modifiers};
    let mut h = harness();
    let s = h.state_mut();
    let element = s.project.manifest().elements[0].element_id.clone();
    let mut pack = Pack::new("Found maps", Origin::User);
    for (i, at) in [0x100u64, 0x180, 0x200].into_iter().enumerate() {
        let mut m = MapDef::new(&format!("KF {i}"), &element, at, 4, 2, le_core::DataMode::U8);
        m.potential = i != 1;
        pack.maps.push(m);
    }
    let id = pack.pack_id.clone();
    let ids: Vec<String> = pack.maps.iter().map(|m| m.map_id.clone()).collect();
    s.maps.change_packs(&mut s.project, "new pack", vec![(id.clone(), Some(pack))]);
    settle(s);
    s.grid.cursor = 0;
    h.run();

    // F: the next potential map, skipping the confirmed one; the list follows.
    let f = |h: &mut egui_kittest::Harness<'static, State>, shift: bool| {
        let m = if shift { Modifiers::SHIFT } else { Modifiers::NONE };
        if shift {
            h.event_modifiers(Event::Key { key: Key::F, physical_key: Some(Key::F), pressed: true, repeat: false, modifiers: m }, m);
        }
        h.event_modifiers(Event::Text(if shift { "F" } else { "f" }.into()), m);
        h.run();
    };
    f(&mut h, false);
    assert_eq!(h.state().grid.cursor, 0x100);
    assert_eq!(h.state().maps.picked(), Some((id.as_str(), ids[0].as_str())));
    f(&mut h, false);
    assert_eq!(h.state().grid.cursor, 0x200, "the confirmed map at 0x180 is passed by");
    f(&mut h, true);
    assert_eq!(h.state().grid.cursor, 0x100, "Shift+F goes back");

    // The hex view's menu confirms.
    let s = h.state_mut();
    s.maps.map_command(crate::grid::MapCmd::Confirm, &s.project, &id, &ids[0]);
    h.run();
    let s = h.state_mut();
    settle(s);
    assert!(!s.project.pack(&id).unwrap().maps[0].potential);
    assert_eq!(s.grid.changes.undo_label(), Some("confirm KF 0"));

    // The map's window says it is potential and dismisses it.
    s.maps.open_window(&id, &ids[2]);
    h.run();
    assert!(h.query_by_label_contains("Potential map: found by structure").is_some());
    h.get_by_label("Dismiss").click();
    h.run();
    h.run();
    let s = h.state_mut();
    settle(s);
    let p = s.project.pack(&id).unwrap();
    assert_eq!((p.maps.len(), p.dismissed.len()), (2, 1));
    f(&mut h, false);
    assert!(h.state().grid.note.as_deref().is_some_and(|n| n.contains("no potential maps")));

    // The Detect button shows only when the extension offers a detector.
    assert!(h.query_by_label("Find maps").is_none());
    h.state_mut().maps.detect_name = Some("Fake detection");
    h.run();
    h.get_by_label("Find maps").click();
    h.run();
    assert!(h.state().maps.requests.is_pending(|r| *r == MapsRequest::Detect));
}

#[test]
fn packs_reorder_and_maps_copy_with_undo() {
    let mut h = harness();
    define_three_rows(&mut h);
    h.key_press(Key::Escape);
    h.run();
    let s = h.state_mut();
    settle(s);
    let mine = s.project.pack_list().next().unwrap().0.clone();
    let (b, c) = (Pack::new("B", Origin::User), Pack::new("C", Origin::User));
    for p in [&b, &c] {
        s.maps.change_packs(&mut s.project, "new pack", vec![(p.pack_id.clone(), Some(p.clone()))]);
    }
    settle(s);
    let names = |s: &State| s.project.pack_list().map(|(p, _)| p.name.clone()).collect::<Vec<_>>();
    let first = mine.name.clone();
    assert_eq!(names(s), [first.as_str(), "B", "C"]);
    // C to the top; undo puts it back.
    let p = &mut s.project;
    s.maps.list_action(ListAction::MovePack(c.pack_id.clone(), 0), p, &mut s.grid);
    settle(s);
    assert_eq!(names(s), ["C", first.as_str(), "B"]);
    s.grid.undo();
    settle(s);
    assert_eq!(names(s), [first.as_str(), "B", "C"]);
    // Copy the map into B: the original stays.
    let p = &mut s.project;
    s.maps.list_action(
        ListAction::Copy { from: mine.pack_id.clone(), map: mine.maps[0].map_id.clone(), to: b.pack_id.clone(), folder: String::new() },
        p,
        &mut s.grid,
    );
    settle(s);
    assert_eq!(s.project.pack(&b.pack_id).unwrap().maps.len(), 1);
    assert_eq!(s.project.pack(&mine.pack_id).unwrap().maps.len(), 1);
    // Delete B, the middle pack, while it is switched off; undo brings it back
    // in the middle, with its copy, still switched off.
    s.project.set_pack_enabled(&b.pack_id, false).unwrap();
    s.maps.change_packs(&mut s.project, "delete pack", vec![(b.pack_id.clone(), None)]);
    settle(s);
    assert_eq!(names(s), [first.as_str(), "C"]);
    s.grid.undo();
    settle(s);
    assert_eq!(names(s), [first.as_str(), "B", "C"]);
    assert_eq!(s.project.pack(&b.pack_id).unwrap().maps.len(), 1);
    assert!(s.project.pack_list().any(|(p, on)| p.pack_id == b.pack_id && !on), "still switched off");
}

#[test]
fn unsaved_filter_tracks_the_draft_not_the_comparison_or_original() {
    use crate::maps_ui::filter::Changes;
    use le_core::project::VersionProps;
    let mut h = harness();
    let s = h.state_mut();
    let element = element_of(&s.project);
    let mut a = MapDef::new("Curve A", &element, 0x100, 3, 1, DataMode::U8);
    a.x_axis.source =
        maps::AxisSource::Memory { address: 0x10, storage: DataMode::U8, signed: false, factor: 1., offset: 0., formula: None };
    let mut b = MapDef::new("Curve B", &element, 0x200, 3, 1, DataMode::U8);
    b.x_axis = a.x_axis.clone();
    let mut pack = Pack::new("Mine", Origin::User);
    pack.maps = vec![a, b];
    s.project.save_pack(pack).unwrap();
    s.maps.controls.filters.changes = Changes::Unsaved;
    s.project.write(0, 0x10, &[8]).unwrap();
    s.grid.image.set_byte(0x10, 8);
    // The comparison matches the new edit, while the working base does not.
    s.grid.compare_with(s.grid.image.data().to_vec());
    h.run();
    h.get_by_label("Curve A");
    h.get_by_label("Curve B");
    h.state_mut().project.save_version(VersionProps::named("Saved edit")).unwrap();
    h.run();
    assert!(h.query_by_label("Curve A").is_none());
    assert!(h.query_by_label("Curve B").is_none());
    h.state_mut().maps.controls.filters.changes = Changes::FromOriginal;
    h.run();
    h.get_by_label("Curve A");
    h.get_by_label("Curve B");
    h.state_mut().maps.controls.filters.changes = Changes::OnlyChanged;
    h.run();
    assert!(h.query_by_label("Curve A").is_none());
    let s = h.state_mut();
    s.maps.controls.filters.changes = Changes::Unsaved;
    s.grid.image.set_byte(0x100, 33);
    h.run();
    h.get_by_label("Curve A: changed");
    assert!(h.query_by_label("Curve B").is_none());
}

#[test]
fn axis_only_edits_refresh_changed_filters_and_indicators_across_packs() {
    use crate::maps_ui::filter::Changes;
    let mut h = harness();
    let s = h.state_mut();
    let element = element_of(&s.project);
    let mut a = MapDef::new("Ignition", &element, 0x100, 4, 3, DataMode::U8);
    a.x_axis.source =
        maps::AxisSource::Memory { address: 0x10, storage: DataMode::U8, signed: false, factor: 1.0, offset: 0.0, formula: None };
    let mut b = MapDef::new("Lambda", &element, 0x200, 4, 4, DataMode::U8);
    b.y_axis.source = a.x_axis.source.clone();
    let mut pack = Pack::new("Mine", Origin::User);
    pack.maps = vec![a.clone(), b];
    // Legacy duplicated packs can share map IDs despite having different breakpoints.
    let mut other = crate::maps_ui::list::duplicate_pack(&pack);
    other.maps.truncate(1);
    other.maps[0].map_id = a.map_id.clone();
    other.maps[0].name = "Separate".into();
    other.maps[0].x_axis = maps::Axis::default();
    let mut win = MapWindow::new(&pack.pack_id, &a.map_id);
    let changes = vec![(pack.pack_id.clone(), Some(pack)), (other.pack_id.clone(), Some(other))];
    assert!(s.maps.change_packs(&mut s.project, "new packs", changes));
    settle(s);
    s.maps.controls.filters.changes = Changes::OnlyChanged;
    h.run();
    assert!(h.query_by_label("Ignition").is_none());
    let s = h.state_mut();
    start_axis_edit(&a, &mut win, &s.grid, &[("Mine", &a)], maps::AxisDir::X, 1);
    let edit = win.axis_edit.as_mut().unwrap();
    edit.text = "77".into();
    edit.allow_unordered = true; // This fixture intentionally moves a point past its neighbours.
    apply_axis_value(&a, edit, &mut s.grid).unwrap();
    h.run();
    h.get_by_label("Ignition: changed");
    h.get_by_label("Lambda: changed");
    assert!(h.query_by_label("Separate").is_none());
    h.state_mut().maps.controls.filters.changes = Changes::OnlyUnchanged;
    h.run();
    h.get_by_label("Separate");
    assert!(h.query_by_label("Separate: changed").is_none());
    assert!(h.query_by_label("Ignition").is_none());
    assert!(h.query_by_label("Lambda").is_none());
    h.state_mut().grid.undo();
    h.run();
    h.get_by_label("Ignition");
    h.get_by_label("Lambda");
    assert!(h.query_by_label("Ignition: changed").is_none());
}

#[test]
fn editing_a_shared_breakpoint_lists_every_map_that_reads_it() {
    let mut h = harness();
    let s = h.state_mut();
    let element = s.project.manifest().elements[0].element_id.clone();
    let axis =
        maps::AxisSource::Memory { address: 0x10, storage: le_core::DataMode::U8, signed: false, factor: 1.0, offset: 0.0, formula: None };
    let mut a = MapDef::new("Ignition", &element, 0x100, 4, 2, le_core::DataMode::U8);
    a.x_axis.source = axis.clone();
    let mut b = MapDef::new("Lambda", &element, 0x200, 4, 3, le_core::DataMode::U8);
    b.x_axis.source = axis;
    let mut pack = Pack::new("Mine", Origin::User);
    pack.maps = vec![a.clone(), b.clone()];
    s.maps.change_packs(&mut s.project, "new pack", vec![(pack.pack_id.clone(), Some(pack.clone()))]);
    settle(s);
    let others = vec![("Mine", &a), ("Mine", &b)];
    let mut win = MapWindow::new(&pack.pack_id, &a.map_id);
    start_axis_edit(&a, &mut win, &s.grid, &others, maps::AxisDir::X, 2);
    let edit = win.axis_edit.as_mut().expect("open");
    assert_eq!(edit.users, ["Mine: Ignition (X axis)", "Mine: Lambda (X axis)"]);
    assert_eq!(edit.text, format!("{}", 0x12), "starts from the current value");
    edit.text = "77".into();
    edit.allow_unordered = true; // This fixture intentionally moves a point past its neighbours.
    apply_axis_value(&a, edit, &mut s.grid).unwrap();
    assert_eq!(s.grid.image.data()[0x12], 77);
    assert_eq!(b.x_axis.values(4, &s.grid.image)[2], 77.0, "the other map sees it too");
    assert!(s.grid.changes.undo_label().is_some_and(|l| l.contains("shared by 2 maps")), "{:?}", s.grid.changes.undo_label());
    edit.text = "300".into();
    assert!(apply_axis_value(&a, edit, &mut s.grid).is_err(), "past what a byte holds");
    s.grid.undo();
    assert_eq!(s.grid.image.data()[0x12], 0x12);
    // An axis not read from the file cannot be edited here.
    start_axis_edit(&a, &mut win, &s.grid, &others, maps::AxisDir::Y, 0);
    assert!(win.note.as_deref().is_some_and(|n| n.contains("Properties")));
}

#[test]
fn a_breakpoint_inside_the_rows_and_a_bit_field_are_edited_in_place() {
    let mut h = harness();
    let s = h.state_mut();
    let element = s.project.manifest().elements[0].element_id.clone();
    // 3 × 3 bytes from 0x101, a spare byte after each row holding the Y axis:
    // breakpoints at 0x100, 0x104, 0x108.
    let mut m = MapDef::new("Denso", &element, 0x101, 3, 3, le_core::DataMode::U8);
    m.row_stride = 1;
    m.y_axis.source =
        maps::AxisSource::EmbeddedInRow { storage: le_core::DataMode::U8, signed: false, factor: 1.0, offset: 0.0, formula: None };
    assert_eq!(m.axis_values(maps::AxisDir::Y, &s.grid.image), [0x100 % 200, 0x104 % 200, 0x108 % 200].map(|v| v as f64));
    let others = vec![("Mine", &m)];
    let mut win = MapWindow::new("p", &m.map_id);
    start_axis_edit(&m, &mut win, &s.grid, &others, maps::AxisDir::Y, 1);
    let edit = win.axis_edit.as_mut().expect("open");
    assert_eq!(edit.users, ["Mine: Denso (Y axis)"]);
    edit.text = "77".into();
    edit.allow_unordered = true; // This fixture intentionally moves a point past its neighbours.
    apply_axis_value(&m, edit, &mut s.grid).unwrap();
    assert_eq!(&s.grid.image.data()[0x103..0x106], &[(0x103 % 200) as u8, 77, (0x105 % 200) as u8], "only the breakpoint byte");
    assert_eq!(m.axis_values(maps::AxisDir::Y, &s.grid.image)[1], 77.0);

    // A 4-bit field in the low half of each byte at 0x300 (0x300 % 200 = 0xA8: field 8).
    let mut b = MapDef::new("Flags", &element, 0x300, 2, 1, le_core::DataMode::U8);
    b.bits = Some(maps::BitField { offset: 0, width: 4 });
    let mut win = MapWindow::new("p", &b.map_id);
    assert_eq!(b.value_at(&s.grid.image, 0, 0), Some(8.0));
    run(&b, &mut win, &mut s.grid, Op::Step(1));
    assert_eq!(s.grid.image.data()[0x300], 0xA9, "the high bits are kept");
    win.entry = "20".into();
    apply_entry(&b, &mut win, &mut s.grid);
    assert!(win.note.as_deref().is_some_and(|n| n.contains("clipped")), "20 does not fit 4 bits: {:?}", win.note);
    apply_entry(&b, &mut win, &mut s.grid);
    assert_eq!(s.grid.image.data()[0x300], 0xAF);
}

/// A two-map WinOLS CSV for the test image: a 4-byte curve at 0x10 and a
/// single value at 0x30 that also sits in `define_three_rows`'s place.
fn write_csv(dir: &std::path::Path) -> std::path::PathBuf {
    let header = "Name;IdName;FolderName;Type;DataOrg;bSigned;Columns;Rows;Fieldvalues.Factor;Fieldvalues.Offset;Fieldvalues.StartAddr;AxisX.DataSrc;AxisY.DataSrc;Fieldvalues.Values";
    let csv = format!(
        "{header}\r\nCurve one;C1;Fuel;eEindim;eByte;0;4;1;1;0;$10;eDataSrcNone;eDataSrcNone;16 17 18 19\r\nThree rows;T3;Fuel;eZweidim;eByte;0;16;3;1;0;$200;eDataSrcNone;eDataSrcNone;{}\r\n",
        (0x200..0x230).map(|i| (i % 200).to_string()).collect::<Vec<_>>().join(" ")
    );
    let path = dir.join("list.csv");
    std::fs::write(&path, csv).unwrap();
    path
}

#[test]
fn completed_kp_import_shows_its_report_before_creating_an_undoable_pack() {
    let mut h = harness();
    let s = h.state_mut();
    let element = element_of(&s.project);
    let mut pack = Pack::new("Pack", Origin::Imported);
    pack.maps.push(MapDef::new("Torque", &element, 8, 1, 1, le_core::DataMode::U8));
    let mut got = le_core::ltdef::Imported {
        pack,
        skipped: vec![("Packed".into(), "bit fields".into())],
        losses: vec![("radix".into(), 1)],
        differing: vec![],
    };
    // As the hosted conversion leaves it: the report is already on the pack.
    le_core::ltdef::record_source(&mut got.pack, "KP 839", "", &got.skipped.clone(), &got.losses.clone());
    let kp = s.dir.join("torque.kp");
    std::fs::write(&kp, b"WinOLS KP stand-in").unwrap();
    let source = crate::services::hosted_import::Source::new(&s.project, &kp, 0).unwrap();
    s.maps.hosted = Some(le_services::testing::FakeServices::new().shared().1);
    s.maps.review_result(
        &s.project,
        crate::services::hosted_import::Reply { source, output: crate::services::hosted_import::Output::Legacy("KP 839".into(), got) },
    );
    assert!(!s.maps.importing.as_ref().unwrap().reviewed);
    h.run();
    h.run();
    let preview = h.state().maps.importing.as_ref().unwrap();
    assert_eq!(preview.format.as_deref(), Some("KP 839"));
    assert_eq!(preview.got.skipped[0].0, "Packed");
    h.get_by_label("I reviewed the placement and conversion report").click();
    h.run();
    assert_eq!(h.state().project.pack_list().count(), 0);
    h.get_by_label("Import").click();
    h.run();
    let s = h.state_mut();
    settle(s);
    let imported = s.project.pack_list().next().unwrap().0;
    assert_eq!(imported.name, "torque");
    assert!(imported.is_source() && imported.origin == Origin::Imported);
    assert!(imported.owner.is_some());
    // What the conversion could not carry over is kept with the pack, with the file's name.
    let source = s.project.pack_list().next().unwrap().0.source.clone().unwrap();
    assert_eq!((source.format.as_str(), source.file_name.as_str()), ("KP 839", "torque.kp"));
    assert_eq!(source.converter.as_ref().unwrap().version, "definitions.convert v1");
    assert_eq!(import_ui::imported_label(imported), "torque.kp · Llandow Tuning");
    assert_eq!((source.skipped[0].name.as_str(), source.losses[0].what.as_str()), ("Packed", "radix"));
    assert!(s.grid.changes.undo_label().is_some_and(|l| l.starts_with("import")));
    // The KP file converted by the service is kept as it was.
    let kept: Vec<String> = s.project.attachments().unwrap().into_iter().filter(|a| a.is_map_list()).map(|a| a.file_name).collect();
    assert_eq!(kept, ["torque.kp"]);
}

fn review_native(maps: &mut MapsUi, p: &Project, path: &std::path::Path) {
    maps.import_file(path, Some(p), false);
}

fn accept_placement(h: &mut egui_kittest::Harness<'static, State>) {
    if !h.state().maps.importing.as_ref().unwrap().reviewed {
        h.get_by_label("I reviewed the placement and conversion report").click();
        crate::tests::settled(h);
    }
}

/// A definition file exported from another project, whose file is as long as this one's.
fn write_native(dir: &std::path::Path) -> std::path::PathBuf {
    let mut pack = Pack::new("Theirs", Origin::User);
    pack.author = "A. Tuner".into();
    let mut m = MapDef::new("Three rows", "their-element", 0x200, 16, 3, DataMode::U8);
    m.folder = "Fuel".into();
    m.x_axis.source = maps::AxisSource::Fixed { values: (0..16).map(f64::from).collect() };
    pack.folders = vec!["Fuel".into()];
    pack.maps.push(m);
    let target = le_core::ltdef::Target { name: "Flash".into(), length: 4096, ..Default::default() };
    let path = dir.join("theirs.ltdef");
    std::fs::write(&path, le_core::ltdef::write(&pack, None, target, None)).unwrap();
    path
}

#[test]
fn a_dropped_ltdef_file_becomes_a_new_pack_or_updates_one() {
    let mut h = harness();
    let path = write_native(&h.state().dir);
    {
        let s = h.state_mut();
        let p = &s.project;
        review_native(&mut s.maps, p, &path);
        let imp = s.maps.importing.as_ref().expect("the import dialog");
        assert!(imp.update.is_none() && imp.name == "Theirs" && imp.got.pack.maps.len() == 1);
        let d = imp.definition.as_ref().expect("a definition file says how it fits");
        assert_eq!(d.placement.fit, le_core::ltdef::Fit::Fits, "the same length, nothing to check");
        assert!(!d.accepted);
        assert!(imp.got.skipped.is_empty());
    }
    h.run();
    h.run();
    accept_placement(&mut h);
    h.get_by_label("Import").click();
    h.run();
    let s = h.state_mut();
    settle(s);
    let element = element_of(&s.project);
    let packs: Vec<(String, usize, String, String)> = s
        .project
        .pack_list()
        .map(|(p, _)| (p.name.clone(), p.maps.len(), p.maps[0].element_id.clone(), p.maps[0].folder.clone()))
        .collect();
    assert_eq!(packs, [("Theirs".to_string(), 1, element, "Fuel".to_string())]);
    assert_eq!(s.project.pack_list().next().unwrap().0.author, "A. Tuner", "what the file says about itself is kept");
    assert!(s.grid.changes.undo_label().is_some_and(|l| l.starts_with("import")));
    // The same file can refresh only its own read-only source. No per-map merge.
    let first = s.project.pack_list().next().unwrap().0.clone();
    assert!(first.is_source() && first.origin == Origin::Imported);
    let owner = first.owner.as_deref().unwrap();
    assert!(owner.starts_with("@file:") && !owner.contains("theirs"));
    let reopened = Project::open(s.project.root()).unwrap();
    assert_eq!(reopened.pack(&first.pack_id).unwrap().owner, first.owner);
    assert!(!definition_text(&first, &s.project).unwrap().contains(owner));
    drop(reopened);
    review_native(&mut s.maps, &s.project, &path);
    let imp = s.maps.importing.as_ref().unwrap();
    assert_eq!(imp.update.as_ref(), Some(&first.pack_id));
    assert_eq!(imp.got.pack.pack_id, first.pack_id);
    h.run();
    h.run();
    accept_placement(&mut h);
    assert!(h.query_by_label("Compare…").is_none());
    h.get_by_label("Update pack").click();
    h.run();
    let s = h.state_mut();
    settle(s);
    assert!(s.maps.merging.is_none() && s.maps.importing.is_none());
    assert_eq!(s.project.pack_list().count(), 1);
    assert_eq!(s.project.pack(&first.pack_id).unwrap().maps, first.maps);
    assert_eq!(s.project.attachments().unwrap().iter().filter(|a| a.is_map_list()).count(), 1);
    // A file from a newer format is refused plainly.
    let junk = s.dir.join("junk.ltdef");
    std::fs::write(&junk, "{\"format\": \"ltdef\", \"formatVersion\": {\"major\": 7, \"minor\": 0}, \"definition\": {}}").unwrap();
    review_native(&mut s.maps, &s.project, &junk);
    assert!(s.maps.problem.as_deref().is_some_and(|p| p.contains("newer")), "{:?}", s.maps.problem);
    // And so is one that is not a definition at all, by its ending alone.
    let text = s.dir.join("text.ltdef");
    std::fs::write(&text, "hello").unwrap();
    review_native(&mut s.maps, &s.project, &text);
    assert!(s.maps.problem.as_deref().is_some_and(|p| p.contains("not valid JSON")), "{:?}", s.maps.problem);
    // The old pack file is not read any more.
    let old = s.dir.join("old.ltpack.json");
    std::fs::write(&old, "{\"format\": \"lteditor.pack\", \"formatVersion\": 1, \"pack\": {}}").unwrap();
    review_native(&mut s.maps, &s.project, &old);
    assert!(s.maps.problem.as_deref().is_some_and(|p| p.contains("definition file")), "{:?}", s.maps.problem);
}

#[test]
fn an_exported_definition_reads_back_the_same() {
    let mut h = harness();
    define_three_rows(&mut h);
    let s = h.state_mut();
    settle(s);
    let mut pack = s.project.pack_list().next().unwrap().0.clone();
    pack.description = "Described".into();
    pack.revision = "2".into();
    let text = definition_text(&pack, &s.project).unwrap();
    let here = le_core::ltdef::ElementInfo::of(s.project.manifest());
    let back = le_core::ltdef::read(text.as_bytes(), &here, Some(s.grid.image.baseline())).unwrap();
    let mut expect = pack.clone();
    expect.origin = Origin::Imported;
    assert_eq!(back.imported.pack, expect);
    assert_eq!(back.placement.fit, le_core::ltdef::Fit::Same, "it was exported from this very file");
    assert!(le_core::pack_io::export_csv(&pack, None, Some(&s.grid.image)).unwrap().lines().count() == 2);
}

#[test]
fn an_exported_definition_imports_back_through_the_window() {
    let mut h = harness();
    define_three_rows(&mut h);
    let s = h.state_mut();
    settle(s);
    let mut pack = s.project.pack_list().next().unwrap().0.clone();
    pack.author = "A. Tuner".into();
    pack.licence = "Private".into();
    s.project.save_pack(pack.clone()).unwrap();
    let path = s.dir.join("out.ltdef");
    write_definition(&pack, &s.project, &path).unwrap();
    // The embedded ID and name match a personal pack. Neither authorises an update.
    review_native(&mut s.maps, &s.project, &path);
    let imp = s.maps.importing.as_ref().expect("the import window");
    assert_eq!(imp.definition.as_ref().unwrap().placement.fit, le_core::ltdef::Fit::Same);
    assert!(imp.update.is_none());
    h.run();
    h.run();
    assert!(h.query_by_label("Update an existing map pack").is_none());
    assert!(h.query_by_label("Pack to update").is_none());
    accept_placement(&mut h);
    h.get_by_label("Import").click();
    h.run();
    let s = h.state_mut();
    settle(s);
    let packs: Vec<&Pack> = s.project.pack_list().map(|(p, _)| p).collect();
    assert_eq!(packs.len(), 2);
    let (old, new) = (packs[0], packs[1]);
    assert_eq!(old, &pack);
    assert!(!old.is_source() && new.is_source());
    assert_ne!(new.pack_id, old.pack_id);
    assert_ne!(new.maps[0].map_id, old.maps[0].map_id);
    let strip = |m: &MapDef| MapDef { map_id: String::new(), ..m.clone() };
    assert_eq!(strip(&new.maps[0]), strip(&old.maps[0]), "every field of the map is the same");
    assert_eq!((new.author.as_str(), new.licence.as_str(), new.name.as_str()), ("A. Tuner", "Private", old.name.as_str()));
}

#[test]
fn a_definition_for_a_different_file_needs_an_explicit_step() {
    let mut h = harness();
    // Made on a file twice as long, with one map beyond the end of this one.
    let mut pack = Pack::new("Longer", Origin::User);
    pack.maps.push(MapDef::new("Near", "x", 0x200, 4, 1, DataMode::U8));
    pack.maps.push(MapDef::new("Far", "x", 0x1800, 4, 1, DataMode::U8));
    let target = le_core::ltdef::Target {
        name: "Flash".into(),
        length: 8192,
        checks: vec![le_core::ltdef::Check { address: 0, bytes: "FF".into() }],
        ..Default::default()
    };
    let path = h.state().dir.join("longer.ltdef");
    std::fs::write(&path, le_core::ltdef::write(&pack, None, target, None)).unwrap();
    {
        let s = h.state_mut();
        let p = &s.project;
        review_native(&mut s.maps, p, &path);
        assert!(s.maps.importing.is_none());
        assert!(s.maps.problem.as_deref().unwrap().contains("does not match"));
        assert_eq!(s.project.pack_list().count(), 0);
    }
}

#[test]
fn a_definition_that_needs_a_feature_this_build_lacks_says_so() {
    let mut h = harness();
    let path = write_native(&h.state().dir);
    let mut v: serde_json::Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    v["requires"] = serde_json::json!(["holograms"]);
    std::fs::write(&path, serde_json::to_vec(&v).unwrap()).unwrap();
    let s = h.state_mut();
    review_native(&mut s.maps, &s.project, &path);
    let problem = s.maps.problem.clone().expect("refused");
    assert!(problem.contains("\"holograms\"") && problem.contains("theirs.ltdef"), "{problem}");
    assert!(s.maps.importing.is_none());
    // A newer minor version is read, with a note.
    v["requires"] = serde_json::json!([]);
    v["formatVersion"] = serde_json::json!({ "major": 1, "minor": 9 });
    std::fs::write(&path, serde_json::to_vec(&v).unwrap()).unwrap();
    s.maps.problem = None;
    review_native(&mut s.maps, &s.project, &path);
    let notes = &s.maps.importing.as_ref().expect("read").definition.as_ref().unwrap().notes;
    assert_eq!(notes.len(), 1);
    assert!(notes[0].contains("1.9"), "{notes:?}");
}

#[test]
fn the_import_window_names_a_definition_files_fit() {
    let mut h = harness();
    let path = write_native(&h.state().dir);
    {
        let s = h.state_mut();
        let p = &s.project;
        review_native(&mut s.maps, p, &path);
    }
    h.run();
    h.run();
    h.get_by_label_contains("Fits Flash");
    h.get_by_label_contains("by A. Tuner");
}

#[test]
fn a_reimport_replaces_the_entire_source_and_undo_restores_every_section() {
    use le_core::faults::{FaultColumn, FaultRole, FaultTable};
    use le_core::symbols::{Inputs, Symbol};
    let mut h = harness();
    let element = element_of(&h.state().project);
    let dir = h.state().dir.clone();
    let mut pack = Pack::new("Theirs", Origin::User);
    let mut m = MapDef::new("Torque", &element, 0x100, 2, 2, DataMode::U8);
    m.inputs = Inputs { x: Some("n".into()), ..Inputs::default() };
    pack.maps.push(m);
    pack.value_tables.push(maps::ValueTable::new("gear", "Gear"));
    pack.symbols = vec![
        Symbol::ram("n", "Speed", 0xD000_0000, DataMode::U16HiLo),
        Symbol::ram("spare", "Spare", 0xD000_0010, DataMode::U8),
        Symbol::file("t", "Temp", &element, 0x300, DataMode::U8),
    ];
    pack.fault_tables =
        vec![FaultTable::new("f", "Faults", &element, 2, vec![FaultColumn::new("Code", FaultRole::Code, 0x400, DataMode::U16HiLo)])];
    let path = dir.join("counts.ltdef");
    let target = le_core::ltdef::Target { name: "Flash".into(), length: 4096, ..Default::default() };
    std::fs::write(&path, le_core::ltdef::write(&pack, None, target, None)).unwrap();
    {
        let s = h.state_mut();
        let p = &s.project;
        review_native(&mut s.maps, p, &path);
    }
    h.run();
    h.run();
    h.get_by_label("1 map read.");
    h.get_by_label("Also read: 1 value table, 3 symbols, 1 fault table.");
    accept_placement(&mut h);
    h.get_by_label("Import").click();
    h.run();
    let s = h.state_mut();
    settle(s);
    let got = s.project.pack_list().next().unwrap().0.clone();
    assert_eq!((got.symbols.len(), got.fault_tables.len(), got.value_tables.len()), (3, 1, 1));
    assert_eq!(got.maps[0].inputs.x.as_deref(), Some("n"));
    // The new revision has a new embedded pack ID, changed metadata, one
    // removed symbol and two overlapping definitions. Keep both valid maps.
    pack.pack_id = maps::new_id();
    pack.revision = "2".into();
    pack.symbols.retain(|s| s.id != "spare");
    pack.symbols[0].name = "Engine speed".into();
    pack.fault_tables[0].name = "Updated faults".into();
    pack.maps[0].value_table = Some("gear".into());
    pack.maps.push(MapDef::new("Torque", &element, 0x100, 2, 2, DataMode::U8));
    pack.maps.push(MapDef::new("Out of range", &element, 0x2000, 2, 2, DataMode::U8));
    write_definition(&pack, &s.project, &path).unwrap();
    review_native(&mut s.maps, &s.project, &path);
    assert_eq!(s.maps.importing.as_ref().unwrap().update.as_ref(), Some(&got.pack_id));
    h.run();
    h.run();
    h.get_by_label("2 maps read.");
    h.get_by_label_contains("Out of range");
    assert!(!h.state().maps.importing.as_ref().unwrap().reviewed);
    assert!(h.query_by_label("Merge").is_none());
    accept_placement(&mut h);
    h.get_by_label("Update pack").click();
    h.run();
    let s = h.state_mut();
    settle(s);
    assert_eq!(s.project.pack_list().count(), 1);
    let after = s.project.pack(&got.pack_id).unwrap();
    assert_eq!(after.owner, got.owner);
    assert_eq!(after.revision, "2");
    assert_eq!(after.source.as_ref().unwrap().skipped[0].name, "Out of range");
    assert_eq!(after.maps.len(), 2);
    assert_eq!(after.maps[0].map_id, got.maps[0].map_id);
    assert_eq!(after.maps[0].value_table.as_deref(), Some("gear"));
    assert_eq!(after.maps[0].inputs.x.as_deref(), Some("n"));
    assert_eq!(after.symbols.len(), 2);
    assert!(after.symbol("spare").is_none());
    assert_eq!(after.symbol("n").unwrap().name, "Engine speed");
    assert_eq!(after.fault_tables[0].name, "Updated faults");
    after.validate().unwrap();
    s.grid.undo();
    settle(s);
    assert_eq!(s.project.pack(&got.pack_id), Some(&got));
    s.grid.redo();
    settle(s);
    assert_eq!(s.project.pack(&got.pack_id).unwrap().revision, "2");
}
