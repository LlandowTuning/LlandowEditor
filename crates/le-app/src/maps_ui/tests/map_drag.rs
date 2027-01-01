//! Moving and duplicating maps with the mouse in the hex view.
use super::*;

type Ui = egui_kittest::Harness<'static, State>;

/// "Boost 1", 4 × 2 at 200 with its X axis just before it at 1FC.
fn one_map() -> Ui {
    let mut h = harness();
    let s = h.state_mut();
    let mut pack = Pack::new("Set", Origin::User);
    let mut map = MapDef::new("Boost 1", &element_of(&s.project), 0x200, 4, 2, DataMode::U8);
    map.x_axis.source =
        maps::AxisSource::Memory { address: 0x1FC, storage: DataMode::U8, signed: false, factor: 1.0, offset: 0.0, formula: None };
    pack.maps.push(map);
    s.project.save_pack(pack).unwrap();
    h.run();
    h.state_mut().grid.scroll_to_offset(0x1C0);
    h.run();
    h
}

fn select_map(h: &mut Ui) {
    h.state_mut().grid.sel.add_cells(vec![0x200..0x208]);
    h.run();
}

fn pointer(h: &mut Ui, at: usize, pressed: Option<bool>, modifiers: egui::Modifiers) {
    let pos = h.state().grid.cell_center(at).expect("in view");
    h.event(egui::Event::ModifiersChanged(modifiers));
    h.event(egui::Event::PointerMoved(pos));
    if let Some(pressed) = pressed {
        h.event(egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers });
    }
    h.run();
}

fn places(h: &Ui) -> Vec<(String, u64, usize)> {
    let axis = |m: &MapDef| m.axis_ranges(maps::AxisDir::X)[0].start;
    h.state().project.pack_list().flat_map(|(p, _)| p.maps.iter().map(|m| (m.name.clone(), m.address, axis(m)))).collect()
}

const NONE: egui::Modifiers = egui::Modifiers::NONE;
const ALT: egui::Modifiers = egui::Modifiers::ALT;

#[test]
fn dragging_a_selected_map_moves_it_and_its_axis_in_one_step() {
    let mut h = one_map();
    let bytes = h.state().grid.image.data().to_vec();
    select_map(&mut h);
    pointer(&mut h, 0x202, Some(true), ALT);
    // Alt is needed for the press only.
    pointer(&mut h, 0x215, None, NONE);
    assert_eq!(h.state().grid.map_preview, Some((0x213..0x21B, 4)), "held by its third cell");
    assert_eq!(h.state().grid.note.as_deref(), Some("move Boost 1 to 213"));
    assert_eq!(places(&h), [("Boost 1".into(), 0x200, 0x1FC)], "nothing changes before the drop");
    pointer(&mut h, 0x222, Some(false), NONE);
    h.run();
    assert_eq!(places(&h), [("Boost 1".into(), 0x220, 0x21C)]);
    assert_eq!(h.state().grid.note.as_deref(), Some("Boost 1 moved to 220"));
    let s = h.state_mut();
    assert_eq!(s.grid.image.data(), bytes, "bytes stay where they are");
    assert_eq!(s.grid.sel.cells, vec![0x220..0x228], "it can be dragged on");
    assert!(s.grid.map_preview.is_none() && s.grid.map_drag.is_none());
    assert_eq!(s.maps.undo_steps.len(), 1);
    let (_, changes, _) = s.maps.undo_steps.pop().unwrap();
    assert!(s.maps.put_back(&mut s.project, changes.into_iter().map(|c| (c.pack_id, c.before)).collect(), None));
    assert_eq!(places(&h), [("Boost 1".into(), 0x200, 0x1FC)]);
}

#[test]
fn with_ctrl_a_copy_is_dropped_instead() {
    let mut h = one_map();
    select_map(&mut h);
    pointer(&mut h, 0x200, Some(true), ALT);
    pointer(&mut h, 0x240, None, egui::Modifiers::CTRL);
    pointer(&mut h, 0x240, Some(false), egui::Modifiers::CTRL);
    h.run();
    assert_eq!(places(&h), [("Boost 1".into(), 0x200, 0x1FC), ("Boost 2".into(), 0x240, 0x23C)]);
    assert_eq!(h.state().maps.undo_steps.len(), 1);
    assert_eq!(h.state().grid.note.as_deref(), Some("Boost 2 duplicated at 240"));
}

#[test]
fn a_copy_dropped_on_its_source_says_that_they_overlap() {
    let mut h = one_map();
    select_map(&mut h);
    pointer(&mut h, 0x200, Some(true), ALT);
    pointer(&mut h, 0x204, None, egui::Modifiers::CTRL);
    pointer(&mut h, 0x204, Some(false), egui::Modifiers::CTRL);
    h.run();
    assert_eq!(places(&h), [("Boost 1".into(), 0x200, 0x1FC), ("Boost 2".into(), 0x204, 0x200)]);
    let note = h.state().grid.note.clone().unwrap();
    assert!(note.starts_with("Boost 2 duplicated at 204. It now overlaps Boost 1 at "), "{note}");
}

#[test]
fn of_two_maps_on_the_same_cells_the_one_picked_in_the_list_is_moved() {
    let mut h = one_map();
    let s = h.state_mut();
    let mut pack = s.project.pack_list().next().unwrap().0.clone();
    let mut copy = pack.maps[0].clone();
    (copy.map_id, copy.name) = (maps::new_id(), "Boost 1 copy".into());
    let (pack_id, copy_id) = (pack.pack_id.clone(), copy.map_id.clone());
    pack.maps.push(copy);
    s.project.save_pack(pack).unwrap();
    s.maps.shared_packs_changed(&s.project);
    h.run();
    let s = h.state_mut();
    s.maps.pick(&s.project, &pack_id, &copy_id);
    select_map(&mut h);
    pointer(&mut h, 0x200, Some(true), ALT);
    pointer(&mut h, 0x220, None, NONE);
    pointer(&mut h, 0x220, Some(false), NONE);
    h.run();
    assert_eq!(places(&h), [("Boost 1".into(), 0x200, 0x1FC), ("Boost 1 copy".into(), 0x220, 0x21C)]);
    let note = h.state().grid.note.clone().unwrap();
    assert!(note.contains("Its X axis was shared with Boost 1"), "{note}");
}

#[test]
fn a_plain_drag_on_a_selected_map_selects_cells_as_it_always_did() {
    let mut h = one_map();
    select_map(&mut h);
    pointer(&mut h, 0x201, Some(true), NONE);
    assert!(h.state().grid.map_drag.is_none());
    pointer(&mut h, 0x203, None, NONE);
    pointer(&mut h, 0x203, Some(false), NONE);
    h.run();
    assert_eq!(places(&h), [("Boost 1".into(), 0x200, 0x1FC)]);
    assert_eq!(h.state().grid.full_selection().ranges(&h.state().grid.layout()), vec![0x201..0x204]);
    assert!(h.state().maps.undo_steps.is_empty());
}

#[test]
fn escape_and_a_drop_off_the_file_leave_the_map() {
    let mut h = one_map();
    select_map(&mut h);
    pointer(&mut h, 0x200, Some(true), ALT);
    pointer(&mut h, 0x220, None, NONE);
    h.key_press(Key::Escape);
    h.run();
    assert!(h.state().grid.map_drag.is_none() && h.state().grid.map_preview.is_none());
    pointer(&mut h, 0x220, Some(false), NONE);
    assert_eq!(places(&h), [("Boost 1".into(), 0x200, 0x1FC)]);

    // At the start of the file the cells would fit, the axis before them not.
    let s = h.state_mut();
    let mut pack = s.project.pack_list().next().unwrap().0.clone();
    pack.maps[0] = pack.maps[0].moved_by(-0x1F0, 4096).unwrap();
    s.project.save_pack(pack).unwrap();
    s.maps.shared_packs_changed(&s.project);
    s.grid.scroll_to_offset(0);
    h.run();
    h.state_mut().grid.clear_selection();
    h.state_mut().grid.sel.add_cells(vec![0x10..0x18]);
    h.run();
    pointer(&mut h, 0x10, Some(true), ALT);
    pointer(&mut h, 0x02, None, NONE);
    assert!(h.state().grid.map_preview.is_none(), "no place to show");
    pointer(&mut h, 0x02, Some(false), NONE);
    h.run();
    assert_eq!(places(&h), [("Boost 1".into(), 0x10, 0x0C)]);
    assert!(h.state().maps.undo_steps.is_empty());
}

#[test]
fn a_drag_inside_a_map_that_is_not_selected_still_selects_cells() {
    let mut h = one_map();
    pointer(&mut h, 0x200, Some(true), NONE);
    pointer(&mut h, 0x203, None, NONE);
    pointer(&mut h, 0x203, Some(false), NONE);
    assert_eq!(places(&h), [("Boost 1".into(), 0x200, 0x1FC)]);
    assert_eq!(h.state().grid.full_selection().ranges(&h.state().grid.layout()), vec![0x200..0x204]);
    // And a click on a selected map is a click, with Alt held too.
    h.state_mut().grid.clear_selection();
    select_map(&mut h);
    pointer(&mut h, 0x205, Some(true), ALT);
    pointer(&mut h, 0x205, Some(false), ALT);
    assert_eq!(h.state().grid.cursor, 0x205);
    assert!(!h.state().grid.has_selection());
    assert!(h.state().grid.clicked_map.is_some());
}

#[test]
fn the_menu_starts_a_drag_that_ends_with_a_click() {
    let mut h = one_map();
    let pos = h.state().grid.cell_center(0x201).unwrap();
    h.event(egui::Event::PointerMoved(pos));
    h.run();
    for pressed in [true, false] {
        h.event(egui::Event::PointerButton { pos, button: egui::PointerButton::Secondary, pressed, modifiers: NONE });
        h.run();
    }
    h.get_by_label("Drag map").click();
    h.run();
    assert!(h.state().grid.map_drag.is_some());
    pointer(&mut h, 0x211, None, NONE);
    assert_eq!(h.state().grid.map_preview, Some((0x210..0x218, 4)));
    pointer(&mut h, 0x211, Some(true), NONE);
    pointer(&mut h, 0x211, Some(false), NONE);
    h.run();
    assert_eq!(places(&h), [("Boost 1".into(), 0x210, 0x20C)]);
}

#[test]
fn a_map_from_a_source_cannot_be_dragged() {
    let mut h = one_map();
    let s = h.state_mut();
    let mut source = Pack::new("Imported", Origin::Imported);
    source.maps.push(MapDef::new("Supplied", &element_of(&s.project), 0x220, 4, 1, DataMode::U8));
    s.project.save_pack(source).unwrap();
    h.run();
    h.state_mut().grid.sel.add_cells(vec![0x220..0x224]);
    h.run();
    pointer(&mut h, 0x220, Some(true), ALT);
    assert!(h.state().grid.map_drag.is_none());
    pointer(&mut h, 0x220, Some(false), ALT);
}

#[test]
fn a_map_drag_and_an_edge_drag_are_never_both_waiting_for_the_click() {
    let mut h = one_map();
    let pos = h.state().grid.cell_center(0x201).unwrap();
    let choose = |h: &mut Ui, item: &str| {
        h.event(egui::Event::PointerMoved(pos));
        h.run();
        for pressed in [true, false] {
            h.event(egui::Event::PointerButton { pos, button: egui::PointerButton::Secondary, pressed, modifiers: NONE });
            h.run();
        }
        h.get_by_label(item).click();
        h.run();
    };
    choose(&mut h, "Drag start");
    assert!(h.state().grid.edge_drag.is_some());
    choose(&mut h, "Drag map");
    assert!(h.state().grid.map_drag.is_some() && h.state().grid.edge_drag.is_none());
    choose(&mut h, "Drag end");
    assert!(h.state().grid.map_drag.is_none() && h.state().grid.edge_drag.is_some());
}
