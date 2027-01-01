use super::*;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use le_core::project::{Project, VersionProps};
use std::path::PathBuf;
use std::time::{Duration, Instant};

type State = (Browser, Option<Action>);

/// A projects folder holding Golf (with a version "Stage 1") and A4.
struct Folder {
    dir: tempfile::TempDir,
    stage: String,
}

impl Folder {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let mut golf = Project::create(&dir.path().join("Golf.ltproj"), "Golf GTD", vec![1; 32]).unwrap();
        golf.set_property(keys::MAKE, "Volkswagen").unwrap();
        let original = golf.root_version_id().to_owned();
        let stage = golf.import_version(&original, 0, vec![9; 32], VersionProps::named("Stage 1")).unwrap();
        Project::create(&dir.path().join("A4.ltproj"), "A4 Avant", vec![2; 32]).unwrap();
        Self { dir, stage }
    }

    fn golf(&self) -> PathBuf {
        self.dir.path().join("Golf.ltproj")
    }

    fn browser(&self) -> Browser {
        let mut b = Browser::new(Some(self.dir.path().to_path_buf()), None, super::super::default_columns(), None, false);
        b.wait_for_refresh();
        b
    }
}

/// Tall enough that every card of the details panel is inside it.
fn harness(b: Browser) -> Harness<'static, State> {
    crate::test_harness().with_size([1300., 1800.]).with_context_setup(crate::theme::apply).build_ui_state(
        |ui, (b, action): &mut State| {
            let a = b.show(ui, false);
            if !matches!(a, Action::Nothing) {
                *action = Some(a);
            }
        },
        (b, None),
    )
}

/// The preview is read on a worker, and its spinner repaints until it answers.
fn wait_for_facts(h: &mut Harness<'static, State>) {
    let start = Instant::now();
    while h.state().0.preview.facts().unwrap().is_none() {
        assert!(start.elapsed() < Duration::from_secs(15), "preview did not finish");
        std::thread::sleep(Duration::from_millis(1));
        h.step();
    }
    h.run_steps(3);
}

/// Pick a project in the list and wait for its details.
fn select(b: Browser, name: &str) -> Harness<'static, State> {
    let mut h = harness(b);
    h.run_steps(3);
    h.get_by_label(name).click();
    h.run_steps(2);
    wait_for_facts(&mut h);
    h
}

fn click(h: &mut Harness<'static, State>, label: &str) {
    h.get_by_label(label).click();
    h.run_steps(3);
}

/// The version row; a linked file may show the same name further down.
fn click_version(h: &mut Harness<'static, State>, name: &str) {
    h.get_all_by_label(name).next().unwrap().click();
    h.run_steps(3);
}

fn disabled(h: &Harness<'static, State>, label: &str) -> bool {
    h.get_by_label(label).accesskit_node().is_disabled()
}

fn shows(h: &Harness<'static, State>, text: &str) -> bool {
    h.query_all_by_label_contains(text).next().is_some()
}

#[test]
fn a_file_size_reads_as_people_say_it() {
    for (bytes, text) in [
        (0, "0 bytes"),
        (1023, "1023 bytes"),
        (1024, "1 KB"),
        (1536, "1.5 KB"),
        (512 * 1024, "512 KB"),
        (1024 * 1024, "1 MB"),
        (2 * 1024 * 1024 + 512 * 1024, "2.5 MB"),
        // Close enough to a whole number is shown as one.
        (1024 * 1024 + 1024, "1 MB"),
    ] {
        assert_eq!(round_size(bytes), text, "{bytes}");
    }
}

#[test]
fn a_list_with_nothing_picked_says_so_and_offers_no_commands() {
    let f = Folder::new();
    let mut h = harness(f.browser());
    h.run_steps(3);
    h.get_by_label("No project selected");
    assert!(h.query_by_label("Open").is_none());
    assert!(h.query_by_label("Delete…").is_none());
}

#[test]
fn a_chosen_version_can_be_unchosen_and_commands_follow_the_choice() {
    let f = Folder::new();
    let mut h = select(f.browser(), "Golf GTD");
    assert!(disabled(&h, "Open at this version"));
    assert!(h.query_by_label("Open in new hex window").is_none());
    assert!(shows(&h, "Select a version"));
    click_version(&mut h, "Stage 1");
    assert_eq!(h.state().0.at_version.as_deref(), Some(f.stage.as_str()));
    assert!(!disabled(&h, "Open at this version"));
    assert!(!shows(&h, "Select a version"));
    click(&mut h, "Open in new hex window");
    assert!(matches!(&h.state().1, Some(Action::OpenVersionWindow(p, v)) if *p == f.golf() && *v == f.stage));
    // Clicking the chosen row again goes back to no choice.
    click_version(&mut h, "Stage 1");
    assert!(h.state().0.at_version.is_none());
    assert!(disabled(&h, "Open at this version"));
}

#[test]
fn a_version_that_is_gone_is_not_kept_as_the_choice() {
    let f = Folder::new();
    let mut h = select(f.browser(), "Golf GTD");
    h.state_mut().0.at_version = Some("deleted elsewhere".into());
    h.run_steps(3);
    assert!(h.state().0.at_version.is_none());
}

#[test]
fn a_closed_project_offers_open_and_a_new_window_only_beside_another() {
    let f = Folder::new();
    let mut h = select(f.browser(), "Golf GTD");
    assert!(disabled(&h, "Open in a new window"), "nothing is open in this window");
    click(&mut h, "Open");
    assert!(matches!(&h.state().1, Some(Action::Open(p)) if *p == f.golf()));

    let mut b = f.browser();
    b.open_here = Some(f.dir.path().join("A4.ltproj"));
    let mut h = select(b, "Golf GTD");
    click(&mut h, "Open in a new window");
    assert!(matches!(&h.state().1, Some(Action::OpenNewWindow(p)) if *p == f.golf()));
}

#[test]
fn the_project_open_here_goes_back_to_its_editor() {
    let f = Folder::new();
    let mut b = f.browser();
    b.open_here = Some(f.golf());
    let mut h = select(b, "Golf GTD");
    assert!(h.query_by_label("Open").is_none());
    // Its editor already has a version, so another one opens beside it.
    assert!(h.query_by_label("Open at this version").is_none());
    click(&mut h, "Back to it");
    assert!(matches!(h.state().1, Some(Action::Close)));
}

#[test]
fn a_project_open_elsewhere_shows_its_window_and_marks_an_open_version() {
    let f = Folder::new();
    let mut b = f.browser();
    b.open_elsewhere = vec![f.golf()];
    b.open_editors = vec![OpenEditor {
        id: 1,
        colour: Default::default(),
        root: f.golf(),
        project: "Golf GTD".into(),
        version_id: f.stage.clone(),
        version: "Stage 1".into(),
        dirty: false,
        writable: true,
        sync: false,
        row_filter_active: false,
        sync_offset: 0,
        offset: 0,
    }];
    let mut h = select(b, "Golf GTD");
    assert!(h.query_by_label("Open").is_none());
    click(&mut h, "Show its window");
    assert!(matches!(&h.state().1, Some(Action::ShowWindow(p)) if *p == f.golf()));
    // The version that has a window goes to it; the other opens a new one.
    click_version(&mut h, "Stage 1");
    assert!(h.query_by_label("Open in new hex window").is_none());
    click(&mut h, "Go to window");
    assert!(matches!(&h.state().1, Some(Action::OpenVersionWindow(_, v)) if *v == f.stage));
    click_version(&mut h, "Original");
    h.get_by_label("Open in new hex window");
}

#[test]
fn the_list_of_open_projects_closes_a_project_and_never_deletes_one() {
    let f = Folder::new();
    let summary = f.browser().index.entries.iter().find(|e| e.name() == "Golf GTD").unwrap().summary.clone().unwrap();
    let mut b = Browser::for_open_projects();
    b.update_open(&f.golf(), summary);
    let mut h = harness(b);
    h.run_steps(2);
    wait_for_facts(&mut h);
    assert!(h.query_by_label("Delete…").is_none());
    assert!(h.query_by_label("Open at this version").is_none());
    click(&mut h, "Close project");
    assert!(matches!(&h.state().1, Some(Action::CloseProject(p)) if *p == f.golf()));
}

#[test]
fn delete_only_asks_so_nothing_moves_before_the_user_confirms() {
    let f = Folder::new();
    let mut h = select(f.browser(), "Golf GTD");
    click(&mut h, "Delete…");
    assert!(h.state().0.confirm_delete.is_some());
    assert!(h.state().1.is_none());
    assert!(f.golf().is_dir());
}

#[test]
fn a_project_that_cannot_be_read_says_why_and_offers_no_properties() {
    let f = Folder::new();
    let broken = f.dir.path().join("Broken.ltproj");
    std::fs::create_dir(&broken).unwrap();
    std::fs::write(broken.join(le_core::project::MANIFEST), b"not json").unwrap();
    let b = f.browser();
    let entry = b.index.entries.iter().find(|e| e.rel_path == "Broken.ltproj").unwrap();
    let (name, problem) = (entry.name().to_owned(), entry.problem.clone().expect("the index reports it"));
    let mut h = harness(b);
    h.run_steps(3);
    h.get_by_label(&name).click();
    h.run_steps(3);
    assert!(shows(&h, &problem));
    assert!(disabled(&h, "Properties…"));
    assert!(h.query_by_label("Versions").is_none(), "there is nothing to list");
    h.get_by_label("Delete…");
}

#[test]
fn a_project_with_nothing_recorded_says_what_is_missing() {
    let f = Folder::new();
    let h = select(f.browser(), "A4 Avant");
    h.get_by_label("No linked documents or photos.");
    assert!(shows(&h, "No checksum blocks defined"));
    h.get_by_label("not identified");
    assert_eq!(h.query_all_by_label("not recorded").count(), 2, "imported from and imported by");
    // No notes, so no Notes card.
    assert!(h.query_by_label("Notes").is_none());
    h.get_by_label("0x20 (32 bytes)");
}

#[test]
fn filled_properties_are_counted_and_notes_and_sizes_follow_the_options() {
    let f = Folder::new();
    {
        let mut p = Project::open(&f.golf()).unwrap();
        p.set_property(keys::NOTES, "Clutch slips above 400 Nm").unwrap();
    }
    let mut b = f.browser();
    b.options.decimal_sizes = true;
    let h = select(b, "Golf GTD");
    let vehicle = keys::GROUPS.iter().find(|(g, _)| *g == "Vehicle").unwrap().1.len();
    h.get_by_label(&format!("1 of {vehicle}"));
    h.get_by_label("Clutch slips above 400 Nm");
    // The File size figure, and the memory in the Project card.
    assert_eq!(h.query_all_by_label("32 bytes").count(), 2);
    assert!(h.query_by_label("0x20 (32 bytes)").is_none());
}

#[test]
fn checksum_settings_are_counted_and_a_bad_file_is_reported() {
    use le_core::checksum::{Algorithm, Block, ChecksumsFile, Order, Storage};
    let block = || {
        Block::new(
            "Block",
            Algorithm::MULTIPOINT,
            std::iter::once(0..8).collect(),
            Storage { offset: 12, order: Order::Little, with_complement: false },
        )
    };
    for (blocks, text) in [(1, "1 checksum block defined"), (2, "2 checksum blocks defined")] {
        let f = Folder::new();
        let mut file = ChecksumsFile::new();
        file.blocks.extend((0..blocks).map(|_| block()));
        le_core::project::checksums::save(&f.golf(), &file).unwrap();
        let h = select(f.browser(), "Golf GTD");
        assert!(shows(&h, text), "{text}");
    }
    let f = Folder::new();
    std::fs::write(f.golf().join("checksums.json"), b"{").unwrap();
    let h = select(f.browser(), "Golf GTD");
    assert!(shows(&h, "checksums.json cannot be read"));
}

#[test]
fn linked_files_name_the_version_or_project_they_belong_to() {
    let f = Folder::new();
    {
        let mut p = Project::open(&f.golf()).unwrap();
        let original = p.root_version_id().to_owned();
        let gone = p.import_version(&original, 0, vec![3; 32], VersionProps::named("Dropped")).unwrap();
        for (name, version) in [("invoice.pdf", None), ("photo.jpg", Some(f.stage.as_str())), ("old.txt", Some(gone.as_str()))] {
            let path = f.dir.path().join(name);
            std::fs::write(&path, b"x").unwrap();
            p.attach_file(version, &path).unwrap();
        }
        p.delete_version(&gone).unwrap();
    }
    let h = select(f.browser(), "Golf GTD");
    for name in ["invoice.pdf", "photo.jpg", "old.txt"] {
        h.get_by_label(name);
    }
    h.get_by_label("project");
    h.get_by_label("a deleted version");
    // The version row and the file linked to it.
    assert_eq!(h.query_all_by_label("Stage 1").count(), 2);
}
