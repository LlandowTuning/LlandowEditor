//! Copying properties of one map and pasting them onto others.
use super::*;

type Ui = egui_kittest::Harness<'static, State>;

/// "Source" at 100 with scaling and a value table, "Next" at 200, "Behind" at
/// 204 and "Table" at 300, all four bytes long.
fn maps_in_a_row() -> Ui {
    let mut h = harness();
    let s = h.state_mut();
    let element = element_of(&s.project);
    let mut pack = Pack::new("Set", Origin::User);
    for (name, address) in [("Source", 0x100), ("Next", 0x200), ("Behind", 0x204), ("Table", 0x300)] {
        pack.maps.push(MapDef::new(name, &element, address, 4, 1, DataMode::U8));
    }
    let mut table = maps::ValueTable::new("states", "States");
    table.entries.push(maps::ValueEntry::new(0, None, "Off"));
    pack.value_tables.push(table);
    let source = &mut pack.maps[0];
    (source.storage, source.factor, source.unit) = (DataMode::U16HiLo, 0.5, "Nm".into());
    source.value_table = Some("states".into());
    s.project.save_pack(pack).unwrap();
    h.run();
    h
}

fn copy(h: &mut Ui, tick: &[&str]) {
    h.get_by_label("Source").click_secondary();
    h.run();
    h.get_by_label("Copy properties…").click();
    h.run();
    for label in tick {
        h.get_by_label(label).click();
        h.run();
    }
    h.get_by_label("Copy").click();
    h.run();
}

fn select(h: &mut Ui, names: &[&str]) {
    for (i, name) in names.iter().enumerate() {
        h.get_by_label(name).click_modifiers(if i == 0 { egui::Modifiers::NONE } else { egui::Modifiers::CTRL });
        h.run();
    }
}

fn pack(h: &Ui) -> Pack {
    h.state().project.pack_list().next().unwrap().0.clone()
}

#[test]
fn a_paste_is_previewed_then_applied_as_one_undo_step() {
    let mut h = maps_in_a_row();
    let (before, bytes) = (pack(&h), h.state().grid.image.data().to_vec());
    copy(&mut h, &["Storage", "Value table"]);
    select(&mut h, &["Next", "Table"]);
    h.get_by_label("Paste properties…").click();
    h.run();
    h.get_all_by_label("8-bit → 16-bit HiLo").next().unwrap();
    assert_eq!(h.get_all_by_label("covers 8 bytes instead of 4").count(), 2);
    h.get_by_label("overlaps Behind at 204–207");
    assert_eq!(pack(&h), before, "a preview changes nothing");
    h.get_by_label("Paste onto 2 maps").click();
    h.run();
    let after = pack(&h);
    for i in [1, 3] {
        let m = &after.maps[i];
        assert_eq!((m.storage, m.factor, m.unit.as_str()), (DataMode::U16HiLo, 0.5, "Nm"));
        assert_eq!(m.value_table.as_deref(), Some("states"));
        assert_eq!((&m.name, m.address, &m.map_id), (&before.maps[i].name, before.maps[i].address, &before.maps[i].map_id));
    }
    assert_eq!(after.maps[2], before.maps[2]);
    assert_eq!(after.value_tables, before.value_tables, "the pack already has the table");
    let s = h.state_mut();
    assert_eq!(s.maps.undo_steps.len(), 1);
    let (_, changes, _) = s.maps.undo_steps.pop().unwrap();
    assert!(s.maps.put_back(&mut s.project, changes.into_iter().map(|c| (c.pack_id, c.before)).collect(), None));
    assert_eq!(s.grid.image.data(), bytes);
    assert_eq!(pack(&h), before);
}

#[test]
fn an_unticked_map_is_left_out_and_one_past_the_file_cannot_be_ticked() {
    let mut h = maps_in_a_row();
    let mut p = pack(&h);
    p.maps[3].address = 4096 - 4;
    h.state_mut().project.save_pack(p).unwrap();
    h.run();
    copy(&mut h, &["Storage"]);
    select(&mut h, &["Next", "Behind", "Table"]);
    h.get_by_label("Paste properties…").click();
    h.run();
    h.get_by_label_contains("Left out: it runs past the end of the file");
    h.get_by_label("Next · 200").click();
    h.run();
    assert!(h.query_by_label_contains("overlaps").is_none(), "Next stays as it was");
    h.get_by_label("Paste onto 1 map").click();
    h.run();
    let storage: Vec<_> = pack(&h).maps.iter().map(|m| m.storage).collect();
    assert_eq!(storage, [DataMode::U16HiLo, DataMode::U8, DataMode::U16HiLo, DataMode::U8]);
}

#[test]
fn a_value_table_goes_along_to_another_map_set() {
    let mut h = maps_in_a_row();
    let s = h.state_mut();
    let mut other = Pack::new("Other", Origin::User);
    other.maps.push(MapDef::new("Elsewhere", &element_of(&s.project), 0x400, 1, 1, DataMode::U8));
    let id = other.pack_id.clone();
    s.project.save_pack(other).unwrap();
    h.run();
    copy(&mut h, &["Value table"]);
    h.get_by_label("Elsewhere").click_secondary();
    h.run();
    h.get_by_label("Paste properties…").click();
    h.run();
    h.get_by_label("none → States");
    h.get_by_label("Paste onto 1 map").click();
    h.run();
    let other = h.state().project.pack(&id).unwrap();
    assert_eq!(other.maps[0].value_table.as_deref(), Some("states"));
    assert_eq!(other.value_tables, pack(&h).value_tables);
}

#[test]
fn source_and_read_only_maps_are_never_changed() {
    let mut h = maps_in_a_row();
    let mut p = pack(&h);
    p.maps[1].read_only = true;
    let mut source = Pack::new("Imported", Origin::Imported);
    source.maps.push(MapDef::new("Supplied", &p.maps[0].element_id, 0x500, 1, 1, DataMode::U8));
    let s = h.state_mut();
    s.project.save_pack(p).unwrap();
    s.project.save_pack(source).unwrap();
    h.run();
    copy(&mut h, &[]);
    select(&mut h, &["Next", "Table"]);
    h.get_by_label("Paste properties…").click();
    h.run();
    h.get_by_label("Left out: Read-only definition");
    h.get_by_label("Paste onto 1 map");
    h.get_by_label("Cancel").click();
    h.run();
    h.get_by_label("Supplied").click_secondary();
    h.run();
    assert!(h.query_by_label("Copy properties…").is_some(), "a source map can be copied from");
}
