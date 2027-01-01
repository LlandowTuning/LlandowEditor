use super::*;
use crate::keymap::{self, Action, Binding, Keymap};
use egui_kittest::{Harness, kittest::Queryable};

fn empty_panel(path: &std::path::Path) -> Harness<'static, (MapsUi, Project, HexGrid)> {
    let project = Project::create(path, "Maps", vec![0; 64]).unwrap();
    let grid = HexGrid::new(le_core::Image::new(vec![0; 64]));
    crate::test_harness().with_size([640.0, 480.0]).with_context_setup(crate::theme::apply).build_ui_state(
        |ui, (maps, project, grid): &mut (MapsUi, Project, HexGrid)| {
            maps.list_panel(ui, Some(project), grid, &mut MapPreferences::default(), |_| {});
        },
        (MapsUi::new(), project, grid),
    )
}

#[test]
fn open_dialogs_stay_above_the_pack_tree_and_ignore_map_filters() {
    let dir = crate::services::extensions::tests::TempDir::new("list-open-map-dialogs");
    let mut h = empty_panel(&dir.0.join("Maps.ltproj"));
    h.run();
    assert!(h.query_by_label("Open map dialogs (0)").is_none());
    let (maps, project, _) = h.state_mut();
    let mut pack = Pack::new(DEFAULT_PACK_NAME, Origin::User);
    let element = &project.manifest().elements[0].element_id;
    for (name, at) in [("Torque limit", 16), ("Fuel pressure", 32)] {
        let map = MapDef::new(name, element, at, 1, 1, le_core::DataMode::U8);
        maps.open_window(&pack.pack_id, &map.map_id);
        pack.maps.push(map);
    }
    let torque = pack.maps[0].map_id.clone();
    project.save_pack(pack).unwrap();
    h.run();
    let header = h.get_by_label("Open map dialogs (2)").rect();
    assert!(h.get_by_label("Open map manager").rect().bottom() <= header.top());
    assert!(header.bottom() < h.get_by_label("Default pack Project maps").rect().top());
    #[cfg(feature = "render-tests")]
    if let Some(dir) = std::env::var_os("LT_RENDER_DIR") {
        h.render().unwrap().save(std::path::PathBuf::from(dir).join("open-map-dialogs.png")).unwrap();
    }
    h.state_mut().0.controls.search = "not a matching map".into();
    h.run();
    h.get_by_label("Search maps");
    assert!(h.query_by_label("No maps yet").is_none());
    assert!(h.query_by_label("Torque limit").is_none());
    h.get_by_label("Show map dialog Torque limit at 0x10").click();
    h.run();
    assert_eq!(h.state().0.focus, h.state().0.windows.iter().find(|w| w.map_id == torque).map(|w| w.serial));
    assert_eq!(h.state().0.windows.len(), 2);
    h.get_by_label("Close map dialog Fuel pressure at 0x20").click();
    h.run();
    h.get_by_label("Open map dialogs (1)");
    h.get_by_label("Show map dialog Torque limit at 0x10");
    assert!(h.query_by_label("Show map dialog Fuel pressure at 0x20").is_none());
    assert_eq!(h.state().0.controls.search, "not a matching map");
}

#[test]
fn tree_buttons_close_one_or_all_without_selecting_or_deleting_maps() {
    let dir = crate::services::extensions::tests::TempDir::new("map-list-close");
    let mut h = empty_panel(&dir.0.join("Maps.ltproj"));
    let (maps, project, _) = h.state_mut();
    let mut pack = Pack::new(DEFAULT_PACK_NAME, Origin::User);
    let element = &project.manifest().elements[0].element_id;
    for (name, address) in [("Torque", 16), ("Pressure", 32)] {
        let map = MapDef::new(name, element, address, 1, 1, le_core::DataMode::U8);
        maps.open_window(&pack.pack_id, &map.map_id);
        pack.maps.push(map);
    }
    let id = pack.pack_id.clone();
    project.save_pack(pack).unwrap();
    h.run();
    h.get_by_label("Close map window Torque").click();
    h.run();
    h.get_by_label("Open map dialogs (1)");
    assert!(h.query_by_label("Close map window Torque").is_none());
    h.get_by_label("Close map window Pressure");
    assert!(h.state().0.picked.is_none());
    h.get_by_label("Pressure").click_secondary();
    h.run();
    h.get_by_label("Close all map windows").click();
    h.run();
    assert!(h.query_by_label("Open map dialogs (0)").is_none());
    assert_eq!(h.state().1.pack(&id).unwrap().maps.len(), 2);
}

#[test]
fn row_tree_is_shared_across_frames_until_the_visible_maps_can_change() {
    use std::sync::Arc;
    let dir = crate::services::extensions::tests::TempDir::new("list-cache");
    let mut h = empty_panel(&dir.0.join("Maps.ltproj"));
    let mut pack = Pack::new("Calibration", Origin::User);
    let element = &h.state().1.manifest().elements[0].element_id;
    for i in 0..64 {
        pack.maps.push(MapDef::new(&format!("Lookup {i}"), element, i, 1, 1, le_core::DataMode::U8));
    }
    let id = pack.pack_id.clone();
    h.state_mut().1.save_pack(pack).unwrap();
    h.run();
    let rows = |maps: &MapsUi| maps.row_cache.as_ref().unwrap().rows.clone();
    let initial = rows(&h.state().0);
    assert_eq!(initial.len(), 66);
    for _ in 0..100 {
        h.step();
        assert!(Arc::ptr_eq(&initial, &rows(&h.state().0)));
    }
    h.state_mut().2.image.set_byte(0, 1);
    h.run();
    assert!(Arc::ptr_eq(&initial, &rows(&h.state().0)), "no filter reads bytes");
    h.state_mut().0.controls.filters.changes = filter::Changes::OnlyChanged;
    h.run();
    let filtered = rows(&h.state().0);
    assert_eq!(filtered.len(), 3);
    h.state_mut().2.image.set_byte(1, 2);
    h.run();
    assert_eq!(rows(&h.state().0).len(), 4);
    h.state_mut().0.controls.search = "Lookup 1".into();
    h.run();
    assert_eq!(rows(&h.state().0).len(), 3);
    h.state_mut().0.folded.insert(id.clone());
    h.run();
    assert_eq!(rows(&h.state().0).len(), 2);
    h.state_mut().1.set_pack_enabled(&id, false).unwrap();
    h.run();
    let disabled = rows(&h.state().0);
    assert!(matches!(disabled[1], list::Row::Pack { enabled: false, .. }));
    h.step();
    assert!(Arc::ptr_eq(&disabled, &rows(&h.state().0)));
}

#[test]
fn manager_opens_from_the_list_with_no_packs_and_in_read_only_projects() {
    let dir = crate::services::extensions::tests::TempDir::new("list-manager");
    let path = dir.0.join("Maps.ltproj");
    let mut h = empty_panel(&path);
    h.run();
    h.get_by_label("Default pack Project maps");
    h.get_by_label("Project maps").click();
    h.run();
    assert!(h.state().0.manager_open);
    assert!(h.state().1.pack_list().next().is_none());
    h.state_mut().0.manager_open = false;
    let button = h.get_by_label("Open map manager");
    assert!(button.rect().width() <= 180.0 - 12.0, "fits the minimum panel width minus margins");
    button.click();
    h.run();
    assert!(h.state().0.manager_open);
    assert!(h.state().1.pack_list().next().is_none());

    h.state_mut().0.manager_open = false;
    h.state_mut().1.save_pack(Pack::new("Example", Origin::User)).unwrap();
    h.state_mut().1 = Project::open_read_only(&path).unwrap();
    h.run();
    h.get_by_label("Default pack Project maps");
    h.get_by_label("Example");
    assert!(h.query_by_label("Default pack Example").is_none());
    h.get_by_label("Open map manager").click();
    h.run();
    assert!(h.state().0.manager_open);
    assert!(!h.state().1.is_writable());
}

#[test]
fn source_menu_keeps_visibility_resync_copy_and_whole_pack_delete() {
    let dir = crate::services::extensions::tests::TempDir::new("list-source");
    let mut h = empty_panel(&dir.0.join("Maps.ltproj"));
    let mut pack = Pack::new("Headers", Origin::Scan);
    pack.owner = Some("detector:Headers".into());
    let element = &h.state().1.active_element().element_id;
    let mut map = MapDef::new("Torque", element, 1, 1, 1, le_core::DataMode::U8);
    map.potential = true;
    pack.maps.push(map);
    h.state_mut().1.save_pack(pack.clone()).unwrap();
    h.run();
    h.get_by_label("Read-only pack Headers");
    h.get_by_label("Headers").click_secondary();
    h.run();
    for action in ["Switch off", "Delete pack…", "Copy to…"] {
        h.get_by_label(action);
    }
    for action in ["Rename", "Merge into", "New folder", "Duplicate", "Dismiss all 1 potential maps"] {
        assert!(h.query_by_label(action).is_none());
    }
    h.get_by_label("Resync from provider").click();
    h.run();
    assert!(h.state().0.requests.is_pending(|r| *r == MapsRequest::Resync(pack.owner.clone().unwrap())));
    h.get_by_label("Torque").click_secondary();
    h.run();
    h.get_by_label("Map properties…");
    for action in ["Copy to…", "Confirm", "Dismiss", "Move to", "Delete map…", "Select for multi-map edit"] {
        assert!(h.query_by_label(action).is_none());
    }
    h.get_by_label("Hide map").click();
    h.run();
    h.run();
    assert!(h.query_by_label("Torque").is_none());
    assert!(h.state().2.map_at(1).is_none());
    assert_eq!(h.state().1.pack(&pack.pack_id).unwrap().dismissed[0].map, pack.maps[0]);

    // Even the last map in a pack can be restored from the empty header.
    h.get_by_label("Headers").click_secondary();
    h.run();
    h.get_by_label("Hidden maps (1)").hover();
    h.run();
    h.get_by_label("1  1  Torque").click();
    h.run();
    h.run();
    h.get_by_label("Torque");
    assert!(h.state().2.map_at(1).unwrap().potential);
    assert_eq!(h.state().1.pack(&pack.pack_id), Some(&pack));
}

#[test]
fn delayed_list_actions_cannot_modify_sources_or_merge_them_into_personal_packs() {
    let dir = crate::services::extensions::tests::TempDir::new("source-guards");
    let mut h = empty_panel(&dir.0.join("Maps.ltproj"));
    let (maps, project, grid) = h.state_mut();
    let mut source = Pack::new("Legacy", Origin::User);
    source.owner = Some("provider:legacy".into());
    let mut map = MapDef::new("A", &project.active_element().element_id, 1, 1, 1, le_core::DataMode::U8);
    map.potential = true;
    let id = map.map_id.clone();
    source.maps.push(map);
    let personal = Pack::new("Other", Origin::User);
    project.save_pack(source.clone()).unwrap();
    project.save_pack(personal.clone()).unwrap();
    let from = source.pack_id.clone();
    let to = personal.pack_id.clone();
    for action in [
        ListAction::Merge(from.clone(), to.clone()),
        ListAction::Merge(to.clone(), from.clone()),
        ListAction::StartRename(RenameTarget::Pack(from.clone()), "Other".into()),
        ListAction::Move { from: from.clone(), map: id.clone(), to: to.clone(), folder: String::new() },
        ListAction::Dismiss(from.clone(), vec!["no longer present".into()]),
        ListAction::Delete(from.clone(), id.clone()),
        ListAction::DuplicatePack(from.clone()),
        ListAction::NewFolder(from.clone(), String::new()),
        ListAction::Confirm(from.clone(), vec![id]),
    ] {
        maps.list_action(action, project, grid);
    }
    assert!(maps.merging.is_none() && maps.renaming.is_none() && maps.confirm_delete.is_none());
    assert_eq!(project.pack(&from), Some(&source));
    assert_eq!(project.pack(&to), Some(&personal));
    assert_eq!(project.pack_list().count(), 2);
    assert!(maps.undo_steps.is_empty());
}

#[test]
fn project_root_survives_filters_and_gives_way_to_the_real_pack() {
    let dir = crate::services::extensions::tests::TempDir::new("list-virtual-pack");
    let mut h = empty_panel(&dir.0.join("Maps.ltproj"));
    h.state_mut().0.controls.search = "Torq".into();
    h.run();
    h.get_by_label("Default pack Project maps");
    assert!(h.state().1.pack_list().next().is_none());

    let project = &mut h.state_mut().1;
    let mut pack = Pack::new("Detected", Origin::Scan);
    pack.maps.push(MapDef::new("Torque", &project.active_element().element_id, 0, 1, 1, le_core::DataMode::U8));
    project.save_pack(pack).unwrap();
    h.run();
    h.get_by_label("Torque");
    h.get_by_label("Project maps");
    h.get_by_label("Clear search").click();
    h.run();
    h.get_by_label("Default pack Project maps");
    assert_eq!(h.state().1.pack_list().count(), 1);

    h.state_mut().1.save_pack(Pack::new(DEFAULT_PACK_NAME, Origin::User)).unwrap();
    h.run();
    assert_eq!(h.get_all_by_label("Project maps").count(), 1);
    assert_eq!(h.state().1.pack_list().count(), 2);
}

#[test]
fn a_long_detected_list_fills_the_panel_and_leaves_a_virtual_personal_pack() {
    let dir = crate::services::extensions::tests::TempDir::new("list-height");
    let mut h = empty_panel(&dir.0.join("Maps.ltproj"));
    let project = &mut h.state_mut().1;
    let mut pack = Pack::new("Detector maps", Origin::Scan);
    pack.owner = Some("detector:Detector maps".into());
    let element = &project.manifest().elements[0].element_id;
    for i in 0..64 {
        pack.maps.push(MapDef::new(&format!("Lookup {i}"), element, i, 1, 1, le_core::DataMode::U8));
    }
    project.save_pack(pack).unwrap();
    h.run();
    h.get_by_label("Default pack Project maps");
    h.get_by_label("Detector potential maps");
    assert_eq!(h.state().1.pack_list().count(), 1);
    let bottom = h.query_all_by_label_contains("Lookup ").map(|node| node.rect().bottom()).fold(0.0, f32::max);
    assert!(h.ctx.content_rect().bottom() - bottom < LIST_ROW_H + 12.0, "last visible row ends at {bottom}");
}

#[test]
fn project_sets_provider_and_imports_fold_independently_after_reopen() {
    let dir = crate::services::extensions::tests::TempDir::new("tree-roots");
    let path = dir.0.join("Maps.ltproj");
    let mut h = empty_panel(&path);
    let (maps, p, _) = h.state_mut();
    maps.set_map_providers(&[le_services::ui::MapProvider {
        id: "example",
        title: "Example Maps",
        identification: Some("lookup"),
        detectors: &[("scan", "Structural matches")],
    }]);
    let element = p.active_element().element_id.clone();
    let mut source_ids = Vec::new();
    let mut legacy = String::new();
    for (i, (name, owner, title)) in [
        ("Changed provider name", "lookup:identification-potential", "Candidate"),
        ("Sport", "", "Sport boost"),
        ("Original", "@file:one", "CSV boost"),
        ("Scan", "scan:struct", "Structure"),
        ("My maps", "", "Local boost"),
        ("Confirmed", "lookup:identification-confirmed", "Confirmed boost"),
    ]
    .into_iter()
    .enumerate()
    {
        let origin = if owner.is_empty() {
            Origin::User
        } else if owner.starts_with('@') {
            Origin::Imported
        } else {
            Origin::Scan
        };
        let mut pack = Pack::new(name, origin);
        if origin != Origin::User {
            pack.owner = Some(owner.into());
            source_ids.push(pack.pack_id.clone());
        }
        if name == "My maps" {
            legacy = pack.pack_id.clone();
        }
        if origin == Origin::Imported {
            le_core::ltdef::record_source(&mut pack, "WinOLS CSV", "Boost.csv", &[], &[]);
        }
        let mut map = MapDef::new(title, &element, i as u64, 1, 1, le_core::DataMode::U8);
        map.potential = matches!(title, "Candidate" | "Structure");
        pack.maps.push(map);
        p.save_pack(pack).unwrap();
    }
    p.save_diagnostic_table_from(&[0; 64], &serde_json::json!({"state":"ready", "maps":[], "dtcs":[]}), Some("lookup")).unwrap();
    *p = Project::open_read_only(&path).unwrap();
    assert_eq!(default_pack(p).unwrap().pack_id, legacy);
    assert_eq!(default_pack(p).unwrap().maps.len(), 1);
    h.run();
    let ordered = [
        "Project maps",
        "Local boost",
        "Sport",
        "Sport boost",
        "Example Maps",
        "Saved DTC table",
        "Confirmed maps",
        "Confirmed boost",
        "Potential maps",
        "Candidate",
        "Structural matches",
        "Structure",
        "Imported maps",
        "Boost.csv",
        "CSV boost",
    ];
    let mut previous = 0.0;
    for title in ordered {
        let top = h.get_by_label(title).rect().top();
        assert!(top > previous, "{title} was out of order");
        previous = top;
    }
    assert!(h.query_by_label("My maps").is_none());
    h.get_by_label("Project maps").click();
    h.run();
    assert!(h.query_by_label("Local boost").is_none());
    assert!(h.query_by_label("Sport boost").is_none());
    h.get_by_label("Candidate");
    h.get_by_label("Example Maps").click();
    h.run();
    for title in ["Saved DTC table", "Candidate", "Confirmed boost", "Structure"] {
        assert!(h.query_by_label(title).is_none());
    }
    h.get_by_label("CSV boost");
    h.get_by_label("Imported maps").click();
    h.run();
    assert!(h.query_by_label("CSV boost").is_none());
    let (maps, p, _) = h.state_mut();
    let source = p.pack(&source_ids[0]).unwrap();
    maps.pick(p, &source.pack_id, &source.maps[0].map_id);
    h.run();
    h.get_by_label("Candidate");
    assert!(h.query_by_label("Local boost").is_none());
    assert!(h.query_by_label("CSV boost").is_none());
    assert_eq!(h.state().1.pack_list().count(), 6);
    assert!(h.state().0.undo_steps.is_empty());
}

fn toggle_source(h: &mut Harness<'static, (MapsUi, Project, HexGrid)>, name: &str) {
    h.get_by_label("Map sources").click();
    h.run();
    h.get_by_role_and_label(egui::Role::CheckBox, name).click();
    h.run();
    h.key_press(Key::Escape);
    h.run();
}

#[test]
fn map_sources_hide_independent_branches_and_overlays_without_changing_the_project() {
    let dir = crate::services::extensions::tests::TempDir::new("map-sources");
    let path = dir.0.join("Maps.ltproj");
    let mut h = empty_panel(&path);
    let (maps, p, _) = h.state_mut();
    maps.set_map_providers(&[le_services::ui::MapProvider {
        id: "example",
        title: "Example Maps",
        identification: Some("lookup"),
        detectors: &[("scan", "Structural matches")],
    }]);
    let element = p.active_element().element_id.clone();
    for (name, origin, owner, at, title) in [
        (DEFAULT_PACK_NAME, Origin::User, None, 4, "Local boost"),
        ("Sport", Origin::User, None, 6, "Sport boost"),
        ("Boost.csv", Origin::Imported, Some("@file:csv"), 4, "Imported boost"),
        ("Fuel.kp", Origin::Imported, Some("@file:kp"), 8, "Imported fuel"),
        ("Off.xdf", Origin::Imported, Some("@file:xdf"), 10, "Switched off"),
        ("Candidates", Origin::Scan, Some("lookup:identification-potential"), 12, "Possible boost"),
        ("Identified", Origin::Scan, Some("lookup:identification-confirmed"), 14, "Known boost"),
        ("Structure", Origin::Scan, Some("scan:struct"), 16, "Structure boost"),
        ("Another detector", Origin::Scan, Some("independent:scan"), 18, "Other boost"),
    ] {
        let mut pack = Pack::new(name, origin);
        pack.owner = owner.map(str::to_owned);
        let mut m = MapDef::new(title, &element, at, 1, 1, le_core::DataMode::U8);
        m.potential = at == 12;
        pack.maps.push(m);
        let id = pack.pack_id.clone();
        p.save_pack(pack).unwrap();
        if at == 10 {
            p.set_pack_enabled(&id, false).unwrap();
        }
    }
    p.save_diagnostic_table_from(&[0; 64], &serde_json::json!({"state":"ready", "maps":[], "dtcs":[]}), Some("lookup")).unwrap();
    *p = Project::open_read_only(&path).unwrap();
    let generation = p.pack_generation();
    h.run();
    assert!(h.state().2.map_at(4).unwrap().text.starts_with("Local boost"));
    h.get_by_label("Saved DTC table");
    toggle_source(&mut h, "Project maps");
    h.get_by_label("Project maps");
    assert!(h.query_by_label("Sport").is_none() && h.query_by_label("Local boost").is_none());
    assert!(h.state().2.map_at(6).is_none());
    assert!(h.state().2.map_at(4).unwrap().text.starts_with("Imported boost"));
    toggle_source(&mut h, "Imported maps");
    assert!(h.query_by_label("Imported maps").is_none() && h.query_by_label("Imported fuel").is_none());
    assert!(h.state().2.map_at(4).is_none() && h.state().2.map_at(8).is_none());
    toggle_source(&mut h, "Example Maps");
    for title in ["Known boost", "Possible boost", "Structural matches", "Saved DTC table"] {
        assert!(h.query_by_label(title).is_none());
    }
    assert!(h.state().2.potential_bands.is_empty());
    assert_eq!(h.state().2.map_labels.len(), 1);
    h.get_by_label("Other boost");
    toggle_source(&mut h, "Another detector");
    assert!(h.state().2.map_bands.is_empty());
    h.state_mut().0.controls.search = "Known boost".into();
    h.run();
    h.get_by_label("Map sources").click();
    h.run();
    h.get_by_role_and_label(egui::Role::CheckBox, "Imported maps");
    h.get_by_label("Show all sources").click();
    h.run();
    h.key_press(Key::Escape);
    h.run();
    h.get_by_label("Known boost");
    assert!(h.query_by_label("Local boost").is_none());
    assert_eq!(h.state().0.controls.search, "Known boost");
    h.get_by_label("Clear search").click();
    h.run();
    h.get_by_label("Local boost");
    h.get_by_label("Saved DTC table");
    h.get_by_label("Imported fuel");
    assert!(h.state().2.map_at(10).is_none());
    assert!(h.state().2.map_at(4).unwrap().text.starts_with("Local boost"));
    assert_eq!(h.state().1.pack_generation(), generation);
    assert!(h.state().0.undo_steps.is_empty());
    assert!(!h.state().0.requests.is_pending(|r| *r == MapsRequest::Detect || *r == MapsRequest::SavedDtc));
}

#[test]
fn map_source_choices_do_not_leak_between_projects() {
    let dir = crate::services::extensions::tests::TempDir::new("map-sources-reset");
    let mut h = empty_panel(&dir.0.join("One.ltproj"));
    let add = |p: &mut Project| {
        let mut pack = Pack::new("Calibration.kp", Origin::Imported);
        pack.maps.push(MapDef::new("Torque", &p.active_element().element_id, 4, 1, 1, le_core::DataMode::U8));
        p.save_pack(pack).unwrap();
    };
    add(&mut h.state_mut().1);
    h.run();
    toggle_source(&mut h, "Imported maps");
    assert!(h.query_by_label("Torque").is_none());
    h.state_mut().1 = Project::create(&dir.0.join("Two.ltproj"), "Two", vec![0; 64]).unwrap();
    add(&mut h.state_mut().1);
    h.run();
    h.get_by_label("Torque");
    assert!(h.state().2.map_at(4).is_some());
    assert!(h.state().0.controls.hidden_sources.is_empty());
}

#[test]
fn project_root_creates_an_additional_user_set_when_no_default_exists() {
    let dir = crate::services::extensions::tests::TempDir::new("project-sets");
    let mut h = empty_panel(&dir.0.join("Maps.ltproj"));
    h.run();
    h.get_by_label("Project maps").click_secondary();
    h.run();
    h.get_by_label("New map set").click();
    h.run();
    let (maps, project, _) = h.state_mut();
    assert!(maps.renaming.is_some());
    assert!(default_pack(project).is_none());
    let set = project.pack_list().next().unwrap().0;
    assert!(!set.is_source());
    assert_eq!(set.name, "New map set");
    assert!(set.maps.is_empty());
}

#[test]
fn saved_table_opens_locally_even_without_definitions_or_a_detector() {
    let dir = crate::services::extensions::tests::TempDir::new("saved-dtc-sidebar");
    let path = dir.0.join("Maps.ltproj");
    let mut h = empty_panel(&path);
    h.run();
    assert!(h.query_by_label("Saved DTC table").is_none());
    let table = serde_json::json!({"state":"ready", "maps":[], "dtcs":[{"code":"P0101", "state":"enabled"}]});
    h.state_mut().1.save_diagnostic_table(&[0; 64], &table).unwrap();
    h.state_mut().1 = Project::open_read_only(&path).unwrap();
    h.run();
    h.get_by_label("Saved DTC table").click();
    h.run();
    assert!(
        h.state().0.requests.is_pending(|r| *r == MapsRequest::SavedDtc) && !h.state().0.requests.is_pending(|r| *r == MapsRequest::Detect)
    );
}

#[test]
fn empty_project_offers_detection_when_a_detector_becomes_available() {
    let dir = crate::services::extensions::tests::TempDir::new("list-detection");
    let mut h = empty_panel(&dir.0.join("Maps.ltproj"));
    h.run();
    assert!(h.query_by_label("Find maps").is_none());
    h.state_mut().0.detect_name = Some("Test detector");
    h.run();
    assert!(!h.state().0.requests.is_pending(|r| *r == MapsRequest::Detect));
    for label in ["Search maps", "Map view", "Protect advanced maps", "Filters", "Open map dialogs (0)"] {
        assert!(h.query_by_label(label).is_none(), "unexpected empty-tree control {label}");
    }
    h.get_by_label("Find maps").click();
    h.run();
    assert!(h.state().0.requests.is_pending(|r| *r == MapsRequest::Detect));
    assert!(h.state().1.pack_list().next().is_none());
    h.state_mut().1.save_pack(Pack::new(DEFAULT_PACK_NAME, Origin::User)).unwrap();
    h.run();
    h.get_by_label("Default pack Project maps");
    h.get_by_label("Find maps");
    h.state_mut().0.detect_name = None;
    h.run();
    assert!(h.query_by_label("Find maps").is_none());
}

#[test]
fn map_panel_uses_the_users_shortcut_and_disables_writes_on_read_only_projects() {
    let dir = crate::services::extensions::tests::TempDir::new("list-permissions");
    let path = dir.0.join("Maps.ltproj");
    let mut h = empty_panel(&path);
    let mut keys = Keymap::default();
    let binding = Binding::ctrl_alt(Key::F8);
    keys.set(Action::DefineMap, binding).unwrap();
    keymap::install(&h.ctx, keys);
    h.run();
    h.get_by_label_contains(&format!("Define map  ({})", binding.label())).click();
    h.run();
    assert!(h.state().0.form.is_some() && !h.state().0.requests.is_pending(|r| *r == MapsRequest::Detect));
    h.state_mut().0.form = None;
    assert!(h.query_by_label_contains("press K").is_none());

    h.state_mut().1 = Project::open_read_only(&path).unwrap();
    h.state_mut().0.detect_name = Some("Test detector");
    h.run();
    h.get_by_label("No maps in this read-only project.");
    assert!(h.query_by_label("Find maps").is_none());
    for label in ["Add to maps", "New map set", "Add folder", "Find maps"] {
        assert!(h.query_by_label(label).is_none());
    }
    assert!(h.query_by_label_contains("Define map").is_none());
    let (maps, project, _) = h.state();
    assert!(maps.form.is_none() && !maps.requests.is_pending(|r| *r == MapsRequest::Detect) && maps.problem.is_none());
    assert!(project.pack_list().next().is_none());
}
