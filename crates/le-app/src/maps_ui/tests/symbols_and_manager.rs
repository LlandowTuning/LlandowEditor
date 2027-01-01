use super::*;

/// A pack with a RAM symbol, a file symbol, a map that names both, and a fault
/// table of three faults at 0x200 (codes) and 0x210 (class) in the first import.
fn symbols_and_faults() -> (egui_kittest::Harness<'static, State>, String) {
    let mut h = harness_seeded(|bytes| {
        bytes[0x200..0x206].copy_from_slice(&[0x04, 0x01, 0xC1, 0x00, 0x01, 0x23]);
        bytes[0x210..0x213].copy_from_slice(&[3, 5, 7]);
        bytes[0x300] = 100;
    });
    use le_core::faults::{CodeFormat, FaultColumn, FaultRole, FaultTable};
    use le_core::symbols::{Inputs, Symbol};
    let s = h.state_mut();
    let element = element_of(&s.project);
    let mut map = MapDef::new("Ignition", &element, 0x100, 2, 2, DataMode::U8);
    map.inputs = Inputs { x: Some("nmot".into()), y: Some("temp".into()), output: None };
    let mut pack = Pack::new("Sym", Origin::User);
    pack.maps = vec![map];
    let mut temp = Symbol::file("temp", "Coolant", &element, 0x300, DataMode::U8);
    temp.factor = 0.5;
    temp.offset = -40.0;
    pack.symbols = vec![Symbol::ram("nmot", "Engine speed", 0xD000_1234, DataMode::U16HiLo), temp];
    pack.memory = Some(maps::Memory {
        regions: Vec::new(),
        ram: vec![maps::RamRange { name: "RAM".into(), cpu_address: 0xD000_0000, length: 0x4000 }],
    });
    pack.fault_tables = vec![FaultTable::new(
        "dfes",
        "DFES",
        &element,
        3,
        vec![
            FaultColumn { code_format: Some(CodeFormat::Obd), ..FaultColumn::new("DTCO", FaultRole::Code, 0x200, DataMode::U16HiLo) },
            FaultColumn::new("Cls", FaultRole::Class, 0x210, DataMode::U8),
        ],
    )];
    let id = pack.pack_id.clone();
    s.maps.change_packs(&mut s.project, "new pack", vec![(id.clone(), Some(pack))]);
    settle(s);
    s.maps.open_manager(Some(&id), None);
    (h, id)
}

#[test]
fn provider_owned_symbols_and_faults_allow_navigation_but_reject_queued_writes() {
    use super::super::symbols_ui::{FaultAct, SymAct};
    let (mut h, id) = symbols_and_faults();
    let s = h.state_mut();
    let mut source = s.project.pack(&id).unwrap().clone();
    source.owner = Some("provider:original".into());
    s.project.save_pack(source.clone()).unwrap();
    s.maps.generation += 1;
    let before = s.grid.image.data().to_vec();
    h.run();
    h.run();
    h.get_all_by_label_contains("Symbols (2)").last().unwrap().click();
    h.run();
    h.state_mut().maps.manager.syms.pick("temp");
    h.run();
    assert!(h.query_by_label("Go to").is_some());
    assert!(h.query_by_label("New symbol").is_none());
    assert!(h.query_by_label("Set to").is_none());
    let s = h.state_mut();
    s.maps.symbols_act(SymAct::GoTo("temp".into()), &mut s.project, &mut s.grid);
    assert_eq!(s.grid.cursor, 0x300);
    s.maps.manager.syms.type_value("25");
    s.maps.symbols_act(SymAct::SetValue("temp".into()), &mut s.project, &mut s.grid);
    h.get_all_by_label_contains("Fault tables (1)").last().unwrap().click();
    h.run();
    h.run();
    assert!(h.query_by_label("P0401").is_some());
    assert!(h.query_by_label("New fault table").is_none());
    assert!(h.query_by_label_contains("Switch off").is_none());
    let s = h.state_mut();
    s.maps.faults_act(FaultAct::SetCell { row: 0, column: 1, entry: 0, text: "9".into() }, &mut s.project, &mut s.grid);
    s.maps.faults_act(FaultAct::Preview(vec![0]), &mut s.project, &mut s.grid);
    s.maps.faults_act(FaultAct::Remove("dfes".into()), &mut s.project, &mut s.grid);
    assert!(s.maps.manager.faults.previewed_cells().is_none());
    assert!(s.grid.edits.is_empty());
    assert_eq!(s.grid.image.data(), before.as_slice());
    assert_eq!(s.project.pack(&id), Some(&source));
}

#[test]
fn manager_never_reads_or_edits_foreign_symbols_and_fault_cells_through_the_grid() {
    use super::super::symbols_ui::{FaultAct, SymAct};
    let (mut h, id) = symbols_and_faults();
    let s = h.state_mut();
    let mut pack = s.project.pack(&id).unwrap().clone();
    s.project = two_elements(&s.dir.join("mixed.ltproj"), s.grid.image.data());
    pack.maps[0].element_id = element_of(&s.project);
    pack.symbols[1].element_id = "second".into();
    pack.fault_tables[0].element_id = "second".into();
    s.project.save_pack(pack).unwrap();
    s.maps.generation += 1;
    h.run();
    h.run();
    h.get_all_by_label_contains("Symbols (2)").last().unwrap().click();
    h.run();
    h.state_mut().maps.manager.syms.pick("temp");
    h.run();
    assert!(h.query_by_label_contains("This symbol belongs to another element").is_some());
    assert!(h.query_by_label("10.0").is_none());
    let s = h.state_mut();
    s.maps.manager.syms.type_value("25");
    s.maps.symbols_act(SymAct::SetValue("temp".into()), &mut s.project, &mut s.grid);
    assert_eq!(s.grid.image.data()[0x300], 100);
    h.get_all_by_label_contains("Fault tables (1)").last().unwrap().click();
    h.run();
    h.run();
    assert!(h.query_by_label_contains("This fault table belongs to another element").is_some());
    assert!(h.query_by_label("P0401").is_none());
    let s = h.state_mut();
    s.maps.faults_act(FaultAct::SetCell { row: 0, column: 1, entry: 0, text: "9".into() }, &mut s.project, &mut s.grid);
    s.maps.faults_act(FaultAct::Preview(vec![0]), &mut s.project, &mut s.grid);
    assert!(s.maps.manager.faults.previewed_cells().is_none());
    assert!(s.grid.edits.is_empty());
    assert_eq!(s.grid.image.data(), s.project.working(0).unwrap());
    assert_eq!(s.project.submitted(), 0);
}

#[test]
fn the_symbols_tab_adds_edits_and_removes_symbols_as_undoable_steps() {
    let (mut h, id) = symbols_and_faults();
    h.run();
    h.run();
    h.get_all_by_label_contains("Symbols (2)").last().unwrap().click();
    h.run();
    h.run();
    // The list shows each symbol: its address in hex, and a file symbol's value now (100 x 0.5 - 40).
    h.get_by_label("Engine speed");
    h.get_by_label("0xD0001234");
    h.get_by_label("10.0");
    h.get_by_label("0x300");
    // Add one.
    h.get_by_label("New symbol").click();
    h.run();
    h.state_mut().maps.manager.syms.fill("Boost", le_core::symbols::SymbolKind::Ram, "D0002000", DataMode::U16HiLo);
    h.run();
    h.get_by_label("Add").click();
    h.run();
    h.run();
    let s = h.state_mut();
    settle(s);
    let pack = s.project.pack(&id).unwrap();
    assert_eq!(pack.symbols.len(), 3);
    assert_eq!((pack.symbols[2].name.as_str(), pack.symbols[2].cpu_address), ("Boost", Some(0xD000_2000)));
    assert!(s.grid.changes.undo_label().is_some_and(|l| l.contains("add symbol")), "{:?}", s.grid.changes.undo_label());
    // A bad address is refused with the reason, and nothing is saved.
    s.maps.manager.syms.pick("symbol-1");
    h.run();
    h.run();
    h.state_mut().maps.manager.syms.fill("Boost", le_core::symbols::SymbolKind::Ram, "zz", DataMode::U16HiLo);
    h.run();
    h.get_by_label("Apply").click();
    h.run();
    h.get_by_label_contains("is not an address");
    assert_eq!(h.state().project.pack(&id).unwrap().symbols.len(), 3);
    // Edit: rename, one undo step.
    let s = h.state_mut();
    s.maps.manager.syms.pick("symbol-1");
    h.run();
    h.run();
    h.state_mut().maps.manager.syms.fill("Boost pressure", le_core::symbols::SymbolKind::Ram, "D0002000", DataMode::U16HiLo);
    h.run();
    h.get_by_label("Apply").click();
    h.run();
    let s = h.state_mut();
    settle(s);
    assert_eq!(s.project.pack(&id).unwrap().symbols[2].name, "Boost pressure");
    assert!(s.grid.changes.undo_label().is_some_and(|l| l.contains("edit symbol")));
    // A symbol a map names as an input cannot be removed; a free one can, and undo brings it back.
    s.maps.manager.syms.pick("nmot");
    h.run();
    h.run();
    assert!(egui_kittest::kittest::NodeT::accesskit_node(&h.get_by_label("Remove symbol")).is_disabled(), "the Ignition map names it");
    h.get_by_label_contains("Used as an input by: Ignition");
    h.state_mut().maps.manager.syms.pick("symbol-1");
    h.run();
    h.run();
    h.get_by_label("Remove symbol").click();
    h.run();
    let s = h.state_mut();
    settle(s);
    assert_eq!(s.project.pack(&id).unwrap().symbols.len(), 2);
    s.grid.undo();
    settle(s);
    assert_eq!(s.project.pack(&id).unwrap().symbols.len(), 3, "undo puts the symbol back");
    // Setting a file symbol goes through the edit history and the journal.
    let s = h.state_mut();
    s.maps.manager.syms.pick("temp");
    h.run();
    h.run();
    h.get_by_label("Go to").click();
    h.run();
    assert_eq!(h.state().grid.cursor, 0x300);
    h.get_by_label_contains("Now: 10.0");
    h.state_mut().maps.manager.syms.type_value("25");
    h.run();
    h.get_by_label("Set").click();
    h.run();
    h.run();
    assert_eq!(h.state().grid.image.data()[0x300], 130, "(25 + 40) / 0.5");
    assert_eq!(h.state().project.working(0).unwrap()[0x300], 130, "the same bytes reached the journal");
    assert!(h.state().grid.changes.undo_label().is_some_and(|l| l.contains("set Coolant")), "{:?}", h.state().grid.changes.undo_label());
    h.state_mut().grid.undo();
    h.run();
    h.run();
    assert_ne!(h.state().project.working(0).unwrap()[0x300], 130, "undo reaches the journal");
}

#[test]
fn a_ram_symbol_outside_every_ram_range_is_noted_and_not_refused() {
    let (mut h, id) = symbols_and_faults();
    let s = h.state_mut();
    let mut pack = s.project.pack(&id).unwrap().clone();
    pack.symbols[0].cpu_address = Some(0xC000_0000);
    s.maps.change_packs(&mut s.project, "move", vec![(id.clone(), Some(pack))]);
    settle(s);
    h.run();
    h.get_all_by_label_contains("Symbols (2)").last().unwrap().click();
    h.run();
    h.state_mut().maps.manager.syms.pick("nmot");
    h.run();
    h.run();
    h.get_by_label_contains("outside every RAM range");
}

#[test]
fn the_fault_tables_tab_shows_decoded_codes_finds_and_switches_off_with_a_preview() {
    let (mut h, id) = symbols_and_faults();
    h.run();
    h.run();
    h.get_all_by_label_contains("Fault tables (1)").last().unwrap().click();
    h.run();
    h.run();
    h.get_by_label("P0401");
    h.get_by_label("U0100");
    h.get_by_label("P0123");
    // Find a code in any spelling.
    h.state_mut().maps.manager.faults.find_text("0xC100");
    h.run();
    h.run();
    assert_eq!(h.state().maps.manager.faults.found(), 1);
    h.get_by_label("1 of 1");
    h.state_mut().maps.manager.faults.find_text("nothing");
    h.run();
    h.run();
    h.get_by_label("no match");
    h.state_mut().maps.manager.faults.find_text("p0401");
    h.run();
    h.run();
    assert_eq!(h.state().maps.manager.faults.found(), 1);
    // Switch off a fault: a preview of the cells first, nothing written until Apply.
    h.state_mut().maps.manager.faults.pick_row(1);
    h.run();
    h.get_by_label("Switch off fault 2…").click();
    h.run();
    h.run();
    assert_eq!(h.state().maps.manager.faults.previewed_cells(), Some(Ok(1)));
    h.get_by_label_contains("Switch off 1 fault: 1 cell change");
    h.get_by_label_contains("fault 2  Cls:  5  →  0");
    h.get_by_label_contains("changes these table cells and nothing else");
    assert_eq!(h.state().grid.image.data()[0x211], 5, "nothing is written by the preview");
    h.get_by_label("Apply").click();
    h.run();
    h.run();
    let s = h.state_mut();
    assert_eq!(s.grid.image.data()[0x211], 0);
    assert!(s.grid.changes.undo_label().is_some_and(|l| l.contains("set enable and class to 0")), "{:?}", s.grid.changes.undo_label());
    // It reached the journal through the project's write, like any edit.
    assert_eq!(s.project.working(0).unwrap()[0x211], 0);
    s.grid.undo();
    h.run();
    h.run();
    assert_eq!(h.state().project.working(0).unwrap()[0x211], 5, "undo reaches the journal too");
    // A cell typed over.
    let s = h.state_mut();
    s.maps.manager.faults.edit_cell(0, 0, "P0402");
    h.run();
    h.key_press(Key::Enter);
    h.run();
    h.run();
    assert_eq!(&h.state().grid.image.data()[0x200..0x202], &[0x04, 0x02]);
    assert_eq!(&h.state().project.working(0).unwrap()[0x200..0x202], &[0x04, 0x02]);
    let _ = id;
}

#[test]
fn a_fault_table_without_enable_or_class_refuses_switching_off_and_says_why() {
    let (mut h, id) = symbols_and_faults();
    let s = h.state_mut();
    let mut pack = s.project.pack(&id).unwrap().clone();
    pack.fault_tables[0].columns.truncate(1);
    s.maps.change_packs(&mut s.project, "edit", vec![(id, Some(pack))]);
    settle(s);
    h.run();
    h.get_all_by_label_contains("Fault tables (1)").last().unwrap().click();
    h.run();
    h.state_mut().maps.manager.faults.pick_row(0);
    h.run();
    h.get_by_label("Switch off fault 1…").click();
    h.run();
    h.run();
    h.get_by_label_contains("has no enable or class column");
    assert_eq!(h.state().grid.image.data()[0x210], 3);
}

#[test]
fn a_read_only_project_cannot_change_fault_cells() {
    let (mut h, id) = symbols_and_faults();
    {
        let s = h.state_mut();
        let root = s.project.root().to_path_buf();
        s.project.flush().unwrap();
        s.project = Project::open_read_only(&root).unwrap();
        s.maps.open_manager(Some(&id), None);
    }
    h.run();
    h.get_all_by_label_contains("Fault tables (1)").last().unwrap().click();
    h.run();
    h.state_mut().maps.manager.faults.pick_row(0);
    h.run();
    h.run();
    h.get_by_label("read-only");
    assert!(egui_kittest::kittest::NodeT::accesskit_node(&h.get_by_label("Switch off fault 1…")).is_disabled());
    // Even asked through the code path, no cell is written.
    let before = h.state().grid.image.data().to_vec();
    let s = h.state_mut();
    s.maps.manager.faults.edit_cell(0, 0, "P0402");
    h.run();
    h.key_press(Key::Enter);
    h.run();
    assert_eq!(h.state().grid.image.data(), &before[..]);
}

#[test]
fn a_maps_inputs_show_in_its_window_and_are_chosen_in_its_properties() {
    let (mut h, id) = symbols_and_faults();
    let map_id = h.state().project.pack(&id).unwrap().maps[0].map_id.clone();
    h.state_mut().maps.open_window(&id, &map_id);
    h.run();
    h.run();
    // The header's second line, which is painted, is the same text as `meta`; the hover lists each input in full.
    let lines = h.state().project.pack(&id).unwrap().input_lines(&h.state().project.pack(&id).unwrap().maps[0]);
    assert_eq!(lines[0], ("X input", "Engine speed (nmot), RAM 0xD0001234".to_string()));
    assert_eq!(lines[1], ("Y input", "Coolant (temp), file 0x300".to_string()));
    // Properties: the form offers the pack's symbols and keeps the choice.
    let s = h.state_mut();
    s.maps.properties(&s.project, &id, &map_id);
    let f = s.maps.form.as_ref().unwrap();
    assert_eq!(f.symbols.len(), 2);
    assert_eq!((f.inputs.x.as_deref(), f.inputs.y.as_deref(), f.inputs.output.as_deref()), (Some("nmot"), Some("temp"), None));
    let mut m = f.map().unwrap();
    assert_eq!(m.inputs, h.state().project.pack(&id).unwrap().maps[0].inputs);
    let s = h.state_mut();
    s.maps.form.as_mut().unwrap().inputs.output = Some("temp".into());
    m = s.maps.form.as_ref().unwrap().map().unwrap();
    assert_eq!(m.inputs.output.as_deref(), Some("temp"));
}

#[test]
fn k_does_not_guess_a_header_or_axes_without_authorisation() {
    // An 8-bit table at 0x800: 3 columns, 2 rows, then its two axes, then the values.
    let header = [3u8, 2, 10, 20, 30, 100, 200, 7, 8, 9, 17, 18, 19];
    let mut h = harness_seeded(|bytes| bytes[0x800..0x800 + header.len()].copy_from_slice(&header));
    h.state_mut().grid.cursor = 0x800 + 9;
    {
        let s = h.state_mut();
        let (grid, project) = (&s.grid, &s.project);
        s.maps.define_from(grid, Some(project));
    }
    h.run();
    let f = h.state().maps.form.as_ref().expect("dialog open");
    assert_eq!((f.columns, f.rows, f.address.as_str()), (1, 1, "809"));
    let m = f.map().unwrap();
    assert!(matches!(m.x_axis.source, le_core::maps::AxisSource::Index));
    assert!(matches!(m.y_axis.source, le_core::maps::AxisSource::Index));
    h.state_mut().maps.detect_name = Some("Online detector");
    h.get_by_label("Recognise at cursor…").click();
    h.run();
    assert!(h.state().maps.requests.is_pending(|r| *r == MapsRequest::CursorScan));
    assert!(h.state().maps.form.is_some());
    // The tabs: the comment has its own.
    h.get_by_label("Comment").click();
    h.run();
    assert_eq!(h.state().maps.form.as_ref().unwrap().tab, crate::maps_ui::props::Tab::Comment);
}

#[test]
fn a_defined_map_is_named_on_the_hex_view_and_has_a_right_click_menu() {
    let mut h = harness();
    define_three_rows(&mut h);
    let l = h.state().grid.map_labels.first().expect("a label").clone();
    assert_eq!(l.range, 0x200..0x230);
    assert!(l.text.contains("16×3"), "{}", l.text);
    assert_eq!(h.state().grid.map_at(0x210).map(|m| m.map_id.clone()), Some(l.map_id.clone()));
    assert!(h.state().grid.map_at(0x230).is_none());
    // Right-click one of its cells: the menu offers its address and the map.
    h.key_press(Key::Escape);
    h.run();
    h.state_mut().maps.windows.clear();
    h.state_mut().grid.keys_elsewhere = false;
    h.state_mut().grid.clear_selection();
    h.run();
    h.state_mut().grid.scroll_to_offset(0x1F0);
    h.run();
    let p = h.state().grid.cell_center(0x210).expect("cell in view");
    let m = egui::Modifiers::NONE;
    let b = egui::PointerButton::Secondary;
    h.event(egui::Event::PointerMoved(p));
    h.run();
    h.event(egui::Event::PointerButton { pos: p, button: b, pressed: true, modifiers: m });
    h.run();
    h.event(egui::Event::PointerButton { pos: p, button: b, pressed: false, modifiers: m });
    h.run();
    h.run();
    assert_eq!(h.state().grid.cursor, 0x210, "the right-click moved to the cell");
    assert!(h.query_by_label_contains("Copy address  210").is_some());
    h.get_by_label_contains("Map properties").click();
    h.run();
    // The app carries the request out as main.rs does.
    let req = h.state_mut().grid.request.take();
    assert_eq!(req, Some(crate::grid::Request::Map(crate::grid::MapCmd::Properties, 0x210)));
    {
        let s = h.state_mut();
        let found = s.grid.map_at(0x210).cloned().unwrap();
        s.maps.map_command(crate::grid::MapCmd::Properties, &s.project, &found.pack_id, &found.map_id);
    }
    h.run();
    let f = h.state().maps.form.as_ref().expect("properties open");
    assert_eq!(f.editing.as_deref(), Some(l.map_id.as_str()));
}

#[test]
fn a_click_on_a_maps_bytes_picks_it_and_show_as_map_lays_the_view_out() {
    let mut h = harness();
    define_three_rows(&mut h); // 16 × 3 at 0x200, 8-bit
    h.key_press(Key::Escape);
    h.run();
    h.state_mut().maps.windows.clear();
    h.state_mut().maps.picked = None;
    h.state_mut().grid.keys_elsewhere = false;
    h.state_mut().grid.clear_selection();
    h.run();
    h.state_mut().grid.scroll_to_offset(0x1F0);
    h.run();
    let p = h.state().grid.cell_center(0x214).expect("in view");
    let (b, m) = (egui::PointerButton::Primary, egui::Modifiers::NONE);
    h.event(egui::Event::PointerMoved(p));
    h.run();
    h.event(egui::Event::PointerButton { pos: p, button: b, pressed: true, modifiers: m });
    h.run();
    h.event(egui::Event::PointerButton { pos: p, button: b, pressed: false, modifiers: m });
    h.run();
    let clicked = h.state_mut().grid.clicked_map.take().expect("the click names the map");
    {
        let s = h.state_mut();
        s.maps.pick(&s.project, &clicked.0, &clicked.1);
    }
    let map_id = h.state().grid.map_labels[0].map_id.clone();
    assert_eq!(h.state().maps.picked().map(|(_, m)| m.to_string()), Some(map_id));
    // Show as map: a 16-bit LoHi 6 × 6 table with a factor.
    let mut t = h.state().project.pack_list().next().unwrap().0.maps[0].clone();
    t.storage = DataMode::U16LoHi;
    t.columns = 6;
    t.rows = 6;
    t.address = 0x300;
    t.factor = 0.5;
    let g = &mut h.state_mut().grid;
    g.show_as_map(&t);
    assert_eq!(g.view.mode, DataMode::U16LoHi);
    assert_eq!(g.columns, 6, "one map row per line");
    assert_eq!(g.origin, 0x300);
    assert_eq!(g.cursor, 0x300);
    assert_eq!(g.view.base, le_core::view::Base::Decimal);
    assert_eq!(g.view.factor, 0.5);
}

#[test]
fn a_double_click_on_a_maps_bytes_asks_to_open_it_and_the_toolbar_works() {
    let mut h = harness();
    define_three_rows(&mut h);
    h.key_press(Key::Escape);
    crate::tests::settled(&mut h);
    settle(h.state_mut());
    h.state_mut().maps.windows.clear();
    h.state_mut().grid.keys_elsewhere = false;
    h.state_mut().grid.scroll_to_offset(0x1F0);
    crate::tests::settled(&mut h);
    crate::tests::settled(&mut h);
    let p = h.state().grid.cell_center(0x214).expect("in view");
    let m = egui::Modifiers::NONE;
    h.event(egui::Event::PointerMoved(p));
    crate::tests::settled(&mut h);
    for _ in 0..2 {
        h.event(egui::Event::PointerButton { pos: p, button: egui::PointerButton::Primary, pressed: true, modifiers: m });
        h.step();
        h.event(egui::Event::PointerButton { pos: p, button: egui::PointerButton::Primary, pressed: false, modifiers: m });
        h.step();
    }
    let map_id = h.state().project.pack_list().next().unwrap().0.maps[0].map_id.clone();
    assert_eq!(h.state_mut().grid.opened_map.take().map(|(_, m)| m), Some(map_id));
    // The toolbar: view by item type, IDs, and a search that clears.
    h.get_by_label("Map view").click();
    crate::tests::settled(&mut h);
    h.get_by_label("View by item type").click();
    crate::tests::settled(&mut h);
    h.get_by_label("Show IDs").click();
    crate::tests::settled(&mut h);
    h.key_press(Key::Escape);
    crate::tests::settled(&mut h);
    assert_eq!(h.state().maps.controls.view_by, crate::maps_ui::list::ViewBy::ItemType);
    assert!(h.state().maps.controls.show_ids);
    h.get_by_label("Search maps").focus();
    crate::tests::settled(&mut h);
    h.get_by_label("Search maps").type_text("nothing like this");
    crate::tests::settled(&mut h);
    crate::tests::settled(&mut h);
    assert_eq!(h.state().maps.controls.search, "nothing like this");
    h.get_by_label("Clear search").click();
    crate::tests::settled(&mut h);
    assert!(h.state().maps.controls.search.is_empty());
}

#[test]
fn the_filter_buttons_hide_maps_and_off_shows_them_again() {
    let mut h = harness();
    define_three_rows(&mut h);
    h.key_press(Key::Escape);
    h.run();
    settle(h.state_mut());
    h.state_mut().maps.windows.clear();
    h.run();
    let name = h.state().project.pack_list().next().unwrap().0.maps[0].name.clone();
    assert!(h.query_by_label(&name).is_some());
    let only_zero = !h.state().grid.image.data()[0x200..0x230].iter().all(|b| *b == 0);
    assert!(only_zero, "the test map holds non-zero bytes");
    h.get_by_label("Filters").click();
    h.run();
    h.get_by_label("Only 0").click();
    h.run();
    h.key_press(Key::Escape);
    h.run();
    assert!(h.query_by_label(&name).is_none(), "hidden by Content: only 0");
    h.run();
    assert!(h.query_by_label_contains("hidden").is_some(), "a chip line under the toolbar");
    h.get_by_label_contains("✕").click();
    h.run();
    h.run();
    assert!(h.query_by_label(&name).is_some());
}

#[test]
fn a_flag_has_a_set_box_and_a_constant_a_slider() {
    let mut h = harness();
    {
        let s = h.state_mut();
        let element = s.project.manifest().elements[0].element_id.clone();
        let mut flag = MapDef::new("VATS enable", &element, 0x300, 1, 1, DataMode::U8);
        flag.bits = Some(maps::BitField { offset: 2, width: 1 });
        let limit = MapDef::new("Spark limit", &element, 0x301, 1, 1, DataMode::U8);
        let mut pack = Pack::new("Editable definitions", Origin::User);
        pack.maps = vec![flag.clone(), limit.clone()];
        s.maps.change_packs(&mut s.project, "new pack", vec![(pack.pack_id.clone(), Some(pack.clone()))]);
        settle(s);
        s.maps.open_window(&pack.pack_id, &flag.map_id);
    }
    h.run();
    h.run();
    let before = h.state().grid.image.data()[0x300];
    assert_eq!(before & 0x04, 0, "0x300 % 200 = A8h has bit 2 clear");
    h.get_by_label("Flag set").click();
    h.run();
    assert_eq!(h.state().grid.image.data()[0x300], before | 0x04, "only bit 2 changed");
    h.state_mut().grid.undo();
    assert_eq!(h.state().grid.image.data()[0x300], before);
    // A constant shows a slider over what a byte holds.
    h.state_mut().maps.windows.clear();
    let (pid, mid) = {
        let p = h.state().project.pack_list().next().unwrap().0;
        (p.pack_id.clone(), p.maps[1].map_id.clone())
    };
    h.state_mut().maps.open_window(&pid, &mid);
    h.run();
    h.run();
    assert!(h.query_by_label("Constant value").is_some());
    assert_eq!(single_range(&h.state().project.pack(&pid).unwrap().maps[1]), Some((0.0, 255.0)));
}

#[test]
fn the_item_summary_lists_values_and_picks_a_clicked_item() {
    let mut h = harness();
    let flag_id = {
        let s = h.state_mut();
        let element = s.project.manifest().elements[0].element_id.clone();
        let mut flag = MapDef::new("VATS enable", &element, 0x300, 1, 1, DataMode::U8);
        flag.bits = Some(maps::BitField { offset: 3, width: 1 });
        let mut limit = MapDef::new("Spark limit", &element, 0x301, 1, 1, DataMode::U8);
        limit.unit = "deg".into();
        let table = MapDef::new("Spark table", &element, 0x400, 4, 2, DataMode::U8);
        let mut pack = Pack::new("XDF", Origin::Imported);
        pack.maps = vec![flag.clone(), limit, table];
        s.maps.change_packs(&mut s.project, "new pack", vec![(pack.pack_id.clone(), Some(pack))]);
        settle(s);
        s.maps.summary_open = true;
        flag.map_id
    };
    h.run();
    h.run();
    // 0x300 holds A8h: bit 3 is set. 0x301 holds A9h = 169.
    assert!(h.query_by_label("Set").is_some() || h.query_by_label_contains("Set").is_some());
    assert!(h.query_by_label("169 deg").is_some());
    assert!(h.query_by_label("(4×2)").is_some());
    h.get_all_by_label("VATS enable").last().unwrap().click();
    h.run();
    assert_eq!(h.state().maps.picked().map(|(_, m)| m.to_string()), Some(flag_id));
    assert_eq!(h.state().grid.cursor, 0x300);
}

#[test]
fn the_map_manager_shows_a_pack_and_switches_its_language_with_undo() {
    let mut h = harness();
    let pack_id = {
        let s = h.state_mut();
        let element = s.project.manifest().elements[0].element_id.clone();
        let mut boost = MapDef::new("Ladedruck", &element, 0x100, 4, 2, DataMode::U8);
        boost.translations.insert("en".into(), le_core::languages::MapText { name: "Boost".into(), description: String::new() });
        let spark = MapDef::new("Zündwinkel", &element, 0x200, 4, 2, DataMode::U8);
        let mut pack = Pack::new("Werk", Origin::User);
        pack.language = Some("de".into());
        pack.maps = vec![boost, spark];
        let id = pack.pack_id.clone();
        s.maps.change_packs(&mut s.project, "new pack", vec![(id.clone(), Some(pack))]);
        settle(s);
        s.maps.open_manager(Some(&id), None);
        id
    };
    h.run();
    h.run();
    assert!(h.query_by_label_contains("Map manager").is_some());
    assert!(h.query_by_label_contains(&le_core::project::pack_file(&pack_id)).is_some(), "the pack's file is shown");
    assert!(h.query_by_label_contains("1 of 2").is_some(), "English covers one map of two");
    // Pictures with the render-tests feature and LT_RENDER_DIR set (they need a graphics adapter).
    let picture = |h: &mut egui_kittest::Harness<'static, State>, name: &str| {
        #[cfg(feature = "render-tests")]
        if let Some(out) = std::env::var_os("LT_RENDER_DIR") {
            h.render().expect("a graphics adapter").save(std::path::Path::new(&out).join(name)).unwrap();
        }
        let _ = (h, name);
    };
    picture(&mut h, "map-manager-maps.png");
    let names = |s: &State| s.project.pack(&pack_id).unwrap().maps.iter().map(|m| m.name.clone()).collect::<Vec<_>>();
    {
        let s = h.state_mut();
        s.maps.show_in(&mut s.project, None, "en");
        settle(s);
        assert_eq!(names(s), vec!["Boost", "Zündwinkel"]);
        assert_eq!(s.project.pack(&pack_id).unwrap().language.as_deref(), Some("en"));
        assert!(s.grid.changes.undo_label().is_some_and(|l| l.starts_with("show maps in")));
        s.grid.undo();
        settle(s);
        assert_eq!(names(s), vec!["Ladedruck", "Zündwinkel"], "undo switches back");
    }
    h.run();
    h.get_by_label("Languages").click();
    h.run();
    h.run();
    assert!(h.query_by_label("Name (en)").is_some(), "the translations table");
    assert!(h.query_by_label_contains("Translate missing online").is_some());
    picture(&mut h, "map-manager-languages.png");
    h.get_all_by_label("Maps").last().unwrap().click();
    h.run();
    h.get_all_by_label("Ladedruck").last().unwrap().click();
    h.run();
    h.get_all_by_label("Definition").next().unwrap().click();
    h.run();
    h.run();
    h.get_by_label("Chosen map");
    h.get_by_role_and_label(egui::Role::Label, "Ladedruck");
    h.get_by_label("Apply");
    h.get_by_label("Revert");
    picture(&mut h, "map-manager-definition.png");
}

#[test]
fn the_map_manager_edits_a_packs_value_tables_as_undoable_steps() {
    let mut h = harness();
    let pack_id = {
        let s = h.state_mut();
        let element = s.project.manifest().elements[0].element_id.clone();
        let mut gear = MapDef::new("Gear", &element, 0x100, 2, 1, DataMode::U8);
        gear.value_table = Some("gear".into());
        let mut pack = Pack::new("Gears", Origin::User);
        pack.maps = vec![gear];
        pack.value_tables
            .push(maps::ValueTable { entries: vec![maps::ValueEntry::new(0, None, "Neutral")], ..maps::ValueTable::new("gear", "Gear") });
        let id = pack.pack_id.clone();
        s.maps.change_packs(&mut s.project, "new pack", vec![(id.clone(), Some(pack))]);
        settle(s);
        s.maps.open_manager(Some(&id), None);
        id
    };
    h.run();
    h.run();
    h.get_all_by_label("Value tables").last().unwrap().click();
    h.run();
    h.run();
    assert!(h.query_by_label_contains("Numbers named by text").is_some());
    h.get_all_by_label_contains("Gear (1)").last().unwrap().click();
    h.run();
    h.run();
    assert_eq!(h.state().maps.manager.table_entries, "0 = Neutral");
    // Type new entries and apply: one undo step, and the map shows the new text.
    h.state_mut().maps.manager.table_entries = "0 = Park\n1..6 = Gear {value}".into();
    h.state_mut().maps.manager.table_dirty = true;
    h.run();
    h.get_by_label("Apply").click();
    h.run();
    h.run();
    let after = h.state().project.pack(&pack_id).unwrap().clone();
    assert_eq!(after.value_tables[0].entries.len(), 2);
    assert_eq!(after.maps[0].text_of(3).as_deref(), Some("Gear 3"));
    settle(h.state_mut());
    let label = h.state().grid.changes.undo_label();
    assert!(label.is_some_and(|l| l.contains("value table")), "{label:?}");
    h.state_mut().grid.undo();
    settle(h.state_mut());
    assert_eq!(h.state().project.pack(&pack_id).unwrap().value_tables[0].entries.len(), 1, "undo puts the table back");
    // Entries that do not read are not applied.
    h.run();
    h.state_mut().maps.manager.table_entries = "zero = Park".into();
    h.state_mut().maps.manager.table_dirty = true;
    h.run();
    assert!(h.query_by_label_contains("is not a whole number").is_some());
    // A table a map uses cannot be removed.
    h.state_mut().maps.manager.table_entries = "0 = Neutral".into();
    h.state_mut().maps.manager.table_dirty = false;
    h.run();
    assert!(egui_kittest::kittest::NodeT::accesskit_node(&h.get_by_label("Remove table")).is_disabled(), "the Gear map uses it");
}

#[test]
fn a_patch_is_made_from_changes_then_applied_and_removed() {
    let mut h = harness();
    {
        let s = h.state_mut();
        let orig = s.grid.image.data()[0x200..0x202].to_vec();
        let p = Proposal::bytes(&s.grid.image, 0x200, &[0x12, 0x34], "type").unwrap();
        s.grid.commit(p);
        s.maps.patches_open = true;
        s.maps.patches.name = "Immo off".into();
        settle(s);
        assert_ne!(orig, vec![0x12, 0x34]);
    }
    h.run();
    h.get_by_label("Make patch").click();
    h.run();
    {
        let s = h.state_mut();
        let patch = s.project.pack_list().flat_map(|(p, _)| p.patches.clone()).next().expect("the patch was made");
        assert_eq!((patch.name.as_str(), patch.entries.len(), patch.entries[0].address), ("Immo off", 1, 0x200));
        assert_eq!(patch.state(&s.grid.image), le_core::patches::PatchState::Applied);
        // Take the edit back: the patch is now off.
        s.grid.undo();
        assert_eq!(patch.state(&s.grid.image), le_core::patches::PatchState::Off);
    }
    h.run();
    assert!(h.query_by_label("not applied").is_some());
    h.get_by_label("Apply").click();
    h.run();
    assert_eq!(&h.state().grid.image.data()[0x200..0x202], &[0x12, 0x34]);
    assert!(h.query_by_label("applied").is_some());
    h.get_by_label("Remove").click();
    h.run();
    assert_ne!(&h.state().grid.image.data()[0x200..0x202], &[0x12, 0x34]);
    // Deleting it is a pack change that undo can take back.
    h.get_by_label("Delete").click();
    h.run();
    assert!(h.state().project.pack_list().all(|(p, _)| p.patches.is_empty()));
}

#[test]
fn map_labels_show_the_name_and_the_id_only_when_asked() {
    let mut m = le_core::maps::MapDef::new("x", "e", 0, 1, 1, DataMode::U8);
    m.name = "Boost limit".into();
    m.symbol = "sample:mappack:6b09".into();
    assert_eq!(label_of(&m, false), "Boost limit");
    assert_eq!(label_of(&m, true), "Boost limit  (sample:mappack:6b09)");
    m.name.clear();
    assert_eq!(label_of(&m, false), "sample:mappack:6b09");
}
