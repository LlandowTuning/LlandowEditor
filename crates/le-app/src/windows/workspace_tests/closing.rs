use super::*;
use egui_kittest::kittest::NodeT;

fn click(h: &mut Harness<'_, Windows>, name: &str) {
    h.get_by_role_and_label(egui::Role::Button, name).click();
    h.run();
}

// egui_kittest places secondary OS windows over the root window. Inject
// root commands under those windows, then interact with the foreground modal.
fn close_project(h: &mut Harness<'_, Windows>, root: &Path) {
    h.state_mut().first.asks.push(Ask::CloseProject(root.to_owned()));
    h.run();
    h.run();
}

fn open_both(h: &mut Harness<'_, Windows>, root: &Path, original: &str, tuned: &str) -> (u64, u64) {
    let ctx = h.ctx.clone();
    let w = h.state_mut();
    let a = w.open_document(&ctx, root.to_owned(), Some(original.to_owned()));
    let b = w.open_document(&ctx, root.to_owned(), Some(tuned.to_owned()));
    w.first.workspace.page = crate::workspace::Page::OpenProjects;
    h.run();
    h.run();
    (a, b)
}

#[test]
fn close_without_saving_expires_on_batch_cancel_or_a_new_revision() {
    use std::io::Write;
    for changed in [false, true] {
        let dir = TempDir::new("close-recovery");
        let (root, _, _) = fixture(&dir);
        let other = dir.0.join("Other.ltproj");
        Project::create(&other, "Other", vec![0; 4096]).unwrap().close();
        let mut h = harness();
        let ctx = h.ctx.clone();
        let w = h.state_mut();
        let a = w.open_document(&ctx, root.clone(), None);
        let b = w.open_document(&ctx, other.clone(), None);
        std::fs::OpenOptions::new().append(true).open(root.join("working/journal")).unwrap().write_all(b"external edit").unwrap();
        edit(&mut w.app(a).unwrap().grid, 5, 6);
        edit(&mut w.app(b).unwrap().grid, 7, 8);
        w.first.asks.push(Ask::CloseEditor(a));
        h.run();
        h.run();

        // The failed editor and a second modified editor enter one close batch.
        h.state_mut().first.asks.push(Ask::Exit);
        h.get_by_label("Close without saving").click_accesskit();
        h.run();
        h.run();
        h.get_by_label("Other  ·  Original");
        if changed {
            // A late edit while the second prompt is open revokes the first answer.
            edit(&mut h.state_mut().app(a).unwrap().grid, 6, 7);
            click(&mut h, "Discard");
            assert_eq!(h.state_mut().app(a).unwrap().grid.image.data()[6], 7);
        } else {
            click(&mut h, "Cancel");
            h.get_by_label("Keep project open").click_accesskit();
            h.run();
            assert!(h.state_mut().app(a).unwrap().session.recovery.is_none());
            h.state_mut().first.asks.push(Ask::CloseEditor(a));
            h.run();
            h.run();
        }
        let w = h.state_mut();
        assert!(!w.exit_requested && w.closing.is_none());
        assert_eq!(w.others.len(), 2);
        assert_eq!(w.app(b).unwrap().grid.image.data()[7], 8);
        assert!(w.app(a).unwrap().session.recovery.is_some());
        h.get_by_label("Close without saving").click_accesskit();
        h.run();
        assert!(h.state_mut().app(a).is_none());
        assert!(h.state_mut().app(b).is_some());
    }
}

#[test]
fn open_project_list_tracks_live_writers_across_folders_and_versions() {
    let dir = TempDir::new("live-projects");
    let other = TempDir::new("live-other");
    let (root, base, tune) = fixture(&dir);
    let (second, _, _) = fixture(&other);
    let unopened = dir.0.join("Closed.ltproj");
    Project::create(&unopened, "Closed", vec![0; 128]).unwrap().close();
    let mut h = harness();
    let (a, _) = open_both(&mut h, &root, &base, &tune);
    let list = |w: &Windows| w.first.workspace.open_list.as_ref().unwrap().entries().len();
    assert_eq!(list(h.state()), 1);
    h.get_by_label("By window");
    h.get_by_label("Search versions…");
    h.get_by_label("Columns…");
    assert!(h.query_by_label("Recent projects").is_none());
    let ctx = h.ctx.clone();
    let w = h.state_mut();
    let c = w.open_document(&ctx, second.clone(), None);
    w.first.workspace.page = crate::workspace::Page::OpenProjects;
    w.update_properties(&second, &[(String::from("make"), String::from("Example"))].into());
    h.run();
    h.run();
    assert_eq!(list(h.state()), 2);
    let browser = h.state().first.workspace.open_list.as_ref().unwrap();
    assert!(browser.entries().iter().any(|e| e.property("make") == "Example"));
    assert!(browser.entries().iter().all(|e| e.name() != "Closed"));
    h.state_mut().first.asks.push(Ask::CloseEditor(a));
    h.run();
    h.run();
    assert_eq!(list(h.state()), 2);
    h.state_mut().first.asks.push(Ask::CloseEditor(c));
    h.run();
    h.run();
    assert_eq!(list(h.state()), 1);
    assert_eq!(h.state().first.workspace.open_list.as_ref().unwrap().recording_target().unwrap().0, root);
}

fn open_shared_maps(w: &mut Windows, a: u64, b: u64) {
    use le_core::maps::{MapDef, Origin, Pack};
    assert!(w.acquire(a));
    let project = w.app(a).unwrap().project.as_mut().unwrap();
    let mut pack = Pack::new("Tables", Origin::User);
    for (name, at) in [("Fuel", 64), ("Torque", 128)] {
        pack.maps.push(MapDef::new(name, &project.manifest().elements[0].element_id, at, 4, 2, le_core::DataMode::U8));
    }
    project.save_pack(pack.clone()).unwrap();
    w.park(a);
    for id in [a, b] {
        for map in &pack.maps {
            w.app(id).unwrap().maps.open_window(&pack.pack_id, &map.map_id);
        }
    }
}

#[test]
fn closing_a_hex_window_retires_its_native_maps_and_leaves_the_other_versions_maps_open() {
    // Install a renderer on a dedicated thread so the nested native viewports
    // run independently without changing other tests' embedded-window mode.
    std::thread::spawn(|| {
        let dir = TempDir::new("close-native-maps");
        let (root, base, tune) = fixture(&dir);
        let ctx = egui::Context::default();
        crate::theme::apply(&ctx);
        ctx.set_embed_viewports(false);
        egui::Context::set_immediate_viewport_renderer(|ctx, child| {
            let mut input = ctx.input(|i| i.raw.clone());
            input.viewport_id = child.ids.this;
            input.viewports.entry(child.ids.this).or_default().parent = Some(child.ids.parent);
            input.screen_rect = Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1100., 700.)));
            let mut out = ctx.run_ui(input, child.viewport_ui_cb);
            out.textures_delta.clear();
        });
        let mut w = Windows::with_workspace(crate::tests::app(&ctx));
        let a = w.open_document(&ctx, root.clone(), Some(base));
        let b = w.open_document(&ctx, root, Some(tune));
        open_shared_maps(&mut w, a, b);
        let frame = |w: &mut Windows, input| {
            let mut out = ctx.run_ui(input, |ui| w.frame(ui, None));
            out.textures_delta.clear();
            out.viewport_output
        };
        let initial = frame(&mut w, egui::RawInput::default());
        let children =
            |owner| initial.iter().filter_map(|(id, window)| (window.parent == viewport_of(owner)).then_some(*id)).collect::<Vec<_>>();
        let (local, peer) = (children(a), children(b));
        assert_eq!((local.len(), peer.len()), (2, 2));
        let mut input = egui::RawInput::default();
        input.viewports.entry(viewport_of(a)).or_default().events.push(egui::ViewportEvent::Close);
        let closed = frame(&mut w, input);
        assert!(w.app(a).is_none());
        for d in &local {
            assert!(closed[d].commands.contains(&ViewportCommand::Visible(false)));
            assert!(closed[d].commands.contains(&ViewportCommand::Close));
        }
        for d in &peer {
            assert!(!closed[d].commands.contains(&ViewportCommand::Close));
        }
        frame(&mut w, egui::RawInput::default());
        let remaining = frame(&mut w, egui::RawInput::default());
        assert!(local.iter().all(|d| !remaining.contains_key(d)));
        assert!(peer.iter().all(|d| remaining.contains_key(d)));
        assert!(w.app(b).unwrap().maps.sibling_dialogs.is_empty());
    })
    .join()
    .unwrap();
}

#[test]
fn window_colours_stay_with_the_editor_when_an_earlier_window_closes() {
    let dir = TempDir::new("editor-colours");
    let (root, base, tune) = fixture(&dir);
    let mut h = harness();
    let (a, b) = open_both(&mut h, &root, &base, &tune);
    let colour = |w: &Windows, id| w.first.workspace.editors.iter().find(|e| e.id == id).unwrap().colour;
    let (first, second) = (colour(h.state(), a), colour(h.state(), b));
    assert_ne!(first.band(), second.band());
    assert_ne!(first.accent(), second.accent());
    h.state_mut().app(a).unwrap().asks.push(Ask::CloseSelf);
    h.run();
    h.run();
    assert_eq!(colour(h.state(), b), second);
    let ctx = h.ctx.clone();
    let c = h.state_mut().open_document(&ctx, root, Some(base));
    h.run();
    assert_eq!(colour(h.state(), b), second);
    assert_eq!(colour(h.state(), c), first);
    assert_eq!(h.state_mut().app(b).unwrap().maps.window_colour, second);
}

#[test]
fn cancelling_a_workspace_close_keeps_the_map_dialogs() {
    let dir = TempDir::new("cancel-close-maps");
    let (root, base, tune) = fixture(&dir);
    let mut h = harness();
    let (a, b) = open_both(&mut h, &root, &base, &tune);
    open_shared_maps(h.state_mut(), a, b);
    edit(&mut h.state_mut().app(a).unwrap().grid, 64, 1);
    h.state_mut().first.asks.push(Ask::CloseEditor(a));
    h.run();
    h.run();
    click(&mut h, "Cancel");
    for id in [a, b] {
        assert_eq!(h.state_mut().app(id).unwrap().maps.open_window_count(), 2);
    }
    h.state_mut().first.asks.push(Ask::CloseEditor(a));
    h.run();
    h.run();
    click(&mut h, "Discard");
    h.run();
    assert!(h.state_mut().app(a).is_none());
    assert_eq!(h.state_mut().app(b).unwrap().maps.open_window_count(), 2);
}

#[test]
fn save_new_on_close_protects_original_and_leaves_other_editor_intact() {
    let dir = TempDir::new("close-new");
    let (root, base, tune) = fixture(&dir);
    let mut h = harness();
    let (a, b) = open_both(&mut h, &root, &base, &tune);
    let w = h.state_mut();
    assert_eq!(w.first.workspace.trees[&root].len(), 2);
    edit(&mut w.app(a).unwrap().grid, 12, 14);
    edit(&mut w.app(b).unwrap().grid, 13, 15);
    w.first.asks.push(Ask::CloseEditor(a));
    h.run();
    h.run();
    assert!(h.get_by_label("Save over version…").accesskit_node().is_disabled());
    click(&mut h, "Save as new version…");
    click(&mut h, "Cancel");
    assert_eq!(h.state().others.len(), 2);
    h.state_mut().first.asks.push(Ask::CloseEditor(a));
    h.run();
    h.run();
    click(&mut h, "Save as new version…");
    click(&mut h, "Save and close");
    h.run();
    let w = h.state_mut();
    assert_eq!(w.others.len(), 1);
    assert_eq!(w.app(b).unwrap().grid.image.data()[13], 15);
    let p = &w.projects[&root];
    let tree = &w.first.workspace.trees[&root];
    assert_eq!(tree.len(), 3);
    assert_eq!(tree[2].depth, 1);
    assert_eq!(p.version_bytes(&tree[2].id, 0).unwrap()[12], 14);
    assert_eq!(p.version_bytes(&base, 0).unwrap()[12], 0);
    assert_eq!(p.version_bytes(&tune, 0).unwrap()[13], 9);
    h.state_mut().first.asks.push(Ask::OpenVersion(root.clone(), base.clone()));
    h.run();
    assert!(h.state().others.iter().any(|o| o.app.session.document.as_ref().unwrap().version_id == base));
}

#[test]
fn close_project_reviews_all_editors_and_rechecks_before_releasing_the_writer() {
    let dir = TempDir::new("close-project");
    let (root, base, tune) = fixture(&dir);
    let mut h = harness();
    let (a, b) = open_both(&mut h, &root, &base, &tune);
    let w = h.state_mut();
    edit(&mut w.app(b).unwrap().grid, 3, 31);
    w.first.asks.push(Ask::CompareEditors(a, b));
    h.run();
    close_project(&mut h, &root);
    h.get_by_label("Close project?");
    h.get_by_label("The linked comparison will also close.");
    click(&mut h, "Cancel");
    assert_eq!(h.state().others.len(), 2);
    close_project(&mut h, &root);
    click(&mut h, "Close windows");
    click(&mut h, "Save over version…");
    click(&mut h, "Cancel");
    assert_eq!(h.state().projects[&root].version_bytes(&tune, 0).unwrap()[3], 9);
    close_project(&mut h, &root);
    click(&mut h, "Close windows");
    click(&mut h, "Save over version…");
    // The first editor became dirty after the last check.
    edit(&mut h.state_mut().app(a).unwrap().grid, 6, 12);
    click(&mut h, "Overwrite and close");
    h.run();
    assert_eq!(h.state().others.len(), 2);
    h.get_by_label("Car  ·  Original");
    click(&mut h, "Discard");
    h.run();
    let w = h.state();
    assert!(w.projects.is_empty() && w.others.is_empty());
    assert!(w.first.workspace.trees.is_empty() && w.first.workspace.editors.is_empty());
    assert!(w.link.is_none() && w.compare_window.is_none());
    let p = Project::open(&root).unwrap();
    assert!(p.is_writable());
    assert_eq!(p.versions().versions.len(), 2);
    assert_eq!(p.version_bytes(&tune, 0).unwrap()[3], 31);
    assert_eq!(p.version_bytes(&base, 0).unwrap()[6], 0);
    assert!(!p.has_draft_changes(&base));
}

#[test]
fn cancelling_second_prompt_preserves_first_draft_and_saved_versions() {
    for save in [false, true] {
        let dir = TempDir::new("close-cancel-second");
        let (root, base, tune) = fixture(&dir);
        let mut h = harness();
        let (a, b) = open_both(&mut h, &root, &base, &tune);
        edit(&mut h.state_mut().app(a).unwrap().grid, 10, 42);
        edit(&mut h.state_mut().app(b).unwrap().grid, 11, 43);
        close_project(&mut h, &root);
        click(&mut h, "Close windows");
        if save {
            click(&mut h, "Save as new version…");
            click(&mut h, "Save and close");
        } else {
            click(&mut h, "Discard");
        }
        h.run();
        click(&mut h, "Cancel");
        let w = h.state_mut();
        assert_eq!(w.app(a).unwrap().grid.image.data()[10], 42);
        assert_eq!(w.app(b).unwrap().grid.image.data()[11], 43);
        let project = &w.projects[&root];
        assert_eq!(project.versions().versions.len(), 2);
        assert!(project.has_draft_changes(&base) && project.has_draft_changes(&tune));
    }
}

#[test]
fn editing_an_approved_draft_aborts_all_pending_discards() {
    let dir = TempDir::new("close-revalidate-draft");
    let (root, base, tune) = fixture(&dir);
    let mut h = harness();
    let (a, b) = open_both(&mut h, &root, &base, &tune);
    edit(&mut h.state_mut().app(a).unwrap().grid, 10, 42);
    edit(&mut h.state_mut().app(b).unwrap().grid, 11, 43);
    close_project(&mut h, &root);
    click(&mut h, "Close windows");
    click(&mut h, "Discard");
    h.run();
    edit(&mut h.state_mut().app(a).unwrap().grid, 12, 44);
    click(&mut h, "Discard");
    let w = h.state_mut();
    assert_eq!(w.app(a).unwrap().grid.image.data()[12], 44);
    assert_eq!(w.app(b).unwrap().grid.image.data()[11], 43);
    let project = &w.projects[&root];
    assert!(project.has_draft_changes(&base) && project.has_draft_changes(&tune));
}

#[test]
fn closing_does_not_discard_later_edits_or_close_unrelated_projects() {
    let dir = TempDir::new("close-race");
    let (root, base, tune) = fixture(&dir);
    let mut h = harness();
    let (a, b) = open_both(&mut h, &root, &base, &tune);
    let ctx = h.ctx.clone();
    let other = dir.0.join("Other.ltproj");
    Project::create(&other, "Other", vec![2; 1024]).unwrap().close();
    let w = h.state_mut();
    let c = w.open_document(&ctx, other.clone(), None);
    edit(&mut w.app(a).unwrap().grid, 5, 10);
    w.app(a).unwrap().asks.push(Ask::CloseSelf);
    h.run();
    h.run();
    edit(&mut h.state_mut().app(a).unwrap().grid, 6, 11);
    click(&mut h, "Discard");
    let w = h.state_mut();
    assert_eq!(w.others.len(), 3);
    assert_eq!(&w.app(a).unwrap().grid.image.data()[5..7], &[10, 11]);
    w.first.asks.push(Ask::Exit);
    h.run();
    h.run();
    click(&mut h, "Cancel");
    assert!(!h.state().exit_requested);
    h.state_mut().first.asks.push(Ask::CloseProject(root.clone()));
    h.run();
    click(&mut h, "Close windows");
    click(&mut h, "Discard");
    let w = h.state_mut();
    assert!(w.app(a).is_none() && w.app(b).is_none() && w.app(c).is_some());
    assert!(w.projects.contains_key(&other) && !w.projects.contains_key(&root));
}

#[test]
fn project_close_reviews_a_newly_opened_sibling_before_acting() {
    let dir = TempDir::new("close-membership");
    let (root, base, tune) = fixture(&dir);
    let mut h = harness();
    let (a, _) = open_both(&mut h, &root, &base, &tune);
    let ctx = h.ctx.clone();
    let w = h.state_mut();
    let third = w.projects.get_mut(&root).unwrap().import_version(&tune, 0, vec![3; 4096], VersionProps::named("Road")).unwrap();
    edit(&mut w.app(a).unwrap().grid, 5, 27);
    close_project(&mut h, &root);
    click(&mut h, "Close windows");
    h.get_by_label("Save changes before closing?");
    h.state_mut().open_document(&ctx, root.clone(), Some(third));
    h.run();
    h.get_by_label("Close project?");
    click(&mut h, "Cancel");
    assert_eq!(h.state().others.len(), 3);
    assert_eq!(h.state_mut().app(a).unwrap().grid.image.data()[5], 27);
}

#[test]
fn standalone_file_close_rechecks_edits_and_respects_cancel_and_discard() {
    let mut h = harness();
    let w = h.state_mut();
    w.first.screen = crate::Screen::Editor;
    w.first.source = "stock.bin".into();
    h.run();
    let id = h.state().others[0].id;
    let w = h.state_mut();
    edit(&mut w.app(id).unwrap().grid, 5, 42);
    w.first.asks.push(Ask::CloseEditor(id));
    h.run();
    h.run();
    h.get_by_label("Save a copy…");
    click(&mut h, "Cancel");
    assert_eq!(h.state_mut().app(id).unwrap().grid.image.data()[5], 42);
    h.state_mut().first.asks.push(Ask::Exit);
    h.run();
    h.run();
    edit(&mut h.state_mut().app(id).unwrap().grid, 6, 43);
    click(&mut h, "Discard");
    assert!(!h.state().exit_requested);
    assert_eq!(h.state_mut().app(id).unwrap().grid.image.data()[6], 43);
    h.state_mut().app(id).unwrap().asks.push(Ask::CloseSelf);
    h.run();
    h.run();
    click(&mut h, "Discard");
    assert!(h.state().others.is_empty());
}

#[test]
fn workspace_close_minimises_but_final_exit_accepts_the_native_close_event() {
    let dir = TempDir::new("close-exit");
    let (root, base, tune) = fixture(&dir);
    let mut h = harness();
    open_both(&mut h, &root, &base, &tune);
    let native_close = |h: &mut Harness<'_, Windows>| {
        h.input_mut().viewports.get_mut(&ViewportId::ROOT).unwrap().events.push(egui::ViewportEvent::Close);
        h.step();
        h.output().viewport_output[&ViewportId::ROOT].commands.contains(&ViewportCommand::CancelClose)
    };
    assert!(native_close(&mut h));
    h.state_mut().first.asks.push(Ask::Exit);
    assert!(!native_close(&mut h));
    assert!(h.state().exit_requested);
}

#[test]
fn a_pending_save_form_keeps_the_document_open() {
    let dir = TempDir::new("close-form");
    let (root, base, tune) = fixture(&dir);
    let mut h = harness();
    let (a, _) = open_both(&mut h, &root, &base, &tune);
    let w = h.state_mut();
    w.app(a).unwrap().versions.start_save(None);
    w.first.asks.push(Ask::CloseEditor(a));
    h.run();
    assert_eq!(h.state().others.len(), 2);
    assert!(h.state_mut().app(a).unwrap().versions.has_pending_form());
}

#[cfg(feature = "render-tests")]
#[test]
fn render_close_project_dialogs() {
    let Some(dir) = std::env::var_os("LT_RENDER_DIR").map(PathBuf::from) else { return };
    let dir_project = TempDir::new("close-preview");
    let (root, base, tune) = fixture(&dir_project);
    // Render the Workspace viewport alone, as it appears on the desktop.
    let first = crate::tests::app(&egui::Context::default());
    let mut h = crate::test_harness().with_size([1060., 640.]).with_context_setup(crate::theme::apply).build_ui_state(
        |ui, w: &mut Windows| {
            w.share_open_projects();
            w.first.render_frame(ui, None);
            w.run_asks(ui.ctx());
            w.close_workspace_editors(ui.ctx());
        },
        Windows::with_workspace(first),
    );
    let (_, b) = open_both(&mut h, &root, &base, &tune);
    let w = h.state_mut();
    assert!(w.acquire(b));
    edit(&mut w.app(b).unwrap().grid, 21, 86);
    assert!(w.app(b).unwrap().flush_document());
    w.park(b);
    h.run();
    click(&mut h, "Close project");
    h.run();
    h.render().unwrap().save(dir.join("workspace-close-project.png")).unwrap();
    click(&mut h, "Close windows");
    h.run();
    h.render().unwrap().save(dir.join("workspace-close-editor.png")).unwrap();
}

#[test]
fn simultaneous_drafts_offer_distinct_version_names_in_the_same_project() {
    let dir = TempDir::new("close-names");
    let (root, base, tune) = fixture(&dir);
    let mut h = harness();
    let (a, b) = open_both(&mut h, &root, &base, &tune);
    edit(&mut h.state_mut().app(a).unwrap().grid, 10, 42);
    edit(&mut h.state_mut().app(b).unwrap().grid, 11, 43);
    close_project(&mut h, &root);
    click(&mut h, "Close windows");
    for _ in 0..2 {
        click(&mut h, "Save as new version…");
        click(&mut h, "Save and close");
        h.run();
    }
    let project = Project::open(&root).unwrap();
    let names: Vec<_> = project.versions().versions.iter().map(|v| v.name.as_str()).collect();
    assert_eq!(names, ["Original", "Stage 1", "Version 3", "Version 4"]);
}
