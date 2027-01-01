use super::*;
use std::time::Duration;

/// Hold the real detector's reply until the test chooses to deliver it.
/// The worker can finish on either side of the document change.
fn delayed_reply(s: &mut State, name: &str) -> impl FnOnce() -> bool + use<> {
    let mut map = found_table();
    map.name = name.into();
    let (detector, _) = FakeDetector::new(Ok(DetectOutput { maps: vec![map], log: vec![name.into()] }));
    s.window.set_detector(Some(detector));
    s.window.detect_maps(&egui::Context::default(), &s.grid, Some(&s.project));
    let run = s.window.document.running.as_mut().expect("manual detection started");
    let (rx, tx) = Background::waiting();
    let worker = std::mem::replace(&mut run.rx, rx);
    move || {
        let output = worker.wait(Duration::from_secs(5)).expect("detector replied").expect("worker answered").expect("detection succeeded");
        tx.send(Ok(output)).is_ok()
    }
}

/// Open a second project with the same bytes and revision counters.
fn switch_project(s: &mut State) {
    let bytes = s.grid.image.data().to_vec();
    let mut next = Project::create(&s.dir.join("Next.ltproj"), "Next", bytes.clone()).unwrap();
    next.save_pack(Pack::new("Next stock", Origin::User)).unwrap();
    assert_eq!(s.project.pack_generation(), next.pack_generation());
    s.project = next;
    s.grid = HexGrid::new(Image::new(bytes));
}

#[test]
fn discarded_reply_cannot_replace_the_next_projects_preview_or_enter_its_pack() {
    let mut h = harness_with("discard-run", &[], plant_table);
    let s = h.state_mut();
    let old = delayed_reply(s, "Old table");
    s.window.discard_document();
    assert!(!s.window.is_running());
    switch_project(s);

    let new = delayed_reply(s, "New table");
    assert!(new());
    s.window.poll(&s.grid, Some(&s.project));
    assert!(s.window.document.preview.is_some());
    assert!(!old(), "the previous receiver was disconnected");
    h.run();
    assert!(!h.state().window.document.console.iter().any(|line| line.contains("Old table")));
    assert!(found_pack(&h).is_none());
    assert_eq!(h.state().grid.changes.len(), 0);
    click(&mut h, "Add to pack \"Found potential maps\"");
    let pack = found_pack(&h).unwrap();
    assert_eq!(pack.maps.len(), 1);
    assert_eq!(pack.maps[0].name, "New table");
    assert_eq!(h.state().grid.changes.len(), 1);
}

#[test]
fn polling_rechecks_the_document_and_permissions_before_publishing_a_reply() {
    let mut h = harness_with("poll-identity", &["ff-runs"], plant_table);
    let s = h.state_mut();
    s.window.grant_everything();
    // Exercise poll's own checks even if a window has not discarded its run yet.
    let previous = delayed_reply(s, "Previous project");
    switch_project(s);
    assert!(previous());
    s.window.poll(&s.grid, Some(&s.project));
    assert!(s.window.document.preview.is_none());
    assert!(matches!(s.window.document.note, Some((false, _))));

    let revoked = delayed_reply(s, "Previous permissions");
    s.window.manager.grants.revoke("ff-runs");
    s.window.save_grants("Disabled ff-runs.".into());
    let _ = revoked();
    h.run();
    let s = h.state();
    assert!(!s.window.is_running());
    assert!(s.window.document.preview.is_none());
    assert!(!s.window.document.console.iter().any(|line| line.contains("Previous")));
    assert_eq!(s.project.pack_list().count(), 1);
    assert_eq!(s.grid.changes.len(), 0);
}

#[test]
fn discard_clears_document_results_and_queued_work_but_keeps_the_plugin_browser() {
    let mut h = harness_with("document-state", &["ff-runs"], plant_table);
    let s = h.state_mut();
    let ready = delayed_reply(s, "Review this table");
    assert!(ready());
    let p = &mut s.window;
    p.poll(&s.grid, Some(&s.project));
    assert!(p.document.preview.is_some());
    assert!(!p.document.console.is_empty());
    p.grant_everything();
    let key = PluginKey::Module(p.manager.found[0].folder.clone());
    p.open_item(key.clone());
    p.search = "runs".into();
    p.params.insert("min".into(), "98".into());
    p.detector_params.insert("min_cells".into(), "11".into());
    p.save_grants("Preferences saved".into());
    let generation = p.generation();

    p.queue_identification_maps(&le_services::identify::Outcome::Unknown {
        raw: serde_json::json!({"mapOffer":{"id":"cached"},"sha256":le_core::project::fsio::sha256_hex(s.grid.image.data())}),
    });
    assert!(p.has_pending_maps());
    p.report_save_failure(&mut s.grid);
    assert!(p.document.scan_status.is_some());
    p.document.on_selection = true;
    p.document.detector_on_selection = true;
    p.document.note = Some((true, "Detection complete".into()));

    p.discard_document();
    assert!(!p.has_pending_maps());
    assert!(p.document.scan_status.is_none() && p.document.preview.is_none());
    assert!(p.document.console.is_empty() && p.document.note.is_none());
    assert!(!p.document.on_selection && !p.document.detector_on_selection);
    assert!(p.open);
    assert_eq!(p.page, Page::Item(key));
    assert_eq!(p.search, "runs");
    assert_eq!(p.params["min"], "98");
    assert_eq!(p.detector_params["min_cells"], "11");
    assert_eq!(p.note, Some((true, "Preferences saved".into())));
    assert_eq!(p.generation(), generation);
    let found = &p.manager.found[p.picked];
    assert_eq!(found.id(), "ff-runs");
    assert!(p.manager.loaded[&found.hash].is_ok());
    let manifest = found.manifest.as_ref().unwrap();
    assert_eq!(p.manager.grants.status_for(manifest, &found.hash), Status::Granted(manifest.requested()));

    // The in-flight discovery belongs to the desktop too.
    p.rescan();
    assert!(p.is_checking());
    p.discard_document();
    assert!(p.is_checking());
    p.finish_checks();
    assert_eq!(p.manager.found[p.picked].id(), "ff-runs");
}

#[test]
fn unpolled_scan_cannot_import_after_the_pack_changes_or_the_document_closes() {
    let mut h = harness_with("scan-identity", &[], plant_table);
    let (detector, state) = FakeDetector::new(answer(vec![found_table()]));
    let mut registry = ServiceRegistry::new();
    registry
        .add_detector(
            crate::flow_tests::extension("remote", "Signed detection"),
            Arc::new(scans::OnlineDetector { inner: detector, public: false }),
        )
        .unwrap();
    let ctx = h.ctx.clone();
    let s = h.state_mut();
    s.window.provide_for_test(registry);
    s.window.want_detect(&ctx, &s.grid, Some(&s.project));
    h.step();
    wait_for_calls(&state, 1);
    let s = h.state_mut();
    let mut stock = s.project.pack_list().next().unwrap().0.clone();
    stock.maps[0].name = "Reviewed torque limit".into();
    s.project.save_pack(stock.clone()).unwrap();
    wait(&mut h);
    assert_eq!(h.state().project.pack(&stock.pack_id), Some(&stock));
    assert!(found_pack(&h).is_none());

    let s = h.state_mut();
    s.window.want_detect(&ctx, &s.grid, Some(&s.project));
    h.step();
    wait_for_calls(&state, 2);
    let s = h.state_mut();
    assert!(s.window.is_running());
    s.window.discard_document();
    assert!(!s.window.is_running());
    h.run();
    assert!(h.state().window.document.scan_status.is_none());
    assert!(found_pack(&h).is_none());
    assert_eq!(h.state().grid.changes.len(), 0);
}

#[test]
fn moved_maps_invalidate_pending_work_and_reviewed_edits_before_apply() {
    let mut h = harness("map-generation");
    click(&mut h, "Map percentage");
    click(&mut h, "Enable");
    let ctx = h.ctx.clone();
    let move_map = |s: &mut State, address| {
        let mut pack = s.project.pack_list().next().unwrap().0.clone();
        pack.maps[0].address = address;
        s.project.save_pack(pack).unwrap();
    };

    let s = h.state_mut();
    s.grid.cursor = 0x204;
    let original = s.grid.image.data().to_vec();
    s.window.start(&ctx, &s.grid, Some(&s.project));
    assert!(s.window.is_running());
    move_map(s, 0x300);
    s.window.poll(&s.grid, Some(&s.project));
    assert!(!s.window.is_running());
    assert!(s.window.document.preview.is_none());
    assert!(s.window.document.note.as_ref().unwrap().1.contains("Map definitions changed"));

    move_map(s, 0x200);
    s.window.start(&ctx, &s.grid, Some(&s.project));
    wait(&mut h);
    h.get_by_label("Apply edit");
    move_map(h.state_mut(), 0x400);
    h.run();
    h.get_by_label_contains("Map definitions changed");
    assert!(h.query_by_label("Apply edit").is_none());
    let s = h.state_mut();
    // An already queued decision must also be rejected at dispatch.
    s.window.document.accept(Decision::ApplyEdit, &s.window.manager, &mut s.grid, Some(&s.project));
    assert_eq!(s.grid.image.data(), original);
    assert!(s.grid.changes.is_empty());
}

#[test]
fn locking_discards_even_a_queued_plugin_success_and_an_open_preview() {
    let mut h = harness("lock-pending");
    click(&mut h, "Map percentage");
    click(&mut h, "Enable");
    let ctx = h.ctx.clone();
    let s = h.state_mut();
    s.grid.cursor = 0x204;
    s.window.start(&ctx, &s.grid, Some(&s.project));
    let run = s.window.document.running.as_mut().unwrap();
    let (rx, tx) = Background::waiting();
    let worker = std::mem::replace(&mut run.rx, rx);
    let reply = worker.wait(Duration::from_secs(10)).unwrap().unwrap().unwrap();
    assert!(!reply.values.is_empty() || !reply.bytes.is_empty());
    tx.send(Ok(reply)).unwrap();
    s.window.lock();
    assert!(!s.window.is_running());
    h.run();
    assert!(h.state().window.document.preview.is_none());

    let s = h.state_mut();
    s.window.start(&ctx, &s.grid, Some(&s.project));
    wait(&mut h);
    h.get_by_label("Apply edit");
    h.state_mut().window.lock();
    h.run();
    assert!(h.query_by_label("Apply edit").is_none());
    assert!(h.state().grid.changes.is_empty());
}

#[test]
fn missing_selection_does_not_launch_over_the_entire_file() {
    let mut h = harness("missing-selection");
    // Detector commands run only in Find maps. Exercise selection validation on a manual command.
    click(&mut h, "Map percentage");
    click(&mut h, "Enable");
    let ctx = h.ctx.clone();
    let s = h.state_mut();
    assert!(!s.grid.has_selection());
    s.window.document.on_selection = true;
    s.window.start(&ctx, &s.grid, Some(&s.project));
    assert!(!s.window.is_running());
    assert!(s.window.document.note.as_ref().unwrap().1.contains("Select the bytes"));
    let (detector, state) = FakeDetector::new(answer(vec![found_table()]));
    s.window.start_detector(&ctx, &s.grid, Some(&s.project), detector, BTreeMap::new(), true);
    assert!(!s.window.is_running());
    assert_eq!(state.lock().unwrap().calls, 0);
}

#[test]
fn dropping_a_plugin_run_signals_the_worker() {
    let mut h = harness_with("cancel-worker", &["map-percent"], |_| {});
    let s = h.state_mut();
    s.window.grant_everything();
    s.window.pick(0);
    s.window.start(&egui::Context::default(), &s.grid, Some(&s.project));
    let run = s.window.document.running.as_ref().unwrap();
    let Worker::Plugin(cancel) = &run.worker else { panic!("expected a plugin worker") };
    let flag = cancel.clone();
    assert!(!flag.load(std::sync::atomic::Ordering::SeqCst));
    s.window.discard_document();
    assert!(flag.load(std::sync::atomic::Ordering::SeqCst));
}

#[test]
fn withdrawing_the_manual_detector_discards_its_worker_and_preview() {
    let mut h = harness_with("detector-withdrawn", &[], plant_table);
    let s = h.state_mut();
    let old = delayed_reply(s, "Withdrawn");
    s.window.set_detector(None);
    assert!(!old());
    assert!(!s.window.is_running());

    let reply = delayed_reply(s, "Waiting for approval");
    assert!(reply());
    s.window.poll(&s.grid, Some(&s.project));
    assert!(s.window.document.preview.is_some());
    s.window.set_detector(None);
    assert!(s.window.document.preview.is_none());
    assert_eq!(s.grid.changes.len(), 0);
}
