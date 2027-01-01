//! `Project::open_read_only`: a compare side opens
//! a project without taking the writer lock, so a writer elsewhere carries on
//! undisturbed and a later writer is not kept out.

use std::fs;
use std::path::PathBuf;

use le_core::project::{self, Error, Project, ReadOnlyReason};

struct Temp(PathBuf);

impl Temp {
    fn new() -> Self {
        // A counter, so that two tests running at once never share a folder.
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let t = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
        let dir = std::env::temp_dir().join(format!("lt-read-only-test-{}-{t}-{n}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        Temp(dir)
    }
    fn project(&self) -> PathBuf {
        self.0.join("Volvo.ltproj")
    }
}

impl Drop for Temp {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn sample(len: usize) -> Vec<u8> {
    (0..len).map(|i| (i * 7 % 251) as u8).collect()
}

#[test]
fn a_read_only_open_leaves_the_writer_alone() {
    let t = Temp::new();
    let mut writer = Project::create(&t.project(), "x", sample(1024)).unwrap();
    writer.write(0, 1, &[9]).unwrap();
    writer.flush().unwrap();
    let lock = t.project().join(project::LOCK);
    // On Windows a locked file cannot be read, so compare what metadata says.
    let stamp = || fs::metadata(&lock).map(|m| (m.len(), m.modified().unwrap())).unwrap();
    let holder = stamp();

    let mut reader = Project::open_read_only(&t.project()).unwrap();
    assert_eq!(reader.report().read_only, Some(ReadOnlyReason::Requested));
    assert!(!reader.is_writable());
    assert_eq!(reader.working(0).unwrap()[1], 9, "the writer's acknowledged edits are seen");
    assert_eq!(reader.original(0).unwrap()[1], sample(1024)[1]);
    assert!(matches!(reader.write(0, 2, &[7]), Err(Error::ReadOnly(_))));
    assert!(matches!(reader.set_name("y"), Err(Error::ReadOnly(_))));

    // The writer goes on writing, and its lock file is untouched.
    assert!(writer.is_writable());
    writer.write(0, 3, &[5]).unwrap();
    writer.flush().unwrap();
    assert_eq!(stamp(), holder);

    // A reopen sees the later edit.
    let again = Project::open_read_only(&t.project()).unwrap();
    assert_eq!(again.working(0).unwrap()[3], 5);
    drop(again);

    // With the writer gone and the reader still open, a new writer gets the lock.
    drop(writer);
    let next = Project::open(&t.project()).unwrap();
    assert!(next.is_writable(), "a read-only open never holds the lock");
    assert_eq!(next.working(0).unwrap()[1..4], [9, sample(1024)[2], 5]);
    drop(reader);
}

#[test]
fn a_read_only_open_with_no_writer_changes_nothing() {
    let t = Temp::new();
    let p = Project::create(&t.project(), "x", sample(256)).unwrap();
    drop(p);
    fs::remove_dir_all(t.project().join(".lteditor")).unwrap();
    let before = listing(&t.project());
    let r = Project::open_read_only(&t.project()).unwrap();
    assert!(!r.is_writable());
    assert_eq!(listing(&t.project()), before, "no lock file, cache folder or journal is created");
    drop(r);
    assert!(Project::open(&t.project()).unwrap().is_writable());
}

/// Every file and folder under `root`, with sizes.
fn listing(root: &std::path::Path) -> Vec<(PathBuf, u64)> {
    let mut out = Vec::new();
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        for e in fs::read_dir(&dir).unwrap().flatten() {
            let m = e.metadata().unwrap();
            if m.is_dir() {
                stack.push(e.path());
            }
            out.push((e.path(), if m.is_dir() { 0 } else { m.len() }));
        }
    }
    out.sort();
    out
}
