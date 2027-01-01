use super::*;
use egui_kittest::kittest::Queryable;
use le_core::project::VersionProps;

thread_local! {
    pub(super) static FOLDER_LOOKUPS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

struct State {
    picker: ComparePicker,
    project: Project,
    opened: usize,
    stops: usize,
    dir: PathBuf,
}

impl Drop for State {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

/// Under one projects folder: "this" (4096 bytes, a version "This tuned"),
/// "same" (4096, a version "Same tuned") and "short" (2048, "Short tuned").
fn harness() -> egui_kittest::Harness<'static, State> {
    let dir = std::env::temp_dir().join(format!("lt-compare-side-{}", le_core::maps::new_id()));
    std::fs::create_dir_all(&dir).unwrap();
    {
        let mut same = Project::create(&dir.join("same.ltproj"), "same", vec![0u8; 4096]).unwrap();
        same.write(0, 8, &[9, 9]).unwrap();
        same.save_version(VersionProps::named("Same tuned")).unwrap();
        let mut short = Project::create(&dir.join("short.ltproj"), "short", vec![0u8; 2048]).unwrap();
        short.write(0, 4, &[7]).unwrap();
        short.save_version(VersionProps::named("Short tuned")).unwrap();
    }
    let mut project = Project::create(&dir.join("this.ltproj"), "this", vec![0u8; 4096]).unwrap();
    project.write(0, 16, &[1, 2, 3]).unwrap();
    project.save_version(VersionProps::named("This tuned")).unwrap();
    let mut picker = ComparePicker::default();
    picker.open(Some(dir.clone()), None);
    picker.wait_for_projects();
    let state = State { picker, project, opened: 0, stops: 0, dir };
    let mut h =
        egui_kittest::Harness::builder().with_size(egui::vec2(900.0, 800.0)).with_context_setup(crate::theme::apply).build_ui_state(
            |ui, s: &mut State| match s.picker.show(ui.ctx(), Some(&s.project)) {
                Some(Effect::Open) => s.opened += 1,
                Some(Effect::Stop) => s.stops += 1,
                None => {}
            },
            state,
        );
    h.run();
    h.run();
    h
}

/// Draws the Compare with window, on each tab, to PNGs in `LT_RENDER_DIR`
/// (the temp folder otherwise).
#[cfg(feature = "render-tests")]
#[test]
fn render_the_compare_with_window() {
    let mut h = harness();
    let out = std::env::var_os("LT_RENDER_DIR").map(PathBuf::from).unwrap_or_else(std::env::temp_dir);
    h.get_by_label("This tuned").click();
    h.run();
    h.run();
    h.render().expect("a graphics adapter").save(out.join("compare-with-this.png")).unwrap();
    let dir = h.state().dir.clone();
    h.state_mut().picker.open_projects =
        vec![(dir.join("same.ltproj"), "same".into(), true), (dir.join("short.ltproj"), "short".into(), false)];
    h.get_by_label("Open editors").click();
    h.run();
    h.run();
    h.render().expect("a graphics adapter").save(out.join("compare-with-open.png")).unwrap();
    h.get_by_label("Other projects").click();
    h.run();
    h.get_by_label_contains("same").click();
    h.run();
    h.run();
    h.render().expect("a graphics adapter").save(out.join("compare-with-others.png")).unwrap();
}

#[test]
fn compare_targets_the_chosen_live_editor_even_when_both_share_the_current_project() {
    let mut h = harness();
    let state = h.state_mut();
    let root = state.project.root().to_owned();
    for (id, version) in [(3, "Original"), (7, "Stage 2")] {
        state.picker.open_projects.push((root.clone(), "this".into(), id == 3));
        state.picker.open_editors.push(OpenEditor {
            id,
            root: root.clone(),
            project: "this".into(),
            version: version.into(),
            version_id: id.to_string(),
            dirty: id == 7,
            writable: true,
            ..Default::default()
        });
    }
    h.get_by_label("Open editors").click();
    h.run();
    h.get_by_label("this · Stage 2 · modified");
    h.get_by_label("Compare").click();
    h.run();
    let p = &mut h.state_mut().picker;
    assert_eq!(p.link_editor, Some(7));
    assert!(p.link_requested.is_none());
    assert!(p.side_b.is_none());
    p.forget();
    assert!(p.link_editor.is_none());
    assert_eq!(p.open_editors.len(), 2);
}

#[test]
fn a_version_of_this_project_opens_the_workspace() {
    let mut h = harness();
    h.get_by_label("This tuned").click();
    h.run();
    let s = h.state();
    assert_eq!(s.opened, 1);
    assert_eq!(&s.picker.side_b.as_ref().unwrap().bytes[16..19], &[1, 2, 3]);
    assert_eq!(s.picker.baseline_label(), "comparing with This tuned");
    assert!(s.picker.this_project_version().is_some());
}

#[test]
fn other_projects_resolves_only_new_aliases_and_never_per_frame_or_version() {
    let mut h = harness();
    FOLDER_LOOKUPS.with(|n| n.set(0));
    h.get_by_label("Other projects").click();
    h.run();
    h.get_by_label("same").click();
    h.run();
    h.get_by_label("Same tuned").click();
    h.run();
    assert_eq!(FOLDER_LOOKUPS.with(|n| n.get()), 0, "indexed paths match directly");

    let dir = h.state().dir.clone();
    let alias = dir.join("short.ltproj").join("..").join("same.ltproj");
    h.state_mut().picker.open_projects.push((alias, "same".into(), false));
    h.run();
    h.get_by_label_contains("open in another window");
    assert_eq!(FOLDER_LOOKUPS.with(|n| n.get()), 2, "only the root and the alias");
    for _ in 0..100 {
        h.step();
    }
    assert_eq!(FOLDER_LOOKUPS.with(|n| n.get()), 2);
    h.state_mut().picker.open_projects.clear();
    h.run();
    h.get_by_label("same");

    // Opening with the alias as the projects root must rebase the original
    // window paths too, so the current project is still excluded.
    let root = dir.join("short.ltproj").join("..");
    let s = h.state_mut();
    s.picker.open(Some(root.clone()), None);
    s.picker.wait_for_projects();
    let index = s.picker.index.as_ref().unwrap();
    assert_eq!(s.picker.folders.lookup(&root, index, s.project.root()), root.join("this.ltproj"));
    let missing = dir.join("missing.ltproj");
    assert_eq!(s.picker.folders.lookup(&root, index, &missing), missing);
}

#[test]
fn only_the_other_projects_tab_requests_a_scan_and_reopening_keeps_the_snapshot() {
    let mut h = harness();
    let dir = h.state().dir.clone();
    let picker = &mut h.state_mut().picker;
    *picker = ComparePicker::default();
    picker.open(Some(dir.clone()), None);
    h.run();
    assert!(matches!(h.state().picker.refresh, ProjectRefresh::Deferred { .. }));
    h.get_by_label("Open editors").click();
    h.run();
    assert!(matches!(h.state().picker.refresh, ProjectRefresh::Deferred { .. }));

    h.state_mut().picker.tab = PickerTab::OtherProjects;
    h.step();
    assert!(!matches!(h.state().picker.refresh, ProjectRefresh::Deferred { .. }));
    h.state_mut().picker.wait_for_projects();
    let snapshot = h.state().picker.index.clone().unwrap();
    assert_eq!(snapshot.entries.len(), 3);

    // Visiting the same tab twice uses the same completed scan.
    h.state_mut().picker.tab = PickerTab::ThisProject;
    h.step();
    h.state_mut().picker.tab = PickerTab::OtherProjects;
    h.step();
    assert!(matches!(h.state().picker.refresh, ProjectRefresh::Idle));
    assert!(Arc::ptr_eq(&snapshot, h.state().picker.index.as_ref().unwrap()));

    h.state_mut().picker.open = false;
    h.run();
    std::fs::create_dir(dir.join("later.ltproj")).unwrap();
    h.state_mut().picker.open(Some(dir), None);
    assert!(Arc::ptr_eq(&snapshot, h.state().picker.index.as_ref().unwrap()));
    h.step();
    assert!(!matches!(h.state().picker.refresh, ProjectRefresh::Deferred { .. }));
    h.state_mut().picker.wait_for_projects();
    assert_eq!(h.state().picker.index.as_ref().unwrap().entries.len(), 4);
}

#[test]
fn switching_tabs_keeps_the_outstanding_scan_until_other_projects_is_visible() {
    let mut h = harness();
    let dir = h.state().dir.clone();
    std::fs::create_dir(dir.join("later.ltproj")).unwrap();
    let picker = &mut h.state_mut().picker;
    picker.open(Some(dir), None);
    // Start without polling so the test is independent of worker timing.
    picker.start_refresh();
    h.get_by_label("Open editors").click();
    h.run();
    assert!(matches!(h.state().picker.refresh, ProjectRefresh::Running(_)));
    assert_eq!(h.state().picker.index.as_ref().unwrap().entries.len(), 3);
    h.state_mut().picker.tab = PickerTab::OtherProjects;
    h.step();
    h.state_mut().picker.wait_for_projects();
    assert_eq!(h.state().picker.index.as_ref().unwrap().entries.len(), 4);
}

#[test]
fn refreshing_the_picker_preserves_the_browsers_saved_index() {
    let h = harness();
    let dir = &h.state().dir;
    let file = dir.join("index.json");
    Index::empty(dir).save(&file).unwrap();
    let mut picker = ComparePicker::default();
    picker.open(Some(dir.clone()), Some(file.clone()));
    picker.wait_for_projects();
    assert_eq!(picker.index.unwrap().entries.len(), 3);
    assert!(Index::load(&file, dir).unwrap().entries.is_empty());
}

#[test]
fn a_version_of_another_project_of_the_same_length_opens_the_workspace() {
    let mut h = harness();
    h.get_by_label("Other projects").click();
    h.run();
    h.get_by_label("same").click();
    h.run();
    h.get_by_label("Same tuned").click();
    h.run();
    let s = h.state();
    assert_eq!(s.opened, 1);
    let side = s.picker.side_b.as_ref().unwrap();
    assert_eq!(side.bytes.len(), 4096);
    assert_eq!(&side.bytes[8..10], &[9, 9]);
    assert!(side.read_only);
    assert!(matches!(&side.source, Source::Other(p) if p.ends_with("same.ltproj")));
    assert_eq!(s.picker.baseline_label(), "comparing with same · Same tuned");
    assert!(s.picker.this_project_version().is_none());
    assert!(s.picker.note.is_none());
}

#[test]
fn a_project_of_another_length_opens_the_workspace_with_the_note() {
    let mut h = harness();
    h.get_by_label("Other projects").click();
    h.run();
    h.get_by_label("short  (2048 bytes)").click();
    h.run();
    h.get_by_label("Short tuned").click();
    h.run();
    h.run();
    {
        let s = h.state();
        assert_eq!(s.opened, 1, "a different length opens the workspace too");
        assert!(s.picker.side_b.is_some());
        assert!(s.picker.note.as_deref().unwrap().contains("2048 bytes"));
    }
    h.get_by_label_contains("The compare window lines them up");
    h.get_by_label("Stop comparing").click();
    h.run();
    let s = h.state();
    assert_eq!(s.stops, 1);
    assert!(s.picker.side_b.is_none() && s.picker.note.is_none());
}

#[test]
fn reference_bytes_follow_the_choice() {
    let h = harness();
    let s = h.state();
    let mut a = CompareSide::working_copy(&s.project);
    let tuned = s.project.versions().versions.iter().find(|v| v.name == "This tuned").unwrap().version_id.clone();
    let index = s.picker.index.as_ref().unwrap();
    let same = index.entries.iter().find(|e| e.rel_path == "same.ltproj").unwrap();
    let same_tuned = same.summary.as_ref().unwrap().versions.iter().find(|v| v.name == "Same tuned").unwrap().version_id.clone();
    let b = CompareSide::other_version(&s.dir.join("same.ltproj"), &same_tuned).unwrap();
    assert_eq!(a.reference_name(&s.project), "Original");
    assert_eq!(a.reference_bytes(&s.project, &b).unwrap().unwrap(), vec![0u8; 4096]);
    a.reference = Reference::None;
    assert_eq!(a.reference_bytes(&s.project, &b).unwrap(), None);
    a.reference = Reference::Version(tuned);
    assert_eq!(&a.reference_bytes(&s.project, &b).unwrap().unwrap()[16..19], &[1, 2, 3]);
    a.reference = Reference::OtherSide;
    assert_eq!(&a.reference_bytes(&s.project, &b).unwrap().unwrap()[8..10], &[9, 9]);
    assert_eq!(a.reference_name(&s.project), "the other side");
    assert!(std::ptr::eq(b.project(&s.project), b.project.as_ref().unwrap()));
}

#[test]
fn each_sides_reference_choice_is_kept() {
    let mut h = harness();
    // Side A: none.
    h.get_by_label("Side A reference").click();
    h.run();
    h.get_all_by_label("none").last().unwrap().click();
    h.run();
    assert_eq!(h.state().picker.a_reference, Reference::None);
    // Side B: a version of this project, against the Original's sibling "This tuned".
    h.get_by_label("This tuned").click();
    h.run();
    h.get_by_label("Side B reference").click();
    h.run();
    h.get_all_by_label("Original").last().unwrap().click(); // Original is the default; pick it explicitly
    h.run();
    h.get_by_label("Side B reference").click();
    h.run();
    h.get_all_by_label("the other side").last().unwrap().click();
    h.run();
    assert_eq!(h.state().picker.side_b.as_ref().unwrap().reference, Reference::OtherSide);
    // Choosing another version of the same project keeps both choices,
    // and so does closing and opening the window again.
    h.get_all_by_label("Original").next().unwrap().click();
    h.run();
    {
        let s = h.state_mut();
        let b = s.picker.side_b.as_ref().unwrap();
        assert_eq!(b.version_name, "Original");
        assert_eq!(b.reference, Reference::OtherSide);
        s.picker.open = false;
    }
    h.run();
    {
        let s = h.state_mut();
        let dir = s.dir.clone();
        s.picker.open(Some(dir), None);
    }
    h.run();
    h.run();
    let s = h.state();
    assert_eq!(s.picker.a_reference, Reference::None);
    assert_eq!(s.picker.side_b.as_ref().unwrap().reference, Reference::OtherSide);
}
