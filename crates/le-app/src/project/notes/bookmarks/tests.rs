use super::*;
use le_core::Image;

#[test]
fn a_bookmark_is_set_stepped_to_saved_with_the_project_and_cleared() {
    let dir = std::env::temp_dir().join(format!("lt-bookmarks-ui-{}-{:?}", std::process::id(), std::thread::current().id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let root = dir.join("B.ltproj");
    let bytes = vec![0u8; 0x1000];
    let mut project = Project::create(&root, "B", bytes.clone()).unwrap();
    let mut grid = HexGrid::new(Image::new(bytes.clone()));
    let mut ui = NotesUi::default();
    ui.load(Some(&mut project));

    grid.jump(0x100);
    ui.toggle_bookmark(grid.bookmark_cell(), false, &mut grid, Some(&mut project));
    ui.sync(&mut grid);
    assert_eq!(grid.marks.bookmarks().iter().map(|b| b.at).collect::<Vec<_>>(), [0x100]);
    assert!(grid.marks.notes().is_empty(), "a bookmark is not drawn or listed as a note");
    // A numbered bookmark is a stop as well.
    grid.bookmarks.toggle(3, 0x300);
    grid.jump(0);
    grid.step_bookmark(true);
    assert_eq!(grid.cursor, 0x100);
    grid.step_bookmark(true);
    assert_eq!(grid.cursor, 0x300);
    grid.step_bookmark(true);
    assert_eq!((grid.cursor, grid.note.as_deref()), (0x300, Some("no later bookmark")));
    grid.step_bookmark(false);
    assert_eq!(grid.cursor, 0x100);
    grid.step_bookmark(false);
    assert_eq!((grid.cursor, grid.note.as_deref()), (0x100, Some("no earlier bookmark")));

    // Another session finds it, and the same key clears it.
    drop(project);
    let mut project = Project::open(&root).unwrap();
    let mut grid = HexGrid::new(Image::new(bytes.clone()));
    let mut ui = NotesUi::default();
    ui.load(Some(&mut project));
    ui.sync(&mut grid);
    assert_eq!(grid.marks.bookmarks().len(), 1);
    grid.jump(0x100);
    ui.toggle_bookmark(grid.bookmark_cell(), false, &mut grid, Some(&mut project));
    ui.sync(&mut grid);
    assert!(grid.marks.bookmarks().is_empty());
    // A read-only project is left alone.
    ui.toggle_bookmark(grid.bookmark_cell(), true, &mut grid, Some(&mut project));
    assert!(ui.notes.bookmarks(&ui.element).next().is_none());
    drop(project);

    // Without a project a bookmark lasts until the file is closed.
    let mut ui = NotesUi::default();
    ui.load(None);
    ui.toggle_bookmark(0x20..0x21, false, &mut grid, None);
    ui.sync(&mut grid);
    assert_eq!(grid.marks.bookmarks().len(), 1);
    ui.reset();
    assert!(ui.notes.is_empty());
    let _ = std::fs::remove_dir_all(&dir);
}
