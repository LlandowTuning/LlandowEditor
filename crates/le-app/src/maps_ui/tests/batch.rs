use super::*;
use egui_kittest::kittest::NodeT;

pub(super) fn banks() -> egui_kittest::Harness<'static, State> {
    let mut h = harness_seeded(|bytes| {
        bytes[0x100..0x104].copy_from_slice(&[10, 20, 30, 40]);
        bytes[0x200..0x204].copy_from_slice(&[10, 21, 31, 40]);
        bytes[0x300..0x304].copy_from_slice(&[12, 22, 32, 42]);
    });
    let s = h.state_mut();
    let element = element_of(&s.project);
    let mut pack = Pack::new("Torque maps", Origin::User);
    for i in 1..=3 {
        let mut map = MapDef::new(&format!("Torque bank {i}"), &element, i * 0x100, 2, 2, DataMode::U8);
        map.unit = "Nm".into();
        pack.maps.push(map);
    }
    s.project.save_pack(pack).unwrap();
    h.run();
    h
}

#[cfg(feature = "render-tests")]
fn capture(h: &mut egui_kittest::Harness<'static, State>, name: &str) {
    if let Some(folder) = std::env::var_os("LT_RENDER_DIR") {
        h.render().expect("renderer").save(std::path::Path::new(&folder).join(name)).unwrap();
    }
}

#[test]
fn multi_map_preview_is_read_only_then_one_undo_restores_both_maps() {
    let mut h = banks();
    let before = h.state().grid.image.data().to_vec();
    h.get_by_label("Torque bank 1").click();
    h.run();
    h.get_by_label("Torque bank 3").click_modifiers(egui::Modifiers::CTRL);
    h.run();
    h.get_by_label("Edit selected maps (2)…").click();
    h.run();
    h.get_by_label("Value").click();
    h.run();
    h.get_by_label("Value").type_text("2");
    h.run();
    h.get_by_label("Preview changes").click();
    h.run();
    h.get_by_label_contains("R1 C1  ·  0x100");
    h.get_by_label_contains("Torque maps  ·  Torque bank 3").click();
    h.run();
    h.get_by_label_contains("R1 C1  ·  0x300");
    assert_eq!(h.state().grid.image.data(), &before);
    #[cfg(feature = "render-tests")]
    capture(&mut h, "multi-map.png");
    h.get_by_label("Apply selected").click();
    h.run();
    let mut expected = before.clone();
    expected[0x100..0x104].copy_from_slice(&[12, 22, 32, 42]);
    expected[0x300..0x304].copy_from_slice(&[14, 24, 34, 44]);
    assert_eq!(h.state().grid.image.data(), &expected);
    assert_eq!(h.state().project.working(0).unwrap(), &expected);
    assert_eq!(h.state().project.original(0).unwrap(), &before);
    h.state_mut().grid.undo();
    h.run();
    assert_eq!(h.state().project.working(0).unwrap(), &before);
}

#[test]
fn bank_sync_uses_only_chosen_target_and_cells_and_undo_restores_working_file() {
    let mut h = banks();
    let before = h.state().grid.image.data().to_vec();
    h.get_by_label("Torque bank 1").click_secondary();
    h.run();
    let (_, service) = le_services::testing::FakeServices::new().shared();
    h.state_mut().maps.hosted = Some(service);
    h.get_by_label("Compare code banks\u{2026}").click();
    h.run();
    assert!(h.get_by_label("Synchronise selected").accesskit_node().is_disabled());
    assert!(h.query_by_label_contains("retention").is_none());
    assert!(h.query_by_label("Cancel search").is_none());
    assert!(h.query_by_label("Include Torque bank 2 at 0x200").is_none());
    h.get_by_label("Find related maps").click();
    for _ in 0..100 {
        h.run();
        if h.query_by_label("Include Torque bank 2 at 0x200").is_some() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
    h.run();
    h.get_by_label("Synchronise selected").click();
    h.run();
    assert_eq!(h.state().grid.image.data(), &before);
    h.get_by_label("Include Torque bank 2 at 0x200").click();
    h.run();
    h.get_by_label_contains("R2 C1  ·  0x202").click();
    h.run();
    #[cfg(feature = "render-tests")]
    capture(&mut h, "code-banks.png");
    h.get_by_label("Synchronise selected").click();
    h.run();
    let mut expected = before.clone();
    expected[0x201] = 20;
    assert_eq!(h.state().grid.image.data(), &expected);
    assert_eq!(h.state().project.working(0).unwrap(), &expected);
    h.state_mut().grid.undo();
    h.run();
    assert_eq!(h.state().project.working(0).unwrap(), &before);
}

#[test]
fn range_selection_and_preview_invalidation_after_an_external_edit() {
    let mut h = banks();
    h.get_by_label("Torque bank 1").click();
    h.run();
    h.get_by_label("Torque bank 3").click_modifiers(egui::Modifiers::SHIFT);
    h.run();
    h.get_by_label("Edit selected maps (3)…").click();
    h.run();
    h.get_by_label("Value").click();
    h.run();
    h.get_by_label("Value").type_text("1");
    h.run();
    h.get_by_label("Preview changes").click();
    h.run();
    let g = &mut h.state_mut().grid;
    g.commit(Proposal::bytes(&g.image, 0x100, &[87], "other edit").unwrap());
    h.run();
    h.get_by_label_contains("working file changed");
    h.get_by_label("Apply selected").click();
    h.run();
    assert_eq!(h.state().project.working(0).unwrap()[0x100], 87);
}

#[test]
fn selected_property_changes_are_one_definition_undo_and_never_change_bytes() {
    let mut h = banks();
    let before = h.state().grid.image.data().to_vec();
    h.get_by_label("Torque bank 1").click();
    h.run();
    h.get_by_label("Torque bank 3").click_modifiers(egui::Modifiers::CTRL);
    h.run();
    h.get_by_label("Edit properties…").click();
    h.run();
    h.get_by_label("Precision").click();
    h.run();
    h.get_by_label("Apply to 2 maps").click();
    h.run();
    let s = h.state_mut();
    let pack = s.project.pack_list().next().unwrap().0;
    assert_eq!(pack.maps.iter().map(|m| m.precision).collect::<Vec<_>>(), vec![Some(2), None, Some(2)]);
    assert_eq!(s.maps.undo_steps.len(), 1);
    let (_, changes, _) = s.maps.undo_steps.pop().unwrap();
    assert!(s.maps.put_back(&mut s.project, changes.into_iter().map(|c| (c.pack_id, c.before)).collect(), None));
    assert!(s.project.pack_list().next().unwrap().0.maps.iter().all(|m| m.precision.is_none()));
    assert_eq!(s.grid.image.data(), before);
}

#[test]
fn saved_group_warns_on_divergence_and_omits_unselected_variants() {
    let mut h = banks();
    h.get_by_label("Torque bank 1").click();
    h.run();
    h.get_by_label("Torque bank 3").click_modifiers(egui::Modifiers::CTRL);
    h.run();
    h.get_by_label("Bank groups…").click();
    h.run();
    h.get_by_label("Group name").click();
    h.run();
    h.get_by_label("Group name").type_text("Approved");
    h.run();
    h.get_by_label("Save bank group").click();
    h.run();
    h.run();
    let bytes = std::fs::read(h.state().project.root().join("bank-groups.json")).unwrap();
    let file: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(file["schemaVersion"], 2);
    assert_eq!(file["groups"][0]["keepInStep"], false);
    assert_eq!(file["groups"][0]["targets"].as_array().unwrap().len(), 1);
    h.get_by_label_contains("4 differing cells");
    h.get_by_label("Review differences…").click();
    h.run();
    assert!(h.query_by_label("Include Torque bank 2 at 0x200").is_none());
    h.get_by_label("Include Torque bank 3 at 0x300").click();
    h.run();
    h.get_by_label("Synchronise selected").click();
    h.run();
    assert_eq!(&h.state().grid.image.data()[0x300..0x304], &[10, 20, 30, 40]);
    assert_eq!(&h.state().grid.image.data()[0x200..0x204], &[10, 21, 31, 40]);
    h.state_mut().grid.undo();
    h.run();
    h.run();
    h.get_by_label_contains("Bank groups · 1 warning");
}

#[test]
fn identical_addresses_in_different_memories_keep_separate_maps_and_writes_after_reopen() {
    let mut h = harness();
    let s = h.state_mut();
    let path = s.dir.join("two.ltproj");
    let mut project = two_elements(&path, &[1; 128]);
    let mut pack = Pack::new("Memories", Origin::User);
    for element in &project.manifest().elements {
        pack.maps.push(MapDef::new(&element.name, &element.element_id, 0, 1, 1, DataMode::U8));
    }
    project.save_pack(pack).unwrap();
    assert!(!project.set_active_index(2));
    for (index, value) in [(0, 10u8), (1, 22u8)] {
        assert!(project.set_active_index(index));
        let mut grid = crate::app::session::project_grid(&project, 1.);
        assert_eq!(grid.element_index, index);
        set_map_bands(Some(&project), &mut grid, false);
        assert_eq!(grid.map_labels.len(), 1);
        assert!(grid.map_labels[0].text.starts_with(&project.active_element().name));
        let edit = Proposal::bytes(&grid.image, 0, &[value], "Edit memory").unwrap();
        grid.commit(edit);
        grid.submit_edits(Some(&mut project), &mut s.maps).unwrap();
    }
    project.flush().unwrap();
    project.close();
    let p = Project::open(&path).unwrap();
    assert_eq!(p.working(0).unwrap()[0], 10);
    assert_eq!(p.working(1).unwrap()[0], 22);
    assert_eq!(p.original(0).unwrap()[0], 1);
    assert_eq!(p.original(1).unwrap()[0], 1);
}

#[test]
fn convert_selected_pressure_definitions_and_undo_without_touching_bytes() {
    let mut h = banks();
    let mut pack = h.state().project.pack_list().next().unwrap().0.clone();
    for m in &mut pack.maps[..2] {
        m.unit = "kPa".into();
        m.factor = 10.;
        m.bounds.max = Some(500.);
    }
    h.state_mut().project.save_pack(pack).unwrap();
    h.run();
    let before = h.state().grid.image.data().to_vec();
    for n in 1..=3 {
        h.get_by_label(&format!("Torque bank {n}")).click_modifiers(if n == 1 { egui::Modifiers::NONE } else { egui::Modifiers::CTRL });
        h.run();
    }
    h.get_by_label("Edit properties…").click();
    h.run();
    h.get_by_label("Convert units and scaling").click();
    h.run();
    for (label, unit) in [("From", "kPa"), ("To", "bar")] {
        h.get_by_label(label).click();
        h.run();
        h.get_by_label(label).type_text(unit);
        h.run();
    }
    h.get_by_label("Apply to 2 maps").click();
    h.run();
    let s = h.state_mut();
    let pack = s.project.pack_list().next().unwrap().0;
    assert_eq!(pack.maps[0].value_at(&s.grid.image, 0, 0), Some(1.));
    assert_eq!(pack.maps[1].bounds.max, Some(5.));
    assert_eq!(pack.maps[2].unit, "Nm");
    assert_eq!(s.maps.undo_steps.len(), 1);
    let (_, changes, _) = s.maps.undo_steps.pop().unwrap();
    assert!(s.maps.put_back(&mut s.project, changes.into_iter().map(|c| (c.pack_id, c.before)).collect(), None));
    assert_eq!(s.project.pack_list().next().unwrap().0.maps[0].value_at(&s.grid.image, 0, 0), Some(100.));
    assert_eq!(s.grid.image.data(), before);
}

#[test]
fn saved_banks_apply_source_delta_only_and_exclude_manual_overrides() {
    let mut h = banks();
    {
        let s = h.state_mut();
        let change = Proposal::bytes(&s.grid.image, 0x100, &[15, 24], "source").unwrap();
        s.grid.commit(change);
        let change = Proposal::bytes(&s.grid.image, 0x301, &[30], "manual").unwrap();
        s.grid.commit(change);
    }
    h.run();
    let before = h.state().grid.image.data().to_vec();
    {
        let s = h.state_mut();
        s.maps.batch.sync_group((0, 0), vec![(0, 2)], &s.project, &s.grid);
    }
    h.run();
    h.get_by_label("Apply difference from each bank’s Original").click();
    h.run();
    assert_eq!(h.state().grid.image.data(), &before);
    h.get_by_label_contains("overrides an existing edit");
    h.get_by_label("Include Torque bank 3 at 0x300").click();
    h.run();
    h.get_by_label("Synchronise selected").click();
    h.run();
    assert_eq!(&h.state().grid.image.data()[0x300..0x304], &[17, 30, 32, 42]);
    h.state_mut().grid.undo();
    h.run();
    assert_eq!(h.state().grid.image.data(), &before);
}
