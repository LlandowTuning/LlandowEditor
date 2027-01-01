use super::*;
use crate::project::resize::Resize;

struct Folder(PathBuf);

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = crate::project::remove_tree(&self.0);
    }
}

/// A project whose working copy sits on the saved version "Stage 1".
fn sample() -> (Folder, Project, String) {
    let root = std::env::temp_dir().join(format!("lt-lock-{}.ltproj", uuid::Uuid::new_v4()));
    let mut p = Project::create(&root, "Test", vec![0; 4096]).unwrap();
    p.write(0, 1, &[1]).unwrap();
    let id = p.save_version(VersionProps::named("Stage 1")).unwrap();
    (Folder(root), p, id)
}

fn refused(result: Result<(), Error>) -> String {
    match result {
        Err(Error::VersionRefused(why)) => why,
        other => panic!("expected a refusal, got {other:?}"),
    }
}

#[test]
fn a_locked_version_is_not_saved_over_deleted_or_resized_until_it_is_unlocked() {
    let (dir, mut p, id) = sample();
    let root = p.root_version_id().to_owned();
    p.lock_version(&id).unwrap();
    // The lock is in the project, not in this instance.
    drop(p);
    let mut p = Project::open(&dir.0).unwrap();
    assert!(p.version(&id).unwrap().is_locked());
    assert_eq!(p.version_protection(&id), Some(Protection::Locked("Stage 1".into())));
    let saved = p.rebuild_version(&id, 0).unwrap();

    // Save over the version.
    p.write(0, 2, &[2]).unwrap();
    assert!(p.overwrite_unavailable().unwrap().contains("finished and locked"));
    assert!(refused(p.overwrite_working_version()).contains("“Stage 1” is finished and locked"));
    assert_eq!(p.rebuild_version(&id, 0).unwrap(), saved);
    // The edits are not lost: they can still become a new version.
    let child = p.save_version(VersionProps::named("Stage 2")).unwrap();
    assert_eq!(p.version(&child).unwrap().parent_id.as_deref(), Some(id.as_str()));

    // Delete it.
    p.switch_working_copy(&root).unwrap();
    assert!(refused(p.delete_version(&id)).contains("Unlock it before deleting it"));
    assert!(p.version(&id).is_some());

    // Change its State in a form. Its name and notes stay free, as the Original's are.
    let state = |text: &str| VersionProps { name: "Stage 1 final".into(), notes: "sent".into(), state: text.into() };
    assert!(refused(p.set_version_properties(&id, state("Tested"))).contains("Unlock it to change its state"));
    assert!(refused(p.set_version_properties(&id, state(""))).contains("Unlock"));
    p.set_version_properties(&id, state(LOCKED_STATE)).unwrap();
    assert_eq!(p.version(&id).unwrap().name, "Stage 1 final");
    assert!(p.version(&id).unwrap().is_locked());

    // A change of size rewrites every version.
    let grow = Resize { front: 0, back: 16, fill: 0xFF };
    assert!(p.resize_preview(0, grow).unwrap_err().to_string().contains("finished and locked"));
    assert!(p.resize_element(0, grow).unwrap_err().to_string().contains("finished and locked"));
    assert_eq!(p.rebuild_version(&id, 0).unwrap(), saved);

    // A copy is free to be worked on.
    let copy = p.duplicate_version(&id).unwrap();
    assert!(!p.version(&copy).unwrap().is_locked());
    p.delete_version(&copy).unwrap();

    // Unlocked, all of it is allowed again.
    p.unlock_version(&id).unwrap();
    assert_eq!(p.version(&id).unwrap().state, "");
    assert_eq!(p.version_protection(&id), None);
    p.delete_version(&child).unwrap();
    p.switch_working_copy(&id).unwrap();
    p.write(0, 3, &[3]).unwrap();
    assert_eq!(p.overwrite_unavailable(), None);
    p.overwrite_working_version().unwrap();
    assert_ne!(p.rebuild_version(&id, 0).unwrap(), saved);
    let report = p.resize_element(0, grow).unwrap();
    // Locked after the resize, the old size is not put back over it either.
    p.lock_version(&id).unwrap();
    assert!(p.restore_resize_backup(&report.backup).unwrap_err().to_string().contains("finished and locked"));
    p.unlock_version(&id).unwrap();
    p.switch_working_copy(&root).unwrap();
    p.delete_version(&id).unwrap();
    assert!(p.version(&id).is_none());
}

#[test]
fn the_lock_is_the_state_text_and_adds_nothing_to_the_file() {
    let (dir, mut p, id) = sample();
    let keys = |root: &Path, id: &str| -> Vec<String> {
        let file: serde_json::Value = serde_json::from_slice(&fs::read(root.join(VERSIONS)).unwrap()).unwrap();
        let version = file["versions"].as_array().unwrap().iter().find(|v| v["versionId"] == id).unwrap().clone();
        assert_eq!(file["schemaVersion"], crate::project::VERSIONS_SCHEMA_VERSION);
        version.as_object().unwrap().keys().cloned().collect()
    };
    let before = keys(&dir.0, &id);
    p.lock_version(&id).unwrap();
    assert_eq!(keys(&dir.0, &id), before);
    assert_eq!(p.version(&id).unwrap().state, "Finished (locked)");
    // Typed by hand in an editor that has no Lock command, it locks as well.
    assert!(is_locked_state("  finished (LOCKED) "));
    assert!(!is_locked_state("Finished"));
    assert!(!is_locked_state(""));
    // The first import and the Original keep their own reasons.
    let root = p.root_version_id().to_owned();
    p.lock_version(&root).unwrap();
    assert_eq!(p.version_protection(&root), Some(Protection::FirstImport));
}
