//! Compare with this and Use as donor, from the library to the editors.
use super::*;
use crate::windows::pairing::{Purpose, Request, SavedVersion};
use le_core::maps::{MapDef, Origin, Pack};

fn version(root: &Path, id: &str) -> SavedVersion {
    SavedVersion { root: root.to_owned(), version: id.to_owned(), element: None }
}

/// A project holding a map at 64 and a version with that map tuned.
fn donor(dir: &TempDir, name: &str) -> (PathBuf, String, String) {
    let root = dir.0.join(format!("{name}.ltproj"));
    let stock: Vec<u8> = (0..4096u32).map(|i| (i.wrapping_mul(2_654_435_761) >> 24) as u8).collect();
    let mut p = Project::create(&root, name, stock.clone()).unwrap();
    let mut pack = Pack::new("maps", Origin::User);
    let mut map = MapDef::new("Torque", &p.manifest().elements[0].element_id, 64, 4, 2, le_core::DataMode::U8);
    map.unit = "Nm".into();
    pack.maps.push(map);
    p.save_pack(pack).unwrap();
    let base = p.versions().working_base_version_id.clone();
    let mut tuned = stock;
    tuned[64..72].fill(200);
    let tuned = p.import_version(&base, 0, tuned, VersionProps::named("Tuned")).unwrap();
    p.close();
    (root, base, tuned)
}

fn ask(h: &mut Harness<'static, Windows>, result: SavedVersion, with: Option<SavedVersion>, purpose: Purpose) {
    h.state_mut().first.asks.push(Ask::PairVersions(Box::new(Request { result, with, purpose })));
    h.run();
    h.run();
}

/// The project folder and version each side of the link shows.
fn linked(w: &mut Windows) -> [(PathBuf, String); 2] {
    w.link.as_ref().expect("a link").windows.map(|id| {
        let d = w.app(id).unwrap().session.document.clone().unwrap();
        (d.root, d.version_id)
    })
}

#[test]
fn compare_opens_both_versions_with_the_reference_first() {
    let dir = TempDir::new("pair-compare");
    let (a, base, _) = fixture(&dir);
    let (b, _, tuned) = donor(&dir, "Other");
    let mut h = harness();
    ask(&mut h, version(&b, &tuned), Some(version(&a, &base)), Purpose::Compare);
    let w = h.state_mut();
    assert_eq!(w.count(), 3);
    assert_eq!(linked(w), [(a.clone(), base.clone()), (b.clone(), tuned.clone())]);
    let cw = w.compare_window.as_ref().unwrap();
    assert!(cw.open && w.tools.is_none());
    // Asked again, the open editors and the link are used as they are.
    let windows = w.link.as_ref().unwrap().windows;
    w.link.as_mut().unwrap().offset = 16;
    w.compare_window.as_mut().unwrap().open = false;
    ask(&mut h, version(&b, &tuned), Some(version(&a, &base)), Purpose::Compare);
    let w = h.state_mut();
    assert_eq!((w.count(), w.link.as_ref().unwrap().windows, w.link.as_ref().unwrap().offset), (3, windows, 16));
    assert!(w.compare_window.as_ref().unwrap().open);
}

#[test]
fn a_second_version_of_one_project_opens_beside_the_first() {
    let dir = TempDir::new("pair-second");
    let (root, base, tuned) = fixture(&dir);
    let mut h = harness();
    ask(&mut h, version(&root, &tuned), Some(version(&root, &base)), Purpose::Compare);
    assert_eq!(linked(h.state_mut()), [(root.clone(), base), (root, tuned)]);
}

#[test]
fn without_a_reference_the_editor_used_last_is_compared() {
    let dir = TempDir::new("pair-last");
    let (a, base, _) = fixture(&dir);
    let (b, _, tuned) = donor(&dir, "Other");
    let mut h = harness();
    ask(&mut h, version(&b, &tuned), None, Purpose::Compare);
    assert!(h.state().link.is_none() && h.state().count() == 1, "no editor is open");
    let ctx = h.ctx.clone();
    let id = h.state_mut().open_document(&ctx, a.clone(), Some(base.clone()));
    h.run();
    ask(&mut h, version(&a, &base), None, Purpose::Compare);
    assert!(h.state().link.is_none(), "a version is not compared with itself");
    edit(&mut h.state_mut().app(id).unwrap().grid, 10, 5);
    h.run();
    ask(&mut h, version(&b, &tuned), None, Purpose::Compare);
    let w = h.state_mut();
    assert_eq!(linked(w), [(a, base), (b, tuned)]);
    assert!(w.link.as_ref().unwrap().note.as_deref().unwrap().contains("Unsaved edits are included: Car"));
}

#[test]
fn the_memory_of_the_result_is_shown_on_both_sides() {
    let dir = TempDir::new("pair-memory");
    let mut p = crate::browser::two_memories_for_test(&dir.0);
    let root = p.root().to_path_buf();
    let base = p.root_version_id().to_owned();
    let second = p.manifest().elements[1].element_id.clone();
    let bytes = vec![7; p.working(1).unwrap().len()];
    let saved = p.import_version(&base, 1, bytes, VersionProps::named("Saved")).unwrap();
    p.close();
    let mut h = harness();
    let result = SavedVersion { element: Some(second), ..version(&root, &saved) };
    ask(&mut h, result, Some(version(&root, &base)), Purpose::Compare);
    let w = h.state_mut();
    for id in w.link.as_ref().expect("a link").windows {
        assert_eq!(w.app(id).unwrap().grid.element_index, 1);
    }
}

#[test]
fn a_donor_feeds_import_changes_into_the_open_project_as_one_step() {
    let dir = TempDir::new("pair-donor");
    let (donor_root, _, tuned) = donor(&dir, "Donor");
    let (recipient, original, _) = donor(&dir, "Recipient");
    let stock = Project::open_read_only(&recipient).unwrap().version_bytes(&original, 0).unwrap().to_vec();
    let mut h = harness();
    let ctx = h.ctx.clone();
    let into = h.state_mut().open_document(&ctx, recipient, Some(original));
    h.run();
    ask(&mut h, version(&donor_root, &tuned), None, Purpose::Donor);
    for _ in 0..500 {
        if h.state().tools.as_ref().is_some_and(|t| !t.maps.is_computing() && !t.maps.rows().is_empty()) {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
        h.step();
    }
    let maps = &mut h.state_mut().tools.as_mut().expect("the maps view opened").maps;
    assert!(maps.note.as_deref().unwrap().contains("tick the ones to bring across"));
    // Stands for the user choosing Match maps.
    maps.match_fixture();
    let w = h.state_mut();
    assert_eq!(linked(w)[0], (donor_root, tuned));
    let windows = w.link.as_ref().unwrap().windows;
    assert_eq!(windows[1], into);
    assert!(!w.compare_window.as_ref().unwrap().open);
    let tools = w.tools.as_mut().unwrap();
    assert_eq!(tools.home, 0, "the donor's maps are listed");
    assert_eq!(tools.maps.sides().a.bytes[64], 200, "the donor's image was read");
    assert!(tools.maps.rows()[0].comparable(), "{:?}", tools.maps.rows()[0].row.how);
    assert_eq!(w.app(into).unwrap().grid.image.data()[..], stock[..], "nothing is written yet");
    let tools = w.tools.as_mut().unwrap();
    tools.maps.set_ticked(0, true);
    tools.maps.send_to_import();
    h.run_steps(3);
    let tools = h.state_mut().tools.as_mut().unwrap();
    assert!(tools.import.open);
    tools.import.apply();
    h.run_steps(3);
    let w = h.state_mut();
    let grid = &mut w.app(into).unwrap().grid;
    assert_eq!(&grid.image.data()[64..72], [200; 8]);
    assert_eq!(grid.changes.len(), 1, "one undo step");
    grid.undo();
    assert_eq!(grid.image.data()[..], stock[..]);
    assert_eq!(w.app(windows[0]).unwrap().grid.image.data()[64], 200, "the donor is untouched");
}

#[test]
fn a_read_only_project_takes_no_donor() {
    let dir = TempDir::new("pair-read-only");
    let (a, ..) = fixture(&dir);
    let (b, _, tuned) = donor(&dir, "Donor");
    let _writer = Project::open(&a).unwrap();
    let mut h = harness();
    let ctx = h.ctx.clone();
    h.state_mut().open_document(&ctx, a, None);
    h.run();
    ask(&mut h, version(&b, &tuned), None, Purpose::Donor);
    let w = h.state_mut();
    assert!(w.link.is_none() && w.tools.is_none());
    assert_eq!(w.count(), 2, "the donor was not opened");
}

#[test]
fn a_second_result_goes_beside_the_same_editor_and_not_beside_the_first_result() {
    let dir = TempDir::new("pair-again");
    let (first, _, first_tuned) = donor(&dir, "First");
    let (second, _, second_tuned) = donor(&dir, "Second");
    let (recipient, original, _) = donor(&dir, "Recipient");
    let mut h = harness();
    let ctx = h.ctx.clone();
    let into = h.state_mut().open_document(&ctx, recipient.clone(), Some(original.clone()));
    h.run();
    ask(&mut h, version(&first, &first_tuned), None, Purpose::Donor);
    let w = h.state_mut();
    assert_eq!(w.link.as_ref().expect("a link").windows[1], into);
    assert_ne!(w.last_active, Some(into), "the donor's window came to the front");
    assert_eq!(w.pairing_target(), Some(into));
    // The window in front is now the first donor. The next one still goes into the recipient.
    ask(&mut h, version(&second, &second_tuned), None, Purpose::Donor);
    let w = h.state_mut();
    assert_eq!(linked(w), [(second.clone(), second_tuned.clone()), (recipient.clone(), original.clone())]);
    assert_eq!(w.link.as_ref().unwrap().windows[1], into);
    // The first donor can be chosen again, and compared with the same editor.
    ask(&mut h, version(&first, &first_tuned), None, Purpose::Donor);
    assert_eq!(linked(h.state_mut()), [(first.clone(), first_tuned.clone()), (recipient.clone(), original.clone())]);
    ask(&mut h, version(&second, &second_tuned), None, Purpose::Compare);
    let w = h.state_mut();
    assert_eq!(linked(w), [(recipient, original), (second, second_tuned)]);
    // Any other editor the user goes to is the one used last again.
    let shown = w.link.as_ref().unwrap().windows;
    let other = w.others.iter().map(|o| o.id).find(|id| !shown.contains(id)).expect("the first donor's editor");
    w.focus_editor(&ctx, other);
    assert_eq!(w.pairing_target(), Some(other));
    w.focus_editor(&ctx, shown[1]);
    assert_eq!(w.pairing_target(), Some(into));
    let home = w.others.iter().position(|o| o.id == into).unwrap();
    w.others.remove(home);
    w.last_active = w.paired.map(|(_, result)| result);
    assert_eq!(w.pairing_target(), w.last_active, "a closed editor is not a target");
}

#[test]
fn another_memory_of_a_linked_pair_is_compared_without_losing_the_link() {
    let dir = TempDir::new("pair-memories");
    let mut p = crate::browser::two_memories_for_test(&dir.0);
    let root = p.root().to_path_buf();
    let base = p.root_version_id().to_owned();
    let [first, second] = [0, 1].map(|i| p.manifest().elements[i].element_id.clone());
    let bytes = vec![7; p.working(1).unwrap().len()];
    let saved = p.import_version(&base, 1, bytes, VersionProps::named("Saved")).unwrap();
    p.close();
    let mut h = harness();
    let result = |element: &str| SavedVersion { element: Some(element.to_owned()), ..version(&root, &saved) };
    ask(&mut h, result(&first), Some(version(&root, &base)), Purpose::Compare);
    let windows = h.state().link.as_ref().expect("a link").windows;
    // Both linked editors change memory for the next result. The link must outlive that.
    ask(&mut h, result(&second), Some(version(&root, &base)), Purpose::Compare);
    h.run();
    let w = h.state_mut();
    assert_eq!(w.link.as_ref().expect("still linked").windows, windows);
    assert!(w.compare_window.as_ref().is_some_and(|c| c.open));
    for id in windows {
        assert_eq!(w.app(id).unwrap().grid.element_index, 1);
        assert!(!w.app(id).unwrap().session.unlink);
    }
    // And back, as a donor: the maps view opens and stays.
    ask(&mut h, result(&first), None, Purpose::Donor);
    h.run();
    let w = h.state_mut();
    assert!(w.link.is_some() && w.tools.is_some());
    for id in w.link.as_ref().unwrap().windows {
        assert_eq!(w.app(id).unwrap().grid.element_index, 0);
    }
}
