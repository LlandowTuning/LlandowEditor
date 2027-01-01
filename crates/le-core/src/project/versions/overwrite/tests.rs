use super::*;
use std::cell::Cell;
use std::panic::{AssertUnwindSafe, catch_unwind};

thread_local! {
    static FAULT: Cell<Option<(&'static str,bool)>> = const { Cell::new(None) };
}

pub(super) fn interrupt(step: &str) -> Result<(), Error> {
    if let Some((target, crash)) = FAULT.get()
        && target == step
    {
        FAULT.set(None);
        if crash {
            panic!("simulated crash at {step}");
        }
        return Err(Error::VersionRefused("simulated write failure".into()));
    }
    Ok(())
}

struct Folder(PathBuf);

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = crate::project::remove_tree(&self.0);
    }
}

fn sample() -> (Folder, Project, String) {
    let root = std::env::temp_dir().join(format!("lt-overwrite-{}.ltproj", uuid::Uuid::new_v4()));
    let mut p = Project::create(&root, "Test", vec![0; 4096]).unwrap();
    p.write(0, 1, &[1]).unwrap();
    let id = p.save_version(VersionProps::named("Stage 1")).unwrap();
    let identity =
        serde_json::json!({"schemaVersion":1,"versions":{&id:{"result":"old"},p.root_version_id():{"result":"original"}},"other":7});
    fs::write(root.join(VERSION_IDENTITY), identity.to_string()).unwrap();
    (Folder(root), p, id)
}

fn identity(root: &Path) -> serde_json::Value {
    serde_json::from_slice(&fs::read(root.join(VERSION_IDENTITY)).unwrap()).unwrap()
}

#[test]
fn keeps_children_older_versions_and_dirty_sibling_drafts_byte_exact() {
    let (dir, mut p, id) = sample();
    let original = p.root_version_id().to_owned();
    p.write(0, 2, &[2]).unwrap();
    let child = p.save_version(VersionProps::named("Child")).unwrap();
    p.write(0, 3, &[3]).unwrap();
    let grandchild = p.save_version(VersionProps::named("Grandchild")).unwrap();
    p.write(0, 4, &[4]).unwrap();
    p.activate_draft(&child).unwrap();
    p.write(0, 5, &[5]).unwrap();
    p.activate_draft(&id).unwrap();
    let eid = p.manifest().elements[0].element_id.clone();
    let child_path = dir.0.join(blob_file(&child, &eid));
    assert_eq!(read_blob_header(&dir.0, &child_path).unwrap().base_version_id.as_ref(), Some(&id));
    let cache = dir.0.join(cache_file(&id, &eid));
    fs::create_dir_all(cache.parent().unwrap()).unwrap();
    fs::write(&cache, p.working(0).unwrap()).unwrap();
    let journal = p.journal_path();
    let old_versions = p.versions().clone();
    assert!(p.overwrite_unavailable().is_none());
    p.write(0, 1, &[9]).unwrap();
    let seq = p.submitted();
    p.overwrite_working_version().unwrap();
    assert!(!p.has_unsaved_edits() && !p.has_working_changes());
    assert_eq!(p.acknowledged(), seq);
    assert_eq!(p.versions().working_base_version_id, id);
    assert_eq!(p.journal_path(), journal);
    assert_eq!(p.versions().versions.len(), old_versions.versions.len());
    assert_eq!(&p.working_base(0).unwrap()[1..6], &[9, 0, 0, 0, 0]);
    assert_eq!(p.verify_versions().unwrap(), 4);
    assert!(!cache.exists());
    let answers = identity(&dir.0);
    assert!(answers["versions"].get(&id).is_none());
    assert_eq!(answers["versions"][&original]["result"], "original");
    assert_eq!(answers["other"], 7);
    for key in [&original, &child, &grandchild] {
        assert_eq!(p.version(key), old_versions.version(key));
    }
    assert_eq!(p.rebuild_version(&child, 0).unwrap()[1..4], [1, 2, 0]);
    assert_eq!(p.rebuild_version(&grandchild, 0).unwrap()[1..4], [1, 2, 3]);
    p.activate_draft(&child).unwrap();
    assert_eq!(p.working(0).unwrap()[1..6], [1, 2, 0, 0, 5]);
    assert_eq!(p.version_bytes(&id, 0).unwrap()[1], 9);
    p.activate_draft(&id).unwrap();
    p.write(0, 1, &[8]).unwrap();
    p.overwrite_working_version().unwrap();
    p.write(0, 6, &[6]).unwrap();
    drop(p);
    let mut p = Project::open(&dir.0).unwrap();
    assert_eq!(p.working_base(0).unwrap()[1], 8);
    assert_eq!(p.working(0).unwrap()[6], 6);
    p.activate_draft(&grandchild).unwrap();
    assert_eq!(p.working(0).unwrap()[1..6], [1, 2, 3, 4, 0]);
    p.activate_draft(&child).unwrap();
    assert_eq!(p.working(0).unwrap()[1..6], [1, 2, 0, 0, 5]);
}

#[test]
fn refuses_protected_original_first_import_reader_and_newer_identity() {
    let (dir, mut p, id) = sample();
    let original = p.root_version_id().to_owned();
    let mut reader = Project::open(&dir.0).unwrap();
    assert!(reader.overwrite_unavailable().is_some());
    assert!(matches!(reader.overwrite_working_version(), Err(Error::ReadOnly(_))));
    drop(reader);
    p.set_original(&id).unwrap();
    p.write(0, 1, &[9]).unwrap();
    assert!(p.overwrite_unavailable().is_some());
    assert!(matches!(p.overwrite_working_version(), Err(Error::VersionRefused(_))));
    p.activate_draft(&original).unwrap();
    p.write(0, 1, &[8]).unwrap();
    assert!(p.overwrite_unavailable().is_some());
    assert!(matches!(p.overwrite_working_version(), Err(Error::VersionRefused(_))));
    p.set_original(&original).unwrap();
    p.activate_draft(&id).unwrap();
    let path = dir.0.join(VERSION_IDENTITY);
    let newer = br#"{"schemaVersion":99,"versions":{}}"#;
    fs::write(&path, newer).unwrap();
    assert!(matches!(p.overwrite_working_version(), Err(Error::NewerSchema { .. })));
    assert_eq!(fs::read(&path).unwrap(), newer);
    assert_eq!(p.working(0).unwrap()[1], 9);
    assert_eq!(p.working_base(0).unwrap()[1], 1);
    assert_eq!(p.first_import(0).unwrap()[1], 0);
}

#[test]
fn failed_publication_keeps_the_open_writer_and_unsaved_edits_retryable() {
    let (dir, mut p, id) = sample();
    for point in ["withdrawn", "blob", "identity", "moved", "journal"] {
        p.write(0, 1, &[2]).unwrap();
        FAULT.set(Some((point, false)));
        assert!(p.overwrite_working_version().is_err());
        assert!(FAULT.get().is_none() && p.is_writable());
        assert_eq!(identity(&dir.0)["versions"][&id]["result"], "old");
        p.write(0, 1, &[3]).unwrap();
        p.flush().unwrap();
        let reader = Project::open_read_only(&dir.0).unwrap();
        assert_eq!(reader.working(0).unwrap()[1], 3);
        assert_eq!(reader.working_base(0).unwrap()[1], 1);
    }
    p.overwrite_working_version().unwrap();
    assert_eq!(p.rebuild_version(&id, 0).unwrap()[1], 3);
}

#[test]
fn failed_discard_and_switch_keeps_the_dirty_writer_and_can_be_retried() {
    let (dir, mut p, id) = sample();
    let original = p.root_version_id().to_owned();
    p.write(0, 1, &[7]).unwrap();
    p.flush().unwrap();
    let index = fs::read(dir.0.join(VERSIONS)).unwrap();
    let journal = fs::read(p.journal_path()).unwrap();
    FAULT.set(Some(("journal", false)));
    assert!(p.discard_and_switch_working_copy(&original).is_err());
    assert!(FAULT.get().is_none());
    assert_eq!(p.versions().working_base_version_id, id);
    assert!(p.has_working_changes() && p.is_writable());
    assert_eq!(p.working(0).unwrap()[1], 7);
    assert_eq!(fs::read(dir.0.join(VERSIONS)).unwrap(), index);
    assert_eq!(fs::read(p.journal_path()).unwrap(), journal);

    // A subsequent edit must reach the restored journal, including on reopen.
    let seq = p.write(0, 2, &[8]).unwrap();
    p.flush().unwrap();
    let reader = Project::open_read_only(&dir.0).unwrap();
    assert_eq!(reader.working(0).unwrap()[1..3], [7, 8]);
    drop(reader);
    p.discard_and_switch_working_copy(&original).unwrap();
    assert_eq!(p.versions().working_base_version_id, original);
    assert_eq!(p.acknowledged(), seq);
    assert!(!p.has_working_changes() && !p.has_unsaved_edits());
    assert_eq!(p.working(0).unwrap()[1..3], [0, 0]);
    assert_eq!(p.rebuild_version(&id, 0).unwrap()[1..3], [1, 0]);
    assert_eq!(identity(&dir.0)["versions"][&id]["result"], "old");
}

#[test]
fn interrupted_discard_from_original_recovers_until_the_index_is_published() {
    let (dir, mut p, target) = sample();
    let original = p.root_version_id().to_owned();
    p.switch_working_copy(&original).unwrap();
    assert!(!dir.0.join("versions").join(&original).exists());
    p.write(0, 1, &[7]).unwrap();
    for point in ["withdrawn", "moved", "journal", "published"] {
        FAULT.set(Some((point, true)));
        assert!(catch_unwind(AssertUnwindSafe(|| p.discard_and_switch_working_copy(&target))).is_err(), "{point}");
        assert!(FAULT.get().is_none());
        drop(p);
        p = Project::open(&dir.0).unwrap();
        if point == "published" {
            assert_eq!(p.versions().working_base_version_id, target);
            assert_eq!(p.working(0).unwrap()[1], 1);
            assert!(!p.has_unsaved_edits() && !p.has_working_changes());
        } else {
            assert_eq!(p.versions().working_base_version_id, original, "{point}");
            assert_eq!(p.working_base(0).unwrap()[1], 0);
            assert_eq!(p.working(0).unwrap()[1], 7);
            assert!(p.has_working_changes() && p.is_writable());
        }
    }
    assert!(!dir.0.join(OLD).exists() && !dir.0.join(PLAN).exists());
    assert_eq!(p.verify_versions().unwrap(), 2);
}

#[test]
fn discard_and_switch_preserves_a_dirty_sibling_across_recovery_and_retry() {
    let (dir, mut p, target) = sample();
    let original = p.root_version_id().to_owned();
    p.write(0, 2, &[2]).unwrap();
    let sibling = p.save_version(VersionProps::named("Sibling")).unwrap();
    p.write(0, 3, &[9]).unwrap();
    p.flush().unwrap();
    let sibling_path = p.journal_path();
    let sibling_bytes = fs::read(&sibling_path).unwrap();
    p.activate_draft(&original).unwrap();
    p.write(0, 1, &[7]).unwrap();
    assert!(p.discard_and_switch_working_copy(&sibling).is_err());
    assert_eq!(p.working(0).unwrap()[1], 7);

    // The active draft can differ from the one the previous index selected.
    FAULT.set(Some(("journal", true)));
    assert!(catch_unwind(AssertUnwindSafe(|| p.discard_and_switch_working_copy(&target))).is_err());
    assert!(FAULT.get().is_none());
    drop(p);
    let mut p = Project::open(&dir.0).unwrap();
    p.activate_draft(&original).unwrap();
    assert_eq!(p.working(0).unwrap()[1], 7);
    p.discard_and_switch_working_copy(&target).unwrap();
    drop(p);
    let mut p = Project::open(&dir.0).unwrap();
    assert_eq!(p.versions().working_base_version_id, target);
    assert_eq!(p.working(0).unwrap()[1..4], [1, 0, 0]);
    assert!(!p.other_draft(&original));
    assert_eq!(fs::read(sibling_path).unwrap(), sibling_bytes);
    p.activate_draft(&sibling).unwrap();
    assert_eq!(p.working(0).unwrap()[1..4], [1, 2, 9]);
}

#[test]
fn writer_recovers_interrupted_overwrite_and_preserves_the_other_journal() {
    let (dir, mut p, id) = sample();
    let root = p.root_version_id().to_owned();
    p.activate_draft(&root).unwrap();
    p.write(0, 1, &[4]).unwrap();
    p.flush().unwrap();
    p.set_version_properties(&id, VersionProps::named("Tune")).unwrap();
    for point in ["withdrawn", "blob", "identity", "moved", "journal"] {
        p.activate_draft(&id).unwrap();
        p.write(0, 1, &[7]).unwrap();
        FAULT.set(Some((point, true)));
        assert!(catch_unwind(AssertUnwindSafe(|| p.overwrite_working_version())).is_err());
        assert!(FAULT.get().is_none());
        drop(p);
        assert!(Project::open_read_only(&dir.0).is_err());
        p = Project::open(&dir.0).unwrap();
        assert_eq!(p.versions().working_base_version_id, root);
        assert_eq!(p.working(0).unwrap()[1], 4);
        p.activate_draft(&id).unwrap();
        assert_eq!(p.working_base(0).unwrap()[1], 1);
        assert_eq!(p.working(0).unwrap()[1], 7);
        assert_eq!(identity(&dir.0)["versions"][&id]["result"], "old");
    }
    p.overwrite_working_version().unwrap();
    assert_eq!(p.verify_versions().unwrap(), 2);
}

#[test]
fn committed_overwrite_survives_a_stop_before_cleanup() {
    let (dir, mut p, id) = sample();
    let first = p.root_version_id().to_owned();
    p.activate_draft(&first).unwrap();
    p.activate_draft(&id).unwrap();
    p.write(0, 1, &[9]).unwrap();
    FAULT.set(Some(("published", true)));
    assert!(catch_unwind(AssertUnwindSafe(|| p.overwrite_working_version())).is_err());
    assert!(FAULT.get().is_none());
    drop(p);
    let mut p = Project::open(&dir.0).unwrap();
    assert_eq!(p.versions().working_base_version_id, id);
    assert_eq!(p.draft_versions(), std::slice::from_ref(&id), "clean sibling retired after marker removal");
    assert_eq!(p.rebuild_version(&id, 0).unwrap()[1], 9);
    assert_eq!(p.working(0).unwrap()[1], 9);
    assert!(!p.has_unsaved_edits());
    assert!(!dir.0.join(OLD).exists() && !dir.0.join(PLAN).exists());
    assert!(identity(&dir.0)["versions"].get(&id).is_none());
    p.write(0, 1, &[8]).unwrap();
    p.overwrite_working_version().unwrap();
}

#[test]
fn outside_changes_to_the_journal_or_index_are_preserved() {
    let (dir, mut p, id) = sample();
    p.write(0, 1, &[4]).unwrap();
    p.flush().unwrap();
    let journal = p.journal_path();
    let old = fs::read(&journal).unwrap();
    let mut changed = old.clone();
    changed.extend_from_slice(b"unrecognised");
    fs::write(&journal, &changed).unwrap();
    assert!(matches!(p.overwrite_working_version(), Err(Error::ExternalChange(_))));
    assert_eq!(fs::read(&journal).unwrap(), changed);
    assert_eq!(p.rebuild_version(&id, 0).unwrap()[1], 1);
    fs::write(&journal, old).unwrap();
    let index = dir.0.join(VERSIONS);
    let mut changed = fs::read(&index).unwrap();
    changed.push(b' ');
    fs::write(&index, &changed).unwrap();
    assert!(matches!(p.overwrite_working_version(), Err(Error::ExternalChange(_))));
    assert_eq!(fs::read(index).unwrap(), changed);
    assert!(p.has_unsaved_edits());
}

#[test]
fn recovery_does_not_replace_an_outside_index_or_discard_the_old_journal() {
    let (dir, mut p, _) = sample();
    p.write(0, 1, &[4]).unwrap();
    let moved = previous(&p.journal_path());
    FAULT.set(Some(("journal", true)));
    assert!(catch_unwind(AssertUnwindSafe(|| p.overwrite_working_version())).is_err());
    assert!(FAULT.get().is_none());
    drop(p);
    let old = fs::read(&moved).unwrap();
    let index = dir.0.join(VERSIONS);
    fs::write(&index, b"outside").unwrap();
    assert!(matches!(Project::open(&dir.0), Err(Error::ExternalChange(_))));
    assert_eq!(fs::read(&index).unwrap(), b"outside");
    assert_eq!(fs::read(&moved).unwrap(), old);
    fs::remove_file(&index).unwrap();
    let p = Project::open(&dir.0).unwrap();
    assert_eq!(p.working(0).unwrap()[1], 4);
}
