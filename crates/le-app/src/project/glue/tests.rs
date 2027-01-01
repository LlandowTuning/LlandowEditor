use super::*;
use crate::services::extensions::tests::TempDir;
use crate::services::plugins::PluginsWindow;
use le_core::project::Project;
use std::path::PathBuf;
use std::sync::Arc;

#[derive(Debug)]
struct Dropped(PathBuf);

impl egui::DroppedFile for Dropped {
    fn path(&self) -> &std::path::Path {
        &self.0
    }
    fn bytes(&self) -> Result<Vec<u8>, String> {
        Err("not read by the editor".into())
    }
}

fn app() -> EditorWindow {
    crate::tests::app(&egui::Context::default())
}

fn file(dir: &TempDir, name: &str, bytes: &[u8]) -> PathBuf {
    let path = dir.0.join(name);
    std::fs::write(&path, bytes).unwrap();
    path
}

/// An app with a new project open, in the editor.
fn with_project(dir: &TempDir) -> EditorWindow {
    let root = dir.0.join("Car.ltproj");
    drop(Project::create(&root, "Car", vec![0; 4096]).unwrap());
    let mut a = app();
    assert!(a.load_project(ProjectTarget::Open(root)));
    a
}

/// Plugin checks that have started and not yet been picked up.
fn checking(dir: &TempDir) -> EditorWindow {
    let mut a = app();
    a.plugins = PluginsWindow::with_paths(dir.0.join("plugins"), None, None, le_ext::Limits::default());
    a.plugins.rescan();
    assert!(a.plugins.is_checking());
    a
}

fn drop_on(a: &mut EditorWindow, files: &[PathBuf]) {
    let ctx = egui::Context::default();
    let input = egui::RawInput {
        dropped_files: files.iter().map(|f| Arc::new(Dropped(f.clone())) as egui::DroppedFileHandle).collect(),
        ..Default::default()
    };
    let mut output = ctx.run_ui(input, |ui| a.take_drops(ui));
    output.textures_delta.clear();
}

#[test]
fn the_overview_window_comes_back_as_it_was_left() {
    let mut a = app();
    a.tools.overview.open = !a.settings.overview_open;
    a.tools.overview.bytes_per_px = Some(64);
    a.save_overview_settings();
    assert_eq!(a.settings.overview_open, a.tools.overview.open);
    assert_eq!(a.settings.overview_bytes_per_px, a.tools.overview.bytes_per_px);
}

#[test]
fn choosing_a_projects_folder_is_remembered_and_shown_by_the_project_list() {
    let dir = TempDir::new("glue-root");
    let root = dir.0.join("projects");
    std::fs::create_dir_all(&root).unwrap();
    let mut a = app();
    a.open_browser();
    a.set_projects_root(root.clone());
    assert_eq!(a.settings.projects_root.as_deref(), Some(root.as_path()));
    assert_eq!(a.browser.as_ref().unwrap().root(), Some(root.as_path()));
}

#[test]
fn new_from_chip_files_starts_in_the_known_projects_folder() {
    let dir = TempDir::new("glue-chips");
    let mut a = app();
    a.settings.projects_root = Some(dir.0.clone());
    a.choose(Choice::NewChips);
    assert!(a.tools.chips.is_some());
}

#[test]
fn a_recent_project_that_has_gone_is_reported_and_an_unknown_entry_does_nothing() {
    let dir = TempDir::new("glue-recent");
    let mut a = app();
    a.settings.recent = vec![dir.0.join("Gone.ltproj")];
    a.choose(Choice::Recent(5));
    assert!(a.project_problem.is_none() && a.project.is_none());
    a.choose(Choice::Recent(0));
    assert!(a.project_problem.as_deref().is_some_and(|p| p.contains("no longer there")), "{:?}", a.project_problem);
    assert!(a.settings.recent.is_empty());
}

#[test]
fn only_winols_files_are_imported_as_separate_projects() {
    let mut a = app();
    a.import_ols_projects(vec!["one.ols".into(), "two.bin".into()]);
    assert_eq!(a.project_problem.as_deref(), Some("Choose only WinOLS .ols files to import as separate projects."));
    assert!(a.tools.ols_import.is_none() && a.asks.is_empty());
    a.import_ols_projects(Vec::new());
    assert!(a.tools.ols_import.is_none());
}

#[test]
fn a_managed_editor_hands_imports_and_new_projects_to_the_window_manager() {
    let mut a = app();
    a.session.managed = true;
    a.import_ols_projects(vec!["one.ols".into()]);
    a.new_project_from("read.bin".into());
    a.new_from_extraction("read.bin".into(), vec![1, 2]);
    assert!(matches!(
        a.asks.as_slice(),
        [windows::Ask::ImportOls(_), windows::Ask::NewProjectFrom(_), windows::Ask::Extracted(_, bytes)] if *bytes == [1, 2]
    ));
    assert!(a.tools.new_project.is_none() && a.tools.incoming.is_none());
}

#[test]
fn a_new_project_is_not_made_over_an_existing_folder() {
    let dir = TempDir::new("glue-destination");
    let taken = dir.0.join("Taken.ltproj");
    std::fs::create_dir_all(&taken).unwrap();
    let mut a = app();
    a.request_creation(file(&dir, "read.bin", &[1; 64]), Some(taken));
    assert_eq!(a.project_problem.as_deref(), Some("Choose an unused destination for the new project."));
    assert!(a.tools.incoming.is_none());
}

#[test]
fn a_file_dropped_while_plugins_are_checked_waits_and_a_second_is_refused() {
    let dir = TempDir::new("glue-defer");
    let first = file(&dir, "first.bin", &[1; 4096]);
    let mut a = checking(&dir);
    a.drop_file(first.clone());
    assert!(matches!(&a.tools.deferred, Some(DeferredFile::Drop(p)) if *p == first));
    assert!(a.project_problem.is_none());
    a.resume_deferred();
    assert!(a.tools.deferred.is_some(), "nothing moves until the checks finish");
    a.drop_file(file(&dir, "second.bin", &[2; 4096]));
    assert_eq!(a.project_problem.as_deref(), Some("Wait for the previous file to finish opening."));
    assert!(matches!(&a.tools.deferred, Some(DeferredFile::Drop(p)) if *p == first), "the first one is kept");
}

#[test]
fn each_way_of_opening_a_file_waits_for_the_plugin_checks() {
    let dir = TempDir::new("glue-defer-kinds");
    let bin = file(&dir, "read.bin", &[1; 4096]);
    let mut a = checking(&dir);
    a.new_project_from(bin.clone());
    assert!(matches!(a.tools.deferred.take(), Some(DeferredFile::New(_))));
    a.start_import(bin.clone());
    assert!(matches!(a.tools.deferred.take(), Some(DeferredFile::Import(_))));
    let purpose = Purpose::New { root: dir.0.clone(), destination: None, chips: None };
    a.begin_incoming(vec![bin.clone()], purpose);
    assert!(matches!(a.tools.deferred.take(), Some(DeferredFile::Inputs(..))));
    let purpose = Purpose::New { root: dir.0.clone(), destination: None, chips: None };
    a.begin_incoming(vec![file(&dir, "one.ols", b"x")], purpose);
    assert!(matches!(a.tools.deferred.take(), Some(DeferredFile::Ols(..))));
    assert!(!a.import_busy());
}

#[test]
fn an_import_that_is_open_blocks_the_next_one() {
    let dir = TempDir::new("glue-busy");
    let mut a = with_project(&dir);
    let tuned = file(&dir, "tuned.bin", &[5; 4096]);
    let wizard = crate::project::drop_in::ImportWizard::with_fixture(a.project.as_ref().unwrap(), &tuned, 0).unwrap();
    a.tools.import_wizard = Some(wizard);
    assert!(a.import_busy());
    a.start_import(tuned.clone());
    assert_eq!(a.versions.problem.as_deref(), None);
    assert_eq!(a.project_problem.as_deref(), Some("Finish the import that is open first."));
    a.begin_reviewed_incoming(vec![tuned], Purpose::New { root: dir.0.clone(), destination: None, chips: None });
    assert_eq!(a.versions.problem.as_deref(), Some("Finish the current import first."));
    assert!(a.tools.incoming.is_none());
}

#[test]
fn several_files_dropped_together_are_refused_unless_all_are_winols() {
    let dir = TempDir::new("glue-multi");
    let mut a = app();
    drop_on(&mut a, &[file(&dir, "a.bin", &[1; 64]), file(&dir, "b.ols", b"x")]);
    assert_eq!(a.project_problem.as_deref(), Some("Drop only WinOLS projects together, or drop one file at a time."));
    a.session.managed = true;
    let ols = vec![dir.0.join("one.ols"), dir.0.join("two.OLS")];
    drop_on(&mut a, &ols);
    assert!(matches!(a.asks.as_slice(), [windows::Ask::ImportOls(paths)] if *paths == ols));
}

#[test]
fn one_dropped_file_goes_the_way_its_kind_belongs_and_an_empty_drop_does_nothing() {
    let dir = TempDir::new("glue-single");
    let mut a = app();
    drop_on(&mut a, &[]);
    drop_on(&mut a, &[PathBuf::new()]);
    assert!(a.tools.csv_drop.is_none() && a.project_problem.is_none());
    let csv = file(&dir, "run.csv", b"time,rpm\n0,800\n");
    drop_on(&mut a, std::slice::from_ref(&csv));
    assert_eq!(a.tools.csv_drop, Some(csv));
}

#[test]
fn a_map_list_dropped_without_a_project_says_to_open_one() {
    let dir = TempDir::new("glue-maps");
    let mut a = app();
    a.drop_file(file(&dir, "maps.ltdef", b"{}"));
    assert!(a.project_problem.as_deref().is_some_and(|p| p.starts_with("Maps live in projects")), "{:?}", a.project_problem);
}

#[test]
fn an_unreadable_drop_says_why_and_what_can_be_dropped() {
    let dir = TempDir::new("glue-unknown");
    let mut a = app();
    a.drop_file(file(&dir, "empty.bin", b""));
    let problem = a.project_problem.as_deref().unwrap();
    assert!(problem.starts_with("The file is empty. Drop an ECU file"), "{problem}");
}

fn csv_choice(a: EditorWindow) -> egui_kittest::Harness<'static, EditorWindow> {
    let mut h = egui_kittest::Harness::builder()
        .with_size([800.0, 600.0])
        .with_context_setup(crate::theme::apply)
        .build_ui_state(|ui, a: &mut EditorWindow| a.choose_csv(ui.ctx()), a);
    h.run_steps(3);
    h
}

#[test]
fn escape_abandons_a_dropped_csv() {
    let mut a = app();
    a.tools.csv_drop = Some("run.csv".into());
    let mut h = csv_choice(a);
    assert!(h.state().tools.csv_drop.is_some(), "the question stays until it is answered");
    h.key_press(egui::Key::Escape);
    h.run_steps(3);
    assert!(h.state().tools.csv_drop.is_none());
}

#[test]
fn a_csv_is_importable_as_maps_only_into_a_writable_project_in_the_editor() {
    use egui_kittest::kittest::{NodeT, Queryable};
    let dir = TempDir::new("glue-csv");
    let csv = file(&dir, "list.csv", b"a,b\n1,2\n");
    let offered = |mut a: EditorWindow| {
        a.tools.csv_drop = Some(csv.clone());
        let h = csv_choice(a);
        !h.get_by_label("Import as a map list…").accesskit_node().is_disabled()
    };
    assert!(!offered(app()), "no project");
    assert!(offered(with_project(&dir)));
    let second = TempDir::new("glue-csv-start");
    let mut start = with_project(&second);
    start.screen = Screen::Start;
    assert!(!offered(start), "not in the editor");
}

#[test]
fn saved_properties_reach_the_open_project_or_the_one_on_disk() {
    let dir = TempDir::new("glue-properties");
    let mut a = with_project(&dir);
    let open = a.project.as_ref().unwrap().root().to_path_buf();
    let other = dir.0.join("Other.ltproj");
    drop(Project::create(&other, "Other", vec![0; 32]).unwrap());
    a.open_browser();
    let values: std::collections::BTreeMap<_, _> = [("vehicle_model".to_string(), "Golf".to_string())].into();
    a.save_properties(&open, &values);
    a.save_properties(&other, &values);
    assert!(a.browser.as_ref().unwrap().problem.is_none(), "{:?}", a.browser.as_ref().unwrap().problem);
    for root in [open, other] {
        let saved = Project::open_read_only(&root).unwrap();
        assert_eq!(saved.manifest().properties.get("vehicle_model").map(String::as_str), Some("Golf"));
    }
}

#[test]
fn properties_of_a_project_open_elsewhere_are_not_saved_and_the_list_says_why() {
    let dir = TempDir::new("glue-properties-locked");
    let root = dir.0.join("Busy.ltproj");
    let _writer = Project::create(&root, "Busy", vec![0; 32]).unwrap();
    let mut a = app();
    a.open_browser();
    a.save_properties(&root, &[("vehicle_model".to_string(), "Golf".to_string())].into());
    let problem = a.browser.as_ref().unwrap().problem.as_deref().unwrap();
    assert!(problem.starts_with("The properties were not saved: "), "{problem}");
    a.save_properties(&dir.0.join("missing.ltproj"), &Default::default());
    assert!(a.browser.as_ref().unwrap().problem.is_some());
}

#[test]
fn deleting_the_open_project_closes_it_and_moves_it_aside() {
    let dir = TempDir::new("glue-delete");
    let mut a = with_project(&dir);
    let root = a.project.as_ref().unwrap().root().to_path_buf();
    a.delete_project(root.clone());
    assert!(root.is_dir(), "nothing is moved without a projects folder");
    a.settings.projects_root = Some(dir.0.clone());
    a.delete_project(root.clone());
    assert!(a.project.is_none());
    assert!(!root.exists());
    assert_eq!(std::fs::read_dir(dir.0.join(le_core::project::DELETED_DIR)).unwrap().count(), 1);
}

#[test]
fn a_project_open_elsewhere_is_not_deleted() {
    let dir = TempDir::new("glue-delete-locked");
    let root = dir.0.join("Busy.ltproj");
    let _writer = Project::create(&root, "Busy", vec![0; 32]).unwrap();
    let mut a = app();
    a.settings.projects_root = Some(dir.0.clone());
    a.open_browser();
    a.delete_project(root.clone());
    assert!(root.is_dir());
    let problem = a.browser.as_ref().unwrap().problem.as_deref().unwrap();
    assert!(problem.starts_with("The project was not deleted: "), "{problem}");
}

#[test]
fn comparing_with_a_version_that_is_not_there_says_so() {
    let dir = TempDir::new("glue-compare-missing");
    let mut a = with_project(&dir);
    a.compare_with_version("nothing");
    assert!(a.versions.problem.is_some());
    assert!(a.compare.this_project_version().is_none() && a.asks.is_empty());
}

#[test]
fn stopping_a_comparison_drops_the_second_side_and_keeps_the_edits() {
    let dir = TempDir::new("glue-compare-stop");
    let mut a = with_project(&dir);
    let base = a.project.as_ref().unwrap().versions().working_base_version_id.clone();
    a.grid.type_nibble(10);
    a.compare_with_version(&base);
    assert_eq!(a.compare.this_project_version(), Some(base.as_str()));
    assert_eq!(a.versions.comparing.as_deref(), Some(base.as_str()));
    a.stop_comparing();
    assert!(a.compare.this_project_version().is_none() && a.versions.comparing.is_none());
    assert_eq!(a.grid.image.data()[0], 0xA0);
}

#[test]
fn a_review_in_progress_holds_back_other_ways_of_making_projects() {
    let dir = TempDir::new("glue-review");
    let mut a = app();
    let (_service, _) = crate::flow_tests::account_for_import(&a);
    a.settings.projects_root = Some(dir.0.clone());
    let purpose = Purpose::New { root: dir.0.clone(), destination: None, chips: None };
    a.begin_reviewed_incoming(vec![file(&dir, "read.bin", &[3; 4096])], purpose);
    assert!(a.tools.incoming.is_some(), "{:?}", a.project_problem);
    a.new_from_extraction("other.bin".into(), vec![1]);
    assert_eq!(a.project_problem.take().as_deref(), Some("Finish the current project first."));
    a.import_ols_projects(vec!["two.ols".into()]);
    assert_eq!(a.project_problem.as_deref(), Some("Finish the current import first."));
    assert!(a.tools.new_project.is_none() && a.tools.ols_import.is_none());
}
