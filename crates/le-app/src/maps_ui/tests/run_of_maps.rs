//! Defining maps one after another, and creating several from one.
use super::*;

type Ui = egui_kittest::Harness<'static, State>;

fn with_maps(list: &[(&str, u64)]) -> Ui {
    let mut h = harness();
    let s = h.state_mut();
    let element = element_of(&s.project);
    let mut pack = Pack::new("Set", Origin::User);
    for (name, address) in list {
        pack.maps.push(MapDef::new(name, &element, *address, 8, 2, DataMode::U8));
    }
    s.project.save_pack(pack).unwrap();
    h.run();
    h
}

fn found(h: &Ui) -> Vec<(String, u64)> {
    h.state().project.pack_list().flat_map(|(p, _)| p.maps.iter().map(|m| (m.name.clone(), m.address))).collect()
}

fn open_creator(h: &mut Ui, name: &str) {
    h.get_by_label(name).click_secondary();
    h.run();
    h.get_by_label("Create several maps…").click();
    h.run();
}

#[test]
fn a_run_is_previewed_with_its_overlaps_and_created_in_one_step() {
    let mut h = with_maps(&[("Trim 1", 0x200), ("Other", 0x225)]);
    let bytes = h.state().grid.image.data().to_vec();
    open_creator(&mut h, "Trim 1");
    h.get_by_label("Trim 2");
    h.state_mut().maps.set_run_count(3);
    h.run();
    for label in ["210", "220", "230", "Trim 3", "Trim 4", "overlaps Other at 225–22F", "overlaps Other at 230–234"] {
        assert!(h.query_all_by_label(label).count() > 0, "{label}");
    }
    assert_eq!(found(&h).len(), 2, "a preview changes nothing");
    h.get_by_label("Create 3 maps").click();
    h.run();
    let expected = [("Trim 1", 0x200), ("Trim 2", 0x210), ("Trim 3", 0x220), ("Trim 4", 0x230), ("Other", 0x225)];
    assert_eq!(found(&h), expected.map(|(n, a)| (n.to_string(), a)));
    assert_eq!(h.state().grid.sel.cells, vec![0x210..0x240], "the new maps are selected");
    let s = h.state_mut();
    assert_eq!(s.maps.undo_steps.len(), 1);
    let (_, changes, _) = s.maps.undo_steps.pop().unwrap();
    assert!(s.maps.put_back(&mut s.project, changes.into_iter().map(|c| (c.pack_id, c.before)).collect(), None));
    assert_eq!(s.grid.image.data(), bytes);
    assert_eq!(found(&h).len(), 2);
}

#[test]
fn a_run_off_the_file_cannot_be_created() {
    let mut h = with_maps(&[("Trim", 0xFD0)]);
    open_creator(&mut h, "Trim");
    h.state_mut().maps.set_run_count(3);
    h.run();
    h.get_by_label_contains("runs past the end of the file");
    h.get_by_label_contains("1 of 3 cannot be created");
    h.get_by_label("Create 3 maps").click();
    h.run();
    assert_eq!(found(&h).len(), 1, "the button does nothing");
    h.state_mut().maps.set_run_count(2);
    h.run();
    h.get_by_label("Create 2 maps").click();
    h.run();
    assert_eq!(found(&h).len(), 3);
}

#[test]
fn defining_with_the_next_place_selected_goes_on_from_map_to_map() {
    let mut h = harness();
    h.state_mut().maps.define_next = true;
    h.state_mut().grid.view.mode = DataMode::U8;
    define_three_rows(&mut h); // 16 × 3 at 0x200
    let s = h.state_mut();
    assert!(s.maps.windows.is_empty(), "the map is not opened");
    assert_eq!(s.grid.sel.cells, vec![0x230..0x260], "the cells after it are ready");
    s.maps.next_map.as_mut().unwrap().columns = 8;
    s.maps.next_map.as_mut().unwrap().rows = 6;
    s.maps.define_from(&s.grid, Some(&s.project));
    h.run();
    h.key_press(Key::Enter);
    h.run();
    h.run();
    assert_eq!(sizes(h.state()), [(16, 3, 0x200), (8, 6, 0x230)], "the size expected there is filled in");
    assert_eq!(h.state().grid.sel.cells, vec![0x260..0x290]);
}

#[test]
fn the_next_place_is_not_selected_where_the_file_ends() {
    let mut h = harness();
    let s = h.state_mut();
    s.maps.define_next = true;
    s.grid.sel.add_cells(vec![0xFD0..0x1000]);
    s.maps.define_from(&s.grid, Some(&s.project));
    h.run();
    h.key_press(Key::Enter);
    h.run();
    h.run();
    assert_eq!(found(&h).len(), 1);
    assert!(h.state().maps.problem.as_deref().unwrap().contains("No room"), "{:?}", h.state().maps.problem);
    assert_eq!(h.state().grid.sel.cells, vec![0xFD0..0x1000]);
}

#[test]
fn the_box_in_the_dialog_is_kept_for_the_next_map() {
    let mut h = harness();
    let s = h.state_mut();
    s.grid.sel.add_cells(vec![0x200..0x230]);
    s.maps.define_from(&s.grid, Some(&s.project));
    h.run();
    assert!(!h.state().maps.define_next);
    h.get_by_label("Then select the space after it").click();
    h.run();
    assert!(h.state().maps.define_next);
    h.key_press(Key::Escape);
    h.run();
    let s = h.state_mut();
    s.maps.reset();
    assert!(s.maps.define_next, "another version keeps it");
}
