mod connections;
mod document;
#[cfg(feature = "render-tests")]
mod layout;
mod offers;
mod ribbon;
mod scans;
use super::*;
use crate::services::extensions::tests::{DetectorState, FakeDetector};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use le_core::DataMode;
use le_core::maps::Origin;

fn temp_file(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("le-plugin-settings-{name}-{}-{}", std::process::id(), le_core::maps::new_id()));
    std::fs::create_dir_all(&dir).unwrap();
    dir.join("plugins.json")
}

#[test]
fn plugins_json_is_versioned_like_the_other_per_user_files() {
    // No version: not read, and copied aside before it is overwritten.
    let file = temp_file("old");
    let old = br#"{"folder": "C:/plugins"}"#;
    std::fs::write(&file, old).unwrap();
    assert!(PluginSettings::load_known(&file).is_none());
    let s = PluginSettings { folder: Some(PathBuf::from("C:/plugins")), ..Default::default() };
    s.save(&file).unwrap();
    assert_eq!(std::fs::read(le_core::userfile::unreadable_path(&file, old)).unwrap(), old);
    assert_eq!(PluginSettings::load_known(&file).unwrap().folder, s.folder);
    let text: serde_json::Value = serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
    assert_eq!(text["schemaVersion"], PLUGINS_VERSION);
    // Newer: read for what it names, copied aside once before it is overwritten.
    let newer = br#"{"schemaVersion": 3, "folder": "D:/more", "extra": true}"#;
    std::fs::write(&file, newer).unwrap();
    let s = PluginSettings::load(&file);
    assert_eq!(s.folder, Some(PathBuf::from("D:/more")));
    s.save(&file).unwrap();
    let copy = file.with_file_name("plugins.json.newer-3.bak");
    assert_eq!(std::fs::read(&copy).unwrap(), newer);
    s.save(&file).unwrap();
    assert_eq!(std::fs::read(&copy).unwrap(), newer, "copied once");
    let text: serde_json::Value = serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
    assert_eq!(text["schemaVersion"], PLUGINS_VERSION);
    let _ = std::fs::remove_dir_all(file.parent().unwrap());
}

struct State {
    account: Option<crate::services::extensions::Guarded>,
    window: PluginsWindow,
    grid: HexGrid,
    project: Project,
    dir: PathBuf,
}

impl Drop for State {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

/// A project with one 16-bit 4 × 2 map at 0x200, a plugins folder with
/// both examples, and the window open.
fn harness(name: &str) -> Harness<'static, State> {
    harness_with(name, &["ff-runs", "map-percent"], |_| {})
}

/// As [`harness`], with these plugins installed and `plant` run on the file.
fn harness_with(name: &str, which: &[&str], plant: fn(&mut [u8])) -> Harness<'static, State> {
    let dir = std::env::temp_dir().join(format!("lt-plugins-ui-{name}-{}", le_core::maps::new_id()));
    let plugins = dir.join("plugins");
    le_ext::examples::install(&plugins, which).unwrap();
    let mut bytes = vec![0x11u8; 0x4000];
    for (i, v) in [1000u16, 2000, 3000, 4000, 100, 200, 300, 400].iter().enumerate() {
        bytes[0x200 + i * 2..0x202 + i * 2].copy_from_slice(&v.to_be_bytes());
    }
    bytes[0x1000..0x1100].fill(0xFF);
    plant(&mut bytes);
    let mut project = Project::create(&dir.join("P.ltproj"), "P", bytes.clone()).unwrap();
    let element = project.manifest().elements[0].element_id.clone();
    let mut pack = Pack::new("Stock", Origin::User);
    pack.maps.push(MapDef::new("Torque limit", &element, 0x200, 4, 2, DataMode::U16HiLo));
    project.save_pack(pack).unwrap();
    let mut window = PluginsWindow::with_paths(plugins, None, Some(dir.join("grants.json")), Limits::default());
    window.open = true;
    let state = State { account: None, window, grid: HexGrid::new(Image::new(bytes)), project, dir };
    let mut h = Harness::builder().with_size([900.0, 1000.0]).with_max_steps(32).with_context_setup(crate::theme::apply).build_ui_state(
        |ui, s: &mut State| {
            s.window.pump(ui.ctx());
            s.window.offer_notices(ui);
            if let Some(d) = s.window.show(ui.ctx(), &mut s.grid, Some(&mut s.project), s.account.as_mut()) {
                // As the app does: save the pack and record the step.
                let writes = d.changes.iter().map(|c| (c.pack_id.clone(), c.after.clone())).collect();
                s.project.apply_pack_changes(writes, None, &Default::default()).unwrap();
                s.grid.changes.record_packs(d.label, d.changes);
            }
            s.grid.submit_edits(Some(&mut s.project), &mut crate::maps_ui::MapsUi::new()).unwrap();
        },
        state,
    );
    h.run();
    settle(&mut h);
    h
}

/// Run until the background checks of the plugins have all answered.
fn settle(h: &mut Harness<'static, State>) {
    for _ in 0..1000 {
        h.run();
        if !h.state().window.is_checking() {
            h.run();
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    panic!("the plugin checks did not finish");
}

fn click(h: &mut Harness<'static, State>, label: &str) {
    h.get_by_label(label).scroll_to_me();
    h.run();
    h.get_by_label(label).click();
    h.run();
}

/// A running scan animates a spinner. Step one frame per poll until
/// the worker has answered, then let the final layout settle.
fn wait(h: &mut Harness<'static, State>) {
    for _ in 0..500 {
        h.step();
        if !h.state().window.is_running() {
            h.run();
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    panic!("the plugin did not finish");
}

#[cfg(feature = "render-tests")]
#[test]
fn render_package_review_in_each_theme() {
    use crate::theme::{self, ThemeKind};
    let mut h = harness_with("review-render", &["ff-runs"], |_| {});
    let dir = h.state().dir.clone();
    let out = std::env::var_os("LT_RENDER_DIR").map(PathBuf::from).unwrap_or_else(std::env::temp_dir);
    let path = dir.join("sample.ltplugin");
    let window = &mut h.state_mut().window;
    let host = window.manager.host();
    std::fs::write(&path, le_ext::package::pack(host, &dir.join("plugins/ff-runs")).unwrap()).unwrap();
    let review = le_ext::package::review(host, &dir.join("installed"), &path).unwrap();
    window.open = false;
    window.package = Some(packages::Action::Install(Box::new(review)));
    for kind in ThemeKind::ALL {
        theme::apply_look(&h.ctx, kind, theme::BODY_SIZE);
        h.run();
        h.run();
        h.get_by_label("Install");
        h.render().expect("a graphics adapter").save(out.join(format!("package-{kind:?}.png"))).unwrap();
    }
}

#[test]
fn a_package_is_reviewed_before_install_and_removal_and_is_not_granted() {
    let mut h = harness_with("package", &["ff-runs"], |_| {});
    let dir = h.state().dir.clone();
    let source = dir.join("example.ltplugin");
    let root = dir.join("installed");
    let bytes = le_ext::package::pack(h.state().window.manager.host(), &dir.join("plugins/ff-runs")).unwrap();
    std::fs::write(&source, bytes).unwrap();
    h.state_mut().window.set_folder(root.clone());
    h.state_mut().window.review_package(&source);
    for _ in 0..500 {
        h.run();
        if h.query_by_label("Install").is_some() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    let destination = root.join("ff-runs.ltplugin");
    assert!(!destination.exists());
    h.run();
    click(&mut h, "Install");
    if let Some(packages::Action::Message(info)) = &h.state().window.package {
        assert!(destination.exists(), "{info}");
    } else {
        panic!("install did not complete: review still open = {}", h.state().window.package.is_some());
    }
    click(&mut h, "OK");
    settle(&mut h);
    let manager = &h.state().window.manager;
    assert_eq!(manager.grants.status("ff-runs", &manager.found[0].hash), Status::NotGranted);
    click(&mut h, "Remove package…");
    click(&mut h, "Cancel");
    assert!(destination.exists());
    click(&mut h, "Remove package…");
    click(&mut h, "Remove");
    assert!(!destination.exists() && source.exists());
    assert!(h.state().window.manager.found.is_empty());
}

#[test]
fn sharing_services_preserves_window_local_previews_and_discards_stale_maps() {
    let mut h = harness("shared");
    use_detector(&mut h, answer(vec![found_table()]));
    detect(&mut h);
    wait(&mut h);
    assert!(h.state().window.document.preview.is_some(), "{:?}, {:?}", h.state().window.document.note, h.state().window.document.console);
    let mut other = PluginsWindow::with_paths(h.state().dir.join("empty"), None, None, Limits::default());
    h.state_mut().window.swap_manager(&mut other);
    assert!(other.manager.found.iter().any(|f| f.id() == "ff-runs"));
    assert!(other.document.preview.is_none());
    h.state_mut().window.swap_manager(&mut other);
    assert!(h.state().window.document.preview.is_some());
    let edit = Proposal::bytes(&h.state().grid.image, 0x1080, &[0x11], "split").unwrap();
    h.state_mut().grid.commit(edit);
    h.run();
    h.get_by_label_contains("Detect maps again");
    assert!(h.query_by_label_contains("Add to pack").is_none());
    assert!(ff_pack(&h).is_none());
    h.state_mut().window.discard_document();
    assert!(h.state().window.document.preview.is_none());
}

#[test]
fn a_built_in_item_shares_the_list_and_its_toggle_writes_the_block_list() {
    use crate::services::extensions::tests::{FakeFactory, TempDir};
    use crate::services::extensions::{Blocked, FILE_NAME};
    // The example modules have not yet been enabled.
    let mut h = harness("no-extensions");
    assert!(h.query_by_label("Built-in").is_none());
    assert!(h.query_by_label("Disable").is_none());
    // With one on offer it is listed in the window, ahead of the plugins.
    let dir = TempDir::new("plugins-window");
    let (factory, _) = FakeFactory::new("fake");
    let (_running, registry) = crate::services::extensions::tests::start_with(vec![factory], Some(&dir.0), false, false, &[]);
    h.state_mut().window.extensions = registry;
    h.run();
    h.get_by_label("Built-in");
    h.get_by_label("Fake 1.2.3");
    h.get_by_label("by Fakers Ltd");
    h.get_by_label("Does fake things.");
    assert!(h.query_by_label("Find 0xFF runs").is_some(), "the plugins are still listed");
    click(&mut h, "Disable");
    h.get_by_label("Restart the editor to disable this extension. It keeps running until then.");
    assert!(Blocked::load(&dir.0.join(FILE_NAME)).is_blocked("fake"));
}

#[test]
fn lists_plugins_with_what_they_ask_for_and_grants_nothing_by_default() {
    let mut h = harness("list");
    assert!(h.query_by_label("Find 0xFF runs").is_some());
    h.get_by_label(Capability::ImageRead.describe());
    click(&mut h, "Map percentage");
    h.get_by_label(Capability::MapsRead.describe());
    assert!(h.query_by_label("Run").is_none());
    click(&mut h, "Enable");
    let w = &h.state().window;
    let f = &w.manager.found[w.picked];
    let m = f.manifest.as_ref().unwrap();
    assert_eq!(w.manager.grants.status_for(m, &f.hash), Status::Granted(m.requested()));
    h.get_by_label("Run");
    click(&mut h, "Disable");
    assert!(h.query_by_label("Run").is_none());
    h.get_by_label("Enable");
}

#[test]
fn map_percent_previews_then_applies_as_one_undo_step() {
    let mut h = harness("percent");
    click(&mut h, "Map percentage");
    click(&mut h, "Enable");
    h.get_by_label("Disable");
    h.state_mut().grid.cursor = 0x204;
    click(&mut h, "Run");
    wait(&mut h);
    assert!(h.query_by_label_contains("Map percentage: Add 1% to the selected map: 8 cells change").is_some());
    assert!(h.query_by_label_contains("000002").is_some(), "the changed bytes are listed");
    assert_eq!(h.state().grid.image.data()[0x200..0x202], 1000u16.to_be_bytes(), "nothing changes before Apply");
    click(&mut h, "Apply edit");
    let v = |h: &Harness<'static, State>, i: usize| {
        u16::from_be_bytes([h.state().grid.image.data()[0x200 + 2 * i], h.state().grid.image.data()[0x201 + 2 * i]])
    };
    assert_eq!((0..8).map(|i| v(&h, i)).collect::<Vec<_>>(), vec![1010, 2020, 3030, 4040, 101, 202, 303, 404]);
    assert_eq!(h.state().grid.changes.len(), 1, "one undo step");
    h.state_mut().grid.undo();
    h.run();
    assert_eq!(v(&h, 0), 1000);
    assert_eq!(v(&h, 7), 400);
}

#[test]
fn a_local_detector_command_is_refused_even_with_a_grant() {
    let mut h = harness("ff");
    grant_ff_runs(&mut h);
    let s = h.state_mut();
    s.window.start(&egui::Context::default(), &s.grid, Some(&s.project));
    assert!(!s.window.is_running());
    assert!(s.window.document.note.as_ref().is_some_and(|(_, message)| message.contains("Find maps")));
    assert!(ff_pack(&h).is_none());
}

#[test]
fn a_detectors_page_points_to_find_maps_and_has_no_run_form() {
    let mut h = harness("detector-page");
    grant_ff_runs(&mut h);
    h.get_by_label("Runs from Maps > Find maps.");
    h.get_by_label("Find maps…");
    for gone in ["Run", "Whole file", "Longer than (bytes)"] {
        assert!(h.query_all_by_label(gone).next().is_none(), "{gone} is still on a detector's page");
    }
    // An ordinary command keeps its form.
    click(&mut h, "Map percentage");
    click(&mut h, "Enable");
    h.get_by_label("Run");
    h.get_by_label("Whole file");
}

fn grant_ff_runs(h: &mut Harness<'static, State>) {
    click(h, "Find 0xFF runs");
    click(h, "Enable");
}

/// The pack ff-runs owns, by owner rather than by name.
fn ff_pack(h: &Harness<'static, State>) -> Option<Pack> {
    h.state().project.pack_list().find(|(p, _)| p.owner.as_deref() == Some("ff-runs:")).map(|(p, _)| p.clone())
}

/// A Bosch-style 6 × 4 table at 0x2000, little-endian: the counts, the X
/// and Y breakpoints, then the values.
fn plant_table(data: &mut [u8]) {
    let mut words: Vec<u16> = vec![6, 4];
    words.extend((0..6).map(|i| 800 + i * 400));
    words.extend((0..4).map(|i| 20 + i * 30));
    words.extend((0..24).map(|i| 500 + (i % 6) * 40 + (i / 6) * 25));
    for (i, w) in words.iter().enumerate() {
        data[0x2000 + i * 2..0x2002 + i * 2].copy_from_slice(&w.to_le_bytes());
    }
}

/// The window's detector, as the app hands it over each frame.
fn use_detector(h: &mut Harness<'static, State>, answer: Result<DetectOutput, String>) -> Arc<std::sync::Mutex<DetectorState>> {
    let (detector, state) = FakeDetector::new(answer);
    h.state_mut().window.set_detector(Some(detector));
    h.run();
    state
}

/// What the fake finds in [`plant_table`]: its 6 x 4 table, axes and all.
fn found_table() -> ProposedMap {
    let mut m = ProposedMap::new("KF 6x4", 0x2000 + 4 + 12 + 8, 6, 4, Storage::U16LoHi);
    m.folder = "Tables".into();
    m.x_axis = Some(ProposedAxis::at(0x2004, Storage::U16LoHi));
    m.y_axis = Some(ProposedAxis::at(0x2010, Storage::U16LoHi));
    m
}

fn answer(maps: Vec<ProposedMap>) -> Result<DetectOutput, String> {
    Ok(DetectOutput { maps, log: vec!["1 table found".into()] })
}

#[test]
fn native_detection_evidence_is_bound_to_the_scanned_image_and_saved_in_the_pack() {
    let mut map = found_table();
    map.evidence = Some(le_services::detect::Evidence {
        method: "header".into(),
        confidence: Some(87),
        role: Some("correction".into()),
        bank: Some("A".into()),
        ..Default::default()
    });
    let result = run_output(answer(vec![map]).unwrap(), std::time::Duration::ZERO);
    let image = Image::new(vec![0; 0x4000]);
    let (defs, bad) = le_ext::proposals::detected_definitions(&result, "e", &image, "test-detector");
    assert!(bad.is_empty());
    let mut pack = Pack::new("lab", Origin::Scan);
    pack.maps = defs;
    let reloaded: Pack = serde_json::from_slice(&serde_json::to_vec(&pack).unwrap()).unwrap();
    let info = reloaded.maps[0].evidence.as_ref().unwrap();
    assert_eq!(info.detector, "test-detector");
    assert_eq!(info.method, "header");
    assert_eq!(info.confidence, Some(87));
    assert_eq!(info.bank.as_deref(), Some("A"));
    assert_eq!(info.source_sha256, le_core::project::fsio::sha256_hex(image.data()));
    assert!(reloaded.maps[0].potential);
}

fn detect(h: &mut Harness<'static, State>) {
    let ctx = h.ctx.clone();
    let s = h.state_mut();
    s.window.detect_maps(&ctx, &s.grid, Some(&s.project));
    h.run();
}

fn found_pack(h: &Harness<'static, State>) -> Option<Pack> {
    h.state().project.pack_list().find(|(p, _)| p.owner.as_deref() == Some("fake-detector:Found maps")).map(|(p, _)| p.clone())
}

#[test]
fn detect_maps_runs_the_extensions_detector_and_its_finds_come_in_potential() {
    let mut h = harness_with("detect", &[], plant_table);
    let state = use_detector(&mut h, answer(vec![found_table()]));
    h.state_mut().window.open = false;
    h.run();
    assert_eq!(h.state().window.detector_name(), Some("Fake detection"));

    // Nothing to grant: Detect runs it on the whole file with its default
    // parameters and shows the preview.
    detect(&mut h);
    wait(&mut h);
    assert!(h.state().window.open, "the preview shows in the Plugins window");
    assert!(h.query_by_label_contains("Proposed by Fake detection: Detect maps").is_some());
    assert!(h.state().window.document.console.iter().any(|l| l.contains("1 table found")));
    {
        let seen = state.lock().unwrap();
        assert_eq!((seen.calls, seen.image_len), (1, 0x4000));
        assert_eq!(seen.params.get("min_cells").map(String::as_str), Some("4"));
    }
    click(&mut h, "Add to pack \"Found potential maps\"");
    let pack = found_pack(&h).unwrap();
    assert_eq!((pack.name.as_str(), pack.origin), ("Found potential maps", Origin::Scan));
    let table = pack.maps.iter().find(|m| m.address == 0x2000 + 4 + 12 + 8).expect("the table is found");
    assert_eq!((table.columns, table.rows, table.storage), (6, 4, DataMode::U16LoHi));
    assert!(table.potential, "found, not yet checked");
    assert_eq!(
        table.x_axis.source,
        le_core::maps::AxisSource::Memory {
            address: 0x2004,
            storage: DataMode::U16LoHi,
            signed: false,
            factor: 1.0,
            offset: 0.0,
            formula: None
        }
    );
    assert_eq!(table.folder, "Tables");
    assert_eq!(h.state().grid.changes.len(), 1, "one undo step");
    assert_eq!(h.state().grid.changes.undo_label(), Some("Fake detection: Detect maps: 1 new"));
    h.state_mut().grid.undo();
    h.run();
    assert!(found_pack(&h).is_none(), "undo takes the pack away again");
}

#[test]
fn running_the_extensions_detector_again_matches_its_pack() {
    let mut h = harness_with("detect-again", &[], plant_table);
    let state = use_detector(&mut h, answer(vec![found_table()]));
    detect(&mut h);
    wait(&mut h);
    click(&mut h, "Add to pack \"Found potential maps\"");
    let first = found_pack(&h).unwrap();

    // The same again: unchanged.
    detect(&mut h);
    wait(&mut h);
    assert!(h.query_by_label_contains("1 unchanged").is_some());
    assert!(h.query_by_label_contains("Nothing new for \"Found potential maps\"").is_some());
    click(&mut h, "Reject");

    // One map gone and another found: new, and no longer found.
    let mut other = found_table();
    other.name = "KF 6x4 elsewhere".into();
    other.address = 0x3000;
    other.x_axis = None;
    other.y_axis = None;
    state.lock().unwrap().answer = answer(vec![other]);
    detect(&mut h);
    wait(&mut h);
    assert!(h.query_by_label_contains("1 new, 1 no longer found").is_some());
    click(&mut h, "Update pack \"Found potential maps\"");
    let after = found_pack(&h).unwrap();
    assert_eq!(after.pack_id, first.pack_id, "the same pack");
    assert_eq!(after.maps.iter().map(|m| m.address).collect::<Vec<_>>(), vec![0x3000]);
    h.state_mut().grid.undo();
    h.run();
    assert_eq!(found_pack(&h).unwrap().maps, first.maps, "undo puts the pack back as it was");
}

#[test]
fn a_pack_the_user_made_with_the_detectors_pack_name_is_left_alone() {
    let mut h = harness_with("detect-samename", &[], plant_table);
    let mine = Pack::new("Found potential maps", Origin::User);
    h.state_mut().project.save_pack(mine.clone()).unwrap();
    use_detector(&mut h, answer(vec![found_table()]));
    detect(&mut h);
    wait(&mut h);
    click(&mut h, "Add to pack \"Found potential maps\"");
    assert_eq!(h.state().project.pack(&mine.pack_id), Some(&mine));
    assert_ne!(found_pack(&h).unwrap().pack_id, mine.pack_id);
}

#[test]
fn a_detector_error_is_shown_and_changes_nothing() {
    let mut h = harness_with("detect-error", &[], plant_table);
    use_detector(&mut h, Err("the file is odd".into()));
    let packs = h.state().project.pack_list().count();
    detect(&mut h);
    wait(&mut h);
    assert!(h.query_all_by_label_contains("Fake detection could not run: the file is odd").count() >= 1, "shown in the window");
    assert_eq!(h.state().window.document.note, Some((false, "Fake detection could not run: the file is odd".to_string())));
    assert!(h.state().window.document.preview.is_none());
    assert_eq!(h.state().project.pack_list().count(), packs);
    assert_eq!(h.state().grid.changes.len(), 0);
}

#[test]
fn the_detectors_parameters_can_be_edited_and_it_is_told_the_ecu() {
    use le_core::index::keys;
    let mut h = harness_with("detect-params", &[], plant_table);
    let state = use_detector(&mut h, answer(vec![]));
    h.state_mut().project.set_property(keys::ECU_MAKER, "Bosch").unwrap();
    let ctx = h.ctx.clone();
    let s = h.state_mut();
    let detector = s.window.detector.clone().unwrap();
    s.window.start_detector(&ctx, &s.grid, Some(&s.project), detector, [("min_cells".into(), "9".into())].into_iter().collect(), false);
    wait(&mut h);
    let seen = state.lock().unwrap();
    assert_eq!(seen.params.get("min_cells").map(String::as_str), Some("9"));
    assert_eq!(seen.ecu.as_ref().and_then(|e| e.maker.as_deref()), Some("Bosch"));
    drop(seen);
    // Nothing proposed: said, not previewed.
    assert!(h.query_by_label_contains("proposed nothing").is_some());
}

#[test]
fn without_a_detector_there_is_nothing_to_run() {
    let mut h = harness("nodetect");
    assert_eq!(h.state().window.detector_name(), None);
    assert!(h.query_by_label_contains("Online map detection").is_none());
    h.state_mut().window.open = false;
    detect(&mut h);
    assert!(!h.state().window.open && h.state().window.document.running.is_none());
}

/// The detector runs on its own thread: wait until it has been called `n` times.
fn wait_for_calls(state: &Arc<std::sync::Mutex<DetectorState>>, n: usize) {
    for _ in 0..500 {
        if state.lock().unwrap().calls >= n {
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    panic!("the detector was not called {n} times");
}

#[test]
fn stop_and_a_lock_let_go_of_a_detector_run_and_no_run_starts_while_locked() {
    let mut h = harness_with("detect-stop", &[], plant_table);
    let state = use_detector(&mut h, answer(vec![found_table()]));
    state.lock().unwrap().hold = true;
    detect(&mut h);
    assert!(h.state().window.document.running.is_some());
    wait_for_calls(&state, 1);
    click(&mut h, "Stop");
    assert!(h.state().window.document.running.is_none());
    assert!(h.query_all_by_label_contains("Stopped at your request").count() >= 1, "shown in the window");
    state.lock().unwrap().hold = false;

    // A lock lets go of a run as well, and nothing starts until the window is shown again.
    state.lock().unwrap().hold = true;
    detect(&mut h);
    assert!(h.state().window.document.running.is_some());
    wait_for_calls(&state, 2);
    h.state_mut().window.lock();
    assert!(h.state().window.document.running.is_none());
    let calls = state.lock().unwrap().calls;
    let ctx = h.ctx.clone();
    let s = h.state_mut();
    s.window.detect_maps(&ctx, &s.grid, Some(&s.project));
    assert!(s.window.document.running.is_none(), "no run starts while locked");
    state.lock().unwrap().hold = false;
    h.run();
    assert!(h.state().window.document.preview.is_none(), "a run let go of proposes nothing");
    assert_eq!(state.lock().unwrap().calls, calls);
}

#[test]
fn a_run_is_told_what_the_project_knows_about_the_ecu() {
    use le_core::index::keys;
    use le_core::project::{ByteOrder, CpuProfile, ProfileSource};
    let mut h = harness("ecu");
    assert_eq!(ecu_of(&h.state().project), Ecu::default(), "nothing known yet");
    let p = &mut h.state_mut().project;
    p.set_property(keys::ECU_MAKER, "Bosch").unwrap();
    p.set_property(keys::ECU_MODEL, " ME7.5 ").unwrap();
    p.set_property(keys::PROCESSOR, "").unwrap();
    p.set_cpu_profile(Some(CpuProfile {
        extra: Default::default(),
        name: "C167".into(),
        pointer_width: 32,
        byte_order: ByteOrder::Little,
        source: ProfileSource::Identification,
    }))
    .unwrap();
    let ecu = ecu_of(&h.state().project);
    assert_eq!(ecu, Ecu { maker: Some("Bosch".into()), model: Some("ME7.5".into()), processor: None, byte_order: Some("little".into()) });
}

#[test]
fn a_changed_plugin_must_be_granted_again() {
    let mut h = harness("changed");
    click(&mut h, "Map percentage");
    click(&mut h, "Enable");
    h.get_by_label("Disable");
    let toml = h.state().window.manager.folder.join("map-percent/plugin.toml");
    let text = std::fs::read_to_string(&toml).unwrap().replace("Adds a percentage", "Adds some percentage");
    std::fs::write(&toml, text).unwrap();
    click(&mut h, "Rescan");
    settle(&mut h);
    h.get_by_label_contains("The plugin changed");
    h.get_by_label("Enable");
    assert!(h.query_by_label("Run").is_none());
}

#[test]
fn locking_stops_new_runs() {
    let mut h = harness("lock");
    click(&mut h, "Map percentage");
    click(&mut h, "Enable");
    h.state_mut().window.lock();
    assert!(h.state().window.manager.host().is_locked());
    h.run(); // shown again: the editor is open, so unlocked
    assert!(!h.state().window.manager.host().is_locked());
}

// --- background checks and the service registry ------------------------------

#[test]
fn plugins_are_checked_in_the_background_and_none_can_be_granted_or_run_before() {
    let dir = std::env::temp_dir().join(format!("lt-plugins-ui-checking-{}", le_core::maps::new_id()));
    let plugins = dir.join("plugins");
    le_ext::examples::install(&plugins, &["ff-runs", "map-percent", "sum16-checksum"]).unwrap();
    let mut window = PluginsWindow::with_paths(plugins, None, Some(dir.join("grants.json")), Limits::default());
    window.rescan();
    assert!(window.is_checking() && window.manager.found.is_empty());
    window.finish_discovery();
    // No compilation results accepted yet: every plugin is "checking".
    assert!(window.is_checking());
    assert!(window.manager.loaded.is_empty(), "nothing can be run before its check has answered");
    assert_eq!(window.manager.checking.len(), 3);
    assert!(window.services().is_empty());
    // Even with a grant in hand, a plugin that has not been checked offers nothing.
    for f in window.manager.found.clone() {
        let m = f.manifest.clone().unwrap();
        window.manager.grants.grant(&m, &f.hash, &m.requested());
    }
    window.manager.rebuild_services();
    assert!(window.services().is_empty());
    for _ in 0..1000 {
        window.manager.poll_checks();
        if !window.is_checking() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    assert!(!window.is_checking() && window.manager.loaded.len() == 3);
    assert!(window.manager.loaded.values().all(|l| l.is_ok()));
    // Now the granted checksum service is on offer.
    assert_eq!(window.services().checksums().len(), 1);
    // A second scan starts over.
    window.rescan();
    assert!(window.is_checking() && window.manager.loaded.is_empty() && window.services().is_empty());
    window.finish_checks();
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn changing_folder_during_discovery_publishes_only_the_new_list() {
    let dir = crate::services::extensions::tests::TempDir::new("plugin-rescan");
    let first = dir.0.join("first");
    let second = dir.0.join("second");
    le_ext::examples::install(&first, &["ff-runs", "sum16-checksum"]).unwrap();
    le_ext::examples::install(&second, &["map-percent"]).unwrap();
    let mut window = PluginsWindow::with_paths(first, None, None, Limits::default());
    window.rescan();
    assert!(window.is_checking() && window.manager.found.is_empty());
    window.set_folder(second);
    window.finish_checks();
    assert_eq!(window.manager.found.len(), 1);
    assert_eq!(window.manager.found[0].id(), "map-percent");
    assert_eq!(window.manager.loaded.len(), 1);
    assert!(window.manager.found[0].wasm.is_none());
    assert!(window.services().is_empty());
    let file = dir.0.join("file");
    std::fs::write(&file, b"not a directory").unwrap();
    window.set_folder(file);
    window.finish_checks();
    assert!(window.manager.found.is_empty() && window.manager.loaded.is_empty());
    assert!(matches!(window.note, Some((false, message)) if message.contains("Could not read plugins")));
}

#[test]
fn the_window_shows_checking_until_the_answer_arrives() {
    let mut h = harness_with("checking-text", &["ff-runs"], |_| {});
    // Settled: the plugin is listed with its state, not "checking".
    assert!(h.query_by_label("Checking…").is_none());
    h.state_mut().window.rescan();
    h.state_mut().window.finish_discovery();
    // Drawn straight after the scan, with the answers held back (the receiver dropped).
    h.state_mut().window.manager.check_rx = None;
    h.run();
    assert!(h.query_by_label("Checking…").is_some(), "the list says so");
    assert!(h.query_by_label("Enable").is_none() && h.query_by_label("Run").is_none(), "no Enable or Run while unchecked");
}

#[test]
fn a_detector_that_panics_is_reported_and_the_editor_carries_on() {
    let mut h = harness_with("detect-panic", &[], plant_table);
    let state = use_detector(&mut h, answer(vec![found_table()]));
    state.lock().unwrap().panics = true;
    let packs = h.state().project.pack_list().count();
    detect(&mut h);
    wait(&mut h);
    let say = "Fake detection stopped after an internal error; nothing was changed.";
    assert_eq!(h.state().window.document.note, Some((false, say.to_string())));
    assert!(h.state().window.document.preview.is_none());
    assert_eq!(h.state().project.pack_list().count(), packs);
    // And it can be run again afterwards.
    state.lock().unwrap().panics = false;
    detect(&mut h);
    wait(&mut h);
    assert!(h.state().window.document.preview.is_some());
}
