//! Drive Workspace, its native viewport passes, and the real project writer
//! together. All project files live in a separate test directory.
use super::*;
use crate::services::extensions::tests::TempDir;
use crate::tests::{PATIENCE, settled, wait_until};
use egui_kittest::{
    Harness,
    kittest::{NodeT, Queryable},
};
use le_core::edit::{Patch, Proposal};
use le_core::project::VersionProps;

mod closing;
mod pairing;
mod searching;

impl Windows {
    pub(crate) fn active_editor_for_test(&mut self) -> &mut EditorWindow {
        self.app(self.last_active.expect("no active editor")).expect("active editor no longer exists")
    }
}

pub(super) fn fixture(dir: &TempDir) -> (PathBuf, String, String) {
    let root = dir.0.join("Car.ltproj");
    let mut p = Project::create(&root, "Car", vec![0; 4096]).unwrap();
    let base = p.versions().working_base_version_id.clone();
    let tuned = p.import_version(&base, 0, vec![9; 4096], VersionProps::named("Stage 1")).unwrap();
    p.close();
    (root, base, tuned)
}

pub(super) fn harness() -> Harness<'static, Windows> {
    let mut first = crate::tests::app(&egui::Context::default());
    first.screen = crate::Screen::Start;
    Harness::builder()
        .with_size([1500., 1000.])
        .with_max_steps(40)
        .with_context_setup(crate::theme::apply)
        .build_ui_state(|ui, w: &mut Windows| w.frame(ui, None), Windows::with_workspace(first))
}

pub(super) fn edit(g: &mut HexGrid, offset: usize, value: u8) {
    g.commit(Proposal {
        label: "set".into(),
        patches: vec![Patch { offset, before: vec![g.image.data()[offset]], after: vec![value] }],
        cells: 1,
        clamped: 0,
        merge_key: None,
    });
}

#[test]
fn workspace_owns_one_writer_and_independent_recoverable_editors() {
    let dir = TempDir::new("workspace-drafts");
    let (root, base, tuned) = fixture(&dir);
    let mut h = harness();
    h.state_mut().first.asks.extend([Ask::OpenVersion(root.clone(), base.clone()), Ask::OpenVersion(root.clone(), tuned.clone())]);
    h.run();
    h.run();
    // The second editable version opens at once, with nothing to confirm.
    assert_eq!(h.state().count(), 3);
    let ctx = h.ctx.clone();
    let w = h.state_mut();
    assert_eq!(w.first.workspace.editors.len(), 2);
    assert_eq!(w.projects.len(), 1);
    assert!(w.first.project.is_none());
    assert!(w.first.workspace.editors.iter().all(|d| d.writable));
    let a = w.others[0].id;
    let b = w.others[1].id;
    assert_eq!(w.open_document(&ctx, root.join("."), Some(base.clone())), a);
    assert_eq!(w.count(), 3);
    assert!(!Project::open(&root).unwrap().is_writable());
    edit(&mut w.app(a).unwrap().grid, 10, 5);
    edit(&mut w.app(b).unwrap().grid, 10, 13);
    h.run();
    h.run();
    let w = h.state_mut();
    assert!(w.first.workspace.editors.iter().all(|d| d.dirty));
    w.app(a).unwrap().grid.undo();
    h.run();
    let w = h.state_mut();
    assert_eq!(w.app(a).unwrap().grid.image.data()[10], 0);
    assert_eq!(w.app(b).unwrap().grid.image.data()[10], 13);
    w.app(a).unwrap().grid.redo();
    w.first.asks.push(Ask::CloseEditor(b));
    h.run();
    h.get_by_label("Cancel").click();
    h.run();
    let w = h.state_mut();
    assert_eq!(w.count(), 3);
    assert_eq!(w.projects.len(), 1);
    assert_eq!(w.open_document(&ctx, root.clone(), Some(tuned.clone())), b);
    assert_eq!(w.app(b).unwrap().grid.image.data()[10], 13);
    // Both journals remain recoverable if the process ends after cancellation.
    drop(h);
    let mut p = Project::open(&root).unwrap();
    assert!(p.is_writable());
    p.activate_draft(&base).unwrap();
    assert_eq!(p.working(0).unwrap()[10], 5);
    assert_eq!(p.original(0).unwrap()[10], 0);
    p.activate_draft(&tuned).unwrap();
    assert_eq!(p.working(0).unwrap()[10], 13);
    assert_eq!(p.version_bytes(&tuned, 0).unwrap()[10], 9);
}

#[test]
fn saved_comparison_follows_merged_edits_and_the_current_original() {
    use crate::compare::side::Reference;
    let dir = TempDir::new("working-reference");
    let (root, base, tuned) = fixture(&dir);
    let mut h = harness();
    let ctx = h.ctx.clone();
    let w = h.state_mut();
    let a = w.open_document(&ctx, root.clone(), Some(base));
    assert!(w.acquire(a));
    let app = w.app(a).unwrap();
    app.compare_with_version(&tuned);
    app.compare.a_reference = Reference::OtherSide;
    app.compare.side_b.as_mut().unwrap().reference = Reference::OtherSide;
    let session = app.grid.session;
    w.park(a);
    h.run();
    h.run();
    for value in [1, 2] {
        let grid = &mut h.state_mut().app(a).unwrap().grid;
        let mut change = Proposal::bytes(&grid.image, 30, &[value], "step").unwrap();
        change.merge_key = Some("step");
        grid.commit(change);
        h.run();
        h.run();
        let w = h.state_mut();
        assert_eq!(w.app(a).unwrap().grid.changes.len(), 1);
        assert_eq!(w.app(a).unwrap().grid.session, session);
        assert_eq!(w.shadow.as_ref().unwrap().grid.image.baseline()[30], value);
    }
    let w = h.state_mut();
    assert_eq!(w.app(a).unwrap().grid.image.original()[30], 0);
    assert_eq!(w.app(a).unwrap().grid.image.reference().unwrap()[30], 9);
    w.app(a).unwrap().compare.a_reference = Reference::None;
    assert!(w.sync_shadow());
    assert_eq!(w.app(a).unwrap().grid.image.reference(), None);
    assert_eq!(w.app(a).unwrap().grid.image.original()[30], 0);
    w.app(a).unwrap().compare.a_reference = Reference::Original;
    w.app(a).unwrap().compare.side_b.as_mut().unwrap().reference = Reference::Original;
    assert!(w.sync_shadow());
    assert_eq!(w.app(a).unwrap().grid.image.baseline()[30], 0);
    w.projects.get_mut(&root).unwrap().set_original(&tuned).unwrap();
    assert!(w.sync_shadow());
    assert_eq!(w.shadow.as_ref().unwrap().grid.image.baseline()[30], 9);
    let grid = &mut w.app(a).unwrap().grid;
    assert_eq!(grid.image.baseline()[30], 9);
    grid.undo();
    assert_eq!(grid.image.data()[30], 0);
    w.unlink();
    let app = w.app(a).unwrap();
    assert!(app.compare.side_b.is_none());
    assert_eq!(app.grid.image.baseline()[30], 9);
    assert!(app.grid.image.reference().is_none());
}

#[test]
fn live_comparison_and_save_move_only_the_chosen_editor() {
    let dir = TempDir::new("workspace-compare");
    let (root, base, tuned) = fixture(&dir);
    let mut h = harness();
    let ctx = h.ctx.clone();
    let w = h.state_mut();
    let a = w.open_document(&ctx, root.clone(), Some(base.clone()));
    let b = w.open_document(&ctx, root.clone(), Some(tuned.clone()));
    w.first.asks.push(Ask::CompareEditors(a, b));
    h.run();
    h.run();
    let w = h.state_mut();
    let cw = w.compare_window.as_mut().unwrap();
    assert_eq!(cw.grid(0).image.data()[20], 0);
    assert_eq!(cw.grid(1).image.data()[20], 9);
    edit(cw.grid(1), 20, 100);
    h.run();
    h.run();
    let w = h.state_mut();
    assert_eq!(w.app(a).unwrap().grid.image.data()[20], 0);
    assert_eq!(w.app(b).unwrap().grid.image.data()[20], 100);
    assert!(w.acquire(b));
    let app = w.app(b).unwrap();
    let p = app.project.as_mut().unwrap();
    assert_eq!(p.working(0).unwrap()[20], 100);
    let saved = p.save_version(VersionProps::named("Stage 2")).unwrap();
    app.reload_image();
    w.park(b);
    h.run();
    let w = h.state_mut();
    assert_eq!(w.open_document(&ctx, root.clone(), Some(saved)), b);
    assert_eq!(w.open_document(&ctx, root.clone(), Some(base)), a);
    let c = w.open_document(&ctx, root, Some(tuned));
    assert_ne!(c, b);
    assert_eq!(w.app(c).unwrap().grid.image.data()[20], 9);
    assert_eq!(w.app(b).unwrap().grid.image.data()[20], 100);
    assert_eq!(w.count(), 4);
}

#[test]
fn map_undo_is_shared_while_value_undo_is_private() {
    use le_core::maps::{MapDef, Origin, Pack};
    let dir = TempDir::new("workspace-maps");
    let (root, base, tuned) = fixture(&dir);
    let mut h = harness();
    let ctx = h.ctx.clone();
    let w = h.state_mut();
    let a = w.open_document(&ctx, root.clone(), Some(base));
    let b = w.open_document(&ctx, root, Some(tuned));
    assert!(w.acquire(a));
    let app = w.app(a).unwrap();
    let p = app.project.as_mut().unwrap();
    let mut pack = Pack::new("User maps", Origin::User);
    pack.maps.push(MapDef::new("Fuel", &p.manifest().elements[0].element_id, 64, 8, 4, le_core::DataMode::U8));
    let id = pack.pack_id.clone();
    assert!(app.maps.put_back(p, vec![(id.clone(), Some(pack.clone()))], None));
    app.maps.undo_steps.push(("create map".into(), vec![le_core::edit::PackChange { pack_id: id, before: None, after: Some(pack) }], None));
    w.park(a);
    h.run();
    let w = h.state_mut();
    assert!(w.app(b).unwrap().grid.map_labels.iter().any(|l| l.text.contains("Fuel")));
    edit(&mut w.app(b).unwrap().grid, 64, 37);
    h.run();
    let w = h.state_mut();
    assert!(w.acquire(b));
    w.app(b).unwrap().undo_map_definition(false);
    w.park(b);
    h.run();
    let w = h.state_mut();
    assert!(w.app(a).unwrap().grid.map_labels.is_empty());
    assert_eq!(w.app(b).unwrap().grid.image.data()[64], 37);
    assert!(w.acquire(a));
    w.app(a).unwrap().undo_map_definition(true);
    w.park(a);
    h.run();
    let w = h.state_mut();
    assert!(!w.app(b).unwrap().grid.map_labels.is_empty());
    w.app(b).unwrap().grid.undo();
    h.run();
    assert_eq!(h.state_mut().app(b).unwrap().grid.image.data()[64], 9);
    assert!(!h.state_mut().app(a).unwrap().grid.map_labels.is_empty());
}

// Give each dialog its own input context. The desktop harness otherwise
// places the two native editor windows on top of each other.
fn checksum_dialog(app: &mut EditorWindow) -> Harness<'_> {
    app.tools.checksums.open = true;
    let mut h = crate::test_harness().with_size([1000., 800.]).with_context_setup(crate::theme::apply).build_ui(move |ui| {
        app.tools.checksums.show(ui.ctx(), &mut app.grid, app.project.as_ref(), app.plugins.providers());
    });
    h.run();
    h.run();
    h
}

#[test]
fn a_new_checksum_block_blocks_switching_and_close_until_cancelled() {
    let dir = TempDir::new("checksum-close");
    let root = dir.0.join("dual.ltproj");
    let mut project = crate::maps_ui::two_elements(&root, &[0; 4096]);
    let base = project.root_version_id().to_owned();
    let tune = project.import_version(&base, 0, vec![1; 4096], VersionProps::named("Tune")).unwrap();
    project.close();
    let mut h = harness();
    let ctx = h.ctx.clone();
    let id = h.state_mut().open_document(&ctx, root, Some(base.clone()));
    h.run();
    let w = h.state_mut();
    assert!(w.acquire(id));
    let app = w.app(id).unwrap();
    {
        let mut ui = checksum_dialog(app);
        ui.get_by_label("Name").click();
        ui.run();
        ui.get_by_label("Name").type_text("Unfinished");
        ui.run();
    }
    app.tools.checksums.open = false;
    assert!(!app.switch_element(1));
    app.work_from_version(&tune);
    assert_eq!(app.grid.element_index, 0);
    assert_eq!(app.project.as_ref().unwrap().versions().working_base_version_id, base);
    assert!(!app.project.as_ref().unwrap().has_working_changes());
    w.park(id);
    w.first.asks.push(Ask::CloseEditor(id));
    h.run_steps(4);
    let w = h.state_mut();
    assert!(w.acquire(id));
    let app = w.app(id).unwrap();
    assert!(app.tools.checksums.open);
    {
        let mut ui = checksum_dialog(app);
        assert_eq!(ui.get_by_label("Name").value().as_deref(), Some("Unfinished"));
        ui.get_by_label("Cancel changes").click();
        ui.run();
    }
    assert!(app.pending_editor_form().is_none());
    assert!(app.switch_element(1));
    w.park(id);
    w.first.asks.push(Ask::CloseEditor(id));
    h.run_steps(4);
    assert!(h.state_mut().app(id).is_none());
}

#[test]
fn saving_checksum_settings_keeps_the_sibling_draft_on_its_own_memory() {
    use le_core::checksum::{Algorithm, Block, ChecksumsFile, Order, Storage};
    use le_core::project::checksums;

    fn rename(h: &mut Harness<'_>, name: &str) {
        h.get_by_label("Edit").click();
        h.run();
        h.get_by_label("Name").click();
        h.run();
        h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
        h.run();
        h.get_by_label("Name").type_text(name);
        h.run();
        assert_eq!(h.get_by_label("Name").value().as_deref(), Some(name));
    }

    let dir = TempDir::new("checksum-siblings");
    let root = dir.0.join("dual.ltproj");
    let mut project = crate::maps_ui::two_elements(&root, &[0; 4096]);
    let base = project.root_version_id().to_owned();
    let tune = project.import_version(&base, 0, vec![1; 4096], VersionProps::named("Tune")).unwrap();
    let mut settings = ChecksumsFile::new();
    for (i, element) in project.manifest().elements.iter().enumerate() {
        let storage = Storage { offset: 16, order: Order::Little, with_complement: true };
        let mut block = Block::new(format!("Memory {i}"), Algorithm::MULTIPOINT, vec![0..8], storage);
        block.element_id.clone_from(&element.element_id);
        settings.blocks.push(block);
    }
    checksums::save(&root, &settings).unwrap();
    project.close();

    let mut h = harness();
    let ctx = h.ctx.clone();
    let w = h.state_mut();
    let a = w.open_document(&ctx, root.clone(), Some(base));
    let b = w.open_document(&ctx, root.clone(), Some(tune));
    h.run();
    let w = h.state_mut();
    assert!(w.acquire(b));
    let app = w.app(b).unwrap();
    assert!(app.switch_element(1));
    rename(&mut checksum_dialog(app), "User draft");
    w.park(b);

    assert!(w.acquire(a));
    let app = w.app(a).unwrap();
    assert!(app.switch_element(0));
    {
        let mut ui = checksum_dialog(app);
        rename(&mut ui, "Memory 0 renamed");
        ui.get_by_label("Save block").click();
        ui.run();
    }
    assert!(app.tools.checksums.blocks_saved);
    w.park(a);
    // The desktop harness shares one viewport between the two open
    // checksum dialogs. Exercise the peer's normal frames before inspecting it.
    h.run_steps(3);
    settings.blocks[0].name = "Memory 0 renamed".into();
    assert_eq!(checksums::load(&root).unwrap(), settings);

    h.state_mut().first.asks.push(Ask::CloseEditor(b));
    h.run_steps(4);
    let w = h.state_mut();
    assert!(w.acquire(b));
    let app = w.app(b).unwrap();
    assert_eq!(app.grid.element_index, 1);
    {
        let mut ui = checksum_dialog(app);
        ui.get_by_label("Memory 1");
        assert!(ui.query_by_label("Memory 0 renamed").is_none());
        assert_eq!(ui.get_by_label("Name").value().as_deref(), Some("User draft"));
        ui.get_by_label("Save block").click();
        ui.run();
    }
    assert!(app.tools.checksums.blocks_saved);
    assert!(!app.tools.checksums.has_pending_changes());
    w.park(b);
    settings.blocks[1].name = "User draft".into();
    assert_eq!(checksums::load(&root).unwrap(), settings);
    w.first.asks.push(Ask::CloseEditor(b));
    h.run_steps(4);
    assert!(h.state_mut().app(b).is_none());
    assert!(h.state_mut().app(a).is_some());
}

#[test]
fn changing_original_notes_and_bookmarks_updates_peers_without_discarding_their_edits() {
    use le_core::notes::NoteKind;
    let dir = TempDir::new("workspace-shared");
    let (root, base, tuned) = fixture(&dir);
    let mut h = harness();
    let ctx = h.ctx.clone();
    let w = h.state_mut();
    let a = w.open_document(&ctx, root.clone(), Some(base));
    let b = w.open_document(&ctx, root, Some(tuned.clone()));
    h.run();
    edit(&mut h.state_mut().app(a).unwrap().grid, 40, 31);
    h.run();
    let w = h.state_mut();
    assert!(w.acquire(b));
    let app = w.app(b).unwrap();
    app.grid.bookmarks.toggle(2, 71);
    app.save_bookmarks();
    assert_eq!(app.notes.add_copies(vec![(60..62, "check here".to_owned(), NoteKind::Note)], app.project.as_mut()), 1);
    app.project.as_mut().unwrap().set_original(&tuned).unwrap();
    app.reload_image();
    w.park(b);
    h.run();
    let app = h.state_mut().app(a).unwrap();
    assert_eq!(app.grid.bookmarks.get(2), Some(71));
    assert_eq!(app.notes.touching(&[60..62])[0].text, "check here");
    assert_eq!(app.grid.image.baseline()[40], 9);
    assert_eq!(app.grid.image.data()[40], 31);
    app.grid.undo();
    h.run();
    assert_eq!(h.state_mut().app(a).unwrap().grid.image.data()[40], 0);
}

#[test]
fn failed_exit_keeps_the_writer_and_the_unsaved_editor_available_for_recovery() {
    use std::io::Write;
    let dir = TempDir::new("workspace-exit");
    let (root, _, _) = fixture(&dir);
    let mut h = harness();
    let ctx = h.ctx.clone();
    let w = h.state_mut();
    let a = w.open_document(&ctx, root.clone(), None);
    std::fs::OpenOptions::new().append(true).open(root.join("working/journal")).unwrap().write_all(b"external edit").unwrap();
    edit(&mut w.app(a).unwrap().grid, 5, 6);
    w.first.asks.push(Ask::Exit);
    h.run();
    let w = h.state_mut();
    assert!(!w.exit_requested);
    assert_eq!(w.projects.len(), 1);
    assert_eq!(w.app(a).unwrap().grid.image.data()[5], 6);
    assert!(w.app(a).unwrap().session.recovery.is_some());
}

#[test]
fn cli_create_without_the_extension_leaves_the_workspace_and_destination_untouched() {
    let dir = TempDir::new("workspace-create");
    let bin = dir.0.join("new.bin");
    let root = dir.0.join("New.ltproj");
    std::fs::write(&bin, vec![12; 4096]).unwrap();
    let mut h = harness();
    h.state_mut().first.session.pending_project = Some(ProjectTarget::Create { root: root.clone(), bin });
    h.run();
    h.run();
    let w = h.state_mut();
    assert_eq!(w.count(), 1);
    assert!(w.first.workspace.enabled && w.first.project.is_none());
    assert!(!root.exists());
}

#[test]
fn queued_creations_wait_for_deferred_files_and_each_review_in_order() {
    use crate::app::launch::{Request, Route, connect};
    use std::time::Duration;
    let dir = TempDir::new("workspace-queued-create");
    let folder = dir.0.join("launch");
    let launch = |request: &Request| connect(&folder, request, Duration::from_secs(1)).unwrap();
    let Route::Start(inbox) = launch(&Request::Workspace) else { panic!() };
    let inputs = [("First", 7), ("Second", 9)].map(|(name, value)| {
        let bin = dir.0.join(format!("{name}.bin"));
        let root = dir.0.join(format!("{name}.ltproj"));
        std::fs::write(&bin, [value; 4096]).unwrap();
        assert!(matches!(launch(&Request::Create { root: root.clone(), bin: bin.clone() }), Route::Delivered));
        (bin, root)
    });
    let mut h = harness();
    let ctx = h.ctx.clone();
    let w = h.state_mut();
    w.accept_launches(inbox, Vec::new());
    w.first.tools.deferred = Some(crate::DeferredFile::Drop(dir.0.join("pending.bin")));
    w.receive_launches(&ctx);
    assert!(!w.first.import_busy());
    assert!(w.first.tools.deferred.take().is_some());
    for (bin, root) in inputs {
        let start = Instant::now();
        while !h.state().first.tools.incoming.as_ref().is_some_and(|i| i.ready()) {
            assert!(
                start.elapsed() < Duration::from_secs(8),
                "missing review for {bin:?}: {:?}",
                crate::flow_tests::problem(&h.state().first)
            );
            h.step();
            std::thread::sleep(Duration::from_millis(5));
        }
        h.run();
        h.get_by_label("Continue").click();
        h.run();
        h.run();
        let first = &h.state().first;
        let dialog = first.tools.new_project.as_ref().unwrap();
        assert_eq!(dialog.bin, bin);
        assert_eq!(dialog.destination.as_ref(), Some(&root));
        assert!(first.tools.incoming.is_none());
        assert_eq!(crate::flow_tests::problem(first), None);
        h.get_by_label("Cancel").click();
        h.step();
        assert!(!root.exists());
    }
    h.run();
    assert!(!h.state().first.import_busy());
}

#[test]
fn launch_requests_share_one_workspace_and_writer_across_scripts_and_the_cli() {
    use crate::app::launch::{Request, Route, connect};
    use std::time::Duration;
    let dir = TempDir::new("script-projects");
    let (root, _, _) = fixture(&dir);
    let other = dir.0.join("Other.ltproj");
    Project::create(&other, "Other", vec![3; 128]).unwrap().close();
    let folder = dir.0.join("launch");
    // A sender waits for the Workspace to draw frames, which a busy PC does slowly.
    let timeout = PATIENCE;
    let Route::Start(inbox) = connect(&folder, &Request::Workspace, timeout).unwrap() else { panic!() };
    let mut h = harness();
    let w = h.state_mut();
    w.first.workspace.page = crate::workspace::Page::OpenProjects;
    w.first.session.pending_project = Some(ProjectTarget::Open(root.clone()));
    w.accept_launches(inbox, vec![other.clone(), root.clone()]);
    settled(&mut h);
    let w = h.state_mut();
    let primary = w.window_of(&root).unwrap();
    assert_eq!(w.last_active, Some(primary));
    assert_eq!(w.first.workspace.editors.len(), 2);
    edit(&mut w.app(primary).unwrap().grid, 17, 47);
    let bin = dir.0.join("ECU read.bin");
    let created = dir.0.join("New.ltproj");
    std::fs::write(&bin, vec![7; 4096]).unwrap();
    let mut senders = Vec::new();
    for request in [
        Request::Projects(vec![other, root.join(".")]),
        Request::Create { root: created.clone(), bin: bin.clone() },
        Request::Binary(bin.clone()),
    ] {
        let folder = folder.clone();
        senders.push(std::thread::spawn(move || {
            assert!(matches!(connect(&folder, &request, timeout), Ok(Route::Delivered)));
        }));
    }
    let wait = Instant::now();
    while senders.iter().any(|t| !t.is_finished()) && wait.elapsed() < timeout {
        h.step();
        std::thread::sleep(Duration::from_millis(25));
    }
    for sender in senders {
        sender.join().unwrap();
    }
    settled(&mut h);
    let w = h.state_mut();
    assert_eq!(w.first.workspace.editors.len(), 2);
    assert_eq!(w.first.workspace.files.len(), 1);
    assert_eq!(w.projects.len(), 2);
    assert!(w.projects.values().all(Project::is_writable));
    assert!(!created.exists(), "no CLI import without extension and consent");
    assert_eq!(w.window_of(&root), Some(primary));
    assert_eq!(w.app(primary).unwrap().grid.image.data()[17], 47);
    let ctx = w.first.ctx.clone();
    w.open_request(&ctx, Request::Binary(bin));
    assert_eq!(w.others.len(), 3);
}

#[test]
fn standalone_file_follows_its_hex_window_without_claiming_a_project() {
    let mut h = harness();
    let w = h.state_mut();
    w.first.screen = crate::Screen::Editor;
    w.first.source = "C:/Reads/stock.bin".into();
    h.run();
    h.run();
    let w = h.state_mut();
    assert!(w.projects.is_empty() && w.first.workspace.editors.is_empty());
    assert_eq!(w.first.workspace.files.len(), 1);
    let file = &w.first.workspace.files[0];
    assert_eq!(file.source, "C:/Reads/stock.bin");
    assert!(!file.dirty);
    let id = file.id;
    let editor = w.app(id).unwrap();
    assert_eq!(name_of(editor), "stock.bin");
    assert_eq!(editor.chrome_state(true).title, "stock.bin  —  LlandowEditor");
    edit(&mut editor.grid, 5, 42);
    assert_eq!(name_of(editor), "stock.bin *");
    assert_eq!(editor.chrome_state(true).title, "stock.bin *  —  LlandowEditor");
    h.run();
    assert!(h.state().first.workspace.files[0].dirty);
    h.state_mut().app(id).unwrap().grid.undo();
    h.run();
    assert!(!h.state().first.workspace.files[0].dirty);
    h.state_mut().first.asks.push(Ask::CloseEditor(id));
    h.run();
    h.run();
    assert!(h.state().first.workspace.files.is_empty());
    assert_eq!(h.state().count(), 1);
}

#[test]
fn log_retry_after_writer_conflict_preserves_the_recording_and_selection() {
    fn wait_for_save(h: &mut Harness<'static, Windows>) {
        wait_until(h, "the recording review to be ready", |h| {
            h.query_by_label("Add to project").is_some_and(|button| !button.accesskit_node().is_disabled())
        });
    }
    let dir = TempDir::new("log-retry");
    let (root, _, tuned) = fixture(&dir);
    let mut h = harness();
    let ctx = h.ctx.clone();
    let path = dir.0.join("Bench.csv");
    std::fs::write(&path, "Time (sec),Speed (rpm)\n0,700\n0.050,901\n0.100,903\n").unwrap();
    let request = crate::project::logs::Request::file(&root, Some(&tuned), None, path.clone());
    h.state_mut().first.logs.start(&ctx, request);
    wait_for_save(&mut h);
    let writer = Project::open(&root).unwrap();
    assert!(writer.is_writable());
    let open = "Open in Analyser after saving";
    h.get_by_label(open).click();
    settled(&mut h);
    std::fs::remove_file(path).unwrap();
    h.get_by_label("Add to project").click();
    wait_until(&mut h, "the refused save", |h| h.query_by_label_contains("Could not save the project log").is_some());
    assert!(writer.attachments().unwrap().is_empty());
    drop(writer);
    h.get_by_label("OK").click();
    wait_for_save(&mut h);
    h.get_by_label("Bench.csv");
    assert_eq!(h.get_by_label(open).accesskit_node().toggled(), Some(egui::accesskit::Toggled::False));
    h.get_by_label("Add to project").click();
    wait_until(&mut h, "the saved recording", |h| h.query_by_label_contains("is associated with the tested binary").is_some());
    h.get_by_label("OK").click();
    wait_until(&mut h, "the review to close", |h| h.query_by_label("Add to project").is_none());
    let p = Project::open_read_only(&root).unwrap();
    let files = p.attachments().unwrap();
    assert_eq!(files.len(), 1);
    assert_eq!(files[0].version_id.as_ref(), Some(&tuned));
    assert!(p.verified_log_path(&files[0]).is_ok());
}

#[test]
fn recording_in_projects_uses_existing_writer_and_keeps_modified_editor() {
    let dir = TempDir::new("log-workspace");
    let (root, base, _) = fixture(&dir);
    let mut h = harness();
    h.state_mut().first.asks.push(Ask::OpenVersion(root.clone(), base.clone()));
    h.run();
    h.run();
    let ctx = h.ctx.clone();
    let id = h.state_mut().open_document(&ctx, root.clone(), Some(base.clone()));
    edit(&mut h.state_mut().app(id).unwrap().grid, 11, 91);
    h.run();
    let path = dir.0.join("Bench.csv");
    std::fs::write(&path, "Time (sec),Speed (rpm)\n0,700\n0.050,901\n0.100,903\n").unwrap();
    let request = crate::project::logs::Request::file(&root, Some(&base), None, path);
    h.state_mut().first.logs.start(&ctx, request);
    let start = std::time::Instant::now();
    loop {
        h.step();
        if h.query_by_label("Add to project").is_some() {
            h.run();
            break;
        }
        assert!(start.elapsed().as_secs() < 15, "Recording review did not open");
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    h.get_by_label("Open in Analyser after saving").click();
    h.run();
    h.get_by_label("Add to project").click();
    h.run();
    h.run();
    let w = h.state_mut();
    let p = &w.projects[&root];
    let files = p.attachments().unwrap();
    assert_eq!(files.len(), 1);
    assert_eq!(files[0].version_id.as_ref(), Some(&base));
    assert_eq!(files[0].log.as_ref().unwrap().binary_sha256, le_core::project::fsio::sha256_hex(&[0; 4096]));
    assert!(p.verified_log_path(&files[0]).is_ok());
    assert_eq!(w.app(id).unwrap().grid.image.data()[11], 91);
    assert!(w.app(id).unwrap().grid.changes.can_undo());
}

#[test]
fn reassigning_a_recording_in_another_editor_disconnects_its_previous_link() {
    let dir = TempDir::new("log-reassigned");
    let (root, base, tuned) = fixture(&dir);
    let mut h = harness();
    let ctx = h.ctx.clone();
    let w = h.state_mut();
    let a = w.open_document(&ctx, root.clone(), Some(base.clone()));
    let b = w.open_document(&ctx, root.clone(), Some(tuned.clone()));
    settled(&mut h);

    let w = h.state_mut();
    assert!(w.acquire(a));
    let first = w.app(a).unwrap();
    let p = first.project.as_mut().unwrap();
    let path = dir.0.join("Bench.csv");
    std::fs::write(&path, "Time (sec),Speed (rpm)\n0,700\n0.050,901\n0.100,903\n").unwrap();
    let log = le_analyser::read_default(&path, None).unwrap();
    let bytes = le_telemetry::native::encode(&log).unwrap();
    let info = le_core::project::attachments::LogInfo {
        original_name: "Bench.csv".into(),
        format: log.format.clone(),
        duration_ms: 100,
        channels: log.channels.len(),
        start_utc_ms: None,
    };
    let element = p.active_element().element_id.clone();
    let sha = le_core::project::fsio::sha256_hex(first.grid.image.data());
    let recording = p.attach_log_checked(&base, &element, &sha, info, &bytes).unwrap();
    first.maps.test_link_recording(p, &recording);
    edit(&mut first.grid, 11, 91);
    first.refresh_recordings(&root);
    w.park(a);
    h.run_steps(3);
    let w = h.state_mut();
    assert!(w.app(a).unwrap().maps.test_has_recording(), "a live edit leaves the tested version unchanged");

    // Isolate the second editor's modal from the shared test viewport.
    assert!(w.acquire(b));
    let second = w.app(b).unwrap();
    second.show_recordings();
    {
        let mut ui = crate::test_harness()
            .with_size([980., 800.])
            .with_context_setup(crate::theme::apply)
            .build_ui(|ui| second.project_logs_ui(ui.ctx()));
        settled(&mut ui);
        ui.get_by_label("Change binary…").click();
        wait_until(&mut ui, "the recording review", |ui| ui.query_by_label("Change association").is_some());
        ui.get_all_by_role(egui::Role::ComboBox).next().expect("Saved version").click();
        settled(&mut ui);
        ui.get_by_label_contains("Stage 1 · ").click();
        settled(&mut ui);
        let open = "Open in Analyser after saving";
        ui.get_by_label(open).click();
        settled(&mut ui);
        assert_eq!(ui.get_by_label(open).accesskit_node().toggled(), Some(egui::accesskit::Toggled::False));
        ui.get_by_label("Change association").click();
        settled(&mut ui);
    }
    w.park(b);
    h.run_steps(3);
    let w = h.state_mut();
    let files = w.projects[&root].attachments().unwrap();
    assert_eq!(files.len(), 1);
    assert_eq!(files[0].attachment_id, recording.attachment_id);
    assert_eq!(files[0].sha256, recording.sha256);
    assert_eq!(files[0].version_id.as_ref(), Some(&tuned));
    let first = w.app(a).unwrap();
    assert!(!first.maps.test_has_recording());
    assert_eq!(first.grid.image.data()[11], 91);
    assert!(first.grid.changes.can_undo());
}

#[test]
fn review_workspace_unlink_restores_both_parked_editors_and_preserves_undo() {
    use crate::compare::{link::Cmd, link_window::Ask as WindowAsk, side::Reference};
    let dir = TempDir::new("review-unlink");
    let (root, base, tuned) = fixture(&dir);
    let mut h = harness();
    let ctx = h.ctx.clone();
    let w = h.state_mut();
    let a = w.open_document(&ctx, root.clone(), Some(base));
    let b = w.open_document(&ctx, root, Some(tuned));
    w.first.asks.push(Ask::CompareEditors(a, b));
    h.run();
    h.run();
    let w = h.state_mut();
    edit(&mut w.app(a).unwrap().grid, 20, 42);
    w.apply_compare_window_asks(vec![WindowAsk::Reference(0, Reference::OtherSide), WindowAsk::Reference(1, Reference::None)], &ctx);
    h.run();
    h.run();
    let w = h.state_mut();
    assert_eq!(w.app(a).unwrap().grid.image.reference().unwrap()[20], 9);
    assert_eq!(w.app(b).unwrap().grid.image.changed_bytes(), 0);
    w.apply_compare_window_asks(vec![WindowAsk::Link(1, Cmd::Unlink)], &ctx);
    h.run();
    h.run();
    let w = h.state_mut();
    assert!(w.link.is_none());
    for (id, value, changed) in [(a, 42, 1), (b, 9, 4096)] {
        let app = w.app(id).unwrap();
        assert!(app.link.is_none() && app.project.is_none());
        let image = &app.grid.image;
        assert_eq!(image.data()[20], value);
        assert_eq!(image.original()[20], 0);
        assert_eq!(image.baseline(), image.original());
        assert!(image.reference().is_none());
        assert_eq!(image.changed_bytes(), changed);
    }
    let grid = &mut w.app(a).unwrap().grid;
    grid.undo();
    assert_eq!(grid.image.data()[20], 0);
}

#[test]
fn review_workspace_unlink_on_peer_close_clears_even_a_byte_identical_reference() {
    use crate::compare::side::Reference;
    let dir = TempDir::new("unlink-peer-close");
    let (root, base, tuned) = fixture(&dir);
    let mut h = harness();
    let ctx = h.ctx.clone();
    let w = h.state_mut();
    let a = w.open_document(&ctx, root.clone(), Some(base.clone()));
    let b = w.open_document(&ctx, root, Some(tuned));
    w.app(b).unwrap().compare.a_reference = Reference::Version(base);
    w.link_editors(a, b);
    h.run();
    let w = h.state_mut();
    let image = &w.app(b).unwrap().grid.image;
    assert_eq!(image.reference(), Some(image.original()));
    w.first.asks.push(Ask::CloseEditor(a));
    h.run();
    h.run();
    let w = h.state_mut();
    assert!(w.link.is_none() && w.app(a).is_none());
    let image = &w.app(b).unwrap().grid.image;
    assert_eq!(image.data()[20], 9);
    assert!(image.reference().is_none());
    assert_eq!(image.baseline(), image.original());
}

#[test]
fn failed_binary_opens_show_the_same_reason_at_startup_and_in_the_workspace() {
    use crate::app::{launch::Request, startup::startup_binary};
    let dir = TempDir::new("launch-errors");
    let mut h = harness();
    let ctx = h.ctx.clone();
    let w = h.state_mut();
    for (name, length, reason) in
        [("missing.bin", None, "Cannot read"), ("empty.bin", Some(0), "empty"), ("oversized.bin", Some((64 << 20) + 1), "67108864")]
    {
        let path = dir.0.join(name);
        if let Some(size) = length {
            std::fs::File::create(&path).unwrap().set_len(size).unwrap();
        }
        let mut message = String::new();
        assert!(startup_binary(&path, |text| message = text.to_owned()).is_none());
        assert!(message.contains(name) && message.contains(reason), "{message}");
        w.open_request(&ctx, Request::Binary(path));
        assert_eq!(w.first.project_problem.take(), Some(message));
        assert!(w.others.is_empty());
    }
    let good = dir.0.join("valid.bin");
    std::fs::write(&good, [3, 4]).unwrap();
    assert_eq!(startup_binary(&good, |_| panic!("Unexpected alert")), Some(vec![3, 4]));
}

#[test]
fn a_binary_queued_during_launch_reaches_the_restarted_workspace() {
    use crate::app::launch::{Request, Route, connect};
    let dir = TempDir::new("deferred-open");
    let folder = dir.0.join("launch");
    let bin = dir.0.join("second file.bin");
    std::fs::write(&bin, [7; 128]).unwrap();
    // Long enough for a busy machine. A second launch that waited for the
    // first, which never answers, would still fail with a timeout.
    let timeout = PATIENCE;
    let Route::Start(Some(first)) = connect(&folder, &Request::Workspace, timeout).unwrap() else { panic!() };
    // No user interface exists yet. The second launch must finish even when
    // the update check never answers and replaces the first process.
    let result = connect(&folder, &Request::Binary(bin.clone()), timeout).unwrap();
    assert!(matches!(result, Route::Delivered));
    drop(first);
    let Route::Start(inbox) = connect(&folder, &Request::Workspace, timeout).unwrap() else { panic!() };
    let mut h = harness();
    h.state_mut().accept_launches(inbox, Vec::new());
    wait_until(&mut h, "the queued binary to open", |h| !h.state().others.is_empty());
    let w = h.state();
    assert_eq!(w.others.len(), 1);
    assert_eq!(w.others[0].app.source, bin.display().to_string());
    assert_eq!(w.others[0].app.grid.image.data(), &[7; 128]);
}
