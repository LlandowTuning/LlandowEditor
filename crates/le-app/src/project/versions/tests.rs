mod evidence;
mod layout;
mod merge;
mod parts;
use super::*;
use egui_kittest::kittest::Queryable;

struct State {
    ui: VersionsUi,
    project: Project,
    reloads: usize,
    requested_window: Option<String>,
    _dir: std::path::PathBuf,
}

fn harness() -> egui_kittest::Harness<'static, State> {
    sized(egui::vec2(1000., 900.))
}

fn sized(size: egui::Vec2) -> egui_kittest::Harness<'static, State> {
    scaled(size, 1.)
}

fn scaled(size: egui::Vec2, scale: f32) -> egui_kittest::Harness<'static, State> {
    let dir = std::env::temp_dir().join(format!("lt-versions-ui-{}", le_core::maps::new_id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let mut project = Project::create(&dir.join("v.ltproj"), "v", vec![0u8; 4096]).unwrap();
    project.write(0, 16, &[1, 2, 3]).unwrap();
    let state = State { ui: VersionsUi::default(), project, reloads: 0, requested_window: None, _dir: dir };
    egui_kittest::Harness::builder().with_size(size).with_pixels_per_point(scale).with_context_setup(crate::theme::apply).build_ui_state(
        |ui, s: &mut State| match s.ui.show(ui.ctx(), Some(&mut s.project)) {
            Some(Effect::Reload) => s.reloads += 1,
            Some(Effect::ReloadWithProblem(message)) => {
                s.reloads += 1;
                s.ui.show_problem(message);
            }
            Some(Effect::OpenWindow(id)) => s.requested_window = Some(id),
            _ => {}
        },
        state,
    )
}

#[test]
fn compare_side_by_side_from_the_toolbar_and_the_right_click_menu() {
    let mut h = harness();
    let root = {
        let s = h.state_mut();
        s.ui.open = true;
        let root = s.project.root_version_id().to_string();
        s.ui.selected = Some(root.clone());
        root
    };
    h.run();
    h.run();
    h.get_by_label("Compare").click();
    h.run();
    assert_eq!(h.state().ui.comparing.as_deref(), Some(root.as_str()));
    assert_eq!(h.state().reloads, 0, "the working copy stays");
    // The right-click menu has the rest.
    h.state_mut().ui.comparing = None;
    h.get_all_by_label("Original").next().unwrap().click_secondary();
    h.run();
    h.run();
    assert!(h.query_by_label("Set as Original").is_some());
    assert!(h.query_by_label("Duplicate").is_some());
}

#[test]
fn saving_then_working_from_the_first_import_branches() {
    let mut h = harness();
    {
        let s = h.state_mut();
        assert!(s.project.has_working_changes());
        let p = &s.project;
        s.ui.start_save(Some(p));
    }
    h.run();
    h.run();
    h.get_by_label("Save").click();
    h.run();
    h.run();
    {
        let s = h.state();
        assert_eq!(s.project.versions().versions.len(), 2);
        assert!(!s.project.has_working_changes());
        assert_eq!(s.reloads, 1);
    }
    // Choose the first import and work from it: the bytes go back.
    h.get_all_by_label("Original").next().unwrap().click(); // the row, not its tag
    h.run();
    h.get_by_label("Work from this").click();
    h.run();
    h.run();
    let s = h.state();
    assert_eq!(s.reloads, 2);
    assert_eq!(&s.project.working(0).unwrap()[16..19], &[0, 0, 0]);
    assert_eq!(s.project.versions().working_base_version_id, s.project.root_version_id());
    assert!(s.ui.problem.is_none(), "{:?}", s.ui.problem);
}

/// Three versions under the first import, with states set.
fn three_versions(s: &mut State) -> (String, String, String) {
    let root = s.project.root_version_id().to_string();
    let p = &mut s.project;
    let a = p
        .import_version(&root, 0, vec![1; 4096], VersionProps { name: "Stage 2".into(), notes: String::new(), state: "tested".into() })
        .unwrap();
    let b = p
        .import_version(
            &root,
            0,
            vec![2; 4096],
            VersionProps { name: "Pops and bangs".into(), notes: "customer asked".into(), state: String::new() },
        )
        .unwrap();
    let c = p
        .import_version(&root, 0, vec![3; 4096], VersionProps { name: "Economy".into(), notes: String::new(), state: "done".into() })
        .unwrap();
    (a, b, c)
}

#[test]
fn imported_display_roots_keep_their_own_children_and_source_times() {
    let mut h = sized(egui::vec2(1280., 900.));
    let s = h.state_mut();
    let p = &mut s.project;
    let original = p.root_version_id().to_owned();
    let stage = p.import_version(&original, 0, vec![1; 4096], VersionProps::named("Stage 1")).unwrap();
    let child = p.import_version(&stage, 0, vec![2; 4096], VersionProps::named("Stage 2")).unwrap();
    let tip = p.import_version(&child, 0, vec![3; 4096], VersionProps::named("EGR")).unwrap();
    p.import_version(&original, 0, vec![4; 4096], VersionProps::named("Local")).unwrap();
    for (id, created, changed) in [(&original, 0, 9), (&stage, 2, 7), (&child, 1, 6), (&tip, 3, 8)] {
        p.set_imported_version_details(id, id == &stage, Some((1_704_067_200 + created, 1_704_067_200 + changed))).unwrap();
    }
    let depths: Vec<_> = version_tree(p).map(|(depth, v)| (depth, v.name.as_str())).collect();
    assert_eq!(depths, [(0, "Original"), (1, "Local"), (0, "Stage 1"), (1, "Stage 2"), (2, "EGR")]);
    assert_eq!(p.version(&stage).unwrap().parent_id.as_ref(), Some(&original));
    s.ui.open = true;
    s.ui.select(&stage);
    h.run();
    h.run();
    h.get_by_label("2024-01-01 00:00:02 UTC");
    h.get_by_label("2024-01-01 00:00:07 UTC");
    assert!(h.query_by_label("Based on").is_none());
    h.get_all_by_label("Changed").next().unwrap().click();
    h.run();
    let s = h.state_mut();
    assert_eq!(s.ui.shown_names(&s.project), ["Stage 2", "Stage 1", "EGR", "Original", "Local"]);
    h.get_by_label("Changed ▲").click();
    h.run();
    let s = h.state_mut();
    assert_eq!(s.ui.shown_names(&s.project), ["Original", "EGR", "Stage 1", "Stage 2", "Local"]);
    s.ui.select(&child);
    h.run();
    h.get_by_label("Based on");
}

#[test]
fn sorting_by_name_date_and_state_and_searching() {
    let mut h = harness();
    {
        let s = h.state_mut();
        three_versions(s);
        s.ui.open = true;
    }
    h.run();
    h.run();
    let names = |h: &mut egui_kittest::Harness<'static, State>| {
        let s = h.state_mut();
        s.ui.shown_names(&s.project)
    };
    assert_eq!(names(&mut h), ["Original", "Stage 2", "Pops and bangs", "Economy"], "the tree, in the order made");

    h.get_by_label("Version").click();
    h.run();
    assert_eq!(names(&mut h), ["Economy", "Original", "Pops and bangs", "Stage 2"]);
    // A second click turns the order round.
    h.get_by_label("Version ▲").click();
    h.run();
    assert_eq!(names(&mut h), ["Stage 2", "Pops and bangs", "Original", "Economy"]);

    h.get_all_by_label("State").next().unwrap().click();
    h.run();
    assert_eq!(names(&mut h)[..2], ["Economy", "Stage 2"], "done, tested, then those with no state");

    h.get_all_by_label("Created").next().unwrap().click();
    h.run();
    assert_eq!(names(&mut h)[0], "Original");

    // The search box narrows the list, by name, notes or state.
    h.get_by_label("Search").click();
    h.run();
    h.get_by_label("Search").type_text("customer");
    h.run();
    h.run();
    assert_eq!(names(&mut h), ["Pops and bangs"]);
    assert!(h.query_by_label("Economy").is_none());
    h.state_mut().ui.search = "TESTED".into();
    h.run();
    assert_eq!(names(&mut h), ["Stage 2"]);
    h.state_mut().ui.search = "nothing like it".into();
    h.run();
    h.get_by_label("No matching versions");
    h.get_by_label("Clear search and filters").click();
    h.run();
    assert_eq!(names(&mut h).len(), 4);
    h.get_by_label("With notes").click();
    h.run();
    assert_eq!(names(&mut h), ["Pops and bangs"]);
    h.get_by_label("All").click();
    h.run();
    h.get_by_label("As tree").click();
    h.run();
    assert_eq!(h.state().ui.sort, Sort::Tree);
}

#[test]
fn another_version_opens_or_focuses_its_window_without_disturbing_this_draft() {
    let mut h = harness();
    let (id, _, _) = three_versions(h.state_mut());
    let state = h.state_mut();
    state.ui.open = true;
    state.ui.select(&id);
    h.run();
    h.run();
    h.get_by_label("Open in new hex window").click();
    h.run();
    let s = h.state_mut();
    assert_eq!(s.requested_window.take().as_ref(), Some(&id));
    assert!(s.ui.open_at(&mut s.project, &id).is_none());
    assert!(s.ui.awaiting_switch());
    s.ui.open_editors.push(OpenEditor {
        id: 10,
        root: s.project.root().to_owned(),
        version_id: id.clone(),
        dirty: true,
        ..Default::default()
    });
    h.run();
    let s = h.state_mut();
    assert_eq!(s.requested_window.take().as_ref(), Some(&id));
    assert!(!s.ui.awaiting_switch());
    h.get_by_label("Go to window").click();
    h.run();
    let s = h.state_mut();
    assert_eq!(s.requested_window.take().as_ref(), Some(&id));
    assert!(matches!(s.ui.open_at(&mut s.project, &id), Some(Effect::OpenWindow(v)) if v == id));
    assert_eq!(s.project.root_version_id(), s.project.versions().working_base_version_id);
    assert!(s.project.has_working_changes());
    assert_eq!(s.reloads, 0);
}

#[test]
fn a_sibling_removing_the_target_cancels_the_switch_without_losing_edits() {
    let mut h = harness();
    let (id, _, _) = three_versions(h.state_mut());
    let s = h.state_mut();
    assert!(s.ui.open_at(&mut s.project, &id).is_none());
    assert!(s.ui.awaiting_switch());
    s.project.delete_version(&id).unwrap();
    h.run();
    assert!(!h.state().ui.awaiting_switch());
    assert!(h.state().project.has_working_changes());
    assert!(h.state().ui.problem.as_deref().is_some_and(|s| s.contains("deleted")));
}

#[test]
fn opening_at_a_version_asks_about_unsaved_edits_first() {
    let mut h = harness();
    let (a, _, _) = three_versions(h.state_mut());
    // The working copy has unsaved edits (bytes 16..19): it asks.
    {
        let s = h.state_mut();
        assert!(s.ui.open_at(&mut s.project, &a).is_none());
    }
    h.run();
    h.run();
    assert_ne!(h.state().project.versions().working_base_version_id, a, "not moved before the answer");
    h.get_by_label("Stay on the working copy").click();
    h.run();
    assert!(h.state().project.has_working_changes(), "staying keeps the edits");

    {
        let s = h.state_mut();
        assert!(s.ui.open_at(&mut s.project, &a).is_none());
    }
    h.run();
    h.run();
    h.get_by_label("Save them as a version").click();
    h.run();
    h.run();
    let s = h.state();
    assert_eq!(s.reloads, 1);
    assert_eq!(s.project.versions().working_base_version_id, a);
    assert_eq!(s.project.versions().versions.len(), 5, "the edits were kept as a version first");
    assert_eq!(s.project.working(0).unwrap()[0], 1);

    // With no edits it moves at once.
    let s = h.state_mut();
    let root = s.project.root_version_id().to_string();
    assert!(matches!(s.ui.open_at(&mut s.project, &root), Some(Effect::Reload)));
    assert_eq!(s.project.versions().working_base_version_id, root);
}

#[test]
fn output_comments_linked_files_and_exports_are_shown() {
    let mut h = harness();
    let dir = h.state()._dir.clone();
    let (a, _, _) = three_versions(h.state_mut());
    {
        let s = h.state_mut();
        s.project
            .set_version_extras(&a, VersionExtras { output_ps: "210".into(), output_kw: String::new(), torque_nm: "400".into() })
            .unwrap();
        let log = dir.join("road log.csv");
        std::fs::write(&log, b"rpm\n").unwrap();
        s.project.attach_file(Some(&a), &log).unwrap();
        let image = s.project.working(0).unwrap().to_vec();
        let out = dir.join("out.bin");
        std::fs::write(&out, &image).unwrap();
        s.project
            .record_export(le_core::project::receipts::ExportDone {
                file: &out,
                format: "Binary",
                base_address: 0,
                element: 0,
                image: &image,
                confirmed: true,
                user: "",
                checksum_methods: &[],
            })
            .unwrap();
        s.ui.open = true;
        s.ui.selected = Some(a.clone());
    }
    h.run();
    h.run();
    assert_eq!(h.get_all_by_label("210 PS · 400 Nm").count(), 1, "in the details (the list shows it on hover)");
    h.get_by_label_contains("No maps differ from");
    h.get_by_label("Files").click();
    h.run();
    h.get_by_label("road log.csv");
    h.get_by_label("Exports (1)");

    h.get_by_label("Comments").click();
    h.run();
    h.get_by_label("Comment").scroll_to_me();
    h.run();
    h.get_by_label("Comment").focus();
    h.run();
    h.get_by_label("Comment").type_text("Smooth on the road");
    h.run();
    h.get_by_label("Add comment").click_accesskit();
    h.run();
    h.run();
    let comments = h.state().project.comments().unwrap();
    assert_eq!(comments.len(), 1);
    assert_eq!(comments[0].version_id.as_deref(), Some(a.as_str()));
    h.get_by_label("Smooth on the road");
    // Not shown under Project; shown under All versions.
    h.get_by_label("Project").click_accesskit();
    h.run();
    assert!(h.query_by_label("Smooth on the road").is_none());
    h.get_by_label("All versions").click_accesskit();
    h.run();
    h.get_by_label("Smooth on the road");
}

fn with_import(size: egui::Vec2) -> egui_kittest::Harness<'static, State> {
    with_path(sized(size), Path::new(r"C:\Projects\Workshop\Road test\run-04.bin"))
}

fn with_path(mut h: egui_kittest::Harness<'static, State>, path: &Path) -> egui_kittest::Harness<'static, State> {
    let s = h.state_mut();
    s.project.set_name("Golf · Workshop project").unwrap();
    let (a, _, _) = three_versions(s);
    let props = VersionProps { name: "Road test".into(), notes: "Reviewed after the final run".into(), state: "Tested".into() };
    let id = s.project.import_version_from(&a, 0, vec![8; 4096], props, path).unwrap();
    s.project
        .set_version_extras(&id, VersionExtras { output_ps: "210".into(), output_kw: String::new(), torque_nm: "400".into() })
        .unwrap();
    s.ui.open = true;
    s.ui.select(&id);
    h.run();
    h.run();
    h
}

#[test]
fn sibling_version_changes_refresh_comments_and_output_search_without_a_tree_change() {
    let mut h = with_import(egui::vec2(1000., 900.));
    let s = h.state_mut();
    let id = s.ui.selected.clone().unwrap();
    let tree = s.project.versions_fingerprint().unwrap().to_owned();
    s.ui.search = "475 Nm".into();
    assert!(s.ui.shown_names(&s.project).is_empty());
    s.project.set_version_extras(&id, VersionExtras { torque_nm: "475".into(), ..Default::default() }).unwrap();
    s.project.add_comment(Some(&id), "Another editor", "New reading").unwrap();
    assert_eq!(s.project.versions_fingerprint().unwrap(), tree);
    h.run();
    let s = h.state_mut();
    assert_eq!(s.ui.shown_names(&s.project), ["Road test"]);
    assert_eq!(s.ui.side.as_ref().unwrap().details.comments[0].text, "New reading");
}

#[test]
fn sibling_version_edits_merge_independent_properties_and_keep_the_newer_fields() {
    let mut h = with_import(egui::vec2(1000., 900.));
    h.get_by_label("More").click();
    h.run();
    h.get_by_label("Properties…").click();
    h.run();
    let s = h.state_mut();
    let id = s.ui.selected.clone().unwrap();
    let form = s.ui.editing.as_mut().unwrap();
    form.props.notes = "Edited here".into();
    form.extras.output_kw = "168".into();
    // Change the name and state only. Clearing the existing notes would
    // conflict with this editor's notes change.
    let mut peer = VersionProps::named("Renamed elsewhere");
    peer.notes.clone_from(&s.project.version(&id).unwrap().notes);
    s.project.set_version_properties(&id, peer).unwrap();
    s.project.set_version_extras(&id, VersionExtras { torque_nm: "475".into(), ..Default::default() }).unwrap();
    h.get_by_label("OK").click();
    h.run();
    let s = h.state();
    assert!(s.ui.editing.is_none());
    let v = s.project.version(&id).unwrap();
    assert_eq!(v.name, "Renamed elsewhere");
    assert_eq!(v.notes, "Edited here");
    assert!(v.state.is_empty());
    let extras = s.project.version_extras(&id);
    assert_eq!(extras.output_kw, "168");
    assert_eq!(extras.torque_nm, "475");
    assert!(extras.output_ps.is_empty());
}

#[test]
fn sibling_version_conflict_keeps_the_form_and_does_not_partially_save() {
    let mut h = with_import(egui::vec2(1000., 900.));
    h.get_by_label("More").click();
    h.run();
    h.get_by_label("Properties…").click();
    h.run();
    let s = h.state_mut();
    let id = s.ui.selected.clone().unwrap();
    let form = s.ui.editing.as_mut().unwrap();
    form.props.name = "My draft".into();
    form.extras.torque_nm = "422".into();
    s.project.set_version_extras(&id, VersionExtras { torque_nm: "475".into(), ..Default::default() }).unwrap();
    h.get_by_label("OK").click();
    h.run();
    h.run();
    h.get_by_label_contains("changed in another window");
    let s = h.state();
    assert_eq!(s.project.version(&id).unwrap().name, "Road test");
    assert_eq!(s.project.version_extras(&id).torque_nm, "475");
    let form = s.ui.editing.as_ref().unwrap();
    assert_eq!(form.props.name, "My draft");
    assert_eq!(form.extras.torque_nm, "422");
}

#[test]
fn failed_version_save_retains_name_and_notes_even_if_save_is_requested_again() {
    let mut h = harness();
    let s = h.state_mut();
    s.ui.start_save(Some(&s.project));
    let draft = s.ui.saving.as_mut().unwrap();
    draft.name = "Draft".into();
    draft.notes = "Do not lose this".into();
    // Simulate the summary changing on disk after the editor opened.
    std::fs::write(s.project.root().join(le_core::project::SUMMARY), b"{}").unwrap();
    h.run();
    h.run();
    h.get_by_label("Save").click();
    h.run();
    let s = h.state_mut();
    assert!(s.ui.has_pending_form());
    assert_eq!(s.project.versions().versions.len(), 1);
    assert!(s.project.has_working_changes());
    s.ui.start_save(Some(&s.project));
    let draft = s.ui.saving.as_ref().unwrap();
    assert_eq!(draft.name, "Draft");
    assert_eq!(draft.notes, "Do not lose this");
}

#[test]
fn version_save_waits_for_a_pending_map_edit_even_when_submitted_by_keyboard() {
    let mut h = harness();
    let s = h.state_mut();
    s.ui.start_save(Some(&s.project));
    s.ui.pending_document_form = Some("the map edit");
    h.run();
    h.run();
    h.get_by_label_contains("Finish or cancel the map edit");
    h.key_press(Key::Enter);
    h.run();
    assert_eq!(h.state().reloads, 0);
    assert!(h.state().ui.saving.is_some());
    h.state_mut().ui.pending_document_form = None;
    h.run();
    h.run();
    h.get_by_label("Save").click();
    h.run();
    assert_eq!(h.state().reloads, 1);
    assert!(!h.state().project.has_working_changes());
}

#[test]
fn version_switch_does_not_drop_an_open_map_form_or_change_the_active_draft() {
    let dir = crate::services::extensions::tests::TempDir::new("pending-map-version");
    let mut app = crate::tests::app(&egui::Context::default());
    let mut project = Project::create(&dir.0.join("pending.ltproj"), "Pending", vec![0; 4096]).unwrap();
    let base = project.root_version_id().to_owned();
    let target = project.import_version(&base, 0, vec![9; 4096], VersionProps::named("Other")).unwrap();
    app.project = Some(project);
    app.reload_image();
    app.maps.define_from(&app.grid, app.project.as_ref());
    app.work_from_version(&target);
    assert!(app.maps.has_pending_form());
    assert_eq!(app.project.as_ref().unwrap().versions().working_base_version_id, base);
    assert!(app.grid.note.as_ref().is_some_and(|note| note.contains("map edit")));
}

#[cfg(windows)]
#[test]
fn failed_discard_switch_keeps_the_original_draft_and_reports_the_failure() {
    use std::os::windows::fs::OpenOptionsExt;
    let mut h = harness();
    let s = h.state_mut();
    let (id, _, _) = three_versions(s);
    let base = s.project.versions().working_base_version_id.clone();
    let before = s.project.working(0).unwrap().to_vec();
    assert!(s.ui.open_at(&mut s.project, &id).is_none());
    let lock = std::fs::OpenOptions::new().read(true).share_mode(1).open(s.project.root().join(le_core::project::VERSIONS)).unwrap();
    h.run();
    h.run();
    h.get_by_label("Discard them").click();
    h.run();
    h.run();
    let s = h.state();
    assert_eq!(s.reloads, 0);
    assert_eq!(s.project.versions().working_base_version_id, base);
    assert_eq!(s.project.working(0).unwrap(), before);
    assert!(s.project.has_working_changes());
    assert_eq!(s.ui.selected.as_ref(), Some(&base));
    assert!(s.ui.open && s.ui.problem.as_deref().is_some_and(|text| text.contains("remain open")));
    drop(lock);
    let s = h.state_mut();
    assert!(s.ui.open_at(&mut s.project, &id).is_none());
    h.run();
    h.get_by_label("Discard them").click();
    h.run();
    assert_eq!(h.state().project.versions().working_base_version_id, id);
    assert_eq!(h.state().reloads, 1);
}

#[test]
fn failed_version_save_before_switch_does_not_reload_the_editor_or_hide_the_error() {
    let mut h = harness();
    let s = h.state_mut();
    let (id, _, _) = three_versions(s);
    assert!(s.ui.open_at(&mut s.project, &id).is_none());
    std::fs::write(s.project.root().join(le_core::project::SUMMARY), b"{}").unwrap();
    h.run();
    h.run();
    h.get_by_label("Save them as a version").click();
    h.run();
    assert_eq!(h.state().reloads, 0);
    assert!(h.state().project.has_working_changes());
    assert!(h.state().ui.open && h.state().ui.problem.is_some());
}

#[test]
fn selecting_a_new_import_reveals_it_after_a_filtered_search() {
    let mut h = with_import(egui::vec2(680., 510.));
    h.get_by_label("With notes").click();
    h.run();
    let s = h.state_mut();
    let root = s.project.root_version_id().to_owned();
    for i in 1..=12 {
        let props = VersionProps::named(&format!("New import {i}"));
        let id = s.project.import_version(&root, 0, vec![i; 4096], props).unwrap();
        s.ui.select(&id);
    }
    h.run();
    h.run();
    assert_eq!(h.state().ui.filter, Filter::All);
    assert_eq!(h.get_all_by_label("New import 12").count(), 2, "the selected row and the details heading are both visible");
}

#[test]
fn narrow_window_keeps_version_actions_and_protects_unsaved_edits() {
    let mut h = with_import(egui::vec2(640., 480.));
    h.get_by_label("More").click();
    h.run();
    h.get_by_label("Properties…").click();
    h.run();
    assert!(h.state().ui.editing.is_some());
    h.get_by_label("Cancel").click();
    h.run();
    h.get_by_label("Work from this").click();
    h.run();
    assert!(h.state().ui.awaiting_switch());
    h.get_by_label("Stay on the working copy").click();
    h.run();
    assert!(!h.state().ui.awaiting_switch());
    assert!(h.state().project.has_working_changes());
    h.get_by_label("Discard edits…").click();
    h.run();
    assert!(h.state().ui.confirm_discard);
}

#[test]
fn narrow_window_shows_and_finds_the_selected_import_path() {
    let mut h = with_import(egui::vec2(680., 510.));
    h.get_by_label_contains("run-04.bin");
    h.get_by_label("Imported").click();
    h.run();
    let s = h.state_mut();
    assert_eq!(s.ui.shown_names(&s.project), ["Road test"]);
    s.ui.filter = Filter::All;
    s.ui.search = "RUN-04.BIN".into();
    h.run();
    let s = h.state_mut();
    assert_eq!(s.ui.shown_names(&s.project), ["Road test"]);
    h.get_by_label("Clear search").click();
    h.run();
    h.get_by_label("Close versions").click();
    h.run();
    assert!(!h.state().ui.open);
}

#[cfg(feature = "render-tests")]
#[test]
fn render_project_version_forms() {
    let Some(dir) = std::env::var_os("LT_RENDER_DIR").map(PathBuf::from) else { return };
    let mut h = with_import(egui::vec2(640., 480.));
    let state = h.state_mut();
    state.ui.start_save(Some(&state.project));
    h.run();
    h.render().unwrap().save(dir.join("project-save-version.png")).unwrap();
    h.get_by_label("Cancel").click();
    h.run();
    for (action, name, cancel) in [
        ("More", "version-properties", "Cancel"),
        ("Work from this", "switch-version", "Stay on the working copy"),
        ("Discard edits…", "discard", "Cancel"),
    ] {
        h.get_by_label(action).click();
        h.run();
        if action == "More" {
            h.get_by_label("Properties…").click();
            h.run();
        }
        h.render().unwrap().save(dir.join(format!("project-{name}.png"))).unwrap();
        h.get_by_label(cancel).click();
        h.run();
    }
}

#[cfg(feature = "render-tests")]
#[test]
fn render_versions_browser() {
    let out = std::env::var_os("LT_RENDER_DIR").map(PathBuf::from).unwrap_or_else(std::env::temp_dir);
    for (name, size) in [("wide", egui::vec2(1140., 730.)), ("narrow", egui::vec2(680., 510.))] {
        let mut h = with_import(size);
        h.render().expect("a graphics adapter").save(out.join(format!("versions-{name}.png"))).unwrap();
        if name == "wide" {
            use crate::theme::{self, ThemeKind};
            layout::mismatch(h.state_mut());
            h.run();
            h.run();
            h.render().unwrap().save(out.join("versions-ecu-mismatch.png")).unwrap();
            for (kind, file) in [(ThemeKind::Dark, "versions-dark.png"), (ThemeKind::HighContrast, "versions-contrast.png")] {
                theme::apply_look(&h.ctx, kind, theme::BODY_SIZE);
                h.run();
                h.run();
                h.render().unwrap().save(out.join(file)).unwrap();
            }
        }
    }
    let mut h = sized(egui::vec2(1140., 650.));
    let s = h.state_mut();
    s.project.set_name("Workshop project").unwrap();
    s.project.set_property(crate::project::details::IMPORT_SOURCE, r"C:\Projects\Workshop\Original.bin").unwrap();
    s.project.discard_unsaved_edits().unwrap();
    s.ui.open = true;
    h.run();
    h.run();
    h.render().unwrap().save(out.join("versions-original.png")).unwrap();
    for label in ["Files", "Comments"] {
        h.get_by_label(label).click();
        h.run();
        h.render().unwrap().save(out.join(format!("versions-{label}.png"))).unwrap();
    }
}

#[test]
fn externally_changed_details_cannot_leave_a_partial_rename() {
    let mut h = with_import(egui::vec2(1000., 900.));
    h.get_by_label("More").click();
    h.run();
    h.get_by_label("Properties…").click();
    h.run();
    let s = h.state_mut();
    let id = s.ui.selected.clone().unwrap();
    let form = s.ui.editing.as_mut().unwrap();
    form.props.name = "My draft".into();
    form.extras.torque_nm = "422".into();
    s.project.add_comment(Some(&id), "test", "baseline").unwrap();
    let path = s.project.root().join("version-details.json");
    let mut bytes = std::fs::read(&path).unwrap();
    bytes.push(b' ');
    std::fs::write(path, bytes).unwrap();
    h.get_by_label("OK").click();
    h.run();
    h.run();
    let s = h.state();
    assert_eq!(s.ui.editing.as_ref().unwrap().props.name, "My draft");
    assert_eq!(s.project.version(&id).unwrap().name, "Road test");
    assert_eq!(s.project.version_extras(&id).torque_nm, "400");
    let reopened = le_core::project::Project::open_read_only(s.project.root()).unwrap();
    assert_eq!(reopened.version(&id).unwrap().name, "Road test");
    assert_eq!(reopened.version_extras(&id).torque_nm, "400");
}

#[test]
#[cfg(windows)]
fn properties_restore_the_output_if_the_version_file_cannot_be_replaced() {
    use std::os::windows::fs::OpenOptionsExt;
    let mut h = with_import(egui::vec2(1000., 900.));
    let s = h.state_mut();
    let id = s.ui.selected.clone().unwrap();
    // Simulate a reader allowing reads but holding the version file against rename.
    let held = std::fs::OpenOptions::new().read(true).share_mode(1).open(s.project.root().join(le_core::project::VERSIONS)).unwrap();
    let save = |p: &mut Project| {
        p.edit_version_properties(
            &id,
            le_core::project::VersionProps::named("New"),
            Some(VersionExtras { torque_nm: "422".into(), ..Default::default() }),
        )
    };
    assert!(save(&mut s.project).is_err());
    assert_eq!(s.project.version(&id).unwrap().name, "Road test");
    assert_eq!(s.project.version_extras(&id).torque_nm, "400");
    drop(held);
    save(&mut s.project).unwrap();
    assert_eq!(s.project.version(&id).unwrap().name, "New");
    assert_eq!(s.project.version_extras(&id).torque_nm, "422");
}
