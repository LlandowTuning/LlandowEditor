//! Versions core (SPEC3 VER-1…VER-9, STO-3): save, branch,
//! rebuild every version to its exact hash through checkpoints and after a
//! crash, As Original, delete rules, import as a version.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use le_core::project::{CHECKPOINT_HOPS, Error, Project, VersionProps, blob_file, changed_ranges, sum8};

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
        let dir = std::env::temp_dir().join(format!("lt-versions-test-{}-{n}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        Temp(dir)
    }
    fn project(&self) -> PathBuf {
        self.0.join("Golf.ltproj")
    }
}

impl Drop for Temp {
    fn drop(&mut self) {
        // The first import is read-only on disk.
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
        unlock(&self.0);
        let _ = fs::remove_dir_all(&self.0);
    }
}

const LEN: usize = 64 * 1024;

fn sample() -> Vec<u8> {
    le_core::synthetic_image(LEN, 0x5EED)
}

fn edit(p: &mut Project, offset: u64, bytes: &[u8]) {
    p.write(0, offset, bytes).unwrap();
    p.flush().unwrap();
}

fn save(p: &mut Project, name: &str) -> String {
    p.save_version(VersionProps::named(name)).unwrap()
}

fn blob_kind(root: &Path, version: &str, element: &str) -> String {
    let file = fs::read(root.join(blob_file(version, element))).unwrap();
    let len = u32::from_le_bytes(file[8..12].try_into().unwrap()) as usize;
    let header: serde_json::Value = serde_json::from_slice(&file[12..12 + len]).unwrap();
    header["kind"].as_str().unwrap().to_string()
}

/// Every file under `versions/`, with its bytes.
fn stored_files(root: &Path) -> BTreeMap<PathBuf, Vec<u8>> {
    let mut out = BTreeMap::new();
    for d in fs::read_dir(root.join("versions")).unwrap().flatten() {
        if d.file_type().unwrap().is_dir() {
            for f in fs::read_dir(d.path()).unwrap().flatten() {
                out.insert(f.path(), fs::read(f.path()).unwrap());
            }
        }
    }
    out
}

/// Rebuild every version from storage alone and compare with what the test
/// expects each to hold.
fn check_all(p: &Project, expected: &BTreeMap<String, Vec<u8>>) {
    assert_eq!(p.verify_versions().unwrap(), p.versions().versions.len());
    for (id, bytes) in expected {
        assert_eq!(&p.rebuild_version(id, 0).unwrap(), bytes, "version {id}");
        assert_eq!(&*p.version_bytes(id, 0).unwrap(), bytes, "version {id} through the caches");
    }
}

#[test]
fn save_makes_a_child_and_clears_the_working_edits() {
    let t = Temp::new();
    let image = sample();
    let mut p = Project::create(&t.project(), "Golf", image.clone()).unwrap();
    let root = p.root_version_id().to_string();
    edit(&mut p, 0x100, &[1, 2, 3, 4]);
    edit(&mut p, 0x8000, &[0xAA; 32]);
    assert!(p.has_unsaved_edits());
    let before_ack = p.acknowledged();
    let props = VersionProps { name: "Stage 1".into(), notes: "more boost".into(), state: "tested".into() };
    let v1 = p.save_version(props).unwrap();

    assert!(!p.has_unsaved_edits() && !p.has_working_changes());
    assert!(p.acknowledged() >= before_ack, "edit numbers do not go back");
    let v = p.version(&v1).unwrap();
    assert_eq!(
        (v.parent_id.as_deref(), v.name.as_str(), v.notes.as_str(), v.state.as_str()),
        (Some(root.as_str()), "Stage 1", "more boost", "tested")
    );
    assert_eq!(p.versions().working_base_version_id, v1);
    assert_eq!(p.original(0).unwrap(), &image[..], "the Original is still the first import");
    let saved = p.working(0).unwrap().to_vec();
    assert_eq!(p.working_base(0).unwrap(), &saved[..]);
    assert_eq!(blob_kind(&t.project(), &v1, &p.manifest().elements[0].element_id), "delta");

    // Edits after the save are on top of the new version, and survive reopening.
    edit(&mut p, 0x10, &[7]);
    drop(p);
    let p = Project::open(&t.project()).unwrap();
    assert!(p.is_writable());
    assert_eq!(p.versions().working_base_version_id, v1);
    assert_eq!(p.report().recovered_edits, 1);
    assert_eq!(p.working_base(0).unwrap(), &saved[..]);
    assert_eq!(p.working(0).unwrap()[0x10], 7);
    assert_eq!(p.summary().version_count, 2);
    check_all(&p, &BTreeMap::from([(root, image), (v1, saved)]));
}

#[test]
fn save_waits_for_an_in_flight_multi_range_edit_before_committing() {
    use le_core::edit::Patch;

    let t = Temp::new();
    let mut p = Project::create(&t.project(), "Golf", vec![0; LEN]).unwrap();
    let patches = [0, LEN - 1].map(|offset| Patch { offset, before: vec![0], after: vec![7] });
    p.write_batch(0, &patches).unwrap();
    let seq = p.submitted();
    let id = save(&mut p, "Both edits");
    assert_eq!(p.acknowledged(), seq);
    assert!(!t.project().join("working/journal.pending").exists());
    drop(p);

    let p = Project::open(&t.project()).unwrap();
    assert_eq!(p.versions().working_base_version_id, id);
    assert_eq!(p.report().recovered_edits, 0);
    let saved = p.rebuild_version(&id, 0).unwrap();
    assert_eq!((saved[0], saved[LEN - 1]), (7, 7));
}

#[test]
fn a_blocked_journal_replacement_leaves_the_save_retryable() {
    let t = Temp::new();
    let root = t.project();
    let mut p = Project::create(&root, "Golf", vec![0; LEN]).unwrap();
    edit(&mut p, 10, &[42]);
    let seq = p.acknowledged();
    let files = ["versions/versions.json", "summary.json", "working/journal"];
    let before = files.map(|name| fs::read(root.join(name)).unwrap());
    let stored = stored_files(&root);

    // An interrupted multi-range edit must never be overwritten by a save.
    let marker = root.join("working/journal.pending");
    fs::write(&marker, b"preserve me").unwrap();
    assert!(p.save_version(VersionProps::named("Blocked")).is_err());
    assert_eq!(fs::read(&marker).unwrap(), b"preserve me");
    assert_eq!(before, files.map(|name| fs::read(root.join(name)).unwrap()));
    assert_eq!(stored, stored_files(&root));
    for dir in [root.clone(), root.join("versions"), root.join("working")] {
        assert!(fs::read_dir(dir).unwrap().all(|e| !e.unwrap().file_name().to_string_lossy().contains(".tmp-")));
    }
    assert_eq!(p.versions().versions.len(), 1);
    assert!(p.has_unsaved_edits() && p.is_writable());

    fs::remove_file(marker).unwrap();
    let id = save(&mut p, "Retry");
    edit(&mut p, 11, &[43]);
    assert!(p.acknowledged() > seq);
    drop(p);
    let p = Project::open(&root).unwrap();
    assert_eq!(p.versions().working_base_version_id, id);
    assert_eq!(&p.working_base(0).unwrap()[10..12], &[42, 0]);
    assert_eq!(&p.working(0).unwrap()[10..12], &[42, 43]);
    assert_eq!(p.verify_versions().unwrap(), 2);
}

#[test]
fn versions_branch_into_a_tree_and_all_rebuild() {
    let t = Temp::new();
    let image = sample();
    let mut p = Project::create(&t.project(), "Golf", image.clone()).unwrap();
    let root = p.root_version_id().to_string();
    let mut expected = BTreeMap::from([(root.clone(), image.clone())]);

    edit(&mut p, 0x200, &[1; 8]);
    let a = save(&mut p, "A");
    expected.insert(a.clone(), p.working(0).unwrap().to_vec());
    edit(&mut p, 0x300, &[2; 8]);
    let b = save(&mut p, "B");
    expected.insert(b.clone(), p.working(0).unwrap().to_vec());

    // Branch from the first import.
    edit(&mut p, 0x400, &[3]);
    assert!(matches!(p.switch_working_copy(&root), Err(Error::UnsavedEdits)), "unsaved edits are not dropped silently");
    p.discard_unsaved_edits().unwrap();
    assert_eq!(p.working(0).unwrap(), &expected[&b][..]);
    p.switch_working_copy(&root).unwrap();
    assert_eq!(p.working(0).unwrap(), &image[..]);
    edit(&mut p, 0x500, &[4; 4]);
    let c = save(&mut p, "C");
    expected.insert(c.clone(), p.working(0).unwrap().to_vec());

    // And from A.
    p.switch_working_copy(&a).unwrap();
    edit(&mut p, 0x600, &[5; 2]);
    let d = save(&mut p, "D");
    expected.insert(d.clone(), p.working(0).unwrap().to_vec());

    let parent = |id: &str| p.version(id).unwrap().parent_id.clone();
    assert_eq!(parent(&a), Some(root.clone()));
    assert_eq!(parent(&b), Some(a.clone()));
    assert_eq!(parent(&c), Some(root.clone()));
    assert_eq!(parent(&d), Some(a.clone()));
    let mut kids: Vec<_> = p.children(&a).iter().map(|v| v.version_id.clone()).collect();
    kids.sort();
    let mut want = vec![b.clone(), d.clone()];
    want.sort();
    assert_eq!(kids, want);
    check_all(&p, &expected);

    // A version picked as a baseline is read-only bytes; nothing moves.
    let baseline = p.version_bytes(&b, 0).unwrap();
    assert_eq!(changed_ranges(&baseline, p.working(0).unwrap()).len(), 2);
    assert_eq!(p.versions().working_base_version_id, d);

    // Reopen with the cache gone: everything still rebuilds.
    drop(p);
    fs::remove_dir_all(t.project().join(".lteditor")).unwrap();
    let p = Project::open(&t.project()).unwrap();
    assert_eq!(p.working(0).unwrap(), &expected[&d][..]);
    check_all(&p, &expected);
}

#[test]
fn long_chains_get_checkpoints_and_still_rebuild_exactly() {
    let t = Temp::new();
    let image = sample();
    let mut p = Project::create(&t.project(), "Golf", image.clone()).unwrap();
    let element = p.manifest().elements[0].element_id.clone();
    let mut expected = BTreeMap::from([(p.root_version_id().to_string(), image)]);
    let mut chain = Vec::new();
    for n in 0..(2 * CHECKPOINT_HOPS + 5) {
        edit(&mut p, (n * 97) as u64 % LEN as u64, &[n as u8, 0x5A, n as u8]);
        let id = save(&mut p, &format!("step {n}"));
        expected.insert(id.clone(), p.working(0).unwrap().to_vec());
        chain.push(id);
    }
    let kinds: Vec<String> = chain.iter().map(|id| blob_kind(&t.project(), id, &element)).collect();
    // Hops from the first import: 1..=16 are deltas, the 17th is a full copy, and so on.
    assert!(kinds[..CHECKPOINT_HOPS].iter().all(|k| k == "delta"), "{kinds:?}");
    assert_eq!(kinds[CHECKPOINT_HOPS], "full");
    assert!(kinds[CHECKPOINT_HOPS + 1..2 * CHECKPOINT_HOPS + 1].iter().all(|k| k == "delta"));
    assert_eq!(kinds[2 * CHECKPOINT_HOPS + 1], "full");
    check_all(&p, &expected);

    // A large change is stored whole rather than as a delta.
    let big = vec![0x33u8; LEN / 2];
    edit(&mut p, 0, &big);
    let id = save(&mut p, "big");
    expected.insert(id.clone(), p.working(0).unwrap().to_vec());
    assert_eq!(blob_kind(&t.project(), &id, &element), "full");

    drop(p);
    fs::remove_dir_all(t.project().join(".lteditor")).unwrap();
    let p = Project::open(&t.project()).unwrap();
    check_all(&p, &expected);
}

#[test]
fn a_crash_leaves_nothing_that_breaks_a_rebuild() {
    let t = Temp::new();
    let image = sample();
    let mut p = Project::create(&t.project(), "Golf", image.clone()).unwrap();
    let element = p.manifest().elements[0].element_id.clone();
    let mut expected = BTreeMap::from([(p.root_version_id().to_string(), image)]);
    edit(&mut p, 0x40, &[9; 16]);
    let a = save(&mut p, "A");
    expected.insert(a.clone(), p.working(0).unwrap().to_vec());

    // The crash happens while the next save is writing: edits in the journal,
    // a half-written version file, a version folder `versions.json` never named.
    edit(&mut p, 0x80, &[8; 4]);
    let pending = p.working(0).unwrap().to_vec();
    drop(p);
    let temp = t.project().join("versions").join(&a).join(format!(".{element}.ltv.tmp-0123abcd"));
    fs::write(&temp, b"half a file").unwrap();
    let orphan = t.project().join("versions").join("0000orphan");
    fs::create_dir_all(&orphan).unwrap();
    fs::write(orphan.join(format!("{element}.ltv")), b"LTVBLOB1 not finished").unwrap();
    let stray = t.project().join("versions").join(".versions.json.tmp-deadbeef");
    fs::write(&stray, b"{").unwrap();

    let p = Project::open(&t.project()).unwrap();
    assert!(p.is_writable());
    assert!(!temp.exists() && !orphan.exists() && !stray.exists(), "leftovers are removed by the writer");
    assert_eq!(p.report().recovered_edits, 1);
    assert_eq!(p.working(0).unwrap(), &pending[..]);
    check_all(&p, &expected);
}

#[test]
fn a_save_interrupted_before_the_new_journal_recovers() {
    let t = Temp::new();
    let mut p = Project::create(&t.project(), "Golf", sample()).unwrap();
    edit(&mut p, 0x100, &[1, 2, 3]);
    edit(&mut p, 0x100, &[4, 5, 6]);
    let old_journal = fs::read(t.project().join("working/journal")).unwrap();
    let v = save(&mut p, "A");
    let saved = p.working(0).unwrap().to_vec();
    drop(p);
    // `versions.json` names the new version, but the journal is still the old one.
    fs::write(t.project().join("working/journal"), &old_journal).unwrap();
    let p = Project::open(&t.project()).unwrap();
    assert!(p.is_writable());
    assert_eq!(p.versions().working_base_version_id, v);
    assert!(!p.has_unsaved_edits(), "the old edits are in the saved version");
    assert_eq!(p.working(0).unwrap(), &saved[..]);
    drop(p);

    // A journal that does not match the version is still refused.
    let mut wrong = String::from_utf8(old_journal).unwrap();
    wrong = wrong.replace("\"040506\"", "\"070809\"");
    fs::write(t.project().join("working/journal"), wrong).unwrap();
    assert!(matches!(Project::open(&t.project()), Err(Error::Invalid { .. })));
}

#[test]
fn as_original_moves_only_the_marker() {
    let t = Temp::new();
    let image = sample();
    let mut p = Project::create(&t.project(), "Golf", image.clone()).unwrap();
    let root = p.root_version_id().to_string();
    let mut expected = BTreeMap::from([(root.clone(), image.clone())]);
    edit(&mut p, 0x1000, &[0xFF; 64]);
    let a = save(&mut p, "A");
    expected.insert(a.clone(), p.working(0).unwrap().to_vec());
    edit(&mut p, 0x2000, &[0x01; 64]);
    let b = save(&mut p, "B");
    expected.insert(b.clone(), p.working(0).unwrap().to_vec());

    let files_before = stored_files(&t.project());
    let first_import_before = fs::read(t.project().join("elements").join(format!("{}.bin", p.manifest().elements[0].element_id))).unwrap();
    p.set_original(&a).unwrap();
    assert_eq!(stored_files(&t.project()), files_before, "no stored bytes are rewritten (VER-6)");
    assert_eq!(p.versions().original_version_id, a);
    let last = p.versions().original_history.last().unwrap();
    assert_eq!((last.previous_version_id.as_deref(), last.version_id.as_str()), (Some(root.as_str()), a.as_str()));
    assert_eq!(p.original(0).unwrap(), &expected[&a][..], "default comparison follows the marker");
    assert_eq!(&*p.first_import(0).unwrap(), &image);

    // 8-bit sums follow the marker too.
    let s = p.version_sum8(&b, 0).unwrap();
    assert_eq!(s.sum, sum8(&expected[&b]));
    assert_eq!(s.original_sum, sum8(&expected[&a]));
    assert_eq!(s.difference, sum8(&expected[&b]) as i64 - sum8(&expected[&a]) as i64);
    check_all(&p, &expected);

    drop(p);
    let p = Project::open(&t.project()).unwrap();
    assert_eq!(p.versions().original_version_id, a);
    assert_eq!(p.original(0).unwrap(), &expected[&a][..]);
    assert_eq!(
        fs::read(t.project().join("elements").join(format!("{}.bin", p.manifest().elements[0].element_id))).unwrap(),
        first_import_before
    );
    check_all(&p, &expected);
}

#[test]
fn delete_refuses_what_others_need_and_rebases_children() {
    let t = Temp::new();
    let image = sample();
    let mut p = Project::create(&t.project(), "Golf", image.clone()).unwrap();
    let element = p.manifest().elements[0].element_id.clone();
    let root = p.root_version_id().to_string();
    let mut expected = BTreeMap::from([(root.clone(), image)]);
    let mut ids = Vec::new();
    // A chain long enough that the version deleted below is a checkpoint.
    for n in 0..(CHECKPOINT_HOPS + 3) {
        edit(&mut p, 0x100 + n as u64 * 3, &[n as u8 + 1; 3]);
        let id = save(&mut p, &format!("v{n}"));
        expected.insert(id.clone(), p.working(0).unwrap().to_vec());
        ids.push(id);
    }
    let checkpoint = ids[CHECKPOINT_HOPS].clone();
    assert_eq!(blob_kind(&t.project(), &checkpoint, &element), "full");

    assert!(matches!(p.delete_version(&root), Err(Error::VersionRefused(_))), "the first import");
    let base = p.versions().working_base_version_id.clone();
    assert!(matches!(p.delete_version(&base), Err(Error::VersionRefused(_))), "the working base");
    p.set_original(&ids[2]).unwrap();
    assert!(matches!(p.delete_version(&ids[2]), Err(Error::VersionRefused(_))), "the Original");
    assert!(matches!(p.delete_version("nope"), Err(Error::UnknownVersion(_))));

    // A middle version with a child: the child moves to its grandparent.
    p.delete_version(&ids[5]).unwrap();
    expected.remove(&ids[5]);
    assert_eq!(p.version(&ids[6]).unwrap().parent_id.as_deref(), Some(ids[4].as_str()));
    assert!(!t.project().join("versions").join(&ids[5]).exists());
    check_all(&p, &expected);

    // The checkpoint itself: its child is now stored against the checkpoint's parent.
    p.delete_version(&checkpoint).unwrap();
    expected.remove(&checkpoint);
    let child = &ids[CHECKPOINT_HOPS + 1];
    assert_eq!(p.version(child).unwrap().parent_id.as_deref(), Some(ids[CHECKPOINT_HOPS - 1].as_str()));
    check_all(&p, &expected);

    // A version with two children.
    p.switch_working_copy(&ids[1]).unwrap();
    edit(&mut p, 0x9000, &[0xEE; 5]);
    let side = save(&mut p, "side");
    expected.insert(side.clone(), p.working(0).unwrap().to_vec());
    p.switch_working_copy(&ids[0]).unwrap();
    p.delete_version(&ids[1]).unwrap();
    expected.remove(&ids[1]);
    for kid in [&ids[2], &side] {
        assert_eq!(p.version(kid).unwrap().parent_id.as_deref(), Some(ids[0].as_str()));
    }
    check_all(&p, &expected);

    drop(p);
    fs::remove_dir_all(t.project().join(".lteditor")).unwrap();
    let p = Project::open(&t.project()).unwrap();
    assert_eq!(p.versions().versions.len(), expected.len());
    check_all(&p, &expected);
}

#[test]
fn rename_and_duplicate() {
    let t = Temp::new();
    let image = sample();
    let mut p = Project::create(&t.project(), "Golf", image.clone()).unwrap();
    let root = p.root_version_id().to_string();
    edit(&mut p, 0x10, &[1; 10]);
    let a = save(&mut p, "A");
    let a_bytes = p.working(0).unwrap().to_vec();

    let props = VersionProps { name: "  Stage 1  ".into(), notes: "for the dyno".into(), state: "done".into() };
    p.set_version_properties(&a, props).unwrap();
    let v = p.version(&a).unwrap();
    assert_eq!((v.name.as_str(), v.notes.as_str(), v.state.as_str()), ("Stage 1", "for the dyno", "done"));
    assert!(matches!(p.set_version_properties(&a, VersionProps::named(" ")), Err(Error::VersionRefused(_))));

    let copy = p.duplicate_version(&a).unwrap();
    let c = p.version(&copy).unwrap();
    assert_eq!((c.name.as_str(), c.parent_id.as_deref(), c.notes.as_str()), ("Stage 1 copy", Some(root.as_str()), "for the dyno"));
    assert_eq!(c.elements, p.version(&a).unwrap().elements, "same bytes, same hash");
    let root_copy = p.duplicate_version(&root).unwrap();
    assert_eq!(p.version(&root_copy).unwrap().parent_id.as_deref(), Some(root.as_str()));
    assert_eq!(p.versions().working_base_version_id, a, "the working copy does not move");

    drop(p);
    let p = Project::open(&t.project()).unwrap();
    assert_eq!(p.version(&a).unwrap().name, "Stage 1");
    check_all(&p, &BTreeMap::from([(root, image.clone()), (a, a_bytes.clone()), (copy, a_bytes), (root_copy, image)]));
}

#[test]
fn imported_roots_and_timestamps_survive_duplicate_delete_and_reopen() {
    let t = Temp::new();
    let mut p = Project::create(&t.project(), "History", sample()).unwrap();
    let original = p.root_version_id().to_owned();
    let mut first = sample();
    first[17] ^= 1;
    let a = p.import_version(&original, 0, first.clone(), VersionProps::named("A")).unwrap();
    first[23] ^= 1;
    let b = p.import_version(&a, 0, first.clone(), VersionProps::named("B")).unwrap();
    p.set_imported_version_details(&a, true, Some((11, 12))).unwrap();
    p.set_imported_version_details(&b, false, Some((9, 10))).unwrap();
    let copy = p.duplicate_version(&a).unwrap();
    let duplicate = p.version(&copy).unwrap();
    assert_eq!(duplicate.display_parent_id(), None);
    assert_eq!(duplicate.source_changed_at(), None);
    assert_ne!(duplicate.created_at, p.version(&a).unwrap().created_at);
    assert_eq!(p.version(&b).unwrap().display_parent_id(), Some(a.as_str()));
    p.delete_version(&a).unwrap();
    p.close();

    let p = Project::open_read_only(&t.project()).unwrap();
    let promoted = p.version(&b).unwrap();
    assert_eq!(promoted.parent_id.as_deref(), Some(original.as_str()));
    assert_eq!(promoted.display_parent_id(), None);
    assert_eq!(promoted.created_at, "1970-01-01T00:00:09Z");
    assert_eq!(promoted.source_changed_at(), Some("1970-01-01T00:00:10Z"));
    assert_eq!(&*p.version_bytes(&b, 0).unwrap(), &first);
    assert!(p.summary().versions.iter().all(|v| v.parent_id.is_none()));
    assert_eq!(p.verify_versions().unwrap(), 3);
}

#[test]
fn import_a_modified_file_as_a_version() {
    let t = Temp::new();
    let image = sample();
    let mut p = Project::create(&t.project(), "Golf", image.clone()).unwrap();
    let root = p.root_version_id().to_string();
    edit(&mut p, 0x20, &[1]);

    let mut tuned = image.clone();
    tuned[0x4000..0x4010].fill(0x77);
    // What would change, shown before admitting it (VER-8).
    assert_eq!(changed_ranges(&p.version_bytes(&root, 0).unwrap(), &tuned), vec![0x4000..0x4010]);
    let id = p.import_version(&root, 0, tuned.clone(), VersionProps::named("from the client")).unwrap();
    assert_eq!(p.version(&id).unwrap().parent_id.as_deref(), Some(root.as_str()));
    assert_eq!(&*p.version_bytes(&id, 0).unwrap(), &tuned);
    assert_eq!(p.working(0).unwrap()[0x20], 1, "the working copy and its edit are untouched");
    assert!(p.has_unsaved_edits());

    // A different length is refused with a clear error (VER-3).
    let short = image[..LEN - 1].to_vec();
    let err = p.import_version(&root, 0, short, VersionProps::named("short")).unwrap_err();
    assert!(matches!(err, Error::LengthMismatch { element: 0, expected, found } if expected == LEN as u64 && found == LEN as u64 - 1));
    assert!(err.to_string().contains("separate project"), "{err}");
    let long = [image.clone(), vec![0]].concat();
    assert!(matches!(p.import_version(&root, 0, long, VersionProps::default()), Err(Error::LengthMismatch { .. })));
    assert!(matches!(p.import_version("nope", 0, image.clone(), VersionProps::default()), Err(Error::UnknownVersion(_))));
    assert!(matches!(p.import_version(&root, 3, image.clone(), VersionProps::default()), Err(Error::UnknownElement(3))));
    assert_eq!(p.versions().versions.len(), 2);
    check_all(&p, &BTreeMap::from([(root, image), (id, tuned)]));
}

#[test]
fn creating_a_project_from_a_file_records_the_root_source() {
    let t = Temp::new();
    let file = t.0.join("Original file.bin");
    fs::write(&file, sample()).unwrap();
    drop(Project::create_from_file(&t.project(), "Golf", &file).unwrap());
    fs::remove_file(&file).unwrap();
    let p = Project::open(&t.project()).unwrap();
    assert_eq!(p.version_import_path(p.root_version_id()), file.to_str());
    assert_eq!(p.working(0).unwrap(), sample());
}

#[test]
fn import_paths_belong_to_the_file_import_and_survive_a_reopen() {
    let t = Temp::new();
    let mut p = Project::create(&t.project(), "Golf", sample()).unwrap();
    let root = p.root_version_id().to_string();
    assert_eq!(p.version_import_path(&root), None);
    let original = r"C:\reads\original.bin";
    p.set_property("importSource", original).unwrap();
    let file = Path::new("client files").join("stage 1.bin");
    let absolute = std::path::absolute(&file).unwrap();
    let first = p.import_version_from(&root, 0, vec![1; LEN], VersionProps::named("First"), &file).unwrap();
    let second_file = t.0.join("other").join("stage 1.bin");
    let second = p.import_version_from(&first, 0, vec![2; LEN], VersionProps::named("Second"), &second_file).unwrap();
    p.set_version_properties(&first, VersionProps::named("Renamed")).unwrap();
    p.switch_working_copy(&second).unwrap();
    edit(&mut p, 0x20, &[3]);
    let saved = save(&mut p, "Changes");
    p.set_original(&saved).unwrap();
    let copy = p.duplicate_version(&second).unwrap();
    let anonymous = p.import_version(&first, 0, vec![4; LEN], VersionProps::named("No file")).unwrap();
    drop(p);

    let p = Project::open(&t.project()).unwrap();
    assert_eq!(p.version_import_path(&root), Some(original), "only the root falls back to the project source");
    assert_eq!(p.version_import_path(&first), absolute.to_str());
    assert_eq!(p.version_import_path(&second), second_file.to_str());
    for id in [&saved, &copy, &anonymous] {
        assert_eq!(p.version_import_path(id), None);
        assert!(serde_json::to_value(p.version(id).unwrap()).unwrap().get("importPath").is_none());
    }
    assert_eq!(p.version_import_path("missing"), None);
    assert_eq!(p.rebuild_version(&second, 0).unwrap(), vec![2; LEN], "the original path need not exist");
}

#[test]
fn damage_to_a_stored_version_is_an_error_not_silence() {
    let t = Temp::new();
    let image = sample();
    let mut p = Project::create(&t.project(), "Golf", image).unwrap();
    let element = p.manifest().elements[0].element_id.clone();
    edit(&mut p, 0x30, &[1, 2, 3, 4]);
    let a = save(&mut p, "A");
    edit(&mut p, 0x50, &[9, 9]);
    let b = save(&mut p, "B");
    p.switch_working_copy(&a).unwrap();
    drop(p);

    // Change the last "after" byte of B's delta: it still parses, and applies.
    let path = t.project().join(blob_file(&b, &element));
    let mut file = fs::read(&path).unwrap();
    *file.last_mut().unwrap() ^= 0xFF;
    fs::write(&path, &file).unwrap();
    let p = Project::open(&t.project()).unwrap();
    assert!(matches!(p.rebuild_version(&b, 0), Err(Error::RebuildMismatch { .. })));
    assert!(p.verify_versions().is_err());
    assert!(p.version_bytes(&b, 0).is_err());
    assert!(p.rebuild_version(&a, 0).is_ok(), "the rest is still readable");
    drop(p);

    // A damaged cache entry is ignored, not trusted.
    let path_a = t.project().join(blob_file(&a, &element));
    assert!(path_a.exists());
    let cache = t.project().join(".lteditor/versions").join(&a);
    fs::create_dir_all(&cache).unwrap();
    fs::write(cache.join(format!("{element}.bin")), vec![0u8; LEN]).unwrap();
    let p = Project::open(&t.project()).unwrap();
    assert_ne!(&*p.version_bytes(&a, 0).unwrap(), &vec![0u8; LEN]);
}

#[test]
fn opening_caches_only_the_saved_version_and_replays_the_journal_separately() {
    let t = Temp::new();
    let mut p = Project::create(&t.project(), "Golf", vec![0; LEN]).unwrap();
    edit(&mut p, 5, &[7]);
    let base = save(&mut p, "Base");
    let saved = p.working(0).unwrap().to_vec();
    edit(&mut p, 6, &[9]);
    let working = p.working(0).unwrap().to_vec();
    let element = &p.manifest().elements[0].element_id;
    let cache = t.project().join(".lteditor/versions").join(&base).join(format!("{element}.bin"));
    drop(p);

    let reader = Project::open_read_only(&t.project()).unwrap();
    assert_eq!(reader.working(0).unwrap(), working);
    drop(reader);
    assert!(!cache.exists());

    let writer = Project::open(&t.project()).unwrap();
    assert!(writer.is_writable());
    assert_eq!(writer.working(0).unwrap(), working);
    drop(writer); // Even an immediate close finishes the cache before releasing the lock.
    assert_eq!(fs::read(&cache).unwrap(), saved);
    fs::write(&cache, &working).unwrap(); // Right length, wrong hash.
    let repaired = Project::open(&t.project()).unwrap();
    assert_eq!(repaired.working_base(0).unwrap(), saved);
    assert_eq!(repaired.working(0).unwrap(), working);
    assert_eq!(repaired.report().recovered_edits, 1);
    drop(repaired);
    assert_eq!(fs::read(&cache).unwrap(), saved);
}

#[test]
fn opening_small_deltas_over_a_large_original_does_not_upload_a_full_image() {
    let t = Temp::new();
    let mut p = Project::create(&t.project(), "Golf", vec![0; 4 << 20]).unwrap();
    edit(&mut p, 23, &[5]);
    let id = save(&mut p, "Small change");
    let element = p.manifest().elements[0].element_id.clone();
    drop(p);

    let cache = t.project().join(".lteditor/versions").join(&id).join(format!("{element}.bin"));
    for _ in 0..2 {
        let p = Project::open(&t.project()).unwrap();
        assert_eq!(p.original(0).unwrap()[23], 0);
        assert_eq!(p.working(0).unwrap()[23], 5);
        drop(p);
        assert!(!cache.exists());
    }
    // A valid cache from an older build is still usable.
    let mut bytes = vec![0; 4 << 20];
    bytes[23] = 5;
    fs::create_dir_all(cache.parent().unwrap()).unwrap();
    fs::write(cache, &bytes).unwrap();
    fs::write(t.project().join(blob_file(&id, &element)), b"damaged").unwrap();
    let p = Project::open_read_only(&t.project()).unwrap();
    assert!(p.working(0).unwrap() == bytes);
    assert!(p.verify_versions().is_err(), "explicit verification still reads the stored versions");
}

#[test]
fn opening_a_small_delta_over_a_full_checkpoint_skips_the_image_upload() {
    let t = Temp::new();
    let root = t.project();
    let mut p = Project::create(&root, "Golf", vec![0; 1 << 20]).unwrap();
    let element = p.manifest().elements[0].element_id.clone();
    edit(&mut p, 0, &vec![7; (1 << 18) + 1]);
    let full = save(&mut p, "Checkpoint");
    assert_eq!(blob_kind(&root, &full, &element), "full");
    edit(&mut p, 30, &[9]);
    let id = save(&mut p, "Small change");
    assert_eq!(blob_kind(&root, &id, &element), "delta");
    let expected = p.working(0).unwrap().to_vec();
    drop(p);

    let cache = root.join(".lteditor/versions").join(&id).join(format!("{element}.bin"));
    for _ in 0..2 {
        let p = Project::open(&root).unwrap();
        assert!(p.working(0).unwrap() == expected);
        drop(p);
        assert!(!cache.exists());
    }
}

#[test]
fn the_first_import_must_match_both_the_manifest_and_the_versions_index() {
    let t = Temp::new();
    let p = Project::create(&t.project(), "Golf", sample()).unwrap();
    let element = p.manifest().elements[0].element_id.clone();
    let mut versions = p.versions().clone();
    versions.versions[0].elements.get_mut(&element).unwrap().sha256 = "0".repeat(64);
    drop(p);
    fs::write(t.project().join(le_core::project::VERSIONS), serde_json::to_vec(&versions).unwrap()).unwrap();
    assert!(matches!(Project::open(&t.project()), Err(Error::RebuildMismatch { .. })));
}

#[test]
fn a_delta_larger_than_the_open_buffer_still_checks_before_bytes() {
    let t = Temp::new();
    let mut p = Project::create(&t.project(), "Golf", vec![0; 4 << 20]).unwrap();
    let original = p.root_version_id().to_owned();
    let mut bytes = vec![0; 4 << 20];
    bytes[..600_000].fill(1);
    let id = p.import_version(&original, 0, bytes.clone(), VersionProps::named("Dense")).unwrap();
    let element = &p.manifest().elements[0].element_id;
    let path = t.project().join(blob_file(&id, element));
    assert_eq!(blob_kind(&t.project(), &id, element), "delta");
    assert!(p.rebuild_version(&id, 0).unwrap() == bytes);
    let mut file = fs::read(&path).unwrap();
    let (_, body) = le_core::project::versions::parse_blob(&path, &file).unwrap();
    file[body + 12] ^= 1;
    fs::write(&path, file).unwrap();
    assert!(matches!(p.rebuild_version(&id, 0), Err(Error::Invalid { reason, .. }) if reason.contains("different bytes")));
}

#[test]
fn a_read_only_instance_refuses_version_writes() {
    let t = Temp::new();
    let mut writer = Project::create(&t.project(), "Golf", sample()).unwrap();
    edit(&mut writer, 0, &[1]);
    let a = save(&mut writer, "A");
    let root = writer.root_version_id().to_string();

    let mut reader = Project::open(&t.project()).unwrap();
    assert!(reader.report().read_only.is_some());
    assert!(reader.version_bytes(&a, 0).is_ok(), "reading is fine");
    let ro = |r: Result<(), Error>| matches!(r, Err(Error::ReadOnly(_)));
    assert!(matches!(reader.save_version(VersionProps::named("x")), Err(Error::ReadOnly(_))));
    assert!(ro(reader.set_original(&a)));
    assert!(ro(reader.switch_working_copy(&root)));
    assert!(ro(reader.delete_version(&a)));
    assert!(ro(reader.set_version_properties(&a, VersionProps::named("y"))));
    assert!(ro(reader.discard_unsaved_edits()));
    assert!(matches!(reader.duplicate_version(&a), Err(Error::ReadOnly(_))));
    assert!(matches!(reader.import_version(&root, 0, sample(), VersionProps::default()), Err(Error::ReadOnly(_))));
    assert_eq!(writer.versions().versions.len(), 2);
}

#[test]
fn an_external_change_to_versions_json_is_not_overwritten() {
    let t = Temp::new();
    let mut p = Project::create(&t.project(), "Golf", sample()).unwrap();
    let path = t.project().join("versions/versions.json");
    let mut text = fs::read_to_string(&path).unwrap();
    text.push(' ');
    fs::write(&path, &text).unwrap();
    edit(&mut p, 0, &[1]);
    assert!(matches!(p.save_version(VersionProps::named("x")), Err(Error::ExternalChange(_))));
    assert_eq!(fs::read_to_string(&path).unwrap(), text);
    assert!(p.has_unsaved_edits(), "the edits are still there");
}

#[test]
fn text_layout_tracks_the_actual_version_through_import_duplicate_and_resize() {
    use le_core::formats::{Block, FileFormat, FormatInfo, HexStart};
    use le_core::project::Resize;
    let t = Temp::new();
    let file = t.0.join("first.hex");
    fs::write(&file, ":021000000102EB\n:021006000304E1\n:0400000301000006F2\n:00000001FF\n").unwrap();
    let mut p = Project::create_from_file(&t.project(), "sparse", &file).unwrap();
    let root = p.root_version_id().to_owned();
    let old = p.working_layout(0).unwrap().clone();
    let bytes = p.working(0).unwrap().to_vec();
    assert_eq!(bytes, [1, 2, 255, 255, 255, 255, 3, 4]);
    assert!(matches!(old.info, FormatInfo::IntelHex(h) if h.start == Some(HexStart::Segment { cs: 0x100, ip: 6 })));
    let converted = old.for_export(&bytes, FileFormat::SRecord, 0x2000, false).unwrap();
    assert_eq!(converted.entry_point(), Some(0x1006));
    assert_eq!(converted.blocks[1].start, 0x2006);
    let id = p.import_with_layout(&root, 0, bytes.clone(), VersionProps::named("other"), None, Some(converted.clone())).unwrap();
    let copy = p.duplicate_version(&id).unwrap();
    p.switch_working_copy(&copy).unwrap();
    assert_eq!(p.working_layout(0), Some(&converted));
    let raw = p.import_version(&copy, 0, bytes, VersionProps::named("bin")).unwrap();
    p.switch_working_copy(&raw).unwrap();
    assert!(p.working_layout(0).is_none());

    // The active binary allows this cut, but the inactive text versions would start in a gap.
    let through_gap = Resize { front: -3, back: 0, fill: 0 };
    let before = p.versions().clone();
    assert!(matches!(p.resize_preview(0, through_gap), Err(Error::VersionRefused(reason)) if reason.contains("gap")));
    assert!(matches!(p.resize_element(0, through_gap), Err(Error::VersionRefused(reason)) if reason.contains("gap")));
    assert_eq!(p.versions(), &before);
    assert!(!t.project().join(le_core::project::backup::BACKUPS).exists());
    drop(p);
    let mut p = Project::open(&t.project()).unwrap();
    assert_eq!(p.versions(), &before);
    assert_eq!(p.verify_versions().unwrap(), before.versions.len());

    p.switch_working_copy(&root).unwrap();
    assert!(p.resize_preview(0, through_gap).is_err());
    assert_eq!(p.working_layout(0), Some(&old));
    p.resize_element(0, Resize { front: 2, back: 1, fill: 0 }).unwrap();
    drop(p);
    let mut p = Project::open(&t.project()).unwrap();
    let placed = p.working_layout(0).unwrap();
    assert_eq!(placed.blocks, [Block { start: 0x0ffe, len: 4 }, Block { start: 0x1006, len: 3 }]);
    assert_eq!(placed.entry_point(), Some(0x1006));
    p.switch_working_copy(&id).unwrap();
    assert_eq!(p.working_layout(0).unwrap().base_address, 0x1ffe);
    assert!(old.placed(0x1001, 0x1009).is_err());
    assert!(old.for_export(p.working(0).unwrap(), FileFormat::IntelHex, 0, true).is_err());
}

#[test]
fn invalid_layout_is_rejected_before_project_creation() {
    use le_core::formats::{FileFormat, Layout};
    let t = Temp::new();
    let bad = Layout::new(FileFormat::IntelHex, u32::MAX, 8);
    assert!(Project::create_with_layout(&t.project(), "bad", vec![0; 8], Some(bad), BTreeMap::new()).is_err());
    assert!(!t.project().exists());
}

#[test]
fn independent_drafts_survive_switches_recovery_and_saving_as_children() {
    let t = Temp::new();
    let mut p = Project::create(&t.project(), "Two windows", vec![0; LEN]).unwrap();
    let root = p.root_version_id().to_owned();
    let tune = p.import_version(&root, 0, vec![2; LEN], VersionProps::named("Tune")).unwrap();
    let index = t.project().join("versions/versions.json");
    assert_eq!(p.versions().schema_version, 2);
    let one_draft = fs::read(&index).unwrap();
    {
        let mut viewer = Project::open(&t.project()).unwrap();
        assert!(!viewer.is_writable());
        viewer.activate_draft(&tune).unwrap();
        assert_eq!(viewer.working(0).unwrap()[11], 2);
        assert!(viewer.write(0, 11, &[9]).is_err());
        assert_eq!(fs::read(&index).unwrap(), one_draft, "read-only views write nothing");
    }
    edit(&mut p, 11, &[1]);
    p.activate_draft(&tune).unwrap();
    assert_eq!(p.versions().schema_version, 2);
    assert!(!p.has_draft_changes(&tune));
    assert!(matches!(p.switch_working_copy(&root), Err(Error::VersionRefused(_))));
    edit(&mut p, 11, &[3]);
    assert!(p.has_draft_changes(&root) && p.has_draft_changes(&tune));
    let before = fs::read(&index).unwrap();
    for _ in 0..10 {
        for (id, value) in [(&root, 1), (&tune, 3)] {
            p.activate_draft(id).unwrap();
            assert_eq!(&p.versions().working_base_version_id, id);
            assert_eq!(p.working(0).unwrap()[11], value);
        }
    }
    assert_eq!(fs::read(&index).unwrap(), before, "focus never writes the index");
    p.release_draft(&root);
    assert_eq!(p.draft_versions(), [tune.clone(), root.clone()], "a dirty draft is retained");
    p.set_original(&tune).unwrap();
    {
        let mut viewer = Project::open(&t.project()).unwrap();
        for (id, value) in [(&root, 1), (&tune, 3)] {
            viewer.activate_draft(id).unwrap();
            assert_eq!(viewer.working(0).unwrap()[11], value);
            assert!(matches!(viewer.save_version(VersionProps::named("No")), Err(Error::ReadOnly(_))));
        }
    }
    drop(p);
    let mut p = Project::open(&t.project()).unwrap();
    assert!(p.has_draft_changes(&root) && p.has_draft_changes(&tune));
    assert_eq!(p.working(0).unwrap()[11], 3);
    let child_tune = save(&mut p, "Tune child");
    assert_eq!(p.version(&child_tune).unwrap().parent_id.as_ref(), Some(&tune));
    assert!(!p.has_draft_changes(&child_tune) && p.has_draft_changes(&root));
    p.activate_draft(&root).unwrap();
    assert_eq!(p.original(0).unwrap()[11], 2, "Original is shared across the project");
    assert_eq!(p.working(0).unwrap()[11], 1);
    let child_root = save(&mut p, "Root child");
    assert_eq!(p.version(&child_root).unwrap().parent_id.as_ref(), Some(&root));
    p.activate_draft(&child_tune).unwrap();
    assert_eq!(p.working(0).unwrap()[11], 3);
    p.release_draft(&child_root);
    drop(p);
    let p = Project::open(&t.project()).unwrap();
    assert!(p.is_writable());
    assert_eq!(p.draft_versions(), std::slice::from_ref(&child_tune));
    assert_eq!(p.verify_versions().unwrap(), 4);
    for (id, value) in [(&root, 0), (&child_root, 1), (&tune, 2), (&child_tune, 3)] {
        assert_eq!(p.version_bytes(id, 0).unwrap()[11], value);
    }
}

#[test]
fn a_secondary_journal_recovers_an_interrupted_save_without_touching_its_sibling() {
    let t = Temp::new();
    let mut p = Project::create(&t.project(), "Interrupted", vec![0; LEN]).unwrap();
    let root = p.root_version_id().to_owned();
    let a = p.duplicate_version(&root).unwrap();
    edit(&mut p, 15, &[1]);
    p.activate_draft(&a).unwrap();
    edit(&mut p, 15, &[2]);
    let name = &p.versions().working_drafts.iter().find(|d| d.version_id == a).unwrap().journal;
    let path = t.project().join("working").join(name);
    let old = fs::read(&path).unwrap();
    let pending = path.with_extension("pending");
    fs::write(&pending, b"unfinished").unwrap();
    assert!(p.save_version(VersionProps::named("Must fail")).is_err());
    assert_eq!(p.versions().working_base_version_id, a);
    fs::remove_file(pending).unwrap();
    let saved = save(&mut p, "New child");
    drop(p);
    // Emulate a crash after the index commit and before the journal rename.
    fs::write(path, old).unwrap();
    let mut p = Project::open(&t.project()).unwrap();
    assert_eq!(p.versions().working_base_version_id, saved);
    assert_eq!(p.working(0).unwrap()[15], 2);
    assert!(!p.has_unsaved_edits());
    p.activate_draft(&root).unwrap();
    assert_eq!(p.working(0).unwrap()[15], 1);
    assert!(p.has_unsaved_edits());
    p.discard_unsaved_edits().unwrap();
    p.activate_draft(&saved).unwrap();
    assert_eq!(p.working(0).unwrap()[15], 2);
}

#[test]
fn parked_and_recoverable_versions_cannot_be_deleted_or_resized_until_released() {
    use le_core::project::Resize;
    let t = Temp::new();
    let mut p = Project::create(&t.project(), "Protect", vec![0; LEN]).unwrap();
    let root = p.root_version_id().to_owned();
    let a = p.duplicate_version(&root).unwrap();
    p.activate_draft(&a).unwrap();
    edit(&mut p, 0, &[1]);
    p.activate_draft(&root).unwrap();
    let grow = Resize { front: 0, back: 1, fill: 0 };
    assert!(matches!(p.delete_version(&a), Err(Error::VersionRefused(_))));
    assert!(matches!(p.resize_element(0, grow), Err(Error::VersionRefused(_))));
    drop(p);
    let mut p = Project::open(&t.project()).unwrap();
    assert!(matches!(p.delete_version(&a), Err(Error::VersionRefused(_))));
    assert!(matches!(p.resize_element(0, grow), Err(Error::VersionRefused(_))));
    p.activate_draft(&a).unwrap();
    assert_eq!(p.working(0).unwrap()[0], 1);
    p.discard_unsaved_edits().unwrap();
    p.activate_draft(&root).unwrap();
    p.release_draft(&a);
    assert_eq!(p.draft_versions(), [root]);
    p.delete_version(&a).unwrap();
    p.resize_element(0, grow).unwrap();
}

#[test]
fn malformed_draft_indexes_do_not_alias_journals_or_escape_the_working_folder() {
    let t = Temp::new();
    let mut p = Project::create(&t.project(), "Validate", vec![0; LEN]).unwrap();
    let root = p.root_version_id().to_owned();
    let a = p.duplicate_version(&root).unwrap();
    p.activate_draft(&a).unwrap();
    drop(p);
    let index = t.project().join("versions/versions.json");
    let good: serde_json::Value = serde_json::from_slice(&fs::read(&index).unwrap()).unwrap();
    for (key, value) in [("journal", "../journal"), ("journal", "journal"), ("versionId", root.as_str()), ("versionId", "absent")] {
        let mut bad = good.clone();
        bad["workingDrafts"][1][key] = value.into();
        fs::write(&index, bad.to_string()).unwrap();
        assert!(matches!(Project::open(&t.project()), Err(Error::Invalid { .. })), "{key}={value}");
    }
}

#[test]
fn three_drafts_recover_after_retiring_the_primary_and_repeated_save_as() {
    let t = Temp::new();
    let mut p = Project::create(&t.project(), "Three monitors", vec![0; LEN]).unwrap();
    let first = p.root_version_id().to_owned();
    let mut ids: Vec<_> = (0..3).map(|_| p.duplicate_version(&first).unwrap()).collect();
    for (i, id) in ids.iter().enumerate() {
        p.activate_draft(id).unwrap();
        edit(&mut p, 11, &[i as u8 + 1]);
    }
    p.release_draft(&first);
    assert!(!t.project().join("working/journal").exists());
    let mut saved = Vec::new();
    for pass in 1..=2 {
        drop(p);
        p = Project::open(&t.project()).unwrap();
        assert_eq!(p.draft_versions().len(), 3);
        for (i, id) in ids.iter_mut().enumerate() {
            assert!(p.has_draft_changes(id));
            p.activate_draft(id).unwrap();
            let value = i as u8 + pass;
            assert_eq!(p.working(0).unwrap()[11], value);
            let child = save(&mut p, "New version");
            assert_eq!(p.version(&child).unwrap().parent_id.as_deref(), Some(id.as_str()));
            saved.push((child.clone(), value));
            *id = child;
            edit(&mut p, 11, &[value + 1]);
        }
    }
    drop(p);
    let mut p = Project::open(&t.project()).unwrap();
    for (id, value) in saved {
        assert_eq!(p.version_bytes(&id, 0).unwrap()[11], value);
    }
    for (i, id) in ids.iter().enumerate() {
        p.activate_draft(id).unwrap();
        assert_eq!(p.working(0).unwrap()[11], i as u8 + 3);
    }
    assert_eq!(p.first_import(0).unwrap()[11], 0);
}

#[test]
fn an_interrupted_inactive_save_is_verified_before_deleting_its_old_parent() {
    let t = Temp::new();
    let mut p = Project::create(&t.project(), "Inactive interrupted save", vec![0; LEN]).unwrap();
    let first = p.root_version_id().to_owned();
    let parent = p.duplicate_version(&first).unwrap();
    p.activate_draft(&parent).unwrap();
    edit(&mut p, 11, &[1]);
    let path = t.project().join("working").join(&p.versions().working_drafts[1].journal);
    let before_save = fs::read(&path).unwrap();
    let child = save(&mut p, "Child");
    p.activate_draft(&first).unwrap();
    edit(&mut p, 11, &[2]);
    p.set_version_properties(&parent, VersionProps::named("Parent")).unwrap();
    let blob = t.project().join(blob_file(&child, &p.manifest().elements[0].element_id));
    drop(p);
    fs::write(&path, &before_save).unwrap();
    let moved = t.project().join("missing.ltv");
    fs::rename(&blob, &moved).unwrap();
    assert!(Project::open(&t.project()).is_err());
    assert_eq!(fs::read(&path).unwrap(), before_save, "retain the old journal until the child actually rebuilds");
    fs::rename(&moved, &blob).unwrap();
    let mut p = Project::open(&t.project()).unwrap();
    assert_eq!(p.working(0).unwrap()[11], 2);
    p.delete_version(&parent).unwrap();
    p.activate_draft(&child).unwrap();
    assert_eq!(p.working(0).unwrap()[11], 1);
    assert!(!p.has_unsaved_edits());
}

#[test]
fn losing_an_open_journal_does_not_publish_a_broken_index_or_lose_the_other_draft() {
    let t = Temp::new();
    let mut p = Project::create(&t.project(), "Outside changes", vec![0; LEN]).unwrap();
    let first = p.root_version_id().to_owned();
    let second = p.duplicate_version(&first).unwrap();
    let index = t.project().join("versions/versions.json");
    let one_draft = fs::read(&index).unwrap();
    let primary = t.project().join("working/journal");
    let moved = t.project().join("working/moved");
    fs::rename(&primary, &moved).unwrap();
    assert!(p.activate_draft(&second).is_err());
    assert_eq!(p.versions().working_base_version_id, first);
    assert_eq!(fs::read(&index).unwrap(), one_draft);
    fs::rename(&moved, &primary).unwrap();
    p.activate_draft(&second).unwrap();
    edit(&mut p, 11, &[5]);
    let secondary = t.project().join("working").join(&p.versions().working_drafts[1].journal);
    let both = fs::read(&index).unwrap();
    fs::rename(&secondary, &moved).unwrap();
    p.release_draft(&first);
    assert!(p.other_draft(&first));
    assert!(primary.exists());
    assert_eq!(fs::read(&index).unwrap(), both);
    drop(p);
    assert!(Project::open(&t.project()).is_err());
    fs::rename(&moved, &secondary).unwrap();
    let mut p = Project::open(&t.project()).unwrap();
    p.activate_draft(&second).unwrap();
    assert_eq!(p.working(0).unwrap()[11], 5);
}
