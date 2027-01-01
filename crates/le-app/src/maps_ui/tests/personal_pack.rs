use super::*;

fn detected(s: &mut State) -> Pack {
    let mut pack = Pack::new("Potential maps", Origin::Scan);
    pack.owner = Some("sample:structural".into());
    let mut m = MapDef::new("Torque", &element_of(&s.project), 0x100, 4, 2, DataMode::U8);
    m.potential = true;
    pack.maps.push(m);
    s.project.save_pack(pack.clone()).unwrap();
    pack
}

fn open_properties(h: &mut egui_kittest::Harness<'static, State>, pack: &Pack) {
    let s = h.state_mut();
    s.maps.properties(&s.project, &pack.pack_id, &pack.maps[0].map_id);
    h.run();
    h.run();
}

fn assert_hidden(project: &Project, source: &Pack) {
    let pack = project.pack(&source.pack_id).unwrap();
    assert!(pack.maps.is_empty());
    assert_eq!(pack.dismissed.len(), 1);
    assert_eq!(pack.dismissed[0].map, source.maps[0]);
    assert_eq!(pack.owner, source.owner);
}

#[test]
fn saving_a_detected_map_creates_the_default_set_and_hides_the_original_in_one_undo_step() {
    let mut h = harness();
    let scan = detected(h.state_mut());
    open_properties(&mut h, &scan);
    assert!(default_pack(&h.state().project).is_none());
    assert!(h.query_by_label("Copy to…").is_none());
    h.get_by_label("Destination map set");
    h.get_by_label("Save to");
    h.get_by_label("Tools");
    let form = h.state_mut().maps.form.as_mut().unwrap();
    form.name = "Reviewed torque".into();
    form.address = "180".into();
    form.factor = 0.5;
    h.get_by_label("Save").click();
    h.run();

    let s = h.state_mut();
    assert!(s.maps.form.is_none());
    assert_hidden(&s.project, &scan);
    let personal = default_pack(&s.project).unwrap().clone();
    assert_eq!(personal.name, DEFAULT_PACK_NAME);
    assert!(personal.owner.is_none());
    let map = &personal.maps[0];
    assert_ne!(map.map_id, scan.maps[0].map_id);
    assert_eq!((map.name.as_str(), map.address, map.factor), ("Reviewed torque", 0x180, 0.5));
    assert!(!map.potential);
    assert_eq!(s.maps.picked(), Some((personal.pack_id.as_str(), map.map_id.as_str())));
    assert_eq!(s.maps.undo_steps.len(), 1);
    assert_eq!(s.maps.undo_steps[0].1.len(), 2);
    settle(s);
    set_map_bands(Some(&s.project), &mut s.grid, false);
    assert_eq!(s.grid.map_labels.len(), 1);
    assert!(s.grid.map_at(0x100).is_none());
    assert!(s.grid.map_at(0x180).unwrap().text.starts_with("Reviewed torque"));
    assert!(s.grid.potential_bands.is_empty());
    s.grid.undo();
    settle(s);
    assert!(default_pack(&s.project).is_none());
    set_map_bands(Some(&s.project), &mut s.grid, false);
    assert!(s.grid.map_at(0x100).unwrap().potential);
    assert_eq!(s.project.pack(&scan.pack_id), Some(&scan));
    s.grid.redo();
    settle(s);
    assert_eq!(default_pack(&s.project), Some(&personal));
    assert_hidden(&s.project, &scan);
    // Deleting a personal definition later does not unhide its original.
    s.maps.map_command(crate::grid::MapCmd::Delete, &s.project, &personal.pack_id, &map.map_id);
    h.run();
    h.get_by_label("Delete").click();
    h.run();
    assert!(default_pack(&h.state().project).unwrap().maps.is_empty());
    assert_hidden(&h.state().project, &scan);
    assert!(h.state().grid.map_at(0x100).is_none());
}

#[test]
fn project_maps_is_default_even_if_other_personal_packs_were_created_first() {
    let mut h = harness();
    let s = h.state_mut();
    let scan = detected(s);
    let target = Pack::new("My calibration", Origin::User);
    s.project.save_pack(target.clone()).unwrap();
    s.maps.define_from(&s.grid, Some(&s.project));
    assert!(s.maps.form.as_ref().unwrap().pack.is_none());
    open_properties(&mut h, &scan);
    h.key_press(Key::Enter);
    h.run();
    let s = h.state_mut();
    let personal = default_pack(&s.project).unwrap().clone();
    assert_eq!(personal.name, DEFAULT_PACK_NAME);
    assert_eq!(personal.maps.len(), 1);
    assert_eq!(s.project.pack(&target.pack_id), Some(&target));
    s.maps.define_from(&s.grid, Some(&s.project));
    assert_eq!(s.maps.form.as_ref().unwrap().pack.as_ref(), Some(&personal.pack_id));
    s.maps.set_source_hidden(&mut s.project, &scan.pack_id, std::slice::from_ref(&scan.maps[0].map_id), false);
    open_properties(&mut h, &scan);
    h.get_by_label("Save").click();
    h.run();
    assert!(h.state().maps.form.as_ref().unwrap().error.as_deref().unwrap().contains("already contains"));
    assert_eq!(default_pack(&h.state().project), Some(&personal));
    assert_eq!(h.state().project.pack(&scan.pack_id), Some(&scan));
}

#[test]
fn hide_from_properties_discards_the_draft_and_a_direct_sync_cannot_resurrect_it() {
    let mut h = harness();
    let scan = detected(h.state_mut());
    open_properties(&mut h, &scan);
    h.state_mut().maps.form.as_mut().unwrap().name = "Unsaved draft".into();
    h.get_by_label("Hide map").click();
    h.run();
    let s = h.state_mut();
    assert!(s.maps.form.is_none());
    assert!(default_pack(&s.project).is_none());
    assert_hidden(&s.project, &scan);
    let before = s.project.pack(&scan.pack_id).cloned();
    let mut next = scan.clone();
    next.maps[0].map_id = maps::new_id();
    next.maps[0].factor = 2.;
    let refresh = PackChange { pack_id: scan.pack_id.clone(), before, after: Some(next) };
    assert!(s.maps.sync_sources(&mut s.project, "refresh".into(), vec![refresh]));
    let refreshed = s.project.pack(&scan.pack_id).unwrap();
    assert!(refreshed.maps.is_empty());
    assert_eq!(refreshed.dismissed[0].map.factor, 2.);
    assert_eq!(refreshed.dismissed[0].map.name, "Torque");
}

#[test]
fn save_to_my_maps_reuses_the_explicit_personal_set_even_if_project_maps_also_exists() {
    let mut h = harness();
    let s = h.state_mut();
    let scan = detected(s);
    let root = Pack::new(DEFAULT_PACK_NAME, Origin::User);
    let mine = Pack::new(MY_MAPS, Origin::User);
    s.project.save_pack(root.clone()).unwrap();
    s.project.save_pack(mine.clone()).unwrap();
    open_properties(&mut h, &scan);
    h.get_by_label("Save").click();
    h.run();
    let project = &h.state().project;
    assert_eq!(project.pack_list().count(), 3);
    assert_eq!(project.pack(&root.pack_id), Some(&root));
    assert_eq!(project.pack(&mine.pack_id).unwrap().maps.len(), 1);
    assert_hidden(project, &scan);
}

#[test]
fn provider_properties_only_edit_an_independent_copy_in_the_chosen_local_pack() {
    let mut h = harness();
    let s = h.state_mut();
    let mut provider = detected(s);
    provider.maps[0].potential = false;
    provider.language = Some("de".into());
    provider.maps[0].value_table = Some("mode".into());
    provider.value_tables.push(maps::ValueTable::new("mode", "Imported table"));
    s.project.save_pack(provider.clone()).unwrap();
    let mut target = Pack::new("Track setup", Origin::User);
    target.value_tables.push(maps::ValueTable::new("mode", "Existing table"));
    s.project.save_pack(target.clone()).unwrap();
    s.maps.map_command(crate::grid::MapCmd::Properties, &s.project, &provider.pack_id, &provider.maps[0].map_id);
    h.run();
    h.run();
    assert!(h.query_by_label("Copy to…").is_none());
    assert!(default_pack(&h.state().project).is_none());
    h.state_mut().maps.form.as_mut().unwrap().factor = 0.75;
    h.get_by_label("Destination map set").click();
    h.run();
    h.get_by_label("My maps");
    #[cfg(feature = "render-tests")]
    if let Some(dir) = std::env::var_os("LT_RENDER_DIR") {
        h.render().unwrap().save(std::path::Path::new(&dir).join("source-map-destinations.png")).unwrap();
    }
    h.get_by_label("Save to Track setup").click();
    h.run();
    h.get_by_label("Save").click();
    h.run();
    let s = h.state_mut();
    assert!(default_pack(&s.project).is_none());
    let map = &s.project.pack(&target.pack_id).unwrap().maps[0];
    assert_ne!(map.map_id, provider.maps[0].map_id);
    assert_eq!(map.factor, 0.75);
    assert_eq!(map.text_language.as_deref(), Some("de"));
    assert_ne!(map.value_table.as_deref(), Some("mode"));
    assert_eq!(s.project.pack(&target.pack_id).unwrap().table(map.value_table.as_ref().unwrap()).unwrap().name, "Imported table");
    assert_eq!(s.maps.picked(), Some((target.pack_id.as_str(), map.map_id.as_str())));
    s.maps.properties(&s.project, &target.pack_id, &map.map_id);
    s.maps.form.as_mut().unwrap().factor = 0.25;
    h.run();
    h.run();
    h.get_by_label("Save").click();
    h.run();
    let p = &h.state().project;
    assert_eq!(p.pack(&target.pack_id).unwrap().maps[0].factor, 0.25);
    assert_hidden(p, &provider);
}

#[test]
fn reimport_preserves_the_edited_project_copy_and_other_import_even_at_the_same_address() {
    let mut h = harness();
    let s = h.state_mut();
    let path = write_native(&s.dir);
    review_native(&mut s.maps, &s.project, &path);
    let first = s.maps.importing.take().unwrap().got.pack;
    s.project.save_pack(first.clone()).unwrap();
    let other_path = path.with_file_name("second.ltdef");
    std::fs::copy(&path, &other_path).unwrap();
    review_native(&mut s.maps, &s.project, &other_path);
    let other = s.maps.importing.take().unwrap().got.pack;
    s.project.save_pack(other.clone()).unwrap();

    open_properties(&mut h, &first);
    h.get_by_label("Save").click();
    h.run();
    let s = h.state_mut();
    settle(s);
    let local = default_pack(&s.project).unwrap().clone();
    assert_ne!(local.maps[0].map_id, first.maps[0].map_id);
    open_properties(&mut h, &local);
    h.state_mut().maps.form.as_mut().unwrap().factor = 0.125;
    h.get_by_label("Save").click();
    h.run();
    let s = h.state_mut();
    settle(s);
    let edited = default_pack(&s.project).unwrap().clone();
    assert_eq!(edited.maps[0].factor, 0.125);
    assert_hidden(&s.project, &first);

    let mut revision = first.clone();
    revision.maps[0].factor = 2.;
    write_definition(&revision, &s.project, &path).unwrap();
    review_native(&mut s.maps, &s.project, &path);
    h.run();
    h.run();
    accept_placement(&mut h);
    h.get_by_label("Update pack").click();
    h.run();
    let s = h.state_mut();
    settle(s);
    let reopened = Project::open_read_only(s.project.root()).unwrap();
    assert_eq!(reopened.pack_list().count(), 3);
    let updated = reopened.pack(&first.pack_id).unwrap();
    assert!(updated.maps.is_empty());
    assert_eq!(updated.dismissed[0].map.factor, 2.);
    assert_eq!(reopened.pack(&other.pack_id), Some(&other));
    assert_eq!(default_pack(&reopened), Some(&edited));
}

#[test]
fn source_properties_do_not_bypass_conflicting_alternatives_or_copy_on_cancel() {
    use egui_kittest::kittest::NodeT;

    let mut h = harness();
    let scan = detected(h.state_mut());
    let mut alternative = Pack::new("Other provider", Origin::Scan);
    alternative.owner = Some("other:tables".into());
    let mut map = scan.maps[0].clone();
    map.map_id = maps::new_id();
    map.factor = 0.25;
    alternative.maps.push(map);
    h.state_mut().project.save_pack(alternative.clone()).unwrap();
    open_properties(&mut h, &scan);
    h.get_by_label("Reason for this choice");
    assert!(h.get_by_label("Save").accesskit_node().is_disabled());
    h.get_by_label("Cancel").click();
    h.run();
    assert!(default_pack(&h.state().project).is_none());
    assert_eq!(h.state().project.pack(&scan.pack_id), Some(&scan));
    assert_eq!(h.state().project.pack(&alternative.pack_id), Some(&alternative));
    assert!(h.state().maps.undo_steps.is_empty());
    open_properties(&mut h, &scan);
    h.state_mut().maps.form.as_mut().unwrap().source.as_mut().unwrap().reason = "Verified scale".into();
    h.run();
    h.get_by_label("Save").click();
    h.run();
    assert!(default_pack(&h.state().project).unwrap().maps[0].comment.contains("Recognition review — Verified scale"));
    assert_hidden(&h.state().project, &scan);
    assert_eq!(h.state().project.pack(&alternative.pack_id), Some(&alternative));
}

#[test]
fn source_save_keeps_the_destination_visible_and_invalid_edits_leave_the_original_alone() {
    let mut h = harness();
    let scan = detected(h.state_mut());
    open_properties(&mut h, &scan);
    #[cfg(feature = "render-tests")]
    if let Some(dir) = std::env::var_os("LT_RENDER_DIR") {
        h.render().unwrap().save(std::path::Path::new(&dir).join("source-map-properties.png")).unwrap();
    }
    h.set_size(egui::vec2(540., 550.));
    crate::theme::apply_look(&h.ctx, crate::theme::ThemeKind::Dark, 16.);
    h.run();
    for label in ["Destination map set", "Save", "Cancel"] {
        assert!(h.ctx.content_rect().contains_rect(h.get_by_label(label).rect()), "{label} is outside the window");
    }
    h.state_mut().maps.form.as_mut().unwrap().address = "invalid".into();
    h.run();
    h.get_by_label("Save").click();
    h.run();
    assert!(h.state().maps.form.as_ref().unwrap().error.is_some());
    assert_eq!(h.state().project.pack(&scan.pack_id), Some(&scan));
    assert!(default_pack(&h.state().project).is_none());
    assert!(h.state().maps.undo_steps.is_empty());
}

#[test]
fn failed_edit_cannot_publish_the_personal_map_or_hide_the_source() {
    let mut h = harness();
    let scan = detected(h.state_mut());
    open_properties(&mut h, &scan);
    let path = h.state().project.root().join("packs").join(format!("{}.json", scan.pack_id));
    let mut bytes = std::fs::read(&path).unwrap();
    bytes.push(b' ');
    std::fs::write(path, bytes).unwrap();
    h.get_by_label("Save").click();
    h.run();
    let s = h.state();
    assert!(s.maps.form.as_ref().unwrap().error.as_deref().unwrap().contains("Not saved"));
    assert!(s.maps.undo_steps.is_empty());
    assert_eq!(s.project.pack(&scan.pack_id), Some(&scan));
    let reopened = Project::open_read_only(s.project.root()).unwrap();
    assert_eq!(reopened.pack(&scan.pack_id), Some(&scan));
    assert!(default_pack(&reopened).is_none());
}

#[test]
fn a_source_refresh_closes_stale_properties_without_copying_an_unseen_revision() {
    let mut h = harness();
    let scan = detected(h.state_mut());
    open_properties(&mut h, &scan);
    let mut revised = scan.clone();
    revised.maps[0].factor = 0.5;
    h.state_mut().project.save_pack(revised.clone()).unwrap();
    h.run();
    assert!(h.state().maps.form.is_none());
    assert!(default_pack(&h.state().project).is_none());
    assert_eq!(h.state().project.pack(&scan.pack_id), Some(&revised));
}

#[test]
fn sources_refuse_edits_and_allow_only_same_owner_sync_and_history() {
    let mut h = harness();
    let s = h.state_mut();
    let scan = detected(s);
    let mut changed = scan.clone();
    changed.maps[0].name = "New revision".into();
    let id = scan.pack_id.clone();
    assert!(!s.maps.change_packs(&mut s.project, "edit", vec![(id.clone(), Some(changed.clone()))]));
    s.maps.resize_map(&mut s.project, &id, &scan.maps[0].map_id, 256, 260);
    assert_eq!(s.project.pack(&id), Some(&scan));
    let mut wrong = changed.clone();
    wrong.owner = Some("unrelated:maps".into());
    let update = |p| vec![PackChange { pack_id: id.clone(), before: Some(scan.clone()), after: Some(p) }];
    assert!(!s.maps.sync_sources(&mut s.project, "sync".into(), update(wrong)));
    assert!(s.maps.sync_sources(&mut s.project, "sync".into(), update(changed.clone())));
    assert!(!s.maps.sync_sources(&mut s.project, "stale".into(), update(scan.clone())));
    assert_eq!(s.project.pack(&id), Some(&changed));
    settle(s);
    s.grid.undo();
    settle(s);
    assert_eq!(s.project.pack(&id), Some(&scan));
    s.project = Project::open_read_only(&s.dir.join("M.ltproj")).unwrap();
    open_properties(&mut h, &scan);
    assert!(h.query_by_label("Copy to…").is_none());
    assert!(h.query_by_label("Save").is_none());
    assert!(h.query_by_label("Destination map set").is_none());
    h.get_by_label("Close");
    assert!(h.query_by_label("Hide map").is_none());
    assert!(default_pack(&h.state().project).is_none());
}
