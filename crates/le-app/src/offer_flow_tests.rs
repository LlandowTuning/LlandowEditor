//! Exercise the opening path through real editor frames, saved grants and the
//! synthetic WebAssembly detector. No account or network service is installed.

use crate::flow_tests::{find_maps_for_review, until};
use crate::services::extensions::tests::TempDir;
use crate::services::plugins::PluginsWindow;
use crate::{EditorWindow, ProjectTarget};
use eframe::egui;
use egui_kittest::{
    Harness,
    kittest::{NodeT, Queryable},
};
use le_core::project::Project;
use le_ext::package::{pack, review};
use std::path::PathBuf;

type Editor = Harness<'static, EditorWindow>;

fn fixture() -> Vec<u8> {
    let mut bytes = vec![0; 4096];
    bytes[0x10..0x16].copy_from_slice(&[3, 232, 7, 208, 11, 184]);
    bytes[0x20..0x2C].copy_from_slice(&[0, 50, 0, 51, 0, 30, 0, 31, 0, 10, 0, 11]);
    bytes
}

fn project_path(dir: &TempDir) -> PathBuf {
    dir.0.join("projects").join("sample.ltproj")
}

fn window(dir: &TempDir) -> EditorWindow {
    with_detector(dir, true)
}

/// Only the installed package goes into the editor's plugin folder. The
/// original build and download stay outside the discovery path.
fn with_detector(dir: &TempDir, enable_on_open: bool) -> EditorWindow {
    let staging = dir.0.join("staging");
    let plugins = dir.0.join("plugins");
    let grants_file = dir.0.join("grants.json");
    le_ext::examples::install(&staging, &["reversed-rows"]).unwrap();
    let host = le_ext::Host::new(le_ext::Limits::default());
    let archive = staging.join("example.ltplugin");
    std::fs::write(&archive, pack(&host, &staging.join("reversed-rows")).unwrap()).unwrap();
    let package = review(&host, &plugins, &archive).unwrap();
    package.install(false).unwrap();
    let manifest = &package.manifest;
    let mut grants = le_ext::Grants::default();
    grants.grant(manifest, &package.hash, &manifest.requested());
    if enable_on_open {
        grants.set_offers_maps(manifest, &package.hash, "find", true).unwrap();
    }
    grants.save(&grants_file).unwrap();

    let mut app = crate::tests::app(&egui::Context::default());
    let projects = dir.0.join("projects");
    std::fs::create_dir_all(&projects).unwrap();
    app.settings.projects_root = Some(projects);
    app.plugins = PluginsWindow::with_paths(plugins, None, Some(grants_file), le_ext::Limits::default());
    // Let the first document arrive before the checks finish.
    app.plugins.rescan();
    assert!(app.plugins.is_checking());
    app
}

fn frames(app: EditorWindow) -> Editor {
    crate::test_harness()
        .with_size([1400.0, 900.0])
        .with_context_setup(crate::theme::apply)
        .build_ui_state(|ui, app: &mut EditorWindow| app.frame(ui, None), app)
}

fn settled(h: &mut Editor, count: usize) {
    until(h, "opening detectors to finish", |a| !a.plugins.is_checking());
    h.run();
    assert!(!h.state().plugins.open, "a background run opened the Plugins window");
    assert_eq!(h.query_all_by_label("Review").count(), count);
    assert_eq!(h.query_all_by_label("Dismiss").count(), count);
    assert!(!h.state().plugins.is_running());
    assert!(h.query_by_label("Sync map packs").is_none());
}

fn project(h: &Editor) -> &Project {
    h.state().project.as_ref().unwrap()
}

#[test]
fn granted_installed_detector_waits_for_find_maps_and_returns_its_reversed_table() {
    let dir = TempDir::new("offer-opt-in");
    let mut app = with_detector(&dir, false);
    let path = project_path(&dir);
    drop(Project::create(&path, "Sample", fixture()).unwrap());
    assert!(app.load_project(ProjectTarget::Open(path)));
    let mut h = frames(app);
    settled(&mut h, 0);
    assert!(h.state().plugins.can_detect());
    assert_eq!(project(&h).pack_list().count(), 0);
    find_maps_for_review(&mut h);
    h.get_by_label("1 map");
    assert_eq!(project(&h).pack_list().count(), 0);
    h.get_by_label("Sync map packs").click();
    until(&mut h, "the installed detector's pack", |a| !a.plugins.is_running());

    let project = project(&h);
    assert_eq!(project.pack_list().count(), 1);
    let pack = project.pack_list().next().unwrap().0;
    assert_eq!(pack.owner.as_deref(), Some("reversed-rows:Example maps"));
    assert_eq!(pack.maps.len(), 1);
    let map = &pack.maps[0];
    assert_eq!(map.name, "Reversed rows");
    assert_eq!(map.element_id, project.active_element().element_id);
    assert_eq!((map.address, map.columns, map.rows, map.storage), (0x20, 2, 3, le_core::DataMode::U16HiLo));
    assert!(map.rows_reversed && map.potential);
    assert!(matches!(map.y_axis.source, le_core::maps::AxisSource::Memory { address: 0x10, .. }));
    assert_eq!(h.state().grid.changes.len(), 1);
}

#[test]
fn a_read_only_project_never_schedules_an_opening_detector() {
    let dir = TempDir::new("offer-read-only");
    let mut app = window(&dir);
    let path = project_path(&dir);
    let writer = Project::create(&path, "Sample", fixture()).unwrap();
    assert!(app.load_project(ProjectTarget::Open(path)));
    assert!(!app.project.as_ref().unwrap().is_writable());
    let mut h = frames(app);
    settled(&mut h, 0);
    assert!(h.state().plugins.can_detect());
    let button = h.get_by_label("Quick find maps");
    assert!(button.accesskit_node().is_disabled());
    button.click();
    h.step();
    assert!(!h.state().plugins.is_running());
    assert_eq!(writer.pack_list().count(), 0);
}

#[test]
fn a_previously_opted_in_wasm_detector_does_not_scan_an_opened_project() {
    let dir = TempDir::new("legacy-offer");
    let mut app = window(&dir);
    let path = project_path(&dir);
    drop(Project::create(&path, "Sample", fixture()).unwrap());
    assert!(app.load_project(ProjectTarget::Open(path)));
    let mut h = frames(app);
    settled(&mut h, 0);
    assert!(h.state().plugins.can_detect());
    assert_eq!(project(&h).pack_list().count(), 0);
}
