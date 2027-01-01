//! Format versions: every file the app saves carries an explicit version that
//! is checked when it is read, and a project records which build wrote it.
//! The rules are in `docs/PROJECT-FORMAT.md`, "Format versions".
//!
//! The ignored `regenerate_fixtures` test rewrites the fixtures' `project.json`
//! and `.ltv` headers through the real writers; run it after a format change:
//!
//! ```text
//! cargo test -p le-core --test format_versions -- --ignored regenerate_fixtures
//! ```

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use le_core::index::{INDEX_SCHEMA, Index};
use le_core::project::fsio::sha256_hex;
use le_core::project::journal;
use le_core::project::versions::{BlobHeader, VersionExtras, encode_blob, parse_blob};
use le_core::project::{
    self, Bookmark, Error, IDENTITY, MANIFEST, Manifest, Project, Resize, SCHEMA_VERSION, VERSION_IDENTITY, VIEW, VersionProps,
    ViewSettings, WrittenBy,
};
use le_core::selection::{SELECTION_VERSION, SavedSelection};
use serde_json::{Value, json};

const NEWER: u64 = 99;

/// A fresh folder for one test, removed when dropped.
struct Temp(PathBuf);

impl Temp {
    fn new() -> Self {
        use std::time::{SystemTime, UNIX_EPOCH};
        // Tests run on several threads at once: the clock alone can repeat.
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let n = format!(
            "{}-{}",
            SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos(),
            NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        );
        let dir = std::env::temp_dir().join(format!("lt-format-versions-{}-{n}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        Temp(dir)
    }

    fn root(&self) -> PathBuf {
        self.0.join("p.ltproj")
    }
}

impl Drop for Temp {
    fn drop(&mut self) {
        unlock(&self.0);
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// The first import is read-only on disk; clear that so the folder can go.
fn unlock(p: &Path) {
    for e in fs::read_dir(p).into_iter().flatten().flatten() {
        if e.file_type().unwrap().is_dir() {
            unlock(&e.path());
        } else {
            let mut perms = fs::metadata(e.path()).unwrap().permissions();
            #[allow(clippy::permissions_set_readonly_false)]
            perms.set_readonly(false);
            let _ = fs::set_permissions(e.path(), perms);
        }
    }
}

fn copy_dir(from: &Path, to: &Path) {
    fs::create_dir_all(to).unwrap();
    for e in fs::read_dir(from).unwrap().flatten() {
        if e.file_type().unwrap().is_dir() {
            copy_dir(&e.path(), &to.join(e.file_name()));
        } else {
            fs::copy(e.path(), to.join(e.file_name())).unwrap();
        }
    }
}

fn image() -> Vec<u8> {
    (0..4096u32).map(|i| (i % 251) as u8).collect()
}

fn app(version: &str) -> WrittenBy {
    WrittenBy::new("TestApp", version)
}

/// A project with a saved version, a bookmark and everything an open project has.
fn make(t: &Temp) -> Project {
    let mut p = Project::create_as(&t.root(), "format versions", image(), BTreeMap::new(), app("1.0.0")).unwrap();
    let element = p.manifest().elements[0].element_id.clone();
    p.set_bookmarks(vec![Bookmark::in_file(1, &element, 4)]).unwrap();
    p.write(0, 0x10, &[0xAA, 0xBB]).unwrap();
    p.save_version(VersionProps::named("tune")).unwrap();
    p.flush().unwrap();
    p
}

fn read(path: &Path) -> Vec<u8> {
    fs::read(path).unwrap()
}

fn json_of(path: &Path) -> Value {
    serde_json::from_slice(&read(path)).unwrap()
}

/// Set `schemaVersion` in a JSON file (`None` removes it).
fn set_schema(path: &Path, version: Option<u64>) {
    let mut v = json_of(path);
    match version {
        Some(n) => v["schemaVersion"] = json!(n),
        None => {
            v.as_object_mut().unwrap().remove("schemaVersion");
        }
    }
    let mut bytes = serde_json::to_vec_pretty(&v).unwrap();
    bytes.push(b'\n');
    fs::write(path, bytes).unwrap();
}

fn open_err(root: &Path) -> Error {
    match Project::open(root) {
        Ok(_) => panic!("{} opened, but should be refused", root.display()),
        Err(e) => e,
    }
}

fn newer_message(e: &Error, file: &str) {
    newer_message_up_to(e, file, SCHEMA_VERSION);
}

fn newer_message_up_to(e: &Error, file: &str, max_schema: u32) {
    let text = e.to_string();
    assert!(matches!(e, Error::NewerSchema { found: 99, supported, .. } if *supported == max_schema), "{text}");
    assert!(text.contains(file) && text.contains("was written by a newer LlandowEditor (schema 99;"), "{text}");
}

// ----- who wrote the file -----

#[test]
fn a_project_records_who_created_it_and_who_last_saved_it() {
    let t = Temp::new();
    {
        let p = Project::create_as(&t.root(), "n", image(), BTreeMap::new(), app("1.0.0")).unwrap();
        assert_eq!((p.created_by(), p.written_by()), (&app("1.0.0"), &app("1.0.0")));
        p.flush().unwrap();
    }
    // On disk, in the documented shape.
    let manifest = json_of(&t.root().join(MANIFEST));
    assert_eq!(manifest["createdBy"], json!({ "app": "TestApp", "version": "1.0.0" }));
    assert_eq!(manifest["writtenBy"], json!({ "app": "TestApp", "version": "1.0.0" }));
    {
        // Opening and looking changes nothing.
        let mut p = Project::open(&t.root()).unwrap();
        p.set_writer(app("2.0.0"));
        assert_eq!(p.written_by(), &app("1.0.0"), "not changed until the manifest is saved");
        assert_eq!(json_of(&t.root().join(MANIFEST))["writtenBy"]["version"], "1.0.0");
        // Saving the manifest refreshes writtenBy; createdBy stays.
        p.set_name("renamed").unwrap();
        assert_eq!((p.created_by(), p.written_by()), (&app("1.0.0"), &app("2.0.0")));
    }
    let p = Project::open(&t.root()).unwrap();
    assert_eq!((p.created_by(), p.written_by()), (&app("1.0.0"), &app("2.0.0")), "survives a reopen");
    assert_eq!(p.manifest().name, "renamed");
}

#[test]
fn saving_other_files_leaves_written_by_alone() {
    let t = Temp::new();
    drop(make(&t));
    let mut p = Project::open(&t.root()).unwrap();
    p.set_writer(app("3.0.0"));
    p.set_view_settings(ViewSettings { columns: 8, ..Default::default() }).unwrap();
    p.set_bookmarks(vec![]).unwrap();
    assert_eq!(p.written_by(), &app("1.0.0"));
    assert_eq!(json_of(&t.root().join(MANIFEST))["writtenBy"]["version"], "1.0.0");
}

#[test]
fn the_default_writer_is_this_library_until_the_app_says_otherwise() {
    let t = Temp::new();
    // Nothing in this test binary registers a writer.
    assert_eq!(WrittenBy::current(), WrittenBy::new("le-core", env!("CARGO_PKG_VERSION")));
    let p = Project::create(&t.root(), "n", image()).unwrap();
    assert_eq!(p.created_by(), &WrittenBy::current());
    assert_eq!(p.written_by().to_string(), format!("le-core {}", env!("CARGO_PKG_VERSION")));
}

#[test]
fn version_files_and_backups_carry_written_by_too() {
    let t = Temp::new();
    let mut p = make(&t);
    let version = p.versions().versions.last().unwrap().version_id.clone();
    let element = p.manifest().elements[0].element_id.clone();
    let blob = t.root().join(project::blob_file(&version, &element));
    let file = read(&blob);
    let (header, _) = parse_blob(&blob, &file).unwrap();
    assert_eq!(header.written_by, app("1.0.0"));
    assert_eq!(header.schema_version, SCHEMA_VERSION);
    // The writer a project is told about is the one its next files carry.
    p.set_writer(app("1.0.1"));
    p.write(0, 0x20, &[1]).unwrap();
    let second = p.save_version(VersionProps::named("again")).unwrap();
    let blob2 = t.root().join(project::blob_file(&second, &element));
    assert_eq!(parse_blob(&blob2, &read(&blob2)).unwrap().0.written_by, app("1.0.1"));
    // A resize writes `backup.json`.
    p.resize_element(0, Resize { front: 0, back: 16, fill: 0 }).unwrap();
    let backups = t.root().join(project::backup::BACKUPS);
    let dir = fs::read_dir(&backups).unwrap().next().unwrap().unwrap().path();
    let record = json_of(&dir.join(project::backup::BACKUP_RECORD));
    assert_eq!(record["writtenBy"], json!({ "app": "TestApp", "version": "1.0.1" }));
    assert_eq!(record["schemaVersion"], SCHEMA_VERSION);
    assert_eq!(p.written_by(), &app("1.0.1"), "a resize rewrites project.json");
}

// ----- essential files -----

const ESSENTIAL: [&str; 5] = ["project.json", "versions/versions.json", "packs/packs.json", "comments.json", "bookmarks.json"];

#[test]
fn an_essential_file_from_a_newer_build_refuses_the_project_and_is_left_alone() {
    for name in ESSENTIAL.into_iter().chain(["summary.json"]) {
        let t = Temp::new();
        drop(make(&t));
        let path = t.root().join(name);
        set_schema(&path, Some(NEWER));
        let before = read(&path);
        let supported = if name == project::VERSIONS { project::VERSIONS_SCHEMA_VERSION } else { SCHEMA_VERSION };
        newer_message_up_to(&open_err(&t.root()), name, supported);
        let read_only = match Project::open_read_only(&t.root()) {
            Ok(_) => panic!("{name}: opened read-only"),
            Err(e) => e,
        };
        newer_message_up_to(&read_only, name, supported);
        assert_eq!(read(&path), before, "{name} was not touched");
    }
}

/// LlandowEditor 0.0.11 writes a version tree of schema 1.
#[test]
fn a_version_tree_of_schema_1_is_read_and_saved_in_the_current_schema() {
    let t = Temp::new();
    drop(make(&t));
    let path = t.root().join(project::VERSIONS);
    assert_eq!(json_of(&path)["schemaVersion"], project::VERSIONS_SCHEMA_VERSION);
    assert!(json_of(&path).get("workingDrafts").is_none_or(|d| d == &json!([])), "one working copy needs no draft list");
    set_schema(&path, Some(1));
    let before = read(&path);
    let versions = Project::open_read_only(&t.root()).unwrap().versions().versions.clone();
    let mut p = Project::open(&t.root()).unwrap();
    assert_eq!(p.versions().versions, versions);
    assert_eq!(read(&path), before, "opening alone writes nothing");
    let tip = p.versions().working_base_version_id.clone();
    p.write(0, 0, &[0xEE]).unwrap();
    p.save_version(VersionProps::named("Next")).unwrap();
    assert_eq!(json_of(&path)["schemaVersion"], project::VERSIONS_SCHEMA_VERSION);
    assert!(p.versions().versions.iter().any(|v| v.version_id == tip));
    drop(p);
    assert_eq!(Project::open(&t.root()).unwrap().versions().versions.len(), versions.len() + 1);
}

/// Two projects with the version index and the packs as LlandowEditor 0.0.11 wrote them.
#[test]
fn the_projects_of_the_earlier_editor_open() {
    for name in ["schema1.ltproj", "two-elements.ltproj"] {
        let t = Temp::new();
        copy_dir(&PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures").join(name), &t.root());
        assert_eq!(json_of(&t.root().join(project::VERSIONS))["schemaVersion"], 1, "{name}");
        let packs = json_of(&t.root().join(project::PACKS))["packs"].as_array().unwrap().len();
        let p = Project::open(&t.root()).unwrap();
        assert!(p.is_writable() && p.report().refused_files.is_empty());
        assert_eq!(p.pack_list().count(), packs, "{name}");
        p.verify_versions().unwrap();
    }
}

/// Schema 1 has no second working copy: a list in it did not come from an editor.
#[test]
fn a_version_tree_of_schema_1_with_a_draft_list_is_invalid() {
    let t = Temp::new();
    let mut p = make(&t);
    let tip = p.versions().working_base_version_id.clone();
    p.write(0, 0, &[0xEE]).unwrap();
    p.save_version(VersionProps::named("Next")).unwrap();
    p.activate_draft(&tip).unwrap();
    drop(p);
    let path = t.root().join(project::VERSIONS);
    assert!(!json_of(&path)["workingDrafts"].as_array().unwrap().is_empty());
    set_schema(&path, Some(1));
    let e = open_err(&t.root()).to_string();
    assert!(e.contains("multiple working copies require versions schema 2"), "{e}");
}

#[test]
fn an_essential_file_without_a_version_or_with_zero_is_invalid() {
    for name in ESSENTIAL {
        for version in [None, Some(0)] {
            let t = Temp::new();
            drop(make(&t));
            let path = t.root().join(name);
            set_schema(&path, version);
            match open_err(&t.root()) {
                Error::Invalid { path: p, reason } => {
                    assert!(p.ends_with(name), "{p:?}");
                    assert!(reason.contains("schemaVersion"), "{name}: {reason}");
                }
                other => panic!("{name} {version:?}: {other}"),
            }
        }
    }
}

#[test]
fn a_summary_without_a_version_is_derived_again() {
    let t = Temp::new();
    drop(make(&t));
    let path = t.root().join("summary.json");
    set_schema(&path, None);
    drop(Project::open(&t.root()).unwrap());
    assert_eq!(json_of(&path)["schemaVersion"], SCHEMA_VERSION);
}

#[test]
fn reversed_rows_survive_definition_import_project_reopen_and_export() {
    use le_core::ltdef::{self, ElementInfo};
    use le_core::maps::{AxisDir, Dismissed, Pack};

    let spec = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../spec");
    let definition = read(&spec.join("ltdef/examples/reversed-rows.ltdef"));
    let example: Pack = serde_json::from_slice(&read(&spec.join("ltproj/examples/reversed-rows.pack.json"))).unwrap();
    let mut bytes = vec![0; 0x2C];
    bytes[0x10..0x16].copy_from_slice(&[3, 232, 7, 208, 11, 184]);
    bytes[0x20..].copy_from_slice(&[0, 50, 0, 51, 0, 30, 0, 31, 0, 10, 0, 11]);
    let t = Temp::new();
    let mut p = Project::create(&t.root(), "Reversed", bytes.clone()).unwrap();
    let here = ElementInfo::of(p.manifest());
    let mut pack = ltdef::read(&definition, &here, Some(&bytes)).unwrap().imported.pack;
    let mut expected = example;
    expected.maps[0].element_id = here[0].element_id.clone();
    assert_eq!(pack, expected);
    let file = t.root().join(project::pack_file(&pack.pack_id));

    // The pack has a number of its own. The pack list and manifest keep theirs.
    pack.schema_version = 1;
    p.save_pack(pack).unwrap();
    p.set_pack_enabled("reversed", false).unwrap();
    drop(p);
    assert_eq!(json_of(&file)["schemaVersion"], le_core::maps::PACK_SCHEMA_VERSION);
    assert_eq!(json_of(&t.root().join(project::PACKS))["schemaVersion"], 1);
    assert_eq!(json_of(&t.root().join(MANIFEST))["schemaVersion"], 1);
    let mut p = Project::open(&t.root()).unwrap();
    let mut pack = p.pack("reversed").unwrap().clone();
    assert_eq!(pack, expected);
    let image = le_core::Image::new(p.working(0).unwrap().to_vec());
    let map = &pack.maps[0];
    assert_eq!(map.axis_values(AxisDir::Y, &image), [1000., 2000., 3000.]);
    assert_eq!(map.cell_offset(0, 1), 0x2A);
    assert_eq!(map.value_at(&image, 0, 1), Some(11.));
    let export = ltdef::export(p.manifest(), None, &pack, None).unwrap();
    let again = ltdef::read(export.as_bytes(), &here, Some(&bytes)).unwrap();
    assert_eq!(again.imported.pack.maps, pack.maps);

    // A dismissed map keeps its layout and can be restored later.
    pack.dismissed.push(Dismissed { map: pack.maps.remove(0), dismissed_at: pack.created_at.clone() });
    p.save_pack(pack.clone()).unwrap();
    drop(p);
    let mut p = Project::open(&t.root()).unwrap();
    let mut map = pack.dismissed.remove(0).map;
    map.rows_reversed = false;
    pack.maps.push(map);
    p.save_pack(pack).unwrap();
    assert_eq!(json_of(&file)["schemaVersion"], le_core::maps::PACK_SCHEMA_VERSION);
    assert!(json_of(&file)["maps"][0].get("rowsReversed").is_none());
    drop(p);
    assert!(!Project::open_read_only(&t.root()).unwrap().pack("reversed").unwrap().maps[0].rows_reversed);
}

/// LlandowEditor 0.0.11 gives a pack the lowest number that has what its maps use.
#[test]
fn a_pack_of_a_lower_schema_is_read_and_saved_in_the_current_one() {
    let t = Temp::new();
    let mut p = make(&t);
    let pack = le_core::maps::Pack::new("Maps", le_core::maps::Origin::User);
    let file = t.root().join(project::pack_file(&pack.pack_id));
    let id = pack.pack_id.clone();
    p.save_pack(pack).unwrap();
    drop(p);
    assert_eq!(json_of(&file)["schemaVersion"], le_core::maps::PACK_SCHEMA_VERSION);
    for old in 1..le_core::maps::PACK_SCHEMA_VERSION {
        set_schema(&file, Some(u64::from(old)));
        let before = read(&file);
        drop(Project::open_read_only(&t.root()).unwrap());
        let mut p = Project::open(&t.root()).unwrap();
        assert_eq!(read(&file), before, "opening alone writes nothing");
        let mut pack = p.pack(&id).unwrap().clone();
        pack.name = format!("Maps {old}");
        p.save_pack(pack).unwrap();
        assert_eq!(json_of(&file)["schemaVersion"], le_core::maps::PACK_SCHEMA_VERSION);
        assert_eq!(json_of(&file)["name"], format!("Maps {old}"));
    }
}

/// A pack says what it holds: a lower number than that is not from an editor.
#[test]
fn a_pack_with_a_schema_too_low_for_its_maps_refuses_the_project() {
    let t = Temp::new();
    let mut p = make(&t);
    let element = p.manifest().elements[0].element_id.clone();
    let mut pack = le_core::maps::Pack::new("Maps", le_core::maps::Origin::User);
    let mut map = le_core::maps::MapDef::new("Fuel", &element, 0, 2, 2, le_core::DataMode::U8);
    map.rows_reversed = true;
    pack.maps.push(map);
    let (id, file) = (pack.pack_id.clone(), t.root().join(project::pack_file(&pack.pack_id)));
    p.save_pack(pack).unwrap();
    // A pack that is switched off is not passed over either.
    p.set_pack_enabled(&id, false).unwrap();
    drop(p);
    set_schema(&file, Some(1));
    let before = read(&file);
    let e = open_err(&t.root()).to_string();
    assert!(e.contains("rowsReversed requires pack schemaVersion 2"), "{e}");
    assert_eq!(read(&file), before);
    set_schema(&file, Some(2));
    assert!(Project::open(&t.root()).unwrap().pack(&id).unwrap().maps[0].rows_reversed);
}

#[test]
fn a_pack_file_from_a_newer_build_refuses_the_project() {
    let t = Temp::new();
    copy_dir(&PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/schema1.ltproj"), &t.root());
    drop(Project::open(&t.root()).unwrap());
    let pack = fs::read_dir(t.root().join("packs")).unwrap().flatten().map(|e| e.path()).find(|p| !p.ends_with("packs.json")).unwrap();
    set_schema(&pack, Some(NEWER));
    newer_message_up_to(&open_err(&t.root()), pack.file_name().unwrap().to_str().unwrap(), le_core::maps::PACK_SCHEMA_VERSION);
    set_schema(&pack, None);
    assert!(matches!(open_err(&t.root()), Error::Invalid { .. }));
}

#[test]
fn a_journal_from_a_newer_build_refuses_the_project() {
    let t = Temp::new();
    let base = {
        let p = make(&t);
        p.versions().working_base_version_id.clone()
    };
    let path = t.root().join(project::JOURNAL);
    let header = |text: &str| {
        let json = text.replace("BASE", &base);
        fs::write(&path, format!("{json} {}\n", &sha256_hex(json.as_bytes())[..16])).unwrap();
    };
    header(&format!(r#"{{"schemaVersion":{NEWER},"baseVersionId":"BASE"}}"#));
    let e = journal::read(&path).err().unwrap();
    assert_eq!(journal::newer_header(&e), Some(99), "journal::read itself checks it");
    newer_message(&open_err(&t.root()), "journal");
    // A newer header need not have the shape this build knows.
    header(&format!(r#"{{"schemaVersion":{NEWER},"somethingElse":true}}"#));
    newer_message(&open_err(&t.root()), "journal");
    header(r#"{"schemaVersion":0,"baseVersionId":"BASE"}"#);
    assert!(matches!(open_err(&t.root()), Error::Invalid { .. }));
    header(r#"{"baseVersionId":"BASE"}"#);
    assert!(matches!(open_err(&t.root()), Error::Invalid { .. }));
    // The current one reads.
    header(r#"{"schemaVersion":1,"baseVersionId":"BASE"}"#);
    drop(Project::open(&t.root()).unwrap());
}

/// Rewrite the JSON header of a `.ltv` file, keeping its body.
fn edit_blob_header(path: &Path, change: impl FnOnce(&mut Value)) {
    let file = read(path);
    assert_eq!(&file[..8], b"LTVBLOB1");
    let len = u32::from_le_bytes(file[8..12].try_into().unwrap()) as usize;
    let mut header: Value = serde_json::from_slice(&file[12..12 + len]).unwrap();
    change(&mut header);
    let json = serde_json::to_vec(&header).unwrap();
    let mut out = b"LTVBLOB1".to_vec();
    out.extend_from_slice(&(json.len() as u32).to_le_bytes());
    out.extend_from_slice(&json);
    out.extend_from_slice(&file[12 + len..]);
    fs::write(path, out).unwrap();
}

#[test]
fn a_version_file_header_is_checked_on_read() {
    let t = Temp::new();
    drop(make(&t));
    let p = Project::open(&t.root()).unwrap();
    let version = p.versions().versions.last().unwrap().version_id.clone();
    let element = p.manifest().elements[0].element_id.clone();
    let blob = t.root().join(project::blob_file(&version, &element));
    let original = read(&blob);
    assert!(p.rebuild_version(&version, 0).is_ok());
    // Newer: refused as every other newer file, and the file is not touched.
    edit_blob_header(&blob, |h| h["schemaVersion"] = json!(NEWER));
    let newer = read(&blob);
    newer_message(&p.rebuild_version(&version, 0).err().unwrap(), ".ltv");
    newer_message(&p.verify_versions().err().unwrap(), ".ltv");
    assert_eq!(read(&blob), newer);
    // Zero and missing are invalid.
    edit_blob_header(&blob, |h| h["schemaVersion"] = json!(0));
    assert!(matches!(p.rebuild_version(&version, 0), Err(Error::Invalid { .. })));
    edit_blob_header(&blob, |h| {
        h.as_object_mut().unwrap().remove("schemaVersion");
    });
    assert!(matches!(p.rebuild_version(&version, 0), Err(Error::Invalid { .. })));
    // No writtenBy is invalid too: every file this build writes has it.
    fs::write(&blob, &original).unwrap();
    edit_blob_header(&blob, |h| {
        h.as_object_mut().unwrap().remove("writtenBy");
    });
    assert!(matches!(p.rebuild_version(&version, 0), Err(Error::Invalid { .. })));
    fs::write(&blob, &original).unwrap();
    assert!(p.rebuild_version(&version, 0).is_ok());
}

#[test]
fn a_backup_record_from_a_newer_build_refuses_the_project() {
    let t = Temp::new();
    {
        let mut p = make(&t);
        p.resize_element(0, Resize { front: 0, back: 16, fill: 0 }).unwrap();
    }
    let dir = fs::read_dir(t.root().join(project::backup::BACKUPS)).unwrap().next().unwrap().unwrap().path();
    let record = dir.join(project::backup::BACKUP_RECORD);
    drop(Project::open(&t.root()).unwrap());
    set_schema(&record, Some(NEWER));
    let before = read(&record);
    newer_message(&open_err(&t.root()), "backup.json");
    assert_eq!(read(&record), before);
    set_schema(&record, None);
    assert!(matches!(open_err(&t.root()), Error::Invalid { .. }));
}

#[test]
fn a_backup_of_a_kind_this_build_does_not_make_refuses_the_project_only_while_unfinished() {
    let t = Temp::new();
    {
        let mut p = make(&t);
        p.resize_element(0, Resize { front: 0, back: 16, fill: 0 }).unwrap();
    }
    let dir = fs::read_dir(t.root().join(project::backup::BACKUPS)).unwrap().next().unwrap().unwrap().path();
    let record = dir.join(project::backup::BACKUP_RECORD);
    // The conversion of older projects made backups of kind "migration", or of no kind.
    for kind in [Some("migration"), None] {
        let write = |state: &str| {
            let mut v = json_of(&record);
            v["state"] = json!(state);
            match kind {
                Some(k) => v["kind"] = json!(k),
                None => drop(v.as_object_mut().unwrap().remove("kind")),
            }
            fs::write(&record, serde_json::to_vec_pretty(&v).unwrap()).unwrap();
            read(&record)
        };
        for state in ["applying", "restoring", "somethingElse"] {
            let (before, manifest) = (write(state), read(&t.root().join(MANIFEST)));
            let e = open_err(&t.root()).to_string();
            assert!(e.contains("backup.json") && e.contains("cannot be read"), "{e}");
            assert_eq!((read(&record), read(&t.root().join(MANIFEST))), (before, manifest));
        }
        for state in ["done", "rolledBack", "restored"] {
            let before = write(state);
            drop(Project::open(&t.root()).unwrap());
            drop(Project::open_read_only(&t.root()).unwrap());
            assert_eq!(read(&record), before);
        }
    }
}

// ----- optional files -----

/// Write `{"schemaVersion": 99, ...}` as an optional file and return its bytes.
fn put_newer(t: &Temp, name: &str, extra: Value) -> Vec<u8> {
    let path = t.root().join(name);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    let mut v = extra;
    v["schemaVersion"] = json!(NEWER);
    fs::write(&path, serde_json::to_vec_pretty(&v).unwrap()).unwrap();
    read(&path)
}

#[test]
fn view_json_from_a_newer_build_is_neither_overwritten_nor_lost() {
    let t = Temp::new();
    drop(make(&t));
    let before = put_newer(&t, VIEW, json!({ "dataMode": "somethingNew", "columns": 12 }));
    let mut p = Project::open(&t.root()).unwrap();
    assert!(p.view_settings().is_none(), "not read");
    assert_eq!(p.report().newer_files, vec![project::NewerFile { name: VIEW.into(), found: 99 }]);
    let message = p.report().newer_files_message().unwrap();
    assert!(message.contains("view.json (schema 99; this build reads up to 1)"), "{message}");
    // The project works, but the view is not saved over the newer one.
    assert!(p.is_writable());
    newer_message(&p.set_view_settings(ViewSettings { columns: 8, ..Default::default() }).err().unwrap(), "view.json");
    p.write(0, 0, &[9]).unwrap();
    p.save_version(VersionProps::named("still works")).unwrap();
    drop(p);
    assert_eq!(read(&t.root().join(VIEW)), before);
    // Read-only opens report it too.
    let p = Project::open_read_only(&t.root()).unwrap();
    assert_eq!(p.report().newer_files.len(), 1);
}

#[test]
fn an_unreadable_view_is_ignored_and_may_be_replaced() {
    let t = Temp::new();
    drop(make(&t));
    for text in ["not json", r#"{"columns": 12}"#, r#"{"schemaVersion": 0}"#] {
        fs::write(t.root().join(VIEW), text).unwrap();
        let mut p = Project::open(&t.root()).unwrap();
        assert!(p.view_settings().is_none(), "{text}");
        assert!(p.report().newer_files.is_empty(), "not a newer file: {text}");
        p.set_view_settings(ViewSettings { columns: 8, ..Default::default() }).unwrap();
        assert_eq!(json_of(&t.root().join(VIEW))["schemaVersion"], SCHEMA_VERSION);
    }
}

#[test]
fn identity_json_from_a_newer_build_is_neither_overwritten_nor_lost() {
    let t = Temp::new();
    drop(make(&t));
    let before = put_newer(&t, IDENTITY, json!({ "result": { "status": "matched" } }));
    let mut p = Project::open(&t.root()).unwrap();
    assert!(p.identity().is_none(), "not read");
    assert!(p.report().newer_files.iter().any(|f| f.name == IDENTITY && f.found == 99));
    newer_message(&p.set_identity(json!({ "status": "unknown" })).err().unwrap(), IDENTITY);
    assert!(p.is_writable());
    drop(p);
    assert_eq!(read(&t.root().join(IDENTITY)), before);
}

#[test]
fn checksums_json_from_a_newer_build_is_neither_overwritten_nor_lost() {
    let t = Temp::new();
    drop(make(&t));
    let before = put_newer(&t, "checksums.json", json!({ "blocks": [{ "kind": "unknown" }] }));
    let p = Project::open(&t.root()).unwrap();
    assert!(p.report().newer_files.iter().any(|f| f.name == "checksums.json"));
    let e = project::checksums::load(&t.root()).err().unwrap().to_string();
    assert!(e.contains("checksums.json") && e.contains("newer LlandowEditor (schema 99;"), "{e}");
    let e = project::checksums::save(&t.root(), &le_core::checksum::ChecksumsFile::new()).err().unwrap().to_string();
    assert!(e.contains("checksums.json") && e.contains("schema 99"), "{e}");
    assert_eq!(read(&t.root().join("checksums.json")), before);
}

#[test]
fn checksums_json_without_a_version_is_invalid() {
    let t = Temp::new();
    drop(make(&t));
    fs::write(t.root().join("checksums.json"), br#"{"blocks": []}"#).unwrap();
    assert!(project::checksums::load(&t.root()).err().unwrap().to_string().contains("schemaVersion"));
    fs::write(t.root().join("checksums.json"), br#"{"schemaVersion": 0}"#).unwrap();
    assert!(project::checksums::load(&t.root()).is_err());
    fs::write(t.root().join("checksums.json"), br#"{"schemaVersion": 1}"#).unwrap();
    assert!(project::checksums::load(&t.root()).unwrap().blocks.is_empty());
}

#[test]
fn side_files_from_a_newer_build_are_neither_overwritten_nor_lost() {
    let t = Temp::new();
    drop(make(&t));
    let details = put_newer(&t, "version-details.json", json!({ "versions": {} }));
    let receipts = put_newer(&t, "receipts.json", json!({ "receipts": [] }));
    let attachments = put_newer(&t, "attachments/attachments.json", json!({ "attachments": [] }));
    let version_identity = put_newer(&t, VERSION_IDENTITY, json!({ "versions": {} }));
    let mut p = Project::open(&t.root()).unwrap();
    let names: Vec<&str> = p.report().newer_files.iter().map(|f| f.name.as_str()).collect();
    for name in ["version-details.json", "receipts.json", "attachments/attachments.json", VERSION_IDENTITY] {
        assert!(names.contains(&name), "{name} in {names:?}");
    }
    let version = p.versions().versions.last().unwrap().version_id.clone();
    newer_message(&p.version_details().err().unwrap(), "version-details.json");
    newer_message(
        &p.set_version_extras(&version, VersionExtras { output_ps: "150".into(), ..Default::default() }).err().unwrap(),
        "version-details.json",
    );
    newer_message(&p.add_comment(None, "me", "hello").err().unwrap(), "version-details.json");
    newer_message(&p.receipts().err().unwrap(), "receipts.json");
    let attachments_max = project::attachments::ATTACHMENTS_SCHEMA_VERSION;
    newer_message_up_to(&p.attachments().err().unwrap(), "attachments.json", attachments_max);
    let source = t.0.join("log.txt");
    fs::write(&source, b"log").unwrap();
    newer_message_up_to(&p.attach_file(None, &source).err().unwrap(), "attachments.json", attachments_max);
    // The rest of the project is usable.
    assert!(p.is_writable());
    p.write(0, 0, &[7]).unwrap();
    p.save_version(VersionProps::named("works")).unwrap();
    drop(p);
    assert_eq!(read(&t.root().join("version-details.json")), details);
    assert_eq!(read(&t.root().join("receipts.json")), receipts);
    assert_eq!(read(&t.root().join("attachments/attachments.json")), attachments);
    assert_eq!(read(&t.root().join(VERSION_IDENTITY)), version_identity);
}

#[test]
fn a_side_file_without_a_version_is_invalid() {
    let t = Temp::new();
    drop(make(&t));
    for (name, text) in [
        ("version-details.json", r#"{"versions": {}}"#),
        ("receipts.json", r#"{"receipts": []}"#),
        ("attachments/attachments.json", r#"{"attachments": []}"#),
    ] {
        fs::create_dir_all(t.root().join(name).parent().unwrap()).unwrap();
        fs::write(t.root().join(name), text).unwrap();
    }
    let p = Project::open(&t.root()).unwrap();
    for e in [p.version_details().err(), p.receipts().err(), p.attachments().err()] {
        let e = e.expect("refused");
        assert!(matches!(&e, Error::Invalid { reason, .. } if reason.contains("schemaVersion")), "{e}");
    }
    // Zero is no better.
    set_schema(&t.root().join("receipts.json"), Some(0));
    assert!(matches!(p.receipts(), Err(Error::Invalid { .. })));
    // A missing file is simply empty.
    fs::remove_file(t.root().join("receipts.json")).unwrap();
    assert!(p.receipts().unwrap().is_empty());
}

/// Exports recorded before a receipt named its job are not half read.
#[test]
fn a_receipt_without_a_job_refuses_the_list_and_leaves_it_alone() {
    let t = Temp::new();
    let mut p = make(&t);
    let image = p.working(0).unwrap().to_vec();
    let out = t.0.join("out.bin");
    fs::write(&out, &image).unwrap();
    let export = |p: &mut Project| {
        p.record_export(project::receipts::ExportDone {
            file: &out,
            format: "Binary",
            base_address: 0,
            element: 0,
            image: &image,
            confirmed: true,
            user: "t",
            checksum_methods: &[],
        })
    };
    export(&mut p).unwrap();
    export(&mut p).unwrap();
    drop(p);
    let path = t.root().join("receipts.json");
    let mut list = json_of(&path);
    list["receipts"][1].as_object_mut().unwrap().remove("job").expect("every receipt names its job");
    fs::write(&path, serde_json::to_vec_pretty(&list).unwrap()).unwrap();
    let before = read(&path);
    let mut p = Project::open(&t.root()).unwrap();
    let refused = &p.report().refused_files;
    assert_eq!(refused.len(), 1);
    assert_eq!(refused[0].name, "receipts.json");
    assert!(refused[0].reason.contains("job"), "{}", refused[0].reason);
    assert!(p.receipts().is_err() && export(&mut p).is_err());
    assert_eq!(read(&path), before);
}

// ----- stand-alone files and caches -----

#[test]
fn an_index_file_of_another_version_is_ignored() {
    let t = Temp::new();
    let file = t.0.join("index.json");
    let root = t.0.join("projects");
    Index::empty(&root).save(&file).unwrap();
    assert!(Index::load(&file, &root).is_some());
    for version in [0, INDEX_SCHEMA as u64 + 1, NEWER] {
        set_schema(&file, Some(version));
        assert!(Index::load(&file, &root).is_none(), "schema {version} is rebuilt, not read");
    }
    set_schema(&file, None);
    assert!(Index::load(&file, &root).is_none());
}

#[test]
fn a_selection_file_must_have_the_current_version() {
    let text = |version: Option<u64>| {
        let mut v = json!({ "cellWidth": 1, "ranges": [[0, 4]] });
        if let Some(n) = version {
            v["schemaVersion"] = json!(n);
        }
        v.to_string()
    };
    assert_eq!(SavedSelection::parse(&text(Some(SELECTION_VERSION as u64)), 16).unwrap(), vec![0..4]);
    for version in [Some(0), Some(SELECTION_VERSION as u64 + 1), Some(NEWER), None] {
        assert!(SavedSelection::parse(&text(version), 16).is_err(), "{version:?}");
    }
}

#[test]
fn the_other_formats_keep_the_project_schema() {
    assert_eq!(le_core::maps::PACK_SCHEMA_VERSION, 4);
    assert_eq!(project::backup::BACKUP_SCHEMA, SCHEMA_VERSION);
    assert_eq!(ViewSettings::default().schema_version, SCHEMA_VERSION);
    assert_eq!(le_core::checksum::ChecksumsFile::new().schema_version, SCHEMA_VERSION);
}

// ----- the fixtures -----

/// Rewrites `project.json` and the `.ltv` headers of the fixtures and of the
/// published example through the real writers, stamping them `LlandowEditor
/// 0.0.1`. Everything else in them is kept byte for byte. Each file keeps its
/// own line endings. Run it after a format change (see the module docs).
#[test]
#[ignore = "rewrites the fixtures; run it after a format change"]
fn regenerate_fixtures() {
    let crate_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let projects = [
        crate_dir.join("tests/fixtures/schema1.ltproj"),
        crate_dir.join("tests/fixtures/two-elements.ltproj"),
        crate_dir.join("../../spec/ltproj/examples/Example.ltproj"),
    ];
    let by = WrittenBy::new("LlandowEditor", "0.0.1");
    for root in projects {
        let path = root.join(MANIFEST);
        let old = read(&path);
        let crlf = old.windows(2).any(|w| w == b"\r\n");
        let mut value: Value = serde_json::from_slice(&old).unwrap();
        value["schemaVersion"] = json!(SCHEMA_VERSION);
        value["createdBy"] = json!({ "app": by.app, "version": by.version });
        value["writtenBy"] = json!({ "app": by.app, "version": by.version });
        let manifest: Manifest = serde_json::from_value(value).unwrap();
        manifest.validate().unwrap();
        let mut text = String::from_utf8(serde_json::to_vec_pretty(&manifest).unwrap()).unwrap();
        text.push('\n');
        fs::write(&path, if crlf { text.replace('\n', "\r\n") } else { text }).unwrap();
        regenerate_blobs(&root.join("versions"), &by);
        // The fixtures of these tests keep the lower numbers of LlandowEditor 0.0.11.
        if !root.ends_with("Example.ltproj") {
            continue;
        }
        restamp(&root.join(project::VERSIONS), project::VERSIONS_SCHEMA_VERSION);
        for e in fs::read_dir(root.join("packs")).unwrap().flatten().filter(|e| !e.path().ends_with(project::PACKS)) {
            restamp(&e.path(), le_core::maps::PACK_SCHEMA_VERSION);
        }
    }
}

/// Raise the schema number of a file, keeping the rest byte for byte.
fn restamp(path: &Path, schema: u32) {
    let text = String::from_utf8(read(path)).unwrap();
    let old = json_of(path)["schemaVersion"].as_u64().unwrap();
    let new = text.replacen(&format!("\"schemaVersion\": {old}"), &format!("\"schemaVersion\": {schema}"), 1);
    fs::write(path, new).unwrap();
}

fn regenerate_blobs(dir: &Path, by: &WrittenBy) {
    for e in fs::read_dir(dir).unwrap().flatten() {
        let path = e.path();
        if e.file_type().unwrap().is_dir() {
            regenerate_blobs(&path, by);
        } else if path.extension().is_some_and(|x| x == "ltv") {
            let file = read(&path);
            let len = u32::from_le_bytes(file[8..12].try_into().unwrap()) as usize;
            let mut value: Value = serde_json::from_slice(&file[12..12 + len]).unwrap();
            value["writtenBy"] = json!({ "app": by.app, "version": by.version });
            let header: BlobHeader = serde_json::from_value(value).unwrap();
            fs::write(&path, encode_blob(&header, &file[12 + len..])).unwrap();
            assert!(parse_blob(&path, &read(&path)).is_ok());
        }
    }
}
