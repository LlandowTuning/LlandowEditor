use super::*;
use le_core::project::{Project, fsio};
use le_core::provenance::Conversion;

fn write(root: &Path, name: &str, bytes: &[u8]) {
    let path = root.join(name);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, bytes).unwrap();
}

fn dirs() -> (tempfile::TempDir, PathBuf, PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let (source, root) = (dir.path().join("Jobs"), dir.path().join("projects"));
    fs::create_dir(&source).unwrap();
    fs::create_dir(&root).unwrap();
    (dir, source, root)
}

fn read(source: &Path, root: &Path) -> Plan {
    scan(source, root, usize::MAX, &AtomicBool::new(false), &Progress::default()).unwrap()
}

fn skips(plan: &Plan) -> Vec<(&str, Option<Skip>)> {
    plan.files.iter().map(|f| (f.name.as_str(), f.skip.clone())).collect()
}

#[test]
fn only_ols_files_are_taken_and_other_files_are_counted() {
    let (_dir, source, root) = dirs();
    for name in ["a.ols", "VW/b.OLS", "VW/Golf/c.Ols"] {
        write(&source, name, name.as_bytes());
    }
    for name in ["map.kp", "VW/map.KP", "VW/list.csv", "VW/readme", ".hidden/d.ols", "VW/.e.ols", "Done.ltproj/f.ols"] {
        write(&source, name, b"x");
    }
    let progress = Progress::default();
    let plan = scan(&source, &root, usize::MAX, &AtomicBool::new(false), &progress).unwrap();
    assert_eq!(skips(&plan), [("VW/Golf/c.Ols", None), ("VW/b.OLS", None), ("a.ols", None)]);
    assert_eq!(plan.files[2].sha256, fsio::sha256_hex(b"a.ols"));
    assert_eq!(plan.files[2].size, 5);
    assert_eq!(plan.other, BTreeMap::from([("kp".into(), 2), ("csv".into(), 1), (String::new(), 1)]));
    assert_eq!((progress.found.load(Ordering::Relaxed), progress.checked.load(Ordering::Relaxed)), (3, 3));
    assert_eq!(progress.bytes.load(Ordering::Relaxed), progress.total.load(Ordering::Relaxed));
    assert!(!plan.unchecked);
}

#[test]
fn a_folder_without_winols_files_gives_an_empty_plan() {
    let (_dir, source, root) = dirs();
    write(&source, "a.bin", b"x");
    assert!(read(&source, &root).files.is_empty());
    assert!(scan(&source.join("gone"), &root, usize::MAX, &AtomicBool::new(false), &Progress::default()).is_err());
}

#[test]
fn empty_and_oversized_files_are_not_sent() {
    let (_dir, source, root) = dirs();
    write(&source, "empty.ols", b"");
    fs::File::create(source.join("big.ols")).unwrap().set_len(MAX_OLS_BYTES + 1).unwrap();
    let plan = read(&source, &root);
    assert_eq!(skips(&plan), [("big.ols", Some(Skip::TooLarge)), ("empty.ols", Some(Skip::Empty))]);
    assert_eq!(plan.to_send().count(), 0);
}

#[test]
fn content_imported_before_or_twice_in_the_folder_is_sent_once() {
    let (_dir, source, root) = dirs();
    for (name, bytes) in [("new.ols", "new"), ("old.ols", "recorded"), ("older.ols", "retained"), ("z/copy.ols", "new")] {
        write(&source, name, bytes.as_bytes());
    }
    let recorded = root.join("Recorded.ltproj");
    let mut p = Project::create(&recorded, "Recorded", vec![0; 16]).unwrap();
    p.set_property(IMPORT_SHA256, &fsio::sha256_hex(b"recorded")).unwrap();
    p.close();
    // Made before the property existed: the kept source file tells.
    fs::create_dir(root.join("Sub")).unwrap();
    let mut p = Project::create(&root.join("Sub/Retained.ltproj"), "Retained", vec![0; 16]).unwrap();
    let conversion = Conversion { provider: crate::services::hosted_import::converter("test"), element: "Original".into(), notes: vec![] };
    let base = p.versions().original_version_id.clone();
    p.keep_converted_bytes(&base, Path::new("Older.OLS"), conversion, b"retained").unwrap();
    p.close();
    let plan = read(&source, &root);
    assert_eq!(
        skips(&plan),
        [
            ("new.ols", None),
            ("old.ols", Some(Skip::Imported("Recorded".into()))),
            ("older.ols", Some(Skip::Imported("Sub/Retained".into()))),
            ("z/copy.ols", Some(Skip::Same("new.ols".into()))),
        ]
    );
    assert_eq!(Skip::Imported("Recorded".into()).reason(), "already imported as Recorded");
}

#[test]
fn a_stopped_read_gives_no_plan() {
    let (_dir, source, root) = dirs();
    write(&source, "a.ols", b"x");
    assert_eq!(scan(&source, &root, usize::MAX, &AtomicBool::new(true), &Progress::default()).unwrap_err(), "");
}

#[test]
fn a_path_past_the_limit_is_refused_before_anything_is_sent() {
    let (_dir, source, root) = dirs();
    write(&source, "a.ols", b"a");
    let length = place("a.ols").longest_path(&root.join("Jobs"), "a.ols");
    let at = |limit| scan(&source, &root, limit, &AtomicBool::new(false), &Progress::default()).unwrap().files.remove(0).skip;
    assert_eq!(at(length), None);
    assert_eq!(at(length - 1), Some(Skip::LongPath(length)));
}

#[test]
fn subfolders_are_mirrored_as_deep_as_the_project_list_looks() {
    let shallow = place("VW/Golf/car.ols");
    assert_eq!(shallow, Place { folders: vec!["VW".into(), "Golf".into()], title: "car".into() });
    assert_eq!(place("car.ols"), Place { folders: vec![], title: "car".into() });
    let edge = place("a/b/c/d/car.ols");
    assert_eq!((edge.folders.len(), edge.title.as_str()), (4, "car"));
    let deep = place("a/b/c/d/e/f/car.ols");
    assert_eq!((deep.folders.join("/"), deep.title.as_str()), ("a/b/c/d".into(), "car - e - f"));
    assert_eq!(place("Old.ltproj./car.ols").folders, ["Old_ltproj"]);
    // The deepest place is still found by the project list.
    let root = tempfile::tempdir().unwrap();
    let mut folder = reserve(root.path(), "Run").unwrap();
    folder.extend(&deep.folders);
    fs::create_dir_all(folder.join(format!("{}.{EXTENSION}", deep.title))).unwrap();
    assert_eq!(le_core::index::find_projects(root.path()), ["Run/a/b/c/d/car - e - f.ltproj"]);
}

#[test]
fn a_taken_run_folder_gets_a_number_and_only_empty_folders_are_removed() {
    let root = tempfile::tempdir().unwrap();
    let first = reserve(root.path(), "Jobs").unwrap();
    assert_eq!(reserve(root.path(), "Jobs").unwrap(), root.path().join("Jobs (2)"));
    fs::create_dir_all(first.join("empty/deeper")).unwrap();
    fs::create_dir_all(first.join("kept/Car.ltproj/versions")).unwrap();
    remove_empty(&first);
    assert!(!first.join("empty").exists());
    assert!(first.join("kept/Car.ltproj/versions").is_dir());
    remove_empty(&root.path().join("Jobs (2)"));
    assert!(!root.path().join("Jobs (2)").exists());
}

#[test]
fn the_run_folder_is_named_after_the_chosen_one() {
    let named = |source: &str| Plan { source: source.into(), ..Default::default() }.folder_name();
    assert_eq!(named("D:/Work/Customer jobs"), "Customer jobs");
    assert_eq!(named("D:/Work/.archive"), "archive");
    assert_eq!(named("/"), "WinOLS");
}

#[cfg(windows)]
#[test]
fn a_linked_folder_is_not_followed() {
    let (dir, source, root) = dirs();
    write(dir.path(), "elsewhere/a.ols", b"a");
    // A junction needs no special right, unlike a symbolic link.
    let made = std::process::Command::new("cmd")
        .args(["/C", "mklink", "/J"])
        .arg(source.join("link"))
        .arg(dir.path().join("elsewhere"))
        .output()
        .unwrap();
    assert!(made.status.success(), "{made:?}");
    assert!(read(&source, &root).files.is_empty());
}
