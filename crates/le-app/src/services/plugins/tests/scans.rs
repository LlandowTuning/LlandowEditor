use super::*;
use crate::flow_tests::extension;
use egui_kittest::kittest::NodeT;

fn start(h: &mut Harness<'static, State>) {
    let ctx = h.ctx.clone();
    let s = h.state_mut();
    s.window.open = false;
    s.window.want_detect(&ctx, &s.grid, Some(&s.project));
}

pub(super) fn approve(h: &mut Harness<'static, State>) {
    h.step();
    h.step();
    h.get_by_label("Scan").click();
    h.step();
}

fn finish(h: &mut Harness<'static, State>) {
    for _ in 0..500 {
        h.step();
        if !h.state().window.is_running() {
            h.run();
            return;
        }
        if h.query_by_label("Sync map packs").is_some() {
            // A shorter replacement can move the button while the modal centres.
            for _ in 0..4 {
                h.step();
            }
            h.get_by_label("Sync map packs").click();
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    panic!("scan did not finish");
}

/// Count online calls without sending any files.
pub(super) struct OnlineDetector {
    pub(super) inner: Arc<FakeDetector>,
    pub(super) public: bool,
}

impl MapDetector for OnlineDetector {
    fn info(&self) -> DetectorInfo {
        if self.public {
            DetectorInfo { id: "example-public", name: "Public detection", pack: "Sample public maps", params: &[] }
        } else {
            DetectorInfo { id: "example-online", name: "Online detection", pack: "Sample online maps", params: &[] }
        }
    }

    fn pack_title(&self) -> Option<&'static str> {
        Some(if self.public { "Sample public maps" } else { "Sample online maps" })
    }

    fn uses_network(&self) -> bool {
        true
    }

    fn detect(&self, input: &DetectInput<'_>) -> Result<DetectOutput, String> {
        self.inner.detect(input)
    }
}

fn identification_fixture() -> (Harness<'static, State>, Counted) {
    let mut h = harness_with("identification-review", &[], plant_table);
    let (online, state) = FakeDetector::new(answer(vec![]));
    let mut registry = ServiceRegistry::new();
    registry
        .add_detector(extension("example-public", "Online detection"), Arc::new(OnlineDetector { inner: online, public: true }))
        .unwrap();
    h.state_mut().window.provide_for_test(registry);
    (h, state)
}

mod combined;
mod plugin_selection;

#[test]
fn readers_and_changed_images_leave_the_identification_offer_for_the_matching_writer() {
    let (mut h, state) = identification_fixture();
    let (fake, services) = le_services::testing::FakeServices::new().shared();
    *fake.identification_maps.lock().unwrap() = Some(("example-public", answer(vec![found_table()]).unwrap()));
    let s = h.state_mut();
    let result = le_services::identify::Outcome::Unknown {
        raw: serde_json::json!({
            "status":"unknown", "sha256":le_core::project::fsio::sha256_hex(s.grid.image.data()),
            "mapOffer":{"id":"shared", "count":1}
        }),
    };
    let reader = Project::open_read_only(s.project.root()).unwrap();
    let mut changed = HexGrid::new(Image::new(s.grid.image.data().to_vec()));
    changed.image.set_byte(0, s.grid.image.data()[0] ^ 1);
    for (grid, project) in [(&s.grid, &reader), (&changed, &s.project)] {
        s.window.queue_identification_maps(&result);
        s.window.review_identification_maps(grid, project, &services);
        assert!(!s.window.is_running());
        assert!(fake.identification_maps.lock().unwrap().is_some(), "the cached reply can only be taken once");
    }
    s.window.queue_identification_maps(&result);
    s.window.review_identification_maps(&s.grid, &s.project, &services);
    finish(&mut h);
    assert!(fake.identification_maps.lock().unwrap().is_none());
    assert_eq!(state.lock().unwrap().calls, 0);
    assert_eq!(h.state().project.pack_list().count(), 2);
    assert_eq!(h.state().grid.changes.len(), 1);
}

#[test]
fn identification_imports_only_matching_cached_maps_without_a_second_scan() {
    use sha2::{Digest, Sha256};
    let (mut h, state) = identification_fixture();
    let (fake, services) = le_services::testing::FakeServices::new().shared();
    let sha = format!("{:x}", Sha256::digest(h.state().grid.image.data()));
    for hash in ["0".repeat(64), sha.clone()] {
        let result = le_services::identify::Outcome::Unknown {
            raw: serde_json::json!({
                "status":"unknown", "sha256":hash, "mapOffer":{"label":"Example", "count":1, "id":"fixture"}
            }),
        };
        assert!(crate::services::ident::describe(&result).contains("Example found 1 public map"));
        let mut table = found_table();
        table.y_axis = Some(ProposedAxis::fixed(vec![0., 10., 20., 30.]));
        *fake.identification_maps.lock().unwrap() = Some(("example-public", answer(vec![table]).unwrap()));
        let s = h.state_mut();
        s.window.open = false;
        s.window.queue_identification_maps(&result);
        s.window.review_identification_maps(&s.grid, &s.project, &services);
        finish(&mut h);
        assert_eq!(h.state().project.pack_list().count(), if hash == sha { 2 } else { 1 });
    }
    h.run();
    assert_eq!(state.lock().unwrap().calls, 0);
    assert_eq!(h.state().grid.changes.len(), 1);
    let pack = h.state().project.pack_list().find(|(p, _)| p.name == "Sample public maps").unwrap().0;
    assert_eq!(pack.maps.len(), 1);
    assert!(pack.maps[0].potential && pack.maps[0].name == "KF 6x4");
    assert_eq!(pack.maps[0].y_axis.source, le_core::maps::AxisSource::Fixed { values: vec![0., 10., 20., 30.] });
    assert!(matches!(pack.maps[0].x_axis.source, le_core::maps::AxisSource::Memory { address: 0x2004, .. }));
}

#[test]
fn explicit_scan_runs_all_providers_and_undo_removes_all_selected_packs() {
    let (mut h, local, online) = sources(&["ff-runs"]);
    assert_eq!(online.lock().unwrap().calls, 0);
    assert_eq!(local.lock().unwrap().calls, 0);
    start(&mut h);
    for _ in 0..500 {
        h.step();
        if h.query_by_label("Sync map packs").is_some() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    assert_eq!(h.state().project.pack_list().count(), 1);
    assert_eq!(local.lock().unwrap().calls, 1);
    assert_eq!(online.lock().unwrap().calls, 1);
    finish(&mut h);
    assert_eq!(h.state().project.pack_list().count(), 4);
    assert_eq!(h.state().grid.changes.len(), 1);
    assert!(ff_pack(&h).is_some());
    start(&mut h);
    finish(&mut h);
    assert_eq!(h.state().grid.changes.len(), 1, "duplicate scan must not change packs");
    h.state_mut().grid.undo();
    h.run();
    assert_eq!(h.state().project.pack_list().count(), 1);
}

#[test]
fn one_provider_failure_keeps_other_proposals() {
    let (mut h, local, online) = sources(&["ff-runs"]);
    online.lock().unwrap().answer = Err("Unavailable".into());
    start(&mut h);
    finish(&mut h);
    assert_eq!(local.lock().unwrap().calls, 1);
    assert_eq!(online.lock().unwrap().calls, 1);
    assert!(ff_pack(&h).is_some());
    assert_eq!(h.state().project.pack_list().count(), 3);
    assert_eq!(h.state().grid.changes.len(), 1);
}

#[test]
fn failed_scan_never_mutates() {
    let (mut h, local, online) = sources(&[]);
    local.lock().unwrap().answer = Err("Failed".into());
    online.lock().unwrap().answer = Err("Unavailable".into());
    start(&mut h);
    finish(&mut h);
    assert!(h.state().grid.note.as_deref().is_some_and(|message| message.contains("Scan failed")));
    assert!(h.state().grid.changes.is_empty());
    assert_eq!(h.state().project.pack_list().count(), 1);
}

const SETTING_MANIFEST: &str = r#"
id = "needs-one"
name = "Needs one"
version = "1.0.0"
interface = 1
wasm = "needs_one.wasm"
capabilities = ["maps.propose"]

[[commands]]
id = "find"
title = "Find with a setting"
kind = "detector"

[[settings]]
id = "x"
label = "X"
default = "0"
"#;

/// Fails unless the context handed to `lt_run` holds the setting `x` with the
/// value "1": it looks for that exact pair in the JSON.
const SETTING_MODULE: &str = r#"(module
    (memory (export "memory") 1)
    (data (i32.const 16) "\"settings\":{\"x\":\"1\"}")
    (func (export "lt_ext_version") (result i32) i32.const 1)
    (func (export "lt_alloc") (param i32) (result i32) i32.const 1024)
    (func (export "lt_run") (param $at i32) (param $len i32) (result i32)
        (local $i i32) (local $j i32)
        (block $found
            (loop $next
                (if (i32.gt_u (i32.add (local.get $i) (i32.const 20)) (local.get $len)) (then (return (i32.const 1))))
                (local.set $j (i32.const 0))
                (block $differs
                    (loop $same
                        (br_if $found (i32.eq (local.get $j) (i32.const 20)))
                        (br_if $differs (i32.ne
                            (i32.load8_u (i32.add (i32.add (local.get $at) (local.get $i)) (local.get $j)))
                            (i32.load8_u (i32.add (i32.const 16) (local.get $j)))))
                        (local.set $j (i32.add (local.get $j) (i32.const 1)))
                        (br $same)))
                (local.set $i (i32.add (local.get $i) (i32.const 1)))
                (br $next)))
        i32.const 0))"#;

#[test]
fn find_maps_gives_a_detector_command_its_saved_settings() {
    let mut h = harness_with("detector-settings", &[], |_| {});
    let folder = h.state().dir.join("plugins/needs-one");
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::write(folder.join("plugin.toml"), SETTING_MANIFEST).unwrap();
    std::fs::write(folder.join("needs_one.wasm"), wat::parse_str(SETTING_MODULE).unwrap()).unwrap();
    let window = &mut h.state_mut().window;
    window.rescan();
    window.finish_checks();
    window.grant_everything();
    // The default "0": the detector fails, so nothing is imported.
    start(&mut h);
    finish(&mut h);
    assert_eq!(h.state().grid.note.as_deref(), Some("Scan failed. See scan details."));
    // Saved as the Settings form saves it: the next Find maps run sees "1".
    let manager = &mut h.state_mut().window.manager;
    let manifest = manager.found[0].manifest.clone().unwrap();
    manager.env.set_setting(&manifest, "x", "1").unwrap();
    manager.module_changed(&manifest.id);
    h.run();
    start(&mut h);
    finish(&mut h);
    assert_eq!(h.state().grid.note.as_deref(), Some("Map packs are up to date."));
}

type Counted = Arc<std::sync::Mutex<DetectorState>>;

/// Registration order puts the local source first and the packaged command last.
fn sources(which: &[&str]) -> (Harness<'static, State>, Counted, Counted) {
    let mut h = harness_with("scan-sources", which, plant_table);
    let (local, local_state) = FakeDetector::new(answer(vec![ProposedMap::new("Boost", 0x2200, 4, 2, Storage::U16LoHi)]));
    let (online, online_state) = FakeDetector::new(answer(vec![found_table()]));
    let mut registry = ServiceRegistry::new();
    registry.add_detector(extension("test", "Local detection"), local).unwrap();
    registry
        .add_detector(extension("example-online", "Online detection"), Arc::new(OnlineDetector { inner: online, public: false }))
        .unwrap();
    h.state_mut().window.provide_for_test(registry);
    h.state_mut().window.grant_everything();
    (h, local_state, online_state)
}

fn hold_online(h: &mut Harness<'static, State>, online: &Counted) {
    online.lock().unwrap().hold = true;
    start(h);
    for _ in 0..500 {
        h.step();
        if online.lock().unwrap().calls == 1 {
            h.step();
            h.step();
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    panic!("the second detector did not start");
}

#[test]
fn stop_discards_completed_and_late_results_and_cancels_the_queue() {
    let (mut h, local, online) = sources(&["ff-runs"]);
    hold_online(&mut h, &online);
    assert_eq!(local.lock().unwrap().calls, 1);
    assert!(found_pack(&h).is_none(), "the first answer waits for the batch");
    h.get_by_label("Detecting maps");
    assert!(h.query_by_label("Import selected").is_none());
    h.get_by_label("Stop scan").click();
    h.step();
    h.step();
    assert!(!h.state().window.is_running(), "Stop must not wait on the provider");
    online.lock().unwrap().hold = false;
    h.run();
    h.get_by_label_contains("Scan stopped");
    assert_eq!(h.state().project.pack_list().count(), 1);
    assert_eq!(h.state().grid.changes.len(), 0);
}

#[test]
fn withdrawing_detectors_during_a_scan_discards_staged_and_late_results() {
    let (mut h, local, online) = sources(&["ff-runs"]);
    hold_online(&mut h, &online);
    assert_eq!(local.lock().unwrap().calls, 1);
    // The local answer is staged, the online answer is in flight and the
    // packaged detector would be next. Only the extension is withdrawn.
    h.state_mut().window.provide_for_test(ServiceRegistry::new());
    online.lock().unwrap().hold = false;
    finish(&mut h);
    assert_eq!(h.state().project.pack_list().count(), 1, "only the original stock pack remains");
    assert!(h.state().grid.changes.is_empty());
}

#[test]
fn a_change_to_the_working_file_invalidates_the_whole_scan() {
    let (mut h, _, online) = sources(&["ff-runs"]);
    hold_online(&mut h, &online);
    let g = &mut h.state_mut().grid;
    let edit = Proposal::bytes(&g.image, 0, &[5], "edit").unwrap();
    g.commit(edit);
    online.lock().unwrap().hold = false;
    finish(&mut h);
    assert_eq!(h.state().project.pack_list().count(), 1);
    assert_eq!(h.state().grid.changes.len(), 1, "only the manual edit remains");
}

#[test]
fn selection_scans_use_exact_disjoint_ranges_and_cannot_expand_after_approval() {
    fn result() -> Result<DetectOutput, String> {
        answer(vec![ProposedMap::new("Hidden find", 8, 2, 1, Storage::U8)])
    }
    struct AtCursor(Arc<std::sync::Mutex<Vec<std::ops::Range<usize>>>>);
    impl MapDetector for AtCursor {
        fn info(&self) -> DetectorInfo {
            DetectorInfo { id: "cursor", name: "Cursor scan", pack: "Cursor maps", params: &[] }
        }
        fn supports_selection(&self) -> bool {
            true
        }
        fn uses_network(&self) -> bool {
            true
        }
        fn cursor_defaults(&self) -> Option<std::collections::BTreeMap<String, String>> {
            Some([("mode".to_owned(), "cursor".to_owned())].into())
        }
        fn detect(&self, input: &DetectInput<'_>) -> Result<DetectOutput, String> {
            assert_eq!(input.params["mode"], "cursor");
            *self.0.lock().unwrap() = input.ranges.to_vec();
            result()
        }
    }
    let ranges = Arc::new(std::sync::Mutex::new(Vec::new()));
    let mut h = harness_with("scan-disjoint", &[], plant_table);
    let mut registry = ServiceRegistry::new();
    registry.add_detector(extension("cursor", "Cursor"), Arc::new(AtCursor(ranges.clone()))).unwrap();
    let ctx = h.ctx.clone();
    let s = h.state_mut();
    s.window.provide_for_test(registry);
    s.window.open = false;
    // The target contains a previously hidden row. A visible find outside
    // the selection must survive the targeted scan as well.
    let mut pack = Pack::new(&Pack::scan_name("Cursor maps"), Origin::Scan);
    pack.owner = Some("cursor:Cursor maps".into());
    let element = &s.project.active_element().element_id;
    let out = run_output(result().unwrap(), std::time::Duration::ZERO);
    pack.maps = le_ext::proposals::detected_definitions(&out, element, &s.grid.image, "cursor").0;
    pack.maps.push(MapDef::new("Other", element, 0x510, 4, 1, DataMode::U8));
    let hidden = pack.with_dismissed(std::slice::from_ref(&pack.maps[0].map_id)).unwrap();
    s.project.save_pack(hidden.clone()).unwrap();

    let chosen = vec![8..12, 20..28];
    s.grid.select_ranges(chosen.clone());
    s.window.want_cursor_scan(&ctx, &s.grid, Some(&s.project));
    h.step();
    h.step();
    h.state_mut().grid.select_ranges(vec![12..16]);
    h.step();
    assert!(h.get_by_label("Scan").accesskit_node().is_disabled());
    assert!(ranges.lock().unwrap().is_empty());
    h.state_mut().grid.select_ranges(chosen.clone());
    approve(&mut h);
    finish(&mut h);
    assert_eq!(*ranges.lock().unwrap(), chosen);
    assert_eq!(h.state().project.pack(&pack.pack_id), Some(&hidden));
    assert!(h.state().grid.changes.is_empty());
}

fn resync(h: &mut Harness<'static, State>, owner: &str) {
    let ctx = h.ctx.clone();
    let s = h.state_mut();
    s.window.resync(&ctx, &s.grid, Some(&s.project), owner);
    finish(h);
}

#[test]
fn find_maps_and_resync_keep_hidden_rows_per_provider_across_reopen() {
    let (mut h, local, online) = sources(&[]);
    let proposed = || ProposedMap::new("Boost", 0x2200, 4, 2, Storage::U16LoHi);
    online.lock().unwrap().answer = answer(vec![proposed()]);
    start(&mut h);
    finish(&mut h);
    let project = &mut h.state_mut().project;
    let old = project.pack_list().map(|(p, _)| p).find(|p| p.owner.as_deref().is_some_and(|k| k.starts_with("test:"))).unwrap().clone();
    let owner = old.owner.as_deref().unwrap();
    let ids = std::slice::from_ref(&old.maps[0].map_id);
    let hidden = old.with_dismissed(ids).unwrap();
    project.save_pack(hidden.clone()).unwrap();

    start(&mut h);
    finish(&mut h);
    assert_eq!(h.state().project.pack(&old.pack_id), Some(&hidden));
    assert_eq!(h.state().grid.changes.len(), 1, "an identical scan leaves no new undo step");

    local.lock().unwrap().answer = answer(vec![]);
    resync(&mut h, owner);
    assert_eq!(h.state().project.pack(&old.pack_id), Some(&hidden));
    let mut revised = proposed();
    revised.name = "Updated boost".into();
    revised.factor = 0.25;
    local.lock().unwrap().answer = answer(vec![revised, ProposedMap::new("New", 0x2300, 2, 1, Storage::U8)]);
    resync(&mut h, owner);
    let project = Project::open_read_only(h.state().project.root()).unwrap();
    let refreshed = project.pack(&old.pack_id).unwrap();
    assert_eq!(refreshed.maps.len(), 1);
    assert_eq!(refreshed.maps[0].name, "New");
    let restored = refreshed.with_restored(ids).unwrap();
    let latest = restored.map(&ids[0]).unwrap();
    assert!(latest.potential);
    assert_eq!(latest.name, "Updated boost");
    assert_eq!(latest.factor, 0.25);
    let other = project.pack_list().map(|(p, _)| p).find(|p| p.owner.as_deref().is_some_and(|k| k.starts_with("example-online:"))).unwrap();
    assert_eq!(other.maps[0].name, "Boost");
}

#[test]
fn resync_changes_only_one_provider_preserving_personal_copies_pack_ids_and_visibility() {
    let (mut h, local, online) = sources(&["ff-runs"]);
    local.lock().unwrap().answer =
        answer(vec![ProposedMap::new("Boost", 0x2200, 4, 2, Storage::U16LoHi), ProposedMap::new("Retired", 0x2900, 2, 1, Storage::U8)]);
    start(&mut h);
    finish(&mut h);
    let old =
        h.state().project.pack_list().map(|(p, _)| p).find(|p| p.owner.as_deref().is_some_and(|k| k.starts_with("test:"))).unwrap().clone();
    let owner = old.owner.as_deref().unwrap();
    let mut personal = Pack::new("My maps", le_core::maps::Origin::User);
    let mut copied = old.maps[0].clone();
    copied.map_id = le_core::maps::new_id();
    copied.name = "My tuned boost".into();
    copied.potential = false;
    personal.maps.push(copied);
    let p = &mut h.state_mut().project;
    p.save_pack(personal.clone()).unwrap();
    p.set_pack_enabled(&old.pack_id, false).unwrap();
    let untouched = p.pack_list().filter(|(p, _)| p.pack_id != old.pack_id).map(|(p, _)| p.clone()).collect::<Vec<_>>();
    let mut revised = ProposedMap::new("Changed boost", 0x2200, 4, 2, Storage::U16LoHi);
    revised.factor = 0.25;
    local.lock().unwrap().answer = answer(vec![revised, ProposedMap::new("New", 0x2700, 3, 1, Storage::U8)]);
    resync(&mut h, owner);
    assert_eq!(online.lock().unwrap().calls, 1);
    assert_eq!(local.lock().unwrap().calls, 2);
    let p = Project::open_read_only(h.state().project.root()).unwrap();
    let new = p.pack(&old.pack_id).unwrap();
    assert!(new.is_source());
    assert_eq!(new.maps.len(), 2);
    assert_eq!(new.maps[0].name, "Changed boost");
    assert_eq!(new.maps[0].factor, 0.25);
    assert_eq!(new.maps[0].map_id, old.maps[0].map_id);
    assert_eq!(new.maps[1].name, "New");
    assert!(p.pack_list().any(|(p, enabled)| p.pack_id == old.pack_id && !enabled));
    for pack in &untouched {
        assert_eq!(p.pack(&pack.pack_id), Some(pack));
    }
    drop(p);
    h.state_mut().grid.undo();
    h.run();
    assert_eq!(h.state().project.pack(&old.pack_id), Some(&old));
    assert_eq!(h.state().project.pack(&personal.pack_id), Some(&personal));
}

#[test]
fn resync_retains_last_good_snapshot_on_invalid_partial_or_failed_scan_and_accepts_valid_empty() {
    let (mut h, local, online) = sources(&[]);
    start(&mut h);
    finish(&mut h);
    let old =
        h.state().project.pack_list().map(|(p, _)| p).find(|p| p.owner.as_deref().is_some_and(|k| k.starts_with("test:"))).unwrap().clone();
    let owner = old.owner.as_deref().unwrap();
    for result in [Err("offline".into()), answer(vec![found_table(), ProposedMap::new("bad", 0xFFFF_FFFF, 8, 2, Storage::U8)])] {
        local.lock().unwrap().answer = result;
        resync(&mut h, owner);
        assert_eq!(h.state().project.pack(&old.pack_id), Some(&old));
        assert_eq!(h.state().grid.changes.len(), 1);
    }
    local.lock().unwrap().answer = answer(Vec::new());
    resync(&mut h, owner);
    assert!(
        h.state().project.pack(&old.pack_id).unwrap().maps.is_empty(),
        "note {:?}, calls {}",
        h.state().grid.note,
        local.lock().unwrap().calls
    );
    assert_eq!(h.state().grid.changes.len(), 2);
    assert_eq!(online.lock().unwrap().calls, 1);
    h.state_mut().grid.undo();
    h.run();
    assert_eq!(h.state().project.pack(&old.pack_id), Some(&old));
}
