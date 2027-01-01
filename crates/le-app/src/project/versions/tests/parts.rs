use super::*;
use egui_kittest::kittest::NodeT;

/// Two versions made from the first import that disagree at offset 1.
fn two_parts(p: &mut Project) -> (String, String, String) {
    let root = p.root_version_id().to_string();
    let len = p.working(0).unwrap().len();
    let mut image = vec![0; len];
    image[..2].copy_from_slice(&[1, 1]);
    let first = p.import_version(&root, 0, image, VersionProps::named("First")).unwrap();
    let mut image = vec![0; len];
    image[1] = 2;
    image[3] = 3;
    let second = p.import_version(&root, 0, image, VersionProps::named("Second")).unwrap();
    (root, first, second)
}

/// What the open dialog says is wrong, for a failed step.
fn problem(h: &egui_kittest::Harness<'static, State>) -> Option<String> {
    let ui = &h.state().ui;
    ui.building.as_ref().and_then(|form| form.view.problem.clone()).or_else(|| ui.problem.clone())
}

/// Press a dialog's main button once the dialog has settled where it is drawn.
fn press(h: &mut egui_kittest::Harness<'static, State>, label: &str) {
    h.run();
    let button = h.get_by_label(label);
    assert!(!button.accesskit_node().is_disabled(), "{label} is not available: {:?}", problem(h));
    button.click_accesskit();
    h.run();
    h.run();
}

#[test]
fn a_version_is_made_from_parts_rebuilt_after_a_part_changes_and_detached() {
    let mut h = harness();
    let (root, first) = {
        let state = h.state_mut();
        let (root, first, _) = two_parts(&mut state.project);
        state.ui.open = true;
        state.ui.select(&first);
        (root, first)
    };
    h.run();
    h.get_by_label("More").click();
    h.run();
    h.get_by_label("New version from parts…").click();
    h.run();
    h.run();
    assert!(h.state().ui.has_pending_form());
    // The selected version is proposed as the first part of its parent.
    h.get_by_role_and_label(egui::Role::CheckBox, "1. First");
    h.get_by_role_and_label(egui::Role::CheckBox, "Second").click();
    h.run();
    h.get_by_label("Preview changes").click();
    h.run();
    h.run();
    h.get_by_label("1 of 1 conflicts unresolved");
    h.get_by_label("Take B").click_accesskit();
    h.run();
    h.get_by_label("0 of 1 conflicts unresolved");
    press(&mut h, "Create version");
    assert!(!h.state().ui.has_pending_form(), "{:?}", problem(&h));
    let state = h.state();
    let id = state.ui.selected.clone().unwrap();
    let p = &state.project;
    let built = p.version(&id).unwrap();
    assert_eq!((built.name.as_str(), built.parent_id.as_deref()), ("First + Second", Some(root.as_str())));
    assert!(built.is_built_from_parts());
    assert_eq!(&p.version_bytes(&id, 0).unwrap()[..4], &[1, 2, 0, 3]);
    h.get_by_label("Up to date with its parts.");

    // A part is overwritten in another window: marked, and nothing rebuilt by itself.
    let p = &mut h.state_mut().project;
    p.activate_draft(&first).unwrap();
    p.write(0, 8, &[9]).unwrap();
    p.overwrite_working_version().unwrap();
    p.activate_draft(&root).unwrap();
    p.release_draft(&first);
    h.run();
    h.get_by_label("Out of date: “First” changed since the last rebuild.");
    assert_eq!(h.state().project.version_bytes(&id, 0).unwrap()[8], 0);
    // The card may be below the fold of the details, so its buttons are pressed by their action.
    h.get_by_label("Rebuild…").click_accesskit();
    h.run();
    h.run();
    assert!(h.state().ui.building.is_some(), "{:?}", problem(&h));
    h.get_by_label("1 earlier choice used again.");
    press(&mut h, "Rebuild");
    assert!(!h.state().ui.has_pending_form(), "{:?}", problem(&h));
    let state = h.state();
    let p = &state.project;
    assert_eq!(&p.version_bytes(&id, 0).unwrap()[..9], &[1, 2, 0, 3, 0, 0, 0, 0, 9]);
    // This window's unsaved edits on another version are as they were.
    assert_eq!(p.versions().working_base_version_id, root);
    assert_eq!(&p.working(0).unwrap()[16..19], &[1, 2, 3]);
    assert_eq!(state.reloads, 0);
    h.get_by_label("Up to date with its parts.");

    h.get_by_label("Detach…").click_accesskit();
    h.run();
    press(&mut h, "Detach");
    let built = h.state().project.version(&id).unwrap();
    assert!(!built.is_built_from_parts());
    assert_eq!(built.notes, "Detached from its parts: First + Second on Original.");
    assert!(h.query_by_label("Detach…").is_none());
}

#[test]
fn the_hex_grid_refuses_an_edit_on_a_version_built_from_parts_and_says_why() {
    let dir = tempfile::tempdir().unwrap();
    let mut p = Project::create(&dir.path().join("parts.ltproj"), "Parts", vec![0; 32]).unwrap();
    let (root, first, second) = two_parts(&mut p);
    let mut build = p.preview_parts(&root, &[first, second]).unwrap();
    assert!(!build.advance(&p).unwrap());
    let plan = build.current_mut().unwrap();
    let conflict = plan.conflicts()[0];
    plan.resolve(conflict, le_core::project::versions::MergeChoice::A).unwrap();
    assert!(build.advance(&p).unwrap());
    let review = build.preflight(&p).unwrap();
    let id = p.save_parts_version(&build, "Built", &review).unwrap();
    p.switch_working_copy(&id).unwrap();

    let prefs = crate::maps_ui::MapPreferences::default();
    let mut g = crate::app::session::project_grid(&p, 1.);
    g.advanced.refresh(Some(&p), &prefs);
    let typed = |g: &crate::grid::HexGrid| le_core::edit::Proposal::bytes(&g.image, 0, &[9], "typed").unwrap();
    g.commit(typed(&g));
    assert_eq!(g.image.data()[0], 1);
    assert!(!g.changes.can_undo());
    assert!(g.note.as_deref().is_some_and(|note| note.contains("rebuilt from its parts")), "{:?}", g.note);

    p.detach_from_parts(&id).unwrap();
    g.advanced.refresh(Some(&p), &prefs);
    g.commit(typed(&g));
    assert_eq!(g.image.data()[0], 9);
}
