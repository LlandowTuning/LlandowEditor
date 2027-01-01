use super::*;

#[test]
fn combine_saved_versions_requires_each_conflict_and_keeps_the_draft() {
    let mut h = harness();
    let (a, b) = {
        let state = h.state_mut();
        let p = &mut state.project;
        let root = p.root_version_id().to_string();
        let a = p.import_version(&root, 0, vec![1; 4096], VersionProps::named("First")).unwrap();
        let mut other = vec![2; 4096];
        other[2] = 0;
        let b = p.import_version(&root, 0, other, VersionProps::named("Second")).unwrap();
        state.ui.open = true;
        state.ui.select(&a);
        (a, b)
    };
    h.run();
    h.get_by_label("More").click();
    h.run();
    h.get_by_label("Combine versions…").click();
    h.run();
    h.run();
    assert!(h.state().ui.has_pending_form());
    h.get_by_label("Preview changes").click();
    h.run();
    h.run();
    h.get_by_label("2 of 2 conflicts unresolved");
    h.get_by_label("Take A").click_accesskit();
    h.run();
    h.get_by_label("1 of 2 conflicts unresolved");
    h.get_by_label("Next unresolved").click();
    h.run();
    h.run();
    h.get_by_label_contains("0x00000003–0x00000FFF");
    h.get_by_label("Take B").click_accesskit();
    h.run();
    h.get_by_label("0 of 2 conflicts unresolved");
    h.get_by_label("Create version").click();
    h.run();
    let state = h.state();
    assert!(!state.ui.has_pending_form());
    let id = state.ui.selected.as_deref().unwrap();
    let p = &state.project;
    assert_eq!(p.versions().versions.len(), 4);
    assert_eq!(&p.version_bytes(id, 0).unwrap()[..5], &[1, 1, 1, 2, 2]);
    assert_eq!(p.version(id).unwrap().extra["versionMerge"]["a"]["versionId"], a);
    assert_eq!(p.version(id).unwrap().extra["versionMerge"]["b"]["versionId"], b);
    assert_eq!(&p.working(0).unwrap()[16..19], &[1, 2, 3]);
    assert_eq!(state.reloads, 0);
}

#[test]
fn changing_operation_or_a_saved_source_discards_the_preview() {
    let mut h = harness();
    let (a, _, _) = three_versions(h.state_mut());
    let state = h.state_mut();
    state.ui.open = true;
    state.ui.combining = Some(super::super::merge::Combine::new(&state.project, &a));
    h.run();
    h.run();
    h.get_by_label("Preview changes").click();
    h.run();
    h.run();
    h.get_by_label("Intersection").click_accesskit();
    h.run();
    h.run();
    assert!(h.query_by_label("Create version").is_none());
    h.get_by_label("Preview changes").click();
    h.run();
    h.state_mut().project.set_version_properties(&a, VersionProps::named("Renamed")).unwrap();
    h.run();
    h.run();
    h.get_by_label_contains("The saved versions changed");
    assert!(h.query_by_label("Create version").is_none());
    h.get_by_label("Cancel").click();
    h.run();
    assert!(!h.state().ui.has_pending_form());
    assert_eq!(h.state().project.versions().versions.len(), 4);
}

#[test]
fn merge_reviews_both_bytes_of_a_cell_and_shows_the_selected_field_value() {
    use le_core::maps::{MapDef, Origin, Pack};
    let mut h = harness();
    let a = {
        let state = h.state_mut();
        let p = &mut state.project;
        let mut pack = Pack::new("User maps", Origin::User);
        let mut m = MapDef::new("Torque", &p.active_element().element_id, 0, 1, 1, le_core::DataMode::U16HiLo);
        m.unit = "Nm".into();
        pack.maps.push(m);
        p.save_pack(pack).unwrap();
        let root = p.root_version_id().to_string();
        let mut bytes = vec![0; 4096];
        bytes[..2].copy_from_slice(&[1, 2]);
        let base = p.import_version(&root, 0, bytes.clone(), VersionProps::named("Shared")).unwrap();
        bytes[..2].copy_from_slice(&[2, 2]);
        let a = p.import_version(&base, 0, bytes.clone(), VersionProps::named("Left")).unwrap();
        bytes[..2].copy_from_slice(&[1, 3]);
        p.import_version(&base, 0, bytes, VersionProps::named("Right")).unwrap();
        state.ui.open = true;
        state.ui.combining = Some(super::super::merge::Combine::new(p, &a));
        a
    };
    h.run();
    h.run();
    h.get_by_label("Preview changes").click();
    h.run();
    h.run();
    h.get_by_label("1 of 1 conflicts unresolved");
    h.get_by_label("Torque · R1 C1 · Nm");
    for label in ["258", "514", "259", "Choose source"] {
        h.get_by_label(label);
    }
    h.get_by_label("Take A").click_accesskit();
    h.run();
    h.run();
    h.get_by_label("0 of 1 conflicts unresolved");
    h.get_by_label("Create version").click();
    h.run();
    let state = h.state();
    let id = state.ui.selected.as_deref().unwrap();
    assert_ne!(id, a);
    assert_eq!(&state.project.version_bytes(id, 0).unwrap()[..2], &[2, 2]);
}

#[test]
fn candidate_preflight_requires_explicit_draft_and_clean_rows_can_be_excluded() {
    use le_core::checksum::{Algorithm, Block, ChecksumsFile, Order, Storage};
    let mut h = harness();
    let state = h.state_mut();
    let p = &mut state.project;
    let base = p.root_version_id().to_string();
    let mut data = vec![0; 4096];
    data[0] = 1;
    data[4] = 1;
    let a = p.import_version(&base, 0, data.clone(), VersionProps::named("A")).unwrap();
    data[0] = 0;
    data[2] = 1;
    p.import_version(&base, 0, data, VersionProps::named("B")).unwrap();
    let mut file = ChecksumsFile::new();
    file.blocks.push(Block::new(
        "Candidate",
        Algorithm::MULTIPOINT,
        vec![0..4],
        Storage { offset: 4, order: Order::Little, with_complement: false },
    ));
    le_core::project::checksums::save(p.root(), &file).unwrap();
    state.ui.open = true;
    state.ui.combining = Some(super::super::merge::Combine::new(p, &a));
    h.run();
    h.run();
    h.get_by_label("Preview changes").click();
    h.run();
    h.run();
    h.get_by_label("Save as draft");
    h.get_by_label("Keep base").click_accesskit();
    h.run();
    h.run();
    h.get_by_label("Create version");
    h.get_by_label("Take A").click_accesskit();
    h.run();
    h.run();
    h.get_by_label("Save as draft").click();
    h.run();
    let state = h.state();
    assert_eq!(state.project.version(state.ui.selected.as_ref().unwrap()).unwrap().state, "Draft");
}
