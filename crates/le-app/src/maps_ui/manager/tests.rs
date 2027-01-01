use super::*;
use crate::maps_ui::{DEFAULT_PACK_NAME, default_pack};
use crate::services::extensions::tests::TempDir;
use egui_kittest::{
    Harness,
    kittest::{NodeT, Queryable},
};
use le_core::{DataMode, Image, maps::Origin};

struct State {
    project: Project,
    grid: HexGrid,
    ui: MapsUi,
    _dir: TempDir,
}

fn manager(width: f32, personal: bool, read_only: bool) -> Harness<'static, State> {
    let dir = TempDir::new("pack-overview");
    let root = dir.0.join("P.ltproj");
    let bytes = vec![0; 1024];
    let mut project = Project::create(&root, "P", bytes.clone()).unwrap();
    let element = project.manifest().elements[0].element_id.clone();
    for (name, origin) in
        [("Downloaded", Origin::Imported), ("Scan results", Origin::Scan), ("Personal A", Origin::User), ("Personal B", Origin::User)]
    {
        if !personal && origin == Origin::User {
            continue;
        }
        let mut pack = Pack::new(name, origin);
        pack.maps.push(MapDef::new(&format!("Map in {name}"), &element, 12, 1, 1, DataMode::U8));
        project.save_pack(pack).unwrap();
    }
    if read_only {
        drop(project);
        project = Project::open_read_only(&root).unwrap();
    }
    let mut ui = MapsUi::new();
    ui.open_manager(None, None);
    let state = State { project, grid: HexGrid::new(Image::new(bytes)), ui, _dir: dir };
    let mut h = crate::test_harness().with_size([width, 810.]).with_context_setup(crate::theme::apply).build_ui_state(
        |ui, s: &mut State| {
            s.ui.manager_window(ui.ctx(), &mut s.project, &mut s.grid);
            for (label, changes, order) in s.ui.undo_steps.drain(..) {
                s.grid.changes.record_definitions(label, changes, order);
            }
            s.grid.submit_edits(Some(&mut s.project), &mut s.ui).unwrap();
        },
        state,
    );
    h.run();
    h
}

#[test]
fn manager_opens_the_common_scan_even_when_the_map_list_is_hidden() {
    use crate::flow_tests::{app_offering, extension, until};
    use crate::services::extensions::tests::FakeDetector;

    let dir = TempDir::new("manager-scan");
    let (detector, state) = FakeDetector::new(Ok(Default::default()));
    let mut registry = le_services::ServiceRegistry::new();
    state.lock().unwrap().online = true;
    registry.add_detector(extension("test-detector", "Test detector"), detector).unwrap();
    let mut h = app_offering(&dir, registry);
    let path = dir.0.join("projects/two.ltproj");
    drop(crate::maps_ui::tests::two_elements(&path, &[0; 4096]));
    h.state_mut().load_project(crate::ProjectTarget::Open(path));
    h.run();
    assert!(h.state_mut().switch_element(1));
    h.state_mut().maps.show_list = false;
    h.state_mut().maps.open_manager(None, None);
    h.run();
    assert_eq!(state.lock().unwrap().calls, 0);
    h.get_by_label("Find maps").click();
    h.step();
    assert!(h.query_by_label("Upload and scan").is_none());
    until(&mut h, "map scan", |app| state.lock().unwrap().calls == 1 && !app.plugins.is_running());
    assert!(!h.state().maps.manager_open);
    assert_eq!(state.lock().unwrap().calls, 1);
    assert_eq!(state.lock().unwrap().scan_element, "second");
    assert!(h.query_by_label("Import selected").is_none());
}

#[test]
fn narrow_manager_enables_detection_when_a_source_is_ready() {
    let mut h = manager(530., false, false);
    let button = h.get_by_label("Find maps");
    assert!(button.accesskit_node().is_disabled());
    assert!(h.ctx.content_rect().contains_rect(button.rect()));
    h.state_mut().ui.detect_name = Some("Test detector");
    h.run();
    h.get_by_label("Find maps").click();
    h.run();
    assert!(h.state().ui.requests.is_pending(|r| *r == MapsRequest::Detect));
}

fn choose_source(h: &mut Harness<'static, State>, source: &str) {
    // In a compact manager, imports follow all local sets and can be below
    // the visible part of the pack list.
    h.get_by_role_and_label(egui::Role::Button, source).scroll_to_me();
    h.run();
    h.get_by_role_and_label(egui::Role::Button, source).click();
    h.run();
    h.get_by_label("Copy to…").click();
    h.run();
    h.run();
    assert!(h.get_by_label("Copy selected").accesskit_node().is_disabled());
}

#[test]
fn copy_detected_maps_into_a_new_default_as_one_undoable_change() {
    let mut h = manager(1210., false, false);
    let mut scan = h.state().project.pack_list().find(|(p, _)| p.origin == Origin::Scan).unwrap().0.clone();
    let element = scan.maps[0].element_id.clone();
    for (name, address) in [("Torque", 28), ("Boost", 34), ("Duplicate", 34)] {
        scan.maps.push(MapDef::new(name, &element, address, 2, 1, DataMode::U8));
    }
    for map in &mut scan.maps {
        map.potential = true;
    }
    scan.value_tables.push(ValueTable::new("mode", "Operating mode"));
    scan.maps[1].value_table = Some("mode".into());
    h.state_mut().project.save_pack(scan.clone()).unwrap();
    choose_source(&mut h, "Scan results");
    h.get_by_label("Select all").click();
    h.run();
    h.get_by_label("Select Map in Scan results at 0000000C").click();
    h.run();
    h.get_by_label("3 selected");
    #[cfg(feature = "render-tests")]
    if let Some(out) = std::env::var_os("LT_RENDER_DIR") {
        h.render().unwrap().save(std::path::Path::new(&out).join("map-manager-copy.png")).unwrap();
    }
    h.get_by_label("Copy selected").click();
    h.run();
    let s = h.state();
    let target = default_pack(&s.project).unwrap().clone();
    assert_eq!(target.name, DEFAULT_PACK_NAME);
    assert_eq!(target.maps.iter().map(|m| m.name.as_str()).collect::<Vec<_>>(), ["Torque", "Boost"]);
    assert!(target.maps.iter().all(|m| !m.potential && scan.map(&m.map_id).is_none()));
    assert_eq!(target.value_tables, scan.value_tables);
    assert_eq!(s.project.pack(&scan.pack_id), Some(&scan));
    assert_eq!(s.grid.changes.len(), 1);

    h.get_by_label("Copy to…").click();
    h.run();
    h.run();
    h.get_by_label("Select Torque at 0000001C").click();
    h.run();
    h.get_by_label("Copy selected").click();
    h.run();
    assert_eq!(default_pack(&h.state().project), Some(&target));
    assert_eq!(h.state().grid.changes.len(), 1);
    h.state_mut().grid.undo();
    h.run();
    assert!(default_pack(&h.state().project).is_none());
    assert_eq!(h.state().project.pack(&scan.pack_id), Some(&scan));
}

#[test]
fn copy_from_an_import_rechecks_the_destination_and_keeps_existing_maps() {
    let mut h = manager(530., true, false);
    assert!(h.query_by_label("Copy to…").is_none());
    let mut source = h.state().project.pack_list().next().unwrap().0.clone();
    let element = source.maps[0].element_id.clone();
    let mut new = MapDef::new("New", &element, 300, 1, 1, DataMode::U8);
    new.value_table = Some("mode".into());
    source.maps.push(new);
    source.value_tables.push(ValueTable::new("mode", "Imported mode"));
    let mut other = h.state().project.pack_list().find(|(p, _)| p.name == "Personal B").unwrap().0.clone();
    other.value_tables.push(ValueTable::new("mode", "Personal mode"));
    h.state_mut().project.save_pack(other).unwrap();
    h.state_mut().project.save_pack(source.clone()).unwrap();
    choose_source(&mut h, "Downloaded");
    h.get_by_label("Select all").click();
    h.run();
    let old = h.state().project.pack_list().find(|(p, _)| p.name == "Personal A").unwrap().0.clone();
    assert!(default_pack(&h.state().project).is_none());
    h.state_mut().project.set_pack_enabled(&old.pack_id, false).unwrap();
    h.run();
    assert!(h.query_by_label("Copy selected").is_none());
    assert!(h.state().grid.changes.is_empty());

    choose_source(&mut h, "Downloaded");
    h.get_by_label("Select all").click();
    h.run();
    h.get_by_label("Destination pack").click();
    h.run();
    assert!(h.query_by_label("Copy to Scan results").is_none());
    h.get_by_label("Copy to Personal B").click();
    h.run();
    h.get_by_label("Copy selected").click();
    h.run();
    let project = &h.state().project;
    assert!(default_pack(project).is_none());
    let target = project.pack_list().find(|(p, _)| p.name == "Personal B").unwrap().0;
    assert_eq!(target.name, "Personal B");
    assert_eq!(target.maps.len(), 2);
    assert_eq!(target.maps[0].name, "Map in Personal B");
    assert_eq!(target.maps[1].name, "New");
    assert_eq!(target.table("mode").unwrap().name, "Personal mode");
    assert_eq!(target.table(target.maps[1].value_table.as_deref().unwrap()).unwrap().name, "Imported mode");
    assert_eq!(project.pack(&source.pack_id), Some(&source));
    assert_eq!(project.pack(&old.pack_id), Some(&old));
}

#[test]
fn source_packs_are_read_only_and_other_user_packs_never_replace_project_maps() {
    let mut h = manager(1210., true, false);
    h.get_by_label_contains("Your default pack for new maps");
    h.get_by_label_contains("Imported  ·");
    h.get_by_label_contains("Detected  ·");
    assert_eq!(h.get_all_by_label("Default").count(), 1);
    h.get_by_label("Scan results").click();
    h.run();
    h.get_by_label("Map in Scan results").click();
    h.run();
    h.get_by_label("Read only");
    h.get_by_label("Copy to…");
    h.get_by_label("Delete pack");
    h.get_by_label("Properties…");
    for label in ["Make default", "Duplicate", "Delete…", "Resync from provider"] {
        assert!(h.query_by_label(label).is_none(), "unexpected source action {label}");
    }
    h.get_by_label("Personal B").click();
    h.run();
    h.get_by_label("Duplicate");
    h.get_by_label("Map in Personal B");
    assert!(h.query_by_label("Make default").is_none());
    assert!(default_pack(&h.state().project).is_none());
    assert!(h.state().grid.changes.is_empty());
    #[cfg(feature = "render-tests")]
    if let Some(out) = std::env::var_os("LT_RENDER_DIR") {
        h.render().unwrap().save(std::path::Path::new(&out).join("map-manager-packs.png")).unwrap();
    }
}

#[test]
fn source_manager_can_hide_and_restore_the_last_definition() {
    let mut h = manager(1210., true, false);
    h.get_by_label("Scan results").click();
    h.run();
    h.get_by_label("Map in Scan results").click();
    h.run();
    h.get_by_label("Hide map").click();
    h.run();
    assert!(h.query_by_label("Map in Scan results").is_none());
    h.get_by_label("Hidden maps (1)").click();
    h.run();
    h.get_by_label("Restore all").click();
    h.run();
    h.get_by_label("Map in Scan results");
    assert!(h.query_by_label("Hidden maps (1)").is_none());
}

#[test]
fn disabled_personal_packs_fall_back_to_a_virtual_pack_without_writing_one() {
    let mut h = manager(1210., true, false);
    h.get_by_label("Disable Personal A").click();
    h.run();
    assert!(default_pack(&h.state().project).is_none());
    assert!(h.query_by_label("Make default").is_none());
    h.get_by_label("Disable Personal B").click();
    h.run();
    assert!(default_pack(&h.state().project).is_none());
    h.get_by_role_and_label(egui::Role::Button, DEFAULT_PACK_NAME).click();
    h.run();
    h.get_by_label_contains("Your default pack for new maps");
    assert_eq!(h.state().project.pack_list().count(), 4);
    h.get_by_label("Enable Personal B").click();
    h.run();
    h.get_by_label_contains("Your default pack for new maps");
    assert!(default_pack(&h.state().project).is_none());
}

#[test]
fn queued_manager_edits_cannot_alter_source_metadata_or_definitions() {
    let mut h = manager(1210., true, false);
    let state = h.state_mut();
    let mut source = state.project.pack_list().find(|(p, _)| p.origin == Origin::Scan).unwrap().0.clone();
    source.owner = Some("detector:tables".into());
    source.language = Some("de".into());
    state.project.save_pack(source.clone()).unwrap();
    let id = source.pack_id.clone();
    let map = source.maps[0].map_id.clone();
    state.ui.open_manager(Some(&id), Some(&map));
    for action in [
        Act::Rename(id.clone(), "Rewritten".into()),
        Act::WrittenIn(id.clone(), Some("fr".into())),
        Act::ShowIn("en".into()),
        Act::ShowPackIn(id.clone(), "en".into()),
        Act::Delete(map),
        Act::NewTable,
        Act::ApplyJson,
    ] {
        state.ui.manager_act(&egui::Context::default(), action, &mut state.project, &mut state.grid);
    }
    assert_eq!(state.project.pack(&id), Some(&source));
    assert!(state.ui.confirm_delete.is_none());
    assert!(state.ui.undo_steps.is_empty());
    h.run();
    h.get_by_label("Resync from provider").click();
    h.run();
    assert!(h.state().ui.requests.is_pending(|r| *r == MapsRequest::Resync(source.owner.clone().unwrap())));
    assert_eq!(h.state().project.pack(&id), Some(&source));
}

#[test]
fn copy_review_targets_my_maps_even_with_other_editable_packs_and_keeps_source_data() {
    let mut h = manager(1210., true, false);
    let mut source = h.state().project.pack_list().next().unwrap().0.clone();
    source.maps[0].address = 40;
    source.maps[0].factor = 0.25;
    source.maps[0].offset = -1.;
    source.maps[0].value_table = Some("modes".into());
    source.value_tables.push(ValueTable::new("modes", "Modes"));
    let map = &source.maps[0];
    let state = h.state_mut();
    state.project.save_pack(source.clone()).unwrap();
    state.ui.manager_open = false;
    state.ui.controls.hidden_sources.insert(crate::maps_ui::map_tree::PROJECT.into());
    state.ui.copy_to(&state.project, &source.pack_id, Some(&map.map_id));
    h.run();
    h.get_by_label("1 selected");
    h.get_by_label("Copy selected").click();
    h.run();
    let state = h.state();
    let target = default_pack(&state.project).unwrap();
    assert!(state.ui.controls.hidden_sources.is_empty());
    assert_eq!(state.project.pack(&source.pack_id), Some(&source));
    assert_eq!(target.value_tables, source.value_tables);
    let mut expected = map.clone();
    assert_ne!(expected.map_id, target.maps[0].map_id);
    expected.map_id = target.maps[0].map_id.clone();
    assert_eq!(target.maps, [expected]);
    assert_eq!(state.grid.changes.len(), 1);
}

#[test]
fn compact_read_only_projects_can_inspect_imports_without_creating_a_pack() {
    let mut h = manager(530., false, true);
    h.state_mut().ui.detect_name = Some("Test detector");
    h.run();
    h.get_by_label_contains("Your default pack for new maps");
    assert_eq!(h.state().project.pack_list().count(), 2);
    h.get_by_label("Downloaded").click();
    h.run();
    h.get_by_label("Map in Downloaded");
    for name in ["New map set", "Find maps", "Disable Downloaded", "Copy to…", "Delete pack"] {
        let node = h.get_by_label(name);
        assert!(node.accesskit_node().is_disabled());
        assert!(h.ctx.content_rect().contains_rect(node.rect()), "{name} is outside the window");
    }
    h.get_by_label("Pack details").click();
    h.run();
    h.get_by_label("Export definition…");
    #[cfg(feature = "render-tests")]
    if let Some(out) = std::env::var_os("LT_RENDER_DIR") {
        h.render().unwrap().save(std::path::Path::new(&out).join("map-manager-narrow.png")).unwrap();
    }
}
