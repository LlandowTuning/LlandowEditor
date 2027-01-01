//! Notes and markers are kept in the project's `comments.json` (SPEC3 ADR-3) and survive a reopen; read-only projects refuse to save them.

use std::fs;
use std::path::PathBuf;

use le_core::notes::{NoteKind, Notes};
use le_core::project::{Error, Project};

struct Temp(PathBuf);

impl Temp {
    fn new() -> Self {
        use std::sync::atomic::{AtomicU64, Ordering};
        use std::time::{SystemTime, UNIX_EPOCH};
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let n = format!(
            "{}-{}-{}",
            std::process::id(),
            SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        );
        let dir = std::env::temp_dir().join(format!("lt-notes-test-{n}"));
        fs::create_dir_all(&dir).unwrap();
        Temp(dir)
    }
}

impl Drop for Temp {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn notes_and_markers_are_saved_with_the_project_and_reopen() {
    let t = Temp::new();
    let root = t.0.join("Notes.ltproj");
    let mut p = Project::create(&root, "Notes", vec![0u8; 0x400]).unwrap();
    let element = p.manifest().elements[0].element_id.clone();
    let mut notes = Notes::load(&mut p).unwrap();
    assert!(notes.is_empty());
    let id = notes.add(&element, 0x100..0x110, "torque limiter", NoteKind::Note);
    assert_eq!(notes.add_markers(&element, [0x20..0x22, 0x40..0x42], "find 12 34"), 2);
    notes.save(&mut p).unwrap();
    assert!(p.external_changes().is_empty(), "the project knows it wrote comments.json");
    drop(p);

    let mut p = Project::open(&root).unwrap();
    let mut back = Notes::load(&mut p).unwrap();
    assert_eq!(back.len(), 3);
    assert_eq!(back.get(&id).unwrap().text, "torque limiter");
    assert_eq!(back.of_element(&element).filter(|n| n.kind == NoteKind::Marker).count(), 2);
    back.update(&id, "torque limiter (gear 1)", NoteKind::Note);
    back.clear_markers(&element);
    back.save(&mut p).unwrap();
    drop(p);

    let p = Project::open_read_only(&root).unwrap();
    let mut p = p;
    let ro = Notes::load(&mut p).unwrap();
    assert_eq!(ro.len(), 1);
    assert_eq!(ro.all()[0].text, "torque limiter (gear 1)");
    assert!(matches!(ro.save(&mut p), Err(Error::ReadOnly(_))));
}

#[test]
fn a_comments_file_changed_by_someone_else_is_not_overwritten() {
    let t = Temp::new();
    let root = t.0.join("Clash.ltproj");
    let mut p = Project::create(&root, "Clash", vec![0u8; 0x100]).unwrap();
    let element = p.manifest().elements[0].element_id.clone();
    let mut notes = Notes::load(&mut p).unwrap();
    notes.add(&element, 0..1, "mine", NoteKind::Note);
    fs::write(root.join("comments.json"), "{\"schemaVersion\":1,\"comments\":[{\"x\":1}]}\n").unwrap();
    assert!(matches!(notes.save(&mut p), Err(Error::ExternalChange(_))));
    // Reading again takes their entry in, and keeps it on the next save.
    let mut again = Notes::load(&mut p).unwrap();
    assert_eq!(again.others(), 1);
    again.add(&element, 0..1, "mine", NoteKind::Note);
    again.save(&mut p).unwrap();
    let text = fs::read_to_string(root.join("comments.json")).unwrap();
    assert!(text.contains("\"x\": 1") && text.contains("mine"));
}

#[test]
fn bookmarks_are_saved_with_the_project_and_an_older_notes_file_still_loads() {
    let t = Temp::new();
    let root = t.0.join("Marks.ltproj");
    let p = Project::create(&root, "Marks", vec![0u8; 0x400]).unwrap();
    let element = p.manifest().elements[0].element_id.clone();
    // The file as an editor without bookmarks wrote it: notes only.
    let older = serde_json::json!({"schemaVersion": 1, "comments": [
        {"noteId": "n1", "elementId": element, "space": "file", "offset": 32, "length": 2, "text": "idle speed", "kind": "note"},
        {"noteId": "m1", "elementId": element, "space": "file", "offset": 64, "length": 1, "text": "find 12", "kind": "marker"},
    ]});
    fs::write(root.join("comments.json"), serde_json::to_string_pretty(&older).unwrap()).unwrap();
    drop(p);
    let mut p = Project::open(&root).unwrap();
    let mut notes = Notes::load(&mut p).unwrap();
    assert_eq!((notes.of_element(&element).count(), notes.bookmarks(&element).count(), notes.others()), (2, 0, 0));

    let mark = notes.add_bookmark(&element, 0x200, "rail pressure");
    notes.add_bookmark(&element, 0x20, "");
    notes.save(&mut p).unwrap();
    drop(p);

    let mut p = Project::open(&root).unwrap();
    let back = Notes::load(&mut p).unwrap();
    assert_eq!(back.bookmarks(&element).map(|b| (b.offset, b.text.as_str())).collect::<Vec<_>>(), [(0x20, ""), (0x200, "rail pressure")]);
    assert_eq!(back.get(&mark).unwrap().length, 1);
    // The notes are as they were, and a bookmark on a note's byte is not that note.
    assert_eq!(back.of_element(&element).map(|n| n.note_id.as_str()).collect::<Vec<_>>(), ["n1", "m1"]);
    assert_eq!(back.at(&element, 0x20).map(|n| n.text.as_str()), Some("idle speed"));
    let file: serde_json::Value = serde_json::from_slice(&fs::read(root.join("comments.json")).unwrap()).unwrap();
    assert_eq!(file["schemaVersion"], 1);
}
