use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use eframe::egui;
use egui_kittest::{Harness, kittest::Queryable};
use le_core::project::Project;

use super::archive::tests::{Entry, entry, zip_bytes};
use super::*;
use crate::services::converting::Purpose;
use crate::services::extensions::tests::TempDir;

fn app(dir: &TempDir) -> EditorWindow {
    let mut a = crate::tests::app(&egui::Context::default());
    a.settings.projects_root = Some(dir.0.join("projects"));
    std::fs::create_dir_all(dir.0.join("projects")).unwrap();
    a
}

fn zipped(dir: &TempDir, name: &str, entries: &[Entry]) -> PathBuf {
    let path = dir.0.join(name);
    std::fs::write(&path, zip_bytes(entries)).unwrap();
    path
}

/// Draw the window until the ZIP has been read.
fn wait(a: &mut EditorWindow) {
    let ctx = egui::Context::default();
    let until = Instant::now() + Duration::from_secs(20);
    while a.zip.open.as_ref().is_some_and(|o| matches!(o.state, State::Reading(_))) {
        assert!(Instant::now() < until, "the ZIP was not read");
        ctx.run_ui(egui::RawInput::default(), |ui| a.show_zip(ui.ctx())).textures_delta.clear();
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn listing(a: &EditorWindow) -> &Unpacked {
    match a.zip.open.as_ref().map(|o| &o.state) {
        Some(State::Listing(unpacked)) => unpacked,
        _ => panic!("no list: {:?}", a.project_problem),
    }
}

fn choose(a: &mut EditorWindow, name: &str) {
    let n = listing(a).items.iter().position(|i| i.name == name).expect(name);
    let open = a.zip.open.take().unwrap();
    a.choose_from_zip(open, n);
}

fn names(a: &EditorWindow) -> Vec<&str> {
    listing(a).items.iter().map(|i| i.name.as_str()).collect()
}

/// The files of a new project called "Car", as entries under `prefix`.
fn project_entries(dir: &TempDir, prefix: &str) -> Vec<Entry> {
    fn walk(from: &Path, at: &str, out: &mut Vec<Entry>) {
        for found in std::fs::read_dir(from).unwrap().flatten() {
            let name = format!("{at}{}", found.file_name().to_string_lossy());
            if found.path().is_dir() {
                walk(&found.path(), &format!("{name}/"), out);
            } else {
                out.push(entry(&name, &std::fs::read(found.path()).unwrap()));
            }
        }
    }
    let source = dir.0.join("source").join("Car.ltproj");
    std::fs::create_dir_all(source.parent().unwrap()).unwrap();
    drop(Project::create(&source, "Car", vec![5; 4096]).unwrap());
    let mut entries = Vec::new();
    walk(&source, prefix, &mut entries);
    entries
}

#[test]
fn a_zipped_project_is_copied_beside_one_of_the_same_name_and_opened() {
    let dir = TempDir::new("zip-project");
    let mut a = app(&dir);
    let there = dir.0.join("projects").join("Car.ltproj");
    drop(Project::create(&there, "Mine", vec![1; 4096]).unwrap());
    let zip = zipped(&dir, "from a friend.zip", &project_entries(&dir, "Car.ltproj/"));
    a.drop_file(zip);
    wait(&mut a);
    assert_eq!(names(&a), ["Car.ltproj"]);
    assert!(a.project.is_none());
    let temp = listing(&a).folder.path().to_owned();
    choose(&mut a, "Car.ltproj");
    let opened = a.project.as_ref().expect("the copy is open").root().to_owned();
    assert_eq!(opened, dir.0.join("projects").join("Car (2).ltproj"));
    assert_eq!(a.grid.image.len(), 4096);
    a.close_project();
    assert_eq!(Project::open_read_only(&there).unwrap().manifest().name, "Mine", "the project there before is untouched");
    assert!(!temp.exists(), "a copied project leaves nothing behind");
}

#[test]
fn a_project_zipped_without_its_folder_takes_the_zips_name() {
    let dir = TempDir::new("zip-bare-project");
    let mut a = app(&dir);
    let zip = zipped(&dir, "Golf.zip", &project_entries(&dir, ""));
    a.drop_file(zip);
    wait(&mut a);
    assert_eq!(names(&a), ["The project in this ZIP"]);
    choose(&mut a, "The project in this ZIP");
    assert_eq!(a.project.as_ref().expect("open").root(), dir.0.join("projects").join("Golf.ltproj"));
}

#[test]
fn a_zipped_project_that_does_not_open_says_so_and_leaves_the_projects_folder_empty() {
    let dir = TempDir::new("zip-bad-project");
    let mut a = app(&dir);
    let zip = zipped(&dir, "bad.zip", &[entry("Bad.ltproj/project.json", b"{}")]);
    a.drop_file(zip);
    wait(&mut a);
    choose(&mut a, "Bad.ltproj");
    assert!(a.project.is_none());
    assert!(a.project_problem.as_deref().is_some_and(|p| p.starts_with("The project was not imported:")), "{:?}", a.project_problem);
    assert_eq!(std::fs::read_dir(dir.0.join("projects")).unwrap().count(), 0);
}

#[test]
fn files_are_listed_as_loose_ones_and_nothing_leaves_the_temporary_folder() {
    let dir = TempDir::new("zip-list");
    let mut a = app(&dir);
    let zip = zipped(
        &dir,
        "reads.zip",
        &[
            entry("reads/stock.bin", &[1; 4096]),
            entry("__MACOSX/reads/._stock.bin", &[0; 100]),
            entry("reads/.DS_Store", b"x"),
            entry("manual.pdf", b"%PDF-1.7"),
            // Not a project: a manifest with neither the folder name nor the files.
            entry("web/project.json", b"{}"),
        ],
    );
    a.drop_file(zip);
    wait(&mut a);
    assert_eq!(names(&a), ["reads/stock.bin", "manual.pdf", "web/project.json"]);
    let unpacked = listing(&a);
    assert!(unpacked.items.iter().all(|i| i.path.starts_with(unpacked.folder.path())), "unpacked outside the temporary folder");
    assert_eq!(unpacked.items[0].what, What::File(Kind::Image(le_core::formats::FileFormat::Binary)));
    let registry = a.plugins.services();
    assert_eq!(offer(&unpacked.items[1], false, registry), ("manual.pdf is a PDF document, not an ECU file".into(), false));
    assert_eq!(Together::of(&unpacked.items), None, "one binary is not several");
    assert_eq!(std::fs::read_dir(dir.0.join("projects")).unwrap().count(), 0);
    assert!(a.project.is_none() && a.tools.incoming.is_none() && a.tools.new_project.is_none());
    let temp = unpacked.folder.path().to_owned();
    a.zip.open = None;
    assert!(!temp.exists(), "cancelling removes what was unpacked");
}

#[test]
fn a_zip_inside_the_zip_is_not_followed() {
    let dir = TempDir::new("zip-nested");
    let mut a = app(&dir);
    let inner = zip_bytes(&[entry("deep.bin", &[9; 4096])]);
    let zip = zipped(&dir, "outer.zip", &[entry("more.zip", &inner)]);
    a.drop_file(zip);
    wait(&mut a);
    assert_eq!(names(&a), ["more.zip"]);
    let unpacked = listing(&a);
    assert_eq!(offer(&unpacked.items[0], false, a.plugins.services()), ("A ZIP inside a ZIP is not opened".into(), false));
    assert!(!unpacked.folder.path().join("outer.zip").join("deep.bin").exists());
}

#[test]
fn a_chosen_binary_goes_where_a_loose_one_would() {
    let dir = TempDir::new("zip-one");
    let mut a = app(&dir);
    let zip = zipped(&dir, "reads.zip", &[entry("tuned.bin", &[2; 4096])]);
    a.drop_file(zip);
    wait(&mut a);
    let temp = listing(&a).folder.path().to_owned();
    choose(&mut a, "tuned.bin");
    assert!(a.tools.incoming.is_some(), "the new-project review: {:?}", a.project_problem);
    assert!(temp.join("reads.zip").join("tuned.bin").is_file(), "kept for the import that reads it");
}

#[test]
fn several_binaries_and_their_definition_go_to_one_new_project() {
    let file = |name: &str, what: What| Item { path: name.into(), name: name.into(), what };
    let image = |name: &str| file(name, What::File(Kind::Image(le_core::formats::FileFormat::Binary)));
    let maps = |name: &str| file(name, What::File(Kind::Maps));
    let paths = |names: &[&str]| names.iter().map(PathBuf::from).collect::<Vec<_>>();
    let two = [image("a.bin"), maps("m.ltdef"), image("b.bin"), file("p", What::Project)];
    assert_eq!(Together::of(&two), Some(Together::New(paths(&["a.bin", "b.bin", "m.ltdef"]))));
    let which = [image("a.bin"), image("b.bin"), maps("m.ltdef"), maps("n.ltdef")];
    assert_eq!(Together::of(&which), Some(Together::New(paths(&["a.bin", "b.bin"]))));
    assert_eq!(Together::of(&[image("a.bin"), maps("m.ltdef")]), None);
    let ols = [image("a.ols"), image("b.OLS"), image("c.bin")];
    assert_eq!(Together::of(&ols), Some(Together::Ols(paths(&["a.ols", "b.OLS"]))));
    assert_eq!(Together::of(&ols).unwrap().label(), "Import all 2 WinOLS projects");
    let many = |n: usize| Together::of(&(0..n).map(|i| image(&format!("{i}.bin"))).collect::<Vec<_>>()).unwrap();
    assert!(!many(12).too_many() && many(13).too_many());
    assert_eq!(many(13).label(), "New project from all 13 files");
}

#[test]
fn the_window_lists_the_files_and_its_buttons_choose_them() {
    for all in [false, true] {
        let dir = TempDir::new("zip-window");
        let mut a = app(&dir);
        let zip = zipped(&dir, "reads.zip", &[entry("stock.bin", &[1; 4096]), entry("tuned.bin", &[2; 4096])]);
        a.drop_file(zip);
        wait(&mut a);
        let mut h = Harness::builder()
            .with_size([900.0, 700.0])
            .with_context_setup(crate::theme::apply)
            .build_ui_state(|ui, a: &mut EditorWindow| a.show_zip(ui.ctx()), a);
        h.run_steps(3);
        h.get_by_label("Open a ZIP");
        h.get_by_label("reads.zip");
        h.get_by_label("stock.bin");
        h.get_by_label("tuned.bin");
        if all {
            h.get_by_label("New project from all 2 files").click();
        } else {
            h.get_all_by_label("Open").next().unwrap().click();
        }
        h.run_steps(3);
        assert!(h.state().zip.open.is_none());
        assert!(h.state().tools.incoming.is_some(), "{:?}", h.state().project_problem);
    }
}

#[test]
fn a_refused_zip_says_why_and_shows_no_list() {
    let dir = TempDir::new("zip-refused");
    let mut a = app(&dir);
    let mut secret = entry("a.bin", b"a");
    secret.flags |= 1;
    let zip = zipped(&dir, "secret.zip", &[secret]);
    a.drop_file(zip);
    wait(&mut a);
    assert!(a.zip.open.is_none());
    assert_eq!(a.project_problem.as_deref(), Some("secret.zip: This ZIP is password protected. Unpack it yourself, then open the files."));
}

#[test]
fn a_zip_chosen_or_named_for_a_new_project_or_a_version_is_listed_too() {
    let dir = TempDir::new("zip-ways");
    let zip = zipped(&dir, "reads.ZIP", &[entry("stock.bin", &[1; 4096])]);
    let mut a = app(&dir);
    a.new_project_from(zip.clone());
    assert!(a.zip.open.is_some() && a.tools.incoming.is_none());
    let mut a = app(&dir);
    a.begin_incoming(vec![zip.clone()], Purpose::New { root: dir.0.clone(), destination: None, chips: None });
    assert!(a.zip.open.is_some() && a.tools.incoming.is_none());
    let project = dir.0.join("Car.ltproj");
    drop(Project::create(&project, "Car", vec![0; 4096]).unwrap());
    let mut a = app(&dir);
    assert!(a.load_project(ProjectTarget::Open(project)));
    a.start_import(zip);
    assert!(a.zip.open.is_some() && a.tools.incoming.is_none());
    wait(&mut a);
    choose(&mut a, "stock.bin");
    assert!(a.tools.incoming.is_some(), "{:?}", a.project_problem);
}

#[test]
fn dragging_a_zip_over_the_window_says_what_a_drop_does() {
    for open in [false, true] {
        assert_eq!(crate::project::drop_in::hover_text(&["x.Zip".into()], open), "Drop to see what is inside the ZIP");
    }
}
