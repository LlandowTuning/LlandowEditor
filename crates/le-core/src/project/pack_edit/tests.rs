use super::*;
use crate::maps::{MapDef, Origin};
use std::cell::Cell;
use std::panic::{AssertUnwindSafe, catch_unwind};

thread_local! {
    // A failure returns an I/O error. A stop unwinds past all explicit
    // recovery code, leaving precisely what a restarted process would see.
    static FAULT: Cell<Option<(usize, bool)>> = const { Cell::new(None) };
}

pub(super) fn before_rename(to: &Path) -> Result<(), Error> {
    match FAULT.take() {
        None => {}
        Some((0, true)) => panic!("simulated interruption at {}", to.display()),
        Some((0, false)) => return Err(io_at(to)(io::Error::other("injected rename failure"))),
        Some((n, stop)) => FAULT.set(Some((n - 1, stop))),
    }
    Ok(())
}

fn interrupt(after: usize, f: impl FnOnce()) {
    FAULT.set(Some((after, true)));
    let interrupted = catch_unwind(AssertUnwindSafe(f)).is_err();
    assert!(FAULT.take().is_none() && interrupted, "expected an interruption after {after} renames");
}

struct Folder(PathBuf);

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn sample() -> (Folder, Project) {
    let root = std::env::temp_dir().join(format!("pack-edit-{}.ltproj", uuid::Uuid::new_v4()));
    let mut project = Project::create(&root, "Test", vec![0; 48]).unwrap();
    let mut a = Pack::new("A", Origin::User);
    a.pack_id = "a".into();
    a.maps.push(MapDef::new("Move", &project.manifest().elements[0].element_id, 0, 1, 2, crate::DataMode::U8));
    let mut b = Pack::new("B", Origin::User);
    b.pack_id = "b".into();
    project.save_pack(a).unwrap();
    project.save_pack(b).unwrap();
    (Folder(root), project)
}

fn move_map(project: &mut Project) -> Result<(), Error> {
    let mut a = project.pack("a").unwrap().clone();
    let mut b = project.pack("b").unwrap().clone();
    b.maps.push(a.maps.pop().unwrap());
    project.apply_pack_changes(vec![("a".into(), Some(a)), ("b".into(), Some(b))], None, &HashSet::new())
}

fn assert_original(project: &Project) {
    assert_eq!(project.pack("a").unwrap().maps.len(), 1);
    assert!(project.pack("b").unwrap().maps.is_empty());
    assert_eq!(project.pack_list().count(), 2);
    let entries = fs::read_dir(project.root().join("packs")).unwrap();
    assert_eq!(entries.count(), 3);
}

#[test]
fn failing_any_publication_rename_restores_both_packs_and_permits_retry() {
    let (_dir, mut p) = sample();
    let generation = p.pack_generation();
    // Withdraw index, old/new A, old/new B, publish index.
    for n in 0..6 {
        FAULT.set(Some((n, false)));
        assert!(matches!(move_map(&mut p), Err(Error::Io { .. })));
        assert!(p.is_writable());
        assert_original(&p);
        assert_original(&Project::open_read_only(p.root()).unwrap());
        assert_eq!(p.pack_generation(), generation);
    }
    move_map(&mut p).unwrap();
    assert_eq!(p.pack_generation(), generation + 1);
    let saved = Project::open_read_only(p.root()).unwrap();
    assert!(saved.pack("a").unwrap().maps.is_empty());
    assert_eq!(saved.pack("b").unwrap().maps.len(), 1);
}

#[test]
fn writer_recovers_interrupted_publications_and_an_interrupted_rollback() {
    let (dir, mut p) = sample();
    for n in 1..6 {
        interrupt(n, || {
            let _ = move_map(&mut p);
        });
        assert!(Project::open(&dir.0).is_err(), "another process holds the lock");
        drop(p);
        assert!(Project::open_read_only(&dir.0).is_err());
        assert!(!dir.0.join(PACKS).exists());
        if n == 5 {
            interrupt(1, || {
                let _ = Project::open(&dir.0);
            });
            assert!(!dir.0.join(PACKS).exists());
        }
        p = Project::open(&dir.0).unwrap();
        assert_original(&p);
    }
}

#[test]
fn interrupted_merge_and_restore_preserve_order_visibility_and_membership() {
    let (dir, mut p) = sample();
    p.set_pack_enabled("a", false).unwrap();
    let a = p.pack("a").unwrap().clone();
    let b = p.pack("b").unwrap().clone();
    let mut merged = b.clone();
    merged.maps = a.maps.clone();
    let merge = |p: &mut Project| p.apply_pack_changes(vec![("a".into(), None), ("b".into(), Some(merged.clone()))], None, &HashSet::new());
    interrupt(4, || {
        let _ = merge(&mut p);
    });
    drop(p);
    let mut p = Project::open(&dir.0).unwrap();
    assert_original(&p);
    assert!(!p.packs.packs[0].enabled);
    merge(&mut p).unwrap();
    let restore = |p: &mut Project| {
        p.apply_pack_changes(
            vec![("a".into(), Some(a.clone())), ("b".into(), Some(b.clone()))],
            Some(&["a".into(), "b".into()]),
            &HashSet::from(["a".into()]),
        )
    };
    interrupt(4, || {
        let _ = restore(&mut p);
    });
    drop(p);
    let mut p = Project::open(&dir.0).unwrap();
    assert!(p.pack("a").is_none());
    assert_eq!(p.pack("b").unwrap().maps.len(), 1);
    restore(&mut p).unwrap();
    assert_original(&p);
    assert_eq!(p.packs.packs[0].pack_id, "a");
    assert!(!p.packs.packs[0].enabled);
}

#[test]
fn recovery_refuses_to_overwrite_an_external_edit_or_trust_another_projects_plan() {
    let (dir, mut p) = sample();
    interrupt(5, || {
        let _ = move_map(&mut p);
    });
    drop(p);
    let path = dir.0.join(pack_file("b"));
    let published = fs::read(&path).unwrap();
    fs::write(&path, "other editor").unwrap();
    assert!(matches!(Project::open(&dir.0), Err(Error::ExternalChange(_))));
    assert_eq!(fs::read(&path).unwrap(), b"other editor");
    fs::write(&path, published).unwrap();
    let bytes = fs::read(dir.0.join(PLAN)).unwrap();
    let mut plan: Plan = serde_json::from_slice(&bytes).unwrap();
    plan.project_id = "someone-else".into();
    fs::write(dir.0.join(PLAN), serde_json::to_vec(&plan).unwrap()).unwrap();
    assert!(matches!(Project::open(&dir.0), Err(Error::Invalid { .. })));
    fs::write(dir.0.join(PLAN), bytes).unwrap();
    assert_original(&Project::open(&dir.0).unwrap());
}

#[test]
fn invalid_second_pack_or_occupied_destination_leaves_the_first_untouched() {
    let (_dir, mut p) = sample();
    let mut a = p.pack("a").unwrap().clone();
    let mut b = p.pack("b").unwrap().clone();
    let mut map = a.maps.pop().unwrap();
    map.address = 100;
    b.maps.push(map);
    let result = p.apply_pack_changes(vec![("a".into(), Some(a)), ("b".into(), Some(b))], None, &HashSet::new());
    assert!(matches!(result, Err(Error::Invalid { .. })));
    assert_original(&p);
    assert_original(&Project::open_read_only(p.root()).unwrap());

    let path = p.root().join(pack_file("extra"));
    fs::write(&path, "someone else's file").unwrap();
    let mut extra = Pack::new("Extra", Origin::User);
    extra.pack_id = "extra".into();
    assert!(matches!(p.save_pack(extra), Err(Error::ExternalChange(_))));
    assert_eq!(fs::read(path).unwrap(), b"someone else's file");
}
