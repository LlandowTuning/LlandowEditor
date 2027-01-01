use super::*;
use crate::services::extensions::tests::TempDir;
use crate::windows::workspace_tests::{edit, fixture, harness};
use le_core::maps::{MapDef, Origin, Pack};

#[test]
fn named_session_restores_two_versions_and_a_read_only_donor_without_storing_edits() {
    let dir = TempDir::new("workspace-sessions");
    let path = dir.0.join("sessions.json");
    let (root, base, tuned) = fixture(&dir);
    let external = dir.0.join("Donor.ltproj");
    let other = Project::create(&external, "Donor", vec![6; 4096]).unwrap();
    let donor = other.root_version_id().to_owned();
    other.close();
    let mut h = harness();
    let ctx = h.ctx.clone();
    let w = h.state_mut();
    let a = w.open_document(&ctx, root.clone(), Some(base.clone()));
    let b = w.open_document(&ctx, root.clone(), Some(tuned.clone()));
    assert!(w.acquire(a));
    let app = w.app(a).unwrap();
    let p = app.project.as_mut().unwrap();
    let mut pack = Pack::new("Definitions", Origin::User);
    let map = MapDef::new("Torque", &p.active_element().element_id, 128, 4, 2, le_core::DataMode::U8);
    let key = (pack.pack_id.clone(), map.map_id.clone());
    pack.maps.push(map);
    p.save_pack(pack).unwrap();
    app.maps.pick(p, &key.0, &key.1);
    app.maps.open_window(&key.0, &key.1);
    app.grid.move_cursor(128, false);
    app.session.sync_offset = -88;
    app.compare.set_side_b(CompareSide::other_version(&external, &donor).unwrap(), 4096);
    w.park(a);
    w.link_shadow(a);
    w.link.as_mut().unwrap().offset = -32;
    w.link.as_mut().unwrap().connect = false;
    w.last_active = Some(a);
    let mut manager = Manager::load(path.clone()).unwrap();
    manager.name = "Review".into();
    manager.save(w).unwrap();
    assert!(std::fs::metadata(&path).unwrap().len() < 4096);
    manager.name = "Review".into();
    assert!(manager.save(w).is_err());
    // Edits after saving the layout are still recovered by the normal journal.
    edit(&mut w.app(a).unwrap().grid, 20, 27);
    edit(&mut w.app(b).unwrap().grid, 20, 32);
    h.run();
    h.run();
    drop(h);
    let mut h = harness();
    let ctx = h.ctx.clone();
    let mut manager = Manager::load(path).unwrap();
    manager.pending = Some(Restore::new(manager.layouts["Review"].clone()));
    h.state_mut().sessions = Some(manager);
    h.run();
    h.run();
    let w = h.state_mut();
    let report = &w.sessions.as_ref().unwrap().report;
    assert_eq!(report, &["Restored 2 of 2 project windows."]);
    assert_eq!(w.projects.len(), 1);
    assert_eq!(w.others.len(), 2);
    let a = w.open_document(&ctx, root.clone(), Some(base));
    let b = w.open_document(&ctx, root.clone(), Some(tuned));
    assert_eq!(w.app(a).unwrap().grid.image.data()[20], 27);
    assert_eq!(w.app(b).unwrap().grid.image.data()[20], 32);
    let app = w.app(a).unwrap();
    assert_eq!(app.maps.open_map_ids(), vec![key.clone()]);
    assert_eq!(app.maps.picked(), Some((key.0.as_str(), key.1.as_str())));
    assert_eq!(app.grid.cursor, 128);
    assert_eq!(app.session.sync_offset, -88);
    assert_eq!(w.link.as_ref().unwrap().windows, [a, SHADOW]);
    assert_eq!(w.link.as_ref().unwrap().offset, -32);
    assert_eq!(w.shadow.as_ref().unwrap().grid.image.data()[0], 6);
    assert!(Project::open(&external).unwrap().is_writable());
}

#[test]
fn reuses_open_editors_preserves_live_comparison_and_reports_missing_or_replaced_projects() {
    let dir = TempDir::new("session-missing");
    let (root, base, _) = fixture(&dir);
    let external = dir.0.join("Another.ltproj");
    Project::create(&external, "Other", vec![2; 4096]).unwrap().close();
    let mut h = harness();
    let ctx = h.ctx.clone();
    let w = h.state_mut();
    let a = w.open_document(&ctx, root, Some(base));
    let b = w.open_document(&ctx, external, None);
    w.link_editors(a, b);
    w.link.as_mut().unwrap().offset = 67;
    let mut session = Session::capture(w).unwrap();
    w.unlink();
    let mut report = vec![];
    assert!(Restore::new(session.clone()).advance(w, &ctx, &mut report));
    assert_eq!(w.link.as_ref().unwrap().offset, 67);
    assert_eq!(w.link.as_ref().unwrap().windows, [a, b]);
    assert_eq!(w.others.len(), 2);
    session.editors[0].project_id = "different identity".into();
    session.editors[1].root = dir.0.join("Missing.ltproj");
    session.comparison.as_mut().unwrap().offset = 123;
    let mut report = vec![];
    assert!(Restore::new(session).advance(w, &ctx, &mut report));
    assert_eq!(report.len(), 4);
    assert!(report.iter().any(|line| line.contains("Missing.ltproj")));
    assert!(report.iter().any(|line| line.contains("Car.ltproj")));
    assert_eq!(w.link.as_ref().unwrap().offset, 67);
    assert_eq!(w.others.len(), 2);
}

#[test]
fn restore_opens_another_version_of_an_open_project_without_asking() {
    let dir = TempDir::new("session-second");
    let (root, base, tuned) = fixture(&dir);
    let mut h = harness();
    let ctx = h.ctx.clone();
    let w = h.state_mut();
    w.open_document(&ctx, root.clone(), Some(base));
    let mut session = Session::capture(w).unwrap();
    session.editors[0].version_id = tuned.clone();
    let mut report = vec![];
    assert!(Restore::new(session).advance(w, &ctx, &mut report));
    assert_eq!(w.others.len(), 2);
    assert_eq!(w.others[1].app.session.document.as_ref().unwrap().version_id, tuned);
    assert!(report[0].contains("1 of 1"), "{report:?}");
}

#[test]
fn restore_skips_a_pending_byte_without_splitting_it_or_moving_the_cursor() {
    let dir = TempDir::new("pending-hex");
    let (root, base, _) = fixture(&dir);
    let mut h = harness();
    let ctx = h.ctx.clone();
    let id = h.state_mut().open_document(&ctx, root, Some(base));
    h.run();
    let w = h.state_mut();
    let grid = &mut w.app(id).unwrap().grid;
    grid.set_view(Default::default());
    grid.move_cursor(0x100, false);
    let layout = Session::capture(w).unwrap();
    let grid = &mut w.app(id).unwrap().grid;
    grid.move_cursor(0x200, false);
    grid.editing = true;
    grid.type_nibble(0xA);
    h.run();
    let w = h.state_mut();
    let mut report = Vec::new();
    assert!(Restore::new(layout).advance(w, &ctx, &mut report));
    assert!(report.iter().any(|s| s.contains("finish the current edit")), "{report:?}");
    let grid = &mut w.app(id).unwrap().grid;
    assert_eq!(grid.cursor, 0x200);
    grid.type_nibble(0xB);
    assert_eq!(grid.image.data()[0x100], 0);
    assert_eq!(grid.image.data()[0x200], 0xAB);
    grid.undo();
    assert_eq!(grid.image.data()[0x200], 0);
}
#[test]
fn filtered_restore_skips_hidden_cursors_and_reports_the_filter() {
    let dir = TempDir::new("filtered-restore");
    let (root, base, _) = fixture(&dir);
    let mut h = harness();
    let ctx = h.ctx.clone();
    let id = h.state_mut().open_document(&ctx, root, Some(base));
    h.run();
    let w = h.state_mut();
    let app = w.app(id).unwrap();
    app.session.sync_position = true;
    app.grid.move_cursor(256, false);
    let layout = Session::capture(w).unwrap();
    let g = &mut w.app(id).unwrap().grid;
    g.move_cursor(768, false);
    g.set_row_filter(Some(vec![768..784]));
    let mut report = vec![];
    assert!(Restore::new(layout).advance(w, &ctx, &mut report));
    let app = w.app(id).unwrap();
    assert_eq!(app.grid.cursor, 768);
    assert!(app.grid.row_shown(app.grid.cursor));
    assert!(app.grid.row_filter_active());
    assert!(report.iter().any(|s| s.contains("Clear the row filter")));
    assert!(report[0].contains("0 of 1"));
}

#[test]
fn session_changes_persist_and_refuse_a_stale_confirmation() {
    let dir = TempDir::new("session-changes");
    let path = dir.0.join("sessions.json");
    let (root, base, _) = fixture(&dir);
    let mut h = harness();
    let ctx = h.ctx.clone();
    let w = h.state_mut();
    let id = w.open_document(&ctx, root, Some(base));
    let mut manager = Manager::load(path.clone()).unwrap();
    manager.name = "Original".into();
    manager.save(w).unwrap();
    let mut stale = Manager::load(path.clone()).unwrap();
    w.app(id).unwrap().grid.move_cursor(128, false);
    manager.change(LibraryEdit::Replace, w).unwrap();
    assert!(stale.change(LibraryEdit::Delete, w).is_err());
    assert_eq!(read(&path).unwrap()["Original"].editors[0].cursor, 128);
    manager.name = "New name".into();
    manager.change(LibraryEdit::Rename, w).unwrap();
    assert_eq!(manager.selected, "New name");
    assert_eq!(read(&path).unwrap().len(), 1);
    manager.change(LibraryEdit::Delete, w).unwrap();
    assert!(read(&path).unwrap().is_empty());
    assert!(manager.selected.is_empty());
}
