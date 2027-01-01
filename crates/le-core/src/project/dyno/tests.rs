use super::*;
use crate::project::{VersionProps, import_project, new_id, remove_tree, sha256_hex};
use serde_json::{Value, json};
use std::{fs, path::PathBuf};

struct Folder(PathBuf);
impl Folder {
    fn new() -> Self {
        let path = std::env::temp_dir().join(format!("le-dyno-{}", new_id()));
        fs::create_dir(&path).unwrap();
        Self(path)
    }
    fn project(&self) -> Project {
        Project::create(&self.0.join("Dyno.ltproj"), "Dyno", vec![3; 16]).unwrap()
    }
}
impl Drop for Folder {
    fn drop(&mut self) {
        let _ = remove_tree(&self.0);
    }
}

fn run() -> RunRef {
    RunRef {
        id: Uuid::new_v4().to_string(),
        name: "Pull A".into(),
        started_utc_ms: 1_730_123_456_000,
        fingerprint: sha256_hex(b"recorded acquisition"),
    }
}

#[test]
fn portable_references_do_not_copy_data_or_modify_working_bytes() {
    let folder = Folder::new();
    let mut p = folder.project();
    let root = p.root().to_owned();
    let original = p.root_version_id().to_owned();
    let el = p.active_element().element_id.clone();
    let hash = sha256_hex(&[3; 16]);
    p.write(0, 0, &[8]).unwrap();
    assert!(p.dyno_links().unwrap().is_empty());
    assert!(!root.join(FILE).exists());
    let run = run();
    let item = p.link_dyno_run(run.clone(), &original, &el, &hash).unwrap();
    assert!(p.attachments().unwrap().is_empty());
    assert_eq!(p.working(0).unwrap()[0], 8);
    assert_eq!(read_links(&root).unwrap(), std::slice::from_ref(&item));
    let mut renamed = run;
    renamed.name = "Revised label".into();
    renamed.id = renamed.id.to_uppercase();
    assert!(item.run.matches(&renamed));
    assert_eq!(p.link_dyno_run(renamed, &original, &el, &hash).unwrap(), item);
    assert_eq!(p.dyno_links().unwrap(), std::slice::from_ref(&item));
    let mut viewer = Project::open_read_only(&root).unwrap();
    assert_eq!(viewer.verify_dyno_target(&item).unwrap(), 0);
    assert!(matches!(viewer.unlink_dyno_run(&item), Err(Error::ReadOnly(_))));
    assert!(matches!(viewer.link_dyno_run(item.run.clone(), &original, &el, &hash), Err(Error::ReadOnly(_))));
    assert!(matches!(viewer.reassign_dyno_run(&item, &original, &el, &hash), Err(Error::ReadOnly(_))));
    drop(viewer);
    drop(p);
    let copy = import_project(&root, &folder.0.join("library")).unwrap();
    let mut p = Project::open(&copy).unwrap();
    assert_eq!(p.verify_dyno_target(&item).unwrap(), 0);
    p.unlink_dyno_run(&item).unwrap();
    assert!(read_links(&copy).unwrap().is_empty());
    assert_eq!(read_links(&root).unwrap(), [item]);
}

#[test]
fn changed_images_and_other_acquisitions_require_review() {
    let folder = Folder::new();
    let mut p = folder.project();
    let original = p.root_version_id().to_owned();
    let el = p.active_element().element_id.clone();
    let hash = sha256_hex(&[3; 16]);
    p.write(0, 1, &[4]).unwrap();
    let tuned = p.save_version(VersionProps::named("Tuned")).unwrap();
    let tested = sha256_hex(&p.rebuild_version(&tuned, 0).unwrap());
    let run = run();
    assert!(p.link_dyno_run(run.clone(), &tuned, &el, &hash).is_err());
    assert!(p.link_dyno_run(run.clone(), &tuned, "unknown", &tested).is_err());
    let old = p.link_dyno_run(run.clone(), &tuned, &el, &tested).unwrap();
    assert!(p.link_dyno_run(run.clone(), &original, &el, &hash).is_err());
    let mut other = run.clone();
    other.fingerprint = sha256_hex(b"replacement");
    assert!(!run.matches(&other));
    assert!(p.link_dyno_run(other, &tuned, &el, &tested).is_err());
    let mut altered = run.clone();
    altered.started_utc_ms += 1;
    assert!(!run.matches(&altered));
    assert!(p.link_dyno_run(altered, &tuned, &el, &tested).is_err());
    p.write(0, 2, &[5]).unwrap();
    assert!(p.verify_dyno_target(&old).is_ok());
    p.overwrite_working_version().unwrap();
    assert!(p.verify_dyno_target(&old).is_err());
    assert_eq!(p.dyno_links().unwrap(), std::slice::from_ref(&old));
    p.save_version(VersionProps::named("Next")).unwrap();
    assert!(p.delete_version(&tuned).unwrap_err().to_string().contains("unlink power runs"));
    let new = p.reassign_dyno_run(&old, &original, &el, &hash).unwrap();
    assert_eq!(new.run, old.run);
    assert!(p.verify_dyno_target(&new).is_ok());
    assert!(p.verify_dyno_target(&old).is_err());
    assert!(p.unlink_dyno_run(&old).is_err());
    assert!(p.reassign_dyno_run(&old, &original, &el, &hash).is_err());
    p.delete_version(&tuned).unwrap();
    p.unlink_dyno_run(&new).unwrap();
    assert!(p.unlink_dyno_run(&new).is_err());
}

#[test]
fn invalid_foreign_newer_or_replaced_indexes_are_never_overwritten() {
    let dir = Folder::new();
    let mut p = dir.project();
    let root = p.root().to_owned();
    let path = root.join(FILE);
    let base = p.root_version_id().to_owned();
    let el = p.active_element().element_id.clone();
    let hash = sha256_hex(&[3; 16]);
    for invalid in [
        RunRef { id: "../path".into(), ..run() },
        RunRef { id: Uuid::nil().to_string(), ..run() },
        RunRef { name: "\r".into(), ..run() },
        RunRef { fingerprint: "x".into(), ..run() },
    ] {
        assert!(p.link_dyno_run(invalid, &base, &el, &hash).is_err());
        assert!(!path.exists());
    }
    let link = p.link_dyno_run(run(), &base, &el, &hash).unwrap();
    let bytes = fs::read(&path).unwrap();
    let mut external = bytes.clone();
    external.push(b'\n');
    fs::write(&path, &external).unwrap();
    assert!(matches!(p.unlink_dyno_run(&link), Err(Error::ExternalChange(_))));
    assert!(p.verify_dyno_target(&link).is_err());
    assert_eq!(fs::read(&path).unwrap(), external);
    drop(p);
    let mut data = serde_json::from_slice::<Value>(&bytes).unwrap();
    let mut duplicate = link.clone();
    duplicate.run.id = duplicate.run.id.to_uppercase();
    data["links"].as_array_mut().unwrap().push(json!(duplicate));
    let bad = serde_json::to_vec(&data).unwrap();
    fs::write(&path, &bad).unwrap();
    assert!(read_links(&root).is_err());
    {
        let mut p = Project::open(&root).unwrap();
        assert!(p.report().refused_files.iter().any(|f| f.name == FILE));
        assert!(p.link_dyno_run(run(), &base, &el, &hash).is_err());
        assert_eq!(fs::read(&path).unwrap(), bad);
    }
    data = serde_json::from_slice(&bytes).unwrap();
    data["schemaVersion"] = json!(SCHEMA_VERSION + 1);
    fs::write(&path, serde_json::to_vec(&data).unwrap()).unwrap();
    {
        let mut p = Project::open(&root).unwrap();
        assert!(p.report().newer_files.iter().any(|f| f.name == FILE));
        assert!(matches!(p.unlink_dyno_run(&link), Err(Error::NewerSchema { .. })));
    }
    let mut foreign = Project::create(&dir.0.join("Other.ltproj"), "Other", vec![3; 16]).unwrap();
    fs::write(foreign.root().join(FILE), &bytes).unwrap();
    assert!(read_links(foreign.root()).is_err());
    assert!(foreign.dyno_links().is_err());
    assert!(foreign.unlink_dyno_run(&link).is_err());
}

#[test]
fn matching_primary_bytes_never_replace_the_selected_memory() {
    use crate::project::{MANIFEST, VERSIONS};
    let folder = Folder::new();
    let mut p = folder.project();
    let root = p.root().to_owned();
    let base = p.root_version_id().to_owned();
    let primary = p.active_element().element_id.clone();
    let mut second = p.active_element().clone();
    let second_id = new_id();
    second.element_id = second_id.clone();
    second.regions[0].region_id = new_id();
    second.name = "EEPROM".into();
    second.sha256 = sha256_hex(&[5; 16]);
    let mut descriptor = p.versions.versions[0].elements[&primary].clone();
    descriptor.sha256 = second.sha256.clone();
    p.versions.versions[0].elements.insert(second_id.clone(), descriptor);
    fs::write(root.join("elements").join(format!("{second_id}.bin")), [5; 16]).unwrap();
    p.manifest.elements.push(second);
    p.write_json(MANIFEST, &p.manifest.clone()).unwrap();
    p.write_json(VERSIONS, &p.versions.clone()).unwrap();
    drop(p);

    let mut p = Project::open(&root).unwrap();
    let id = run();
    let primary_hash = sha256_hex(&[3; 16]);
    let tested = sha256_hex(&[5; 16]);
    assert!(p.link_dyno_run(id.clone(), &base, &second_id, &primary_hash).is_err());
    let link = p.link_dyno_run(id.clone(), &base, &second_id, &tested).unwrap();
    assert_eq!(p.verify_dyno_target(&link).unwrap(), 1);
    assert!(p.link_dyno_run(id, &base, &primary, &primary_hash).is_err());
    let moved = p.reassign_dyno_run(&link, &base, &primary, &primary_hash).unwrap();
    assert_eq!(p.verify_dyno_target(&moved).unwrap(), 0);
    assert!(p.verify_dyno_target(&link).is_err());
}
