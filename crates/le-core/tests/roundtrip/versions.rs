//! The `.ltv` delta a saved version is stored as: save random changes, then
//! rebuild every version from its stored files alone.

use std::fs;
use std::path::PathBuf;

use le_core::project::{Project, VersionProps, blob_file};

use crate::{Rng, cases};

/// A project folder of this test's own, removed afterwards.
struct Temp(PathBuf);

impl Temp {
    fn new() -> Self {
        use std::time::{SystemTime, UNIX_EPOCH};
        let n = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
        let dir = std::env::temp_dir().join(format!("lt-roundtrip-{}-{n}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        Temp(dir)
    }
}

impl Drop for Temp {
    fn drop(&mut self) {
        // The first import is read-only on disk: give every file the
        // permissions of one just made, or Windows may not remove it.
        fn unlock(dir: &std::path::Path, writable: &fs::Permissions) {
            for entry in fs::read_dir(dir).into_iter().flatten().flatten() {
                if entry.path().is_dir() {
                    unlock(&entry.path(), writable);
                } else {
                    let _ = fs::set_permissions(entry.path(), writable.clone());
                }
            }
        }
        let new = self.0.join("writable");
        if let Ok(meta) = fs::write(&new, b"").and_then(|()| fs::metadata(&new)) {
            unlock(&self.0, &meta.permissions());
        }
        let _ = fs::remove_dir_all(&self.0);
    }
}

const LEN: usize = 2048;

/// The `kind` a version file says it is: a delta or a full copy.
fn kind(project: &Project, version: &str) -> String {
    let element = &project.manifest().elements[0].element_id;
    let file = fs::read(project.root().join(blob_file(version, element))).unwrap();
    let header = u32::from_le_bytes(file[8..12].try_into().unwrap()) as usize;
    let header: serde_json::Value = serde_json::from_slice(&file[12..12 + header]).unwrap();
    header["kind"].as_str().unwrap().to_string()
}

/// Save `bytes` as the next version and rebuild it from storage.
fn save(project: &mut Project, bytes: &[u8]) -> String {
    let now = project.working(0).unwrap().to_vec();
    assert_eq!(bytes.len(), now.len());
    // Write each changed run, as edits arrive.
    let mut at = 0;
    while at < bytes.len() {
        if bytes[at] == now[at] {
            at += 1;
            continue;
        }
        let end = (at..bytes.len()).find(|&i| bytes[i] == now[i]).unwrap_or(bytes.len());
        project.write(0, at as u64, &bytes[at..end]).unwrap();
        at = end;
    }
    project.flush().unwrap();
    let id = project.save_version(VersionProps::named("step")).unwrap();
    assert_eq!(project.rebuild_version(&id, 0).unwrap(), bytes);
    id
}

/// A few runs of new bytes, short gaps between some of them (the writer joins
/// those into one range), now and then at the very start or end.
fn change(rng: &mut Rng, bytes: &mut [u8]) {
    let mut at = rng.below(LEN);
    for _ in 0..1 + rng.below(8) {
        let len = (1 + rng.below(40)).min(LEN - at);
        match rng.below(8) {
            // Erased, so some bytes often stay as they were.
            0 => bytes[at..at + len].fill(0),
            _ => bytes[at..at + len].copy_from_slice(&rng.bytes(len)),
        }
        at = match rng.below(6) {
            0 => 0,
            1 => LEN - 1,
            2 => rng.below(LEN),
            _ => (at + len + rng.below(12)) % LEN,
        };
    }
}

#[test]
fn saved_versions_rebuild_to_the_bytes_saved() {
    let temp = Temp::new();
    let base = Rng::for_case(0x4001, 0).bytes(LEN);
    let mut project = Project::create(&temp.0.join("p.ltproj"), "p", base.clone()).unwrap();
    let mut saved = vec![(project.root_version_id().to_string(), base.clone())];
    let mut bytes = base;

    // The named edges first, each a delta unless it is too large for one.
    let flip = |bytes: &mut Vec<u8>, range: std::ops::Range<usize>| bytes[range].iter_mut().for_each(|b| *b = !*b);
    for (what, range, stored) in [
        ("no change", 0..0, "delta"),
        ("the first byte", 0..1, "delta"),
        ("the last byte", LEN - 1..LEN, "delta"),
        ("every byte", 0..LEN, "full"),
    ] {
        flip(&mut bytes, range);
        let id = save(&mut project, &bytes);
        assert_eq!(kind(&project, &id), stored, "{what}");
        saved.push((id, bytes.clone()));
    }

    // Then random ones, long enough to pass the full copy a long chain gets.
    // Not many: every save waits for the disk.
    let mut deltas = 0;
    cases(0x4002, 24, |rng| {
        change(rng, &mut bytes);
        let id = save(&mut project, &bytes);
        deltas += u32::from(kind(&project, &id) == "delta");
        saved.push((id, bytes.clone()));
    });
    assert!((20..24).contains(&deltas), "{deltas} of the random changes were stored as deltas, the rest as full copies");

    // Every version still rebuilds, whatever was saved after it.
    for (n, (id, bytes)) in saved.iter().enumerate() {
        assert_eq!(&project.rebuild_version(id, 0).unwrap(), bytes, "version {n}");
    }
}
