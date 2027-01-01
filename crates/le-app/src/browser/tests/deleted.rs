//! The Deleted projects window over a library made for each test.
use super::*;
use le_core::project::{DELETED_DIR, delete_project};

/// Delete a new project, as long ago as `stamp` says. Returns its folder.
fn deleted(root: &Path, folder: &str, name: &str, stamp: &str) -> PathBuf {
    let p = root.join(folder);
    drop(Project::create(&p, name, vec![1; 32]).unwrap());
    let moved = delete_project(&p, root).unwrap();
    let dated = moved.with_file_name(format!("{folder}.deleted-{stamp}"));
    std::fs::rename(moved, &dated).unwrap();
    dated
}

fn settle(h: &mut Harness<'static, (Browser, Option<PathBuf>)>) {
    let start = Instant::now();
    h.step();
    while h.state().0.deleted.as_ref().is_some_and(|d| d.busy()) || h.state().0.refreshing.is_some() {
        assert!(start.elapsed() < Duration::from_secs(180), "the worker did not finish");
        std::thread::sleep(Duration::from_millis(2));
        h.step();
    }
    crate::tests::settled(h);
}

fn open(root: &Path) -> Harness<'static, (Browser, Option<PathBuf>)> {
    let mut b = Browser::new(Some(root.to_path_buf()), None, default_columns(), None, false);
    b.wait_for_refresh();
    let mut h = Harness::builder().with_size([1300., 850.]).with_max_steps(64).with_context_setup(crate::theme::apply).build_ui_state(
        |ui, (b, opened): &mut (Browser, Option<PathBuf>)| {
            if let Action::Open(p) = b.show(ui, false) {
                *opened = Some(p);
            }
        },
        (b, None),
    );
    crate::tests::settled(&mut h);
    h.get_by_label("Deleted projects…").click();
    settle(&mut h);
    h
}

#[test]
fn a_deleted_project_is_restored_from_the_window_and_listed_again() {
    let t = projects();
    // The name is taken by the Golf still in the list.
    let moved = deleted(&t.0, "Old.ltproj", "Old Polo", "20200102T030405Z");
    let taken = moved.with_file_name("Golf.ltproj.deleted-20200102T030405Z");
    std::fs::rename(moved, &taken).unwrap();
    let mut h = open(&t.0);
    h.get_by_label("Old Polo");
    h.get_by_label("2020-01-02 03:04");
    h.get_by_label("Restore").click();
    h.run_steps(2);
    settle(&mut h);
    h.get_by_label_contains("“Golf (2).ltproj”");
    h.get_by_label("There are no deleted projects.");
    assert!(!taken.exists() && t.0.join("Golf.ltproj/project.json").is_file());
    assert!(names(&mut h.state_mut().0).contains(&"Old Polo".to_string()));
}

#[test]
fn permanent_deletion_lists_what_goes_and_needs_a_yes() {
    let t = projects();
    let old = deleted(&t.0, "Old.ltproj", "Old Polo", "20200102T030405Z");
    let kept = deleted(&t.0, "Kept.ltproj", "Kept Passat", "20200102T030406Z");
    let mut h = open(&t.0);
    // Nothing ticked: the button does nothing.
    h.get_by_label("Delete permanently…").click();
    crate::tests::settled(&mut h);
    assert!(h.query_by_label("Delete permanently").is_none());
    h.get_by_label("Select Old Polo").click();
    crate::tests::settled(&mut h);
    h.get_by_label("Delete permanently…").click();
    crate::tests::settled(&mut h);
    h.get_by_label("Permanently delete 1 project?");
    h.get_by_label("Old.ltproj.deleted-20200102T030405Z");
    assert!(h.query_by_label("Kept.ltproj.deleted-20200102T030406Z").is_none());
    h.get_by_label_contains("This cannot be undone.");
    h.get_by_label("Keep them").click();
    crate::tests::settled(&mut h);
    assert!(old.is_dir() && kept.is_dir(), "the answer was no");
    // Escape is a no as well.
    h.get_by_label("Delete permanently…").click();
    crate::tests::settled(&mut h);
    h.key_press(egui::Key::Escape);
    crate::tests::settled(&mut h);
    assert!(h.query_by_label("Delete permanently").is_none() && old.is_dir());
    h.get_by_label("Delete permanently…").click();
    crate::tests::settled(&mut h);
    h.get_by_label("Delete permanently").click();
    h.run_steps(2);
    settle(&mut h);
    h.get_by_label("1 project permanently deleted.");
    assert!(!old.exists() && kept.is_dir());
    assert!(t.0.join("Golf.ltproj/project.json").is_file());
}

#[test]
fn emptying_by_age_leaves_recent_projects() {
    let t = projects();
    let old =
        [deleted(&t.0, "Old.ltproj", "Old Polo", "20200102T030405Z"), deleted(&t.0, "Older.ltproj", "Older Passat", "20190102T030405Z")];
    let recent = delete_project(&t.0.join("Golf.ltproj"), &t.0).unwrap();
    let mut h = open(&t.0);
    h.get_by_label("Empty older than 30 days…").click();
    crate::tests::settled(&mut h);
    h.get_by_label("Permanently delete 2 projects?");
    assert!(h.query_by_label(recent.file_name().unwrap().to_str().unwrap()).is_none());
    assert!(old.iter().all(|p| p.is_dir()), "nothing goes before the yes");
    h.get_by_label("Delete permanently").click();
    h.run_steps(2);
    settle(&mut h);
    assert!(old.iter().all(|p| !p.exists()) && recent.is_dir());
    // Only the recent one is left, so there is nothing more to empty.
    h.get_by_label("Empty older than 30 days…").click();
    crate::tests::settled(&mut h);
    assert!(h.query_by_label("Delete permanently").is_none());
    assert_eq!(std::fs::read_dir(t.0.join(DELETED_DIR)).unwrap().count(), 1);
}
