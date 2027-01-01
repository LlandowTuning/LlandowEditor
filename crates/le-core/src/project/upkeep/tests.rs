//! Every test works in a folder of its own under the temp folder.
use super::*;
use std::fs;
use std::path::PathBuf;

struct Temp(PathBuf);

impl Temp {
    fn new() -> Self {
        let dir = std::env::temp_dir().join(format!("lt-upkeep-{}-{}", std::process::id(), super::super::new_id()));
        fs::create_dir_all(&dir).unwrap();
        Temp(dir)
    }
}

impl Drop for Temp {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// A project with a pack, as an older build saved its version list and its pack.
fn older_project(t: &Temp) -> PathBuf {
    let root = t.0.join("old.ltproj");
    let mut p = Project::create(&root, "Old", vec![7; 64]).unwrap();
    p.save_pack(crate::maps::Pack::new("Maps", crate::maps::Origin::User)).unwrap();
    let pack = pack_file(&p.packs().packs[0].pack_id);
    drop(p);
    for name in [VERSIONS, pack.as_str()] {
        let path = root.join(name);
        let mut raw: serde_json::Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        raw["schemaVersion"] = 1.into();
        fs::write(&path, serde_json::to_vec_pretty(&raw).unwrap()).unwrap();
    }
    root
}

/// Every file of the project itself with its bytes: not the cache, not the backups.
fn project_files(root: &Path) -> BTreeMap<String, Vec<u8>> {
    fn walk(root: &Path, dir: &Path, out: &mut BTreeMap<String, Vec<u8>>) {
        for entry in fs::read_dir(dir).unwrap().flatten() {
            let path = entry.path();
            let name = backup::relative(root, &path);
            if name == super::super::CACHE_DIR || name == backup::BACKUPS {
                continue;
            }
            if path.is_dir() {
                walk(root, &path, out);
            } else {
                out.insert(name, fs::read(&path).unwrap());
            }
        }
    }
    let mut out = BTreeMap::new();
    walk(root, root, &mut out);
    out
}

fn number(root: &Path, name: &str) -> u64 {
    serde_json::from_slice::<serde_json::Value>(&fs::read(root.join(name)).unwrap()).unwrap()["schemaVersion"].as_u64().unwrap()
}

#[test]
fn the_format_move_copies_the_old_files_first_and_writes_the_current_numbers() {
    let t = Temp::new();
    let root = older_project(&t);
    let mut p = Project::open(&root).unwrap();
    let before = project_files(&root);
    let older = p.older_format_files().unwrap();
    assert_eq!(older.iter().map(|f| (f.found, f.current)).collect::<Vec<_>>(), [(1, 2), (1, crate::maps::PACK_SCHEMA_VERSION)]);
    let dir = p.move_to_current_format().unwrap().expect("a backup folder");
    assert!(dir.starts_with(root.join(backup::BACKUPS)) && dir.file_name().unwrap().to_string_lossy().starts_with("format-"));
    let record: serde_json::Value = serde_json::from_slice(&fs::read(dir.join(FORMAT_RECORD)).unwrap()).unwrap();
    assert_eq!(record["files"][0], serde_json::json!({ "file": VERSIONS, "sha256": sha256_hex(&before[VERSIONS]) }));
    assert!(!dir.join(backup::BACKUP_RECORD).exists());
    for f in &older {
        assert_eq!(fs::read(dir.join("files").join(&f.file)).unwrap(), before[&f.file], "{}", f.file);
        assert_eq!(number(&root, &f.file), u64::from(f.current), "{}", f.file);
    }
    assert!(p.older_format_files().unwrap().is_empty());
    assert_eq!(p.move_to_current_format().unwrap(), None);
    // This instance goes on writing, and the project opens again.
    p.set_name("Moved").unwrap();
    drop(p);
    let again = Project::open(&root).unwrap();
    assert_eq!(again.verify_versions().unwrap(), 1);
    assert_eq!(again.check_stored(), Vec::<String>::new());
}

#[test]
fn a_format_move_that_fails_leaves_every_project_file_as_it_was() {
    let t = Temp::new();
    let root = older_project(&t);
    let mut p = Project::open(&root).unwrap();
    let before = project_files(&root);
    // Two copies and their list, then two project files: stop at each write in turn.
    for writes in 0..5 {
        assert!(p.move_format_with(Some(writes)).is_err(), "stopped after {writes} writes");
        assert_eq!(project_files(&root), before, "stopped after {writes} writes");
    }
    // A read-only project is refused before anything is copied.
    drop(p);
    let mut reader = Project::open_read_only(&root).unwrap();
    assert!(matches!(reader.move_to_current_format(), Err(Error::ReadOnly(_))));
    assert_eq!(project_files(&root), before);
    assert!(Project::open(&root).unwrap().move_to_current_format().unwrap().is_some());
}

#[test]
fn checking_names_a_damaged_version_and_a_stale_summary_and_sees_a_writer() {
    let t = Temp::new();
    let root = t.0.join("a.ltproj");
    let mut p = Project::create(&root, "A", vec![1; 64]).unwrap();
    let id = p.import_version(&p.root_version_id().to_string(), 0, vec![2; 64], super::super::VersionProps::named("Stage 1")).unwrap();
    assert_eq!(p.check_stored(), Vec::<String>::new());
    assert_eq!(p.summary_state().unwrap(), SummaryState::Current);
    assert!(has_writer(&root).unwrap());
    drop(p);
    assert!(!has_writer(&root).unwrap());
    let element = Project::open_read_only(&root).unwrap().manifest().elements[0].element_id.clone();
    let blob = root.join(super::super::blob_file(&id, &element));
    let mut bytes = fs::read(&blob).unwrap();
    *bytes.last_mut().unwrap() ^= 0xFF;
    fs::write(&blob, bytes).unwrap();
    let mut summary: serde_json::Value = serde_json::from_slice(&fs::read(root.join(super::super::SUMMARY)).unwrap()).unwrap();
    summary["name"] = "Someone else".into();
    fs::write(root.join(super::super::SUMMARY), serde_json::to_vec(&summary).unwrap()).unwrap();
    let p = Project::open_read_only(&root).unwrap();
    let found = p.check_stored();
    assert_eq!(found.len(), 1, "{found:?}");
    assert!(found[0].starts_with("Version \"Stage 1\" cannot be rebuilt: "), "{found:?}");
    assert_eq!(p.summary_state().unwrap(), SummaryState::Stale);
    fs::remove_file(root.join(super::super::SUMMARY)).unwrap();
    assert_eq!(p.summary_state().unwrap(), SummaryState::Missing);
}

#[test]
fn tidying_trims_and_fills_from_the_same_whole_vin_only_when_the_others_agree() {
    const VIN: &str = "TEST0000000000001";
    let fields = |pairs: &[(&str, &str)]| pairs.iter().map(|(k, v)| ((*k).to_owned(), (*v).to_owned())).collect::<BTreeMap<_, _>>();
    let projects = [
        fields(&[
            (keys::VIN, VIN),
            (keys::MAKE, "Audi"),
            (keys::MODEL, "A4"),
            (keys::CLIENT_NAME, " Jones "),
            (keys::NOTES, "  as typed\n"),
        ]),
        fields(&[(keys::VIN, " test0000000000001"), (keys::MODEL, "A4 Avant"), (keys::BUILD_YEAR, "N/A")]),
        fields(&[(keys::VIN, VIN), (keys::MAKE, "  "), (keys::BUILD_YEAR, "unknown")]),
        // Part of a VIN, or a job number, may be two cars.
        fields(&[(keys::VIN, "WVWZZZ"), (keys::MAKE, "Seat")]),
        fields(&[(keys::VIN, "WVWZZZ")]),
        fields(&[(keys::MAKE, "Ford")]),
    ];
    let all = tidy_fields(&projects.iter().collect::<Vec<_>>());
    let change =
        |key, old: &str, new: &str, donors: &[usize]| FieldChange { key, old: old.into(), new: new.into(), donors: donors.to_vec() };
    // The notes are left as typed.
    assert_eq!(all[0], [change(keys::CLIENT_NAME, " Jones ", "Jones", &[])]);
    // The make comes from the one project that has it. The build year is only ever a placeholder.
    assert_eq!(all[1], [change(keys::VIN, " test0000000000001", "test0000000000001", &[]), change(keys::MAKE, "", "Audi", &[0])]);
    // The two models disagree, so none is copied. A make of spaces counts as empty.
    assert_eq!(all[2], [change(keys::MAKE, "  ", "Audi", &[0])]);
    assert_eq!((all[3].len(), all[4].len(), all[5].len()), (0, 0, 0));
}
