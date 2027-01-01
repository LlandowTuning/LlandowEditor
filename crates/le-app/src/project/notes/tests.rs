use super::*;
use eframe::egui::Modifiers;
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use le_core::Image;

struct State {
    grid: HexGrid,
    notes: NotesUi,
    project: Option<Project>,
    markers: Option<(Vec<Range<usize>>, String)>,
    root: PathBuf,
}

impl Drop for State {
    fn drop(&mut self) {
        self.project = None;
        let _ = std::fs::remove_dir_all(self.root.parent().unwrap());
    }
}

fn temp_root() -> PathBuf {
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::time::{SystemTime, UNIX_EPOCH};
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let n = format!(
        "{}-{}-{}",
        std::process::id(),
        SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    );
    std::env::temp_dir().join(format!("lt-notes-ui-{n}")).join("N.ltproj")
}

fn harness() -> Harness<'static, State> {
    let root = temp_root();
    std::fs::create_dir_all(root.parent().unwrap()).unwrap();
    let bytes: Vec<u8> = (0..0x2000).map(|i| (i % 251) as u8).collect();
    let project = Project::create(&root, "N", bytes.clone()).unwrap();
    let state = State { grid: HexGrid::new(Image::new(bytes)), notes: NotesUi::default(), project: Some(project), markers: None, root };
    let mut h = crate::test_harness().with_size([1200.0, 700.0]).with_context_setup(crate::theme::apply).build_ui_state(
        |ui, s: &mut State| {
            s.grid.handle_keys(ui);
            s.grid.show(ui);
            let markers = s.markers.take();
            s.notes.show(ui.ctx(), &mut s.grid, s.project.as_mut(), markers);
        },
        state,
    );
    h.run();
    h.run();
    h
}

fn key(h: &mut Harness<'static, State>, key: Key, modifiers: Modifiers) {
    h.key_press_modifiers(modifiers, key);
    h.run();
    h.run();
}

fn saved(h: &mut Harness<'static, State>) -> Notes {
    Notes::load(h.state_mut().project.as_mut().unwrap()).unwrap()
}

#[cfg(feature = "render-tests")]
#[test]
fn render_project_notes() {
    let Some(dir) = std::env::var_os("LT_RENDER_DIR").map(PathBuf::from) else { return };
    let mut h = harness();
    let state = h.state_mut();
    state.grid.move_cursor(0x400, false);
    state.notes.notes.add(
        &state.notes.element,
        0x400..0x408,
        "Intake temperature correction under load. Compare both runs once the engine is warm.",
        NoteKind::Note,
    );
    state.markers = Some((vec![0x200..0x202, 0x800..0x802], "find: 12 34".into()));
    h.run();
    key(&mut h, Key::L, Modifiers::COMMAND | Modifiers::SHIFT);
    h.render().unwrap().save(dir.join("project-notes.png")).unwrap();
    key(&mut h, Key::L, Modifiers::COMMAND | Modifiers::SHIFT);
    key(&mut h, Key::N, Modifiers::COMMAND | Modifiers::SHIFT);
    h.render().unwrap().save(dir.join("project-edit-note.png")).unwrap();
}

#[test]
fn a_note_is_added_edited_and_deleted_and_saved_each_time() {
    let mut h = harness();
    {
        let g = &mut h.state_mut().grid;
        g.move_cursor(0x100, false);
        g.move_cursor(0x10F, true);
    }
    key(&mut h, Key::N, Modifiers::COMMAND | Modifiers::SHIFT);
    assert!(h.query_by_label("Text").is_some(), "the editor is open");
    h.get_by_label("Text").type_text("lambda target");
    h.run();
    h.get_by_label("Save").click();
    h.run();
    h.run();
    let n = saved(&mut h);
    assert_eq!(n.len(), 1);
    assert_eq!((n.all()[0].offset, n.all()[0].length, n.all()[0].text.as_str()), (0x100, 0x10, "lambda target"));
    assert_eq!(h.state().grid.marks.notes().len(), 1, "the hex view has it");
    assert_eq!(h.state().grid.note_at(0x108).map(|m| m.title.as_str()), Some("lambda target"));

    // Ctrl+Shift+N on the note opens it again.
    h.state_mut().grid.move_cursor(0x104, false);
    key(&mut h, Key::N, Modifiers::COMMAND | Modifiers::SHIFT);
    h.get_by_label("Text").type_text(" (bank 1)");
    h.run();
    h.get_by_label("Save").click();
    h.run();
    assert_eq!(saved(&mut h).all()[0].text, "lambda target (bank 1)");

    key(&mut h, Key::N, Modifiers::COMMAND | Modifiers::SHIFT);
    h.get_by_label("Delete").click();
    h.run();
    h.run();
    assert!(saved(&mut h).is_empty());
    assert!(h.state().grid.marks.notes().is_empty());
}

#[test]
fn refused_save_keeps_the_draft_and_retry_never_duplicates_it() {
    let mut h = harness();
    key(&mut h, Key::N, Modifiers::COMMAND | Modifiers::SHIFT);
    h.get_by_label("Text").type_text("keep this draft");
    h.run();
    let path = h.state().root.join(le_core::project::COMMENTS);
    let before = std::fs::read(&path).unwrap();
    let external = br#"{"schemaVersion":1,"comments":[],"external":true}"#;
    std::fs::write(&path, external).unwrap();
    h.get_by_label("Save").click();
    h.run();
    h.run();
    assert!(h.state().notes.has_failed_draft());
    assert_eq!(h.state().notes.editor.as_ref().unwrap().text, "keep this draft");
    assert!(h.state().grid.marks.notes().is_empty());
    assert!(h.query_by_label_contains("Notes not saved").is_some());
    assert_eq!(std::fs::read(&path).unwrap(), external);
    std::fs::write(&path, before).unwrap();
    h.get_by_label("Retry").click();
    h.run();
    h.run();
    assert!(!h.state().notes.has_failed_draft());
    let notes = saved(&mut h);
    assert_eq!(notes.len(), 1);
    assert_eq!(notes.all()[0].text, "keep this draft");
}

#[test]
fn an_excessive_marker_request_is_refused_before_copying_its_labels() {
    let mut h = harness();
    h.state_mut().markers = Some(((0..8000).map(|i| i..i + 1).collect(), "A".repeat(9000)));
    h.run();
    assert!(h.state().grid.note.as_deref().unwrap().contains("Markers not saved"));
    assert!(h.state().notes.notes.is_empty());
    assert!(saved(&mut h).is_empty());
}

#[test]
fn the_list_finds_jumps_and_clears_markers_and_search_hits_become_markers() {
    let mut h = harness();
    h.state_mut().markers = Some((vec![0x200..0x202, 0x800..0x802, 0x1000..0x1002], "find: 12 34".into()));
    h.run();
    h.run();
    assert_eq!(saved(&mut h).len(), 3);
    assert!(h.state().grid.note.as_deref().unwrap().contains("3 markers set"));
    // The same hits again add nothing.
    h.state_mut().markers = Some((vec![0x200..0x202], "find: 12 34".into()));
    h.run();
    assert!(h.state().grid.note.as_deref().unwrap().contains("already marked"));
    {
        let s = h.state_mut();
        s.notes.notes.add(&s.notes.element.clone(), 0x400..0x401, "idle speed", NoteKind::Note);
    }
    h.run();
    key(&mut h, Key::L, Modifiers::COMMAND | Modifiers::SHIFT);
    h.run();
    assert!(h.state().notes.list_open);
    h.get_by_label("Find").type_text("idle");
    h.run();
    h.run();
    h.get_by_label_contains("idle speed").click();
    h.run();
    assert_eq!(h.state().grid.cursor, 0x400);
    h.get_by_label("Clear 3 markers").click();
    h.run();
    h.run();
    let left = saved(&mut h);
    assert_eq!(left.len(), 1);
    assert_eq!(left.all()[0].text, "idle speed", "the list's own note was saved with the clear");
    // Alt+Shift+↓ steps to the note from the start.
    h.state_mut().grid.move_cursor(0, false);
    key(&mut h, Key::ArrowDown, Modifiers::ALT | Modifiers::SHIFT);
    assert_eq!(h.state().grid.cursor, 0x400);
}

#[test]
fn editing_a_filtered_note_keeps_its_identity_when_a_shorter_note_overlaps() {
    let mut h = harness();
    let notes = &mut h.state_mut().notes;
    let long = notes.notes.add(&notes.element, 0x400..0x410, "Long note", NoteKind::Note);
    let short = notes.notes.add(&notes.element, 0x400..0x401, "Short note", NoteKind::Note);
    notes.filter = "Long".into();
    notes.list_open = true;
    h.run();
    h.run();
    h.get_by_label("Edit note").click();
    h.run();
    h.run();
    assert_eq!(h.state().notes.editor.as_ref().unwrap().id.as_ref(), Some(&long));
    assert!(!h.state().notes.has_pending_changes());
    h.state_mut().notes.editor.as_mut().unwrap().text = "Long revised".into();
    assert!(h.state().notes.has_pending_changes());
    h.get_by_label("Save").click();
    h.run();
    h.run();
    let disk = saved(&mut h);
    assert_eq!(disk.get(&long).unwrap().text, "Long revised");
    assert_eq!(disk.get(&short).unwrap().text, "Short note");
    h.get_by_label("Edit note").click();
    h.run();
    h.run();
    h.get_by_label("Delete").click();
    h.run();
    h.run();
    let disk = saved(&mut h);
    assert!(disk.get(&long).is_none());
    assert_eq!(disk.get(&short).unwrap().text, "Short note");
}

#[test]
fn reopening_a_note_keeps_drafts_and_switching_requires_a_choice() {
    let mut h = harness();
    let notes = &mut h.state_mut().notes;
    let long = notes.notes.add(&notes.element, 0x600..0x610, "Existing note", NoteKind::Note);
    let short = notes.notes.add(&notes.element, 0x600..0x601, "Short note", NoteKind::Note);
    notes.edit_at(0x608..0x609);
    h.run();
    h.run();
    let notes = &mut h.state_mut().notes;
    notes.editor.as_mut().unwrap().text = "Unfinished".into();
    notes.edit_at(0x609..0x60A);
    assert_eq!(notes.editor.as_ref().unwrap().text, "Unfinished");
    assert!(notes.switch_to.is_none());
    notes.edit_at(0x600..0x601);
    h.run();
    h.run();
    h.get_by_label("Cancel").click();
    h.run();
    let notes = &mut h.state_mut().notes;
    assert_eq!(notes.editor.as_ref().unwrap().text, "Unfinished");
    assert!(notes.switch_to.is_none());
    notes.edit_at(0x600..0x601);
    h.run();
    h.run();
    h.get_by_label("Save").click();
    h.run();
    h.run();
    assert_eq!(saved(&mut h).get(&long).unwrap().text, "Unfinished");
    let notes = &mut h.state_mut().notes;
    assert_eq!(notes.editor.as_ref().unwrap().id.as_ref(), Some(&short));
    notes.editor.as_mut().unwrap().text = "Discard me".into();
    notes.edit_at(0x610..0x611);
    h.run();
    h.run();
    h.get_by_label("Discard").click();
    h.run();
    h.run();
    assert_eq!(saved(&mut h).get(&short).unwrap().text, "Short note");
    let notes = &mut h.state_mut().notes;
    assert!(notes.editor.as_ref().unwrap().id.is_none());
    notes.editor.as_mut().unwrap().text = "New".into();
    notes.edit_at(0x610..0x611);
    assert_eq!(notes.editor.as_ref().unwrap().text, "New");
}
