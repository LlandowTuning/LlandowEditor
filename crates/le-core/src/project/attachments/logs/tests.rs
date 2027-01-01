use super::*;
use crate::project::{MANIFEST, VersionProps, import_project};

struct Folder(PathBuf);

impl Folder {
    fn new() -> Self {
        let path = std::env::temp_dir().join(format!("lt-log-tests-{}", new_id()));
        fs::create_dir(&path).unwrap();
        Self(path)
    }

    fn project(&self) -> Project {
        Project::create(&self.0.join("ECU.ltproj"), "ECU", vec![3; 16]).unwrap()
    }
}
impl Drop for Folder {
    fn drop(&mut self) {
        let _ = crate::project::remove_tree(&self.0);
    }
}

fn info() -> LogInfo {
    LogInfo {
        original_name: "Tuesday run.csv".into(),
        format: "CSV".into(),
        duration_ms: 12000,
        channels: 4,
        start_utc_ms: Some(1234567890100),
    }
}

#[test]
fn native_recording_follows_the_saved_binary_and_survives_portable_copy() {
    let dir = Folder::new();
    let mut p = dir.project();
    let base = p.root_version_id().to_owned();
    let element = p.active_element().element_id.clone();
    let digest = sha256_hex(&[3; 16]);
    let native = b"encoded bytes";
    p.write(0, 1, &[9]).unwrap();
    let original_project = p.root().to_path_buf();
    let log = p.attach_log_checked(&base, &element, &digest, info(), native).unwrap();
    assert!(log.is_project_log());
    assert_eq!(log.log.as_ref().unwrap().info, info());
    assert_eq!(log.file_name, "Tuesday run.ltlog");
    assert_eq!(log.version_id.as_deref(), Some(base.as_str()));
    let path = verified_log_path(p.root(), &log).unwrap();
    assert_eq!(fs::read(&path).unwrap(), native);
    assert_eq!(fs::read_dir(path.parent().unwrap()).unwrap().count(), 1);
    assert_eq!(p.working(0).unwrap()[1], 9);
    assert_eq!(p.attach_log_checked(&base, &element, &digest, info(), native).unwrap(), log);
    assert_eq!(read_attachments(p.root()), std::slice::from_ref(&log));
    let mut viewer = Project::open_read_only(p.root()).unwrap();
    assert!(matches!(viewer.attach_log_checked(&base, &element, &digest, info(), native), Err(Error::ReadOnly(_))));
    assert!(matches!(viewer.reassign_log_checked(&log, &base, &element, &digest), Err(Error::ReadOnly(_))));
    assert_eq!(viewer.read_log(&log).unwrap(), native);
    drop(viewer);
    drop(p);
    let copy = import_project(&original_project, &dir.0.join("Library")).unwrap();
    assert_ne!(copy, original_project);
    let mut p = Project::open(&copy).unwrap();
    assert_eq!(p.read_log(&log).unwrap(), native);
    let copied = p.verified_log_path(&log).unwrap();
    assert_ne!(copied, path);
    assert!(copied.starts_with(&copy));
    p.remove_attachment(&log.attachment_id).unwrap();
    assert!(p.read_log(&log).is_err());
    assert!(!copied.exists());
    assert!(path.exists());
}

#[test]
fn stale_binary_needs_explicit_reassignment_and_its_log_blocks_deletion() {
    let dir = Folder::new();
    let mut p = dir.project();
    let base = p.root_version_id().to_owned();
    let element = p.active_element().element_id.clone();
    p.write(0, 0, &[9]).unwrap();
    let id = p.save_version(VersionProps::named("Tuesday")).unwrap();
    let tested = sha256_hex(&p.rebuild_version(&id, 0).unwrap());
    let original = sha256_hex(&[3; 16]);
    let log = p.attach_log_checked(&id, &element, &tested, info(), b"run").unwrap();
    p.write(0, 1, &[9]).unwrap();
    assert!(p.verified_log_path(&log).is_ok());
    p.overwrite_working_version().unwrap();
    assert!(p.verified_log_path(&log).is_err());
    assert_eq!(p.read_log(&log).unwrap(), b"run");
    assert!(p.attach_log_checked(&id, &element, &tested, info(), b"other").is_err());
    assert!(p.reassign_log_checked(&log, &base, &element, &tested).is_err());
    p.save_version(VersionProps::named("Wednesday")).unwrap();
    assert!(p.delete_version(&id).unwrap_err().to_string().contains("project logs"));
    let current = p.reassign_log_checked(&log, &base, &element, &original).unwrap();
    assert!(p.verified_log_path(&log).is_err());
    assert!(p.reassign_log_checked(&log, &base, &element, &original).is_err());
    assert_eq!(log.attachment_id, current.attachment_id);
    assert_eq!(p.verify_log_target(&current).unwrap(), 0);
    assert_eq!(p.read_log(&current).unwrap(), b"run");
    p.delete_version(&id).unwrap();
    assert_eq!(p.attachments().unwrap(), [current]);
}

#[test]
fn changed_files_and_invalid_associations_are_refused() {
    let dir = Folder::new();
    let mut p = dir.project();
    let base = p.root_version_id().to_owned();
    let element = p.active_element().element_id.clone();
    let digest = sha256_hex(&[3; 16]);
    let bad = LogInfo { original_name: "../escape.csv".into(), ..info() };
    assert!(p.attach_log_checked(&base, &element, &digest, bad, b"sample").is_err());
    assert!(p.attach_log_checked(&base, "unknown", &digest, info(), b"sample").is_err());
    assert!(p.attach_log_checked("unknown", &element, &digest, info(), b"sample").is_err());
    assert!(p.attach_log_checked(&base, &element, &digest, info(), b"").is_err());
    assert!(p.attachments().unwrap().is_empty());
    let log = p.attach_log_checked(&base, &element, &digest, info(), b"sample").unwrap();
    let path = p.verified_log_path(&log).unwrap();
    let mut fake = log.clone();
    fake.log.as_mut().unwrap().element_id = "../".into();
    assert!(fake.check().is_err());
    fake.log = None;
    assert!(fake.check().is_err());
    fs::write(path, b"change").unwrap();
    assert!(p.read_log(&log).is_err());
    assert!(p.verified_log_path(&log).is_err());
    assert!(p.reassign_log_checked(&log, &base, &element, &digest).is_err());
    assert!(p.attach_log_checked(&base, &element, &digest, info(), b"sample").is_err());
    assert_eq!(p.attachments().unwrap(), [log]);
}

#[test]
fn duplicate_detection_scopes_the_recording_to_its_tested_memory() {
    let dir = Folder::new();
    let mut p = dir.project();
    let root = p.root().to_owned();
    let base = p.root_version_id().to_owned();
    let first = p.active_element().element_id.clone();
    let mut second = p.active_element().clone();
    second.element_id = new_id();
    second.regions[0].region_id = new_id();
    second.name = "EEPROM".into();
    let id = second.element_id.clone();
    second.sha256 = sha256_hex(&[5; 16]);
    let mut hash = p.versions.versions[0].elements[&first].clone();
    hash.sha256 = second.sha256.clone();
    p.versions.versions[0].elements.insert(id.clone(), hash);
    fs::write(root.join("elements").join(format!("{id}.bin")), [5; 16]).unwrap();
    p.manifest.elements.push(second);
    p.write_json(MANIFEST, &p.manifest.clone()).unwrap();
    p.write_json(VERSIONS, &p.versions.clone()).unwrap();
    drop(p);
    let mut p = Project::open(&root).unwrap();
    let digest = sha256_hex(&[5; 16]);
    let a = p.attach_log_checked(&base, &first, &sha256_hex(&[3; 16]), info(), b"sample").unwrap();
    let b = p.attach_log_checked(&base, &id, &digest, info(), b"sample").unwrap();
    assert_eq!(p.verify_log_target(&a).unwrap(), 0);
    assert_eq!(p.verify_log_target(&b).unwrap(), 1);
    assert!(p.reassign_log_checked(&a, &base, &id, &digest).is_err());
    assert_eq!(p.attachments().unwrap(), [a, b]);
}

#[test]
fn the_list_is_written_in_one_schema() {
    let dir = Folder::new();
    let mut p = dir.project();
    let root = p.root().to_owned();
    let index = root.join(ATTACHMENTS);
    let read = |path: &Path| serde_json::from_slice::<serde_json::Value>(&fs::read(path).unwrap()).unwrap();
    let note = dir.0.join("note.txt");
    fs::write(&note, "notes").unwrap();
    p.attach_file(None, &note).unwrap();
    assert_eq!(read(&index)["schemaVersion"], ATTACHMENTS_SCHEMA_VERSION);
    let base = p.root_version_id().to_owned();
    let element = p.active_element().element_id.clone();
    let digest = sha256_hex(&[3; 16]);
    let a = p.attach_log_checked(&base, &element, &digest, info(), b"first").unwrap();
    let b = p.attach_log_checked(&base, &element, &digest, info(), b"second").unwrap();
    assert_eq!(read(&root.join(MANIFEST))["schemaVersion"], crate::project::SCHEMA_VERSION);
    assert_eq!(read(&index)["schemaVersion"], ATTACHMENTS_SCHEMA_VERSION);
    assert_eq!(crate::project::schema::newer_on_disk(&index), None);
    assert!(crate::project::schema::refuse_if_newer(&index).is_ok());
    drop(p);
    let mut p = Project::open(&root).unwrap();
    assert!(p.report().newer_files.is_empty());
    assert!(p.report().refused_files.is_empty());
    p.attach_file(None, &note).unwrap();
    p.remove_attachment(&a.attachment_id).unwrap();
    assert_eq!(read(&index)["schemaVersion"], ATTACHMENTS_SCHEMA_VERSION);
    assert_eq!(p.read_log(&b).unwrap(), b"second");
    p.remove_attachment(&b.attachment_id).unwrap();
    assert_eq!(read(&index)["schemaVersion"], ATTACHMENTS_SCHEMA_VERSION);
    assert_eq!(p.attachments().unwrap().len(), 2);
}

/// LlandowEditor 0.0.11 writes versions, packs and an ordinary list in schema 1.
/// Everything that rewrites the list must work in such a project.
#[test]
fn a_schema_1_list_can_be_changed_in_every_way_and_is_saved_in_the_current_schema() {
    let dir = Folder::new();
    let mut p = dir.project();
    let root = p.root().to_owned();
    let index = root.join(ATTACHMENTS);
    let read = |path: &Path| serde_json::from_slice::<serde_json::Value>(&fs::read(path).unwrap()).unwrap();
    let note = dir.0.join("note.txt");
    fs::write(&note, "notes").unwrap();
    let base = p.root_version_id().to_owned();
    p.write(0, 1, &[9]).unwrap();
    let old = p.save_version(crate::project::VersionProps::named("Old")).unwrap();
    p.attach_file(Some(&old), &note).unwrap();
    p.switch_working_copy(&base).unwrap();
    drop(p);
    let as_before = || {
        for name in [crate::project::VERSIONS, ATTACHMENTS] {
            let mut v = read(&root.join(name));
            v["schemaVersion"] = serde_json::json!(1);
            fs::write(root.join(name), serde_json::to_vec_pretty(&v).unwrap()).unwrap();
        }
    };
    as_before();
    let mut p = Project::open(&root).unwrap();
    assert!(p.report().refused_files.is_empty());
    assert_eq!(p.attachments().unwrap().len(), 1);
    p.delete_version(&old).unwrap();
    assert_eq!(read(&root.join(crate::project::VERSIONS))["schemaVersion"], crate::project::VERSIONS_SCHEMA_VERSION);
    assert_eq!(read(&index)["schemaVersion"], 1, "deleting a version only reads the list");
    let linked = p.attach_file(None, &note).unwrap();
    assert_eq!(read(&index)["schemaVersion"], ATTACHMENTS_SCHEMA_VERSION);
    drop(p);
    as_before();
    let mut p = Project::open(&root).unwrap();
    p.remove_attachment(&linked.attachment_id).unwrap();
    assert_eq!(read(&index)["schemaVersion"], ATTACHMENTS_SCHEMA_VERSION);
}

#[test]
fn a_schema_1_list_with_a_recording_is_refused_and_left_alone() {
    let dir = Folder::new();
    let mut p = dir.project();
    let root = p.root().to_owned();
    let index = root.join(ATTACHMENTS);
    let base = p.root_version_id().to_owned();
    let element = p.active_element().element_id.clone();
    p.attach_log_checked(&base, &element, &sha256_hex(&[3; 16]), info(), b"first").unwrap();
    drop(p);
    let mut list: serde_json::Value = serde_json::from_slice(&fs::read(&index).unwrap()).unwrap();
    list["schemaVersion"] = serde_json::json!(1);
    let list = serde_json::to_vec(&list).unwrap();
    fs::write(&index, &list).unwrap();
    let p = Project::open(&root).unwrap();
    assert_eq!(p.report().refused_files.len(), 1);
    assert!(p.attachments().unwrap_err().to_string().contains("requires attachment schema 2"));
    assert_eq!(fs::read(&index).unwrap(), list);
}
