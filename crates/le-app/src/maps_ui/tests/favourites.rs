use super::*;
use crate::app::settings::Settings;

fn menu(h: &mut egui_kittest::Harness<'static, State>, map: &str, action: &str) {
    h.get_by_label(map).click_secondary();
    h.run();
    h.get_by_label(action).click();
    h.run();
}

fn choose_view(h: &mut egui_kittest::Harness<'static, State>, label: &str) {
    h.get_by_label("Map view").click();
    h.run();
    h.get_by_label(label).click();
    h.run();
    h.key_press(Key::Escape);
    h.run();
}

fn seed(p: &mut Project, family: &str, symbol_name: &str, base: u64) -> Pack {
    let elem = element_of(p);
    let mut pack = Pack::new("Engine", Origin::User);
    let mut boost = MapDef::new(symbol_name, &elem, base, 4, 3, DataMode::U8);
    boost.symbol = "BOOST_TARGET".to_owned();
    let mut temp = MapDef::new("Temperature compensation", &elem, base + 0x10, 4, 1, DataMode::U8);
    temp.unit = "°C".to_owned();
    temp.folder = "Corrections".to_owned();
    pack.maps = vec![boost, temp];
    p.save_pack(pack.clone()).unwrap();
    if !family.is_empty() {
        p.set_identity(serde_json::json!({
            "status":"matched", "identity":{"maker":"Bosch", "family": family, "model":"EDC16C3"}
        }))
        .unwrap();
    }
    pack
}

#[test]
fn favourites_and_simple_follow_family_across_reopened_settings_and_relocated_maps() {
    let mut h = harness();
    let s = h.state_mut();
    let pack = seed(&mut s.project, "EDC16", "Boost target", 0x40);
    let bytes = s.grid.image.data().to_vec();
    let generation = s.project.pack_generation();
    h.run();
    menu(&mut h, "Boost target", "Pin to favourites");
    menu(&mut h, "Temperature compensation", "Mark as advanced");
    h.get_by_label("Boost target: favourite");
    h.get_by_label("Temperature compensation: advanced");
    #[cfg(feature = "render-tests")]
    if let Some(folder) = std::env::var_os("LT_RENDER_DIR") {
        h.render().expect("renderer").save(std::path::Path::new(&folder).join("map-favourites.png")).unwrap();
    }
    choose_view(&mut h, "Simple");
    h.get_by_label("Boost target");
    assert!(h.query_by_label("Temperature compensation").is_none());
    assert!(h.query_by_label("Corrections").is_none());
    let s = h.state_mut();
    assert_eq!(s.grid.image.data(), bytes);
    assert_eq!(s.project.pack_generation(), generation);
    assert_eq!(s.project.pack(&pack.pack_id).unwrap().maps, pack.maps);
    let path = s.dir.join("settings.json");
    Settings { map_preferences: s.prefs.clone(), ..Default::default() }.save_to(&path).unwrap();
    s.prefs = Settings::from_bytes(&std::fs::read(path).unwrap()).map_preferences;
    s.maps.reset();
    s.project = Project::create(&s.dir.join("Next.ltproj"), "Next", bytes.clone()).unwrap();
    seed(&mut s.project, " edc16 ", "Requested boost", 0x80);
    h.run();
    h.get_by_label("Requested boost: favourite");
    assert!(h.query_by_label("Temperature compensation").is_none());
    choose_view(&mut h, "All");
    h.get_by_label("Temperature compensation: advanced");
    // The two tags are independent. Favourites can show a pinned advanced map.
    menu(&mut h, "Temperature compensation", "Pin to favourites");
    choose_view(&mut h, "Favourites");
    h.get_by_label("Temperature compensation: favourite, advanced");
    menu(&mut h, "Requested boost", "Unpin favourite");
    assert!(h.query_by_label("Requested boost").is_none());
    menu(&mut h, "Temperature compensation", "Show in simple view");
    menu(&mut h, "Temperature compensation", "Unpin favourite");
    h.get_by_label_contains("No matching favourites");
    choose_view(&mut h, "All");
    h.get_by_label("Temperature compensation");
    h.get_by_label("Requested boost");
}

#[test]
fn favourites_do_not_leak_across_projects_or_families_and_allow_read_only_use() {
    let mut h = harness();
    let s = h.state_mut();
    seed(&mut s.project, "", "Target", 0x40);
    let path = s.project.root().to_owned();
    s.project = Project::open_read_only(&path).unwrap();
    h.run();
    menu(&mut h, "Target", "Pin to favourites");
    h.get_by_label("Target: favourite");
    let s = h.state_mut();
    s.project = Project::create(&s.dir.join("Other.ltproj"), "Other", s.grid.image.data().to_vec()).unwrap();
    seed(&mut s.project, "", "Target", 0x40);
    h.run();
    assert!(h.query_by_label("Target: favourite").is_none());
    // A late identification reply must switch scope even if packs stay put.
    let identify = |family| serde_json::json!({"status":"matched", "identity":{"family": family, "maker":"Bosch"}});
    h.state_mut().project.set_identity(identify("ME7")).unwrap();
    h.run();
    menu(&mut h, "Target", "Pin to favourites");
    h.get_by_label("Target: favourite");
    h.state_mut().project.set_identity(identify("ME9")).unwrap();
    h.run();
    assert!(h.query_by_label("Target: favourite").is_none());
    h.state_mut().project.set_identity(identify("ME7")).unwrap();
    h.run();
    h.get_by_label("Target: favourite");
    h.state_mut().project = Project::open_read_only(&path).unwrap();
    h.run();
    h.get_by_label("Target: favourite");
}

#[test]
fn favourites_use_pack_and_map_ids_locally_and_leave_ambiguous_banks_unpinned() {
    let mut h = harness();
    let s = h.state_mut();
    let mut pack = seed(&mut s.project, "EDC16", "Requested fuel", 0x40);
    let mut other = crate::maps_ui::list::duplicate_pack(&pack);
    other.maps.truncate(1);
    other.maps[0].map_id = pack.maps[0].map_id.clone(); // Older duplicates shared map IDs.
    other.maps[0].name = "Other pack".into();
    s.project.save_pack(other).unwrap();
    h.run();
    menu(&mut h, "Requested fuel", "Pin to favourites");
    pack.maps[0].name = "Fuel".into();
    h.state_mut().project.save_pack(pack).unwrap();
    h.run();
    h.get_by_label("Fuel: favourite");
    assert!(h.query_by_label("Other pack: favourite").is_none());
    let s = h.state_mut();
    s.project = Project::create(&s.dir.join("Two.ltproj"), "Two", s.grid.image.data().to_vec()).unwrap();
    let mut next = seed(&mut s.project, "EDC16", "First bank", 0x80);
    let mut second = next.maps[0].clone();
    second.address = 0x100;
    second.map_id = maps::new_id();
    second.name = "Second bank".to_owned();
    next.maps.push(second);
    s.project.save_pack(next).unwrap();
    h.run();
    h.get_by_label("First bank");
    h.get_by_label("Second bank");
    assert!(h.query_by_label_contains(": favourite").is_none());
}

#[test]
fn a_conflicting_destination_id_keeps_both_personal_tags_through_rename_undo_and_redo() {
    let mut h = harness();
    let s = h.state_mut();
    let mut source = Pack::new("Original", Origin::User);
    let mut dest = Pack::new("Reviewed", Origin::User);
    let map = MapDef::new("Limit", &element_of(&s.project), 16, 2, 2, DataMode::U8);
    source.maps.push(map.clone());
    let mut other = map.clone();
    other.name = "Other".into();
    dest.maps.push(other);
    s.project.save_pack(source.clone()).unwrap();
    s.project.save_pack(dest.clone()).unwrap();
    h.run();
    menu(&mut h, "Limit", "Pin to favourites");
    menu(&mut h, "Limit", "Mark as advanced");

    let s = h.state_mut();
    let action = ListAction::Move { from: source.pack_id, map: map.map_id.clone(), to: dest.pack_id.clone(), folder: String::new() };
    s.maps.list_action_with_prefs(action, &mut s.project, &mut s.grid, Some(&mut s.prefs));
    settle(s);
    let mut renamed = s.project.pack(&dest.pack_id).unwrap().clone();
    assert_ne!(renamed.maps[1].map_id, map.map_id);
    renamed.maps[1].name = "New limit".into();
    assert!(s.maps.change_packs(&mut s.project, "rename", vec![(dest.pack_id, Some(renamed))]));
    settle(s);
    s.prefs = serde_json::from_slice(&serde_json::to_vec(&s.prefs).unwrap()).unwrap();
    let check = |s: &State, moved: bool| {
        let mut personal = crate::maps_ui::favourites::PersonalMaps::default();
        personal.prepare(&s.project, &s.prefs, false);
        let marks = personal.marks(if moved { (1, 1) } else { (0, 0) });
        assert!(marks.advanced && marks.favourite);
        let other = personal.marks((1, 0));
        assert!(!other.advanced && !other.favourite);
    };
    check(s, true);
    for moved in [true, false] {
        s.grid.undo();
        settle(s);
        check(s, moved);
    }
    for _ in 0..2 {
        s.grid.redo();
        settle(s);
        check(s, true);
    }
}

#[test]
fn favourites_follow_moves_and_compare_remaps_indices_past_disabled_packs() {
    let mut h = harness();
    let s = h.state_mut();
    s.project.set_property(le_core::index::keys::ECU_MODEL, "EDC16C3").unwrap();
    let pack = seed(&mut s.project, "", "Requested fuel", 0x40);
    h.run();
    menu(&mut h, "Requested fuel", "Pin to favourites");
    let s = h.state_mut();
    let next = Pack::new("Reviewed", Origin::User);
    for changed in crate::maps_ui::list::move_map(&pack, &pack.maps[0].map_id, &next, "Primary") {
        s.project.save_pack(changed).unwrap();
    }
    s.project.set_pack_enabled(&pack.pack_id, false).unwrap();
    h.run();
    h.get_by_label("Requested fuel: favourite");
    let s = h.state_mut();
    let mut compare = MapFilterCache::default();
    assert!(compare.personal.prepare(&s.project, &s.prefs, true));
    assert!(compare.personal.marks((0, 0)).favourite);
    assert!(!compare.personal.marks((1, 0)).favourite);
    assert!(!compare.personal.prepare(&s.project, &s.prefs, true));
    s.project.set_property(le_core::index::keys::ECU_MODEL, "EDC17").unwrap();
    assert!(compare.personal.prepare(&s.project, &s.prefs, true));
    assert!(!compare.personal.marks((0, 0)).favourite);
}
