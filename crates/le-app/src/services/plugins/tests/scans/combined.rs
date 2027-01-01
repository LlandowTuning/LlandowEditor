#[cfg(feature = "render-tests")]
mod render;

use super::*;
use crate::services::extensions::{Guarded, tests::TestAccount};
use le_services::{ProviderState, identify::Outcome, testing::FakeServices};
use serde_json::json;
use std::sync::Mutex;

use le_services::detect::{ParamInfo, ParamUi};

struct Structure;

impl MapDetector for Structure {
    fn info(&self) -> DetectorInfo {
        DetectorInfo {
            id: "structural-test",
            name: "Structure scan",
            pack: "Detected maps",
            params: &[
                ParamInfo { id: "mode", label: "Search method", default: "structure" },
                ParamInfo { id: "size", label: "Columns × rows", default: "" },
                ParamInfo { id: "min_cells", label: "Minimum cells", default: "4" },
                ParamInfo { id: "order", label: "Byte order", default: "auto" },
            ],
        }
    }

    fn parameter_ui(&self, id: &str) -> ParamUi {
        let mut spec = ParamUi::default();
        match id {
            "mode" => {
                spec.main = true;
                spec.choices = &[("structure", "Map structures"), ("related", "Related maps")];
            }
            "size" => {
                spec.main = true;
                spec.required = true;
                spec.visible_when = Some(("mode", &["related"]));
            }
            "order" => {
                spec.choices = &[("auto", "Automatic"), ("little", "Little-endian"), ("big", "Big-endian")];
            }
            _ => spec.visible_when = Some(("mode", &["structure"])),
        }
        spec
    }

    fn needs_selection(&self, params: &BTreeMap<String, String>) -> bool {
        params.get("mode").is_some_and(|value| value == "related")
    }

    fn uses_network(&self) -> bool {
        true
    }

    fn supports_selection(&self) -> bool {
        true
    }

    fn detect(&self, _: &DetectInput<'_>) -> Result<DetectOutput, String> {
        Ok(DetectOutput::default())
    }
}

const ID: &str = "combined-lookup";

struct PublicLookup;
impl MapDetector for PublicLookup {
    fn info(&self) -> DetectorInfo {
        DetectorInfo { id: ID, name: "Combined public lookup", pack: "Online maps", params: &[] }
    }
    fn uses_network(&self) -> bool {
        true
    }
    fn requires_identification(&self) -> bool {
        true
    }
    fn detect(&self, _: &DetectInput<'_>) -> Result<DetectOutput, String> {
        panic!("a combined identification must never launch a second scan")
    }
}

fn fixture() -> (Harness<'static, State>, Arc<FakeServices>, Arc<Mutex<ProviderState>>) {
    let mut h = harness_with("combined-lookup", &[], plant_table);
    let mut registry = ServiceRegistry::new();
    registry.add_detector(extension("structural-test", "Structure scan"), Arc::new(Structure)).unwrap();
    registry.add_detector(extension(ID, "Lookup"), Arc::new(PublicLookup)).unwrap();
    let mut fake = FakeServices::new();
    fake.identification_detector = Some(ID);
    let (fake, services) = fake.shared();
    let state = Arc::new(Mutex::new(ProviderState::Ready));
    let s = h.state_mut();
    s.window.provide_for_test(registry);
    s.window.open = false;
    s.account = Some(Guarded::new(Box::new(TestAccount { state: state.clone(), services })));
    let mut named = found_table();
    named.folder = "Confirmed".to_owned();
    let mut potential = ProposedMap::new("Shape", 0x2300, 4, 2, Storage::U16LoHi);
    potential.folder = "Potential".to_owned();
    fake.identification_offers
        .lock()
        .unwrap()
        .extend([("named".to_owned(), answer(vec![named]).unwrap()), ("shape".to_owned(), answer(vec![potential]).unwrap())]);
    fake.identifications.lock().unwrap().push(Outcome::Matched {
        identity: Default::default(),
        raw: json!({
            "sha256": le_core::project::fsio::sha256_hex(s.grid.image.data()),
            "elementId": s.project.active_element().element_id,
            "ecu": {"manufacturer": "Example", "type": "Q1", "identifiers":[{"kind":"Software","value":"R123"}]},
            "mapSetStates":{"identified":"ready","possible":"ready","tables":"ready"},
            "tables":{"state":"ready","maps":[],"dtcs":[{"code":"P0101","group":"Sample","state":"on","address":null}]},
            "mapOffers": [
                {"kind":"confirmed","id":"named","count":1},
                {"kind":"potential","id":"shape","count":1}
            ],
            "mapOffer":{"id":"named","count":1}
        }),
    });
    (h, fake, state)
}

fn settings(h: &mut Harness<'static, State>) {
    let ctx = h.ctx.clone();
    let s = h.state_mut();
    s.window.want_structural_scan(&ctx, &s.grid, Some(&s.project));
    h.step();
    h.step();
}

fn submit(h: &mut Harness<'static, State>) {
    start(h);
    wait_for_review(h);
}

fn wait_for_review(h: &mut Harness<'static, State>) {
    for _ in 0..160 {
        h.step();
        assert!(h.query_by_label("Upload and scan").is_none());
        assert!(h.query_by_label("Advanced settings").is_none());
        if h.query_by_label("ECU identification and map review").is_some() {
            // The modal is re-centred once its tables and tabs have measured.
            for _ in 0..5 {
                h.step();
            }
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(4));
    }
    panic!("No identification review");
}

#[test]
fn advanced_settings_stay_in_the_dedicated_structural_scan() {
    let (mut h, fake, _) = fixture();
    settings(&mut h);
    h.run();
    assert!(h.query_all_by_label("Search method").next().is_some());
    assert!(h.query_all_by_label("Columns × rows").next().is_none());
    assert!(h.query_all_by_label("Minimum cells").next().is_none());
    h.get_by_label("Advanced settings").click();
    h.run();
    assert!(h.query_all_by_label("Minimum cells").next().is_some());
    h.get_by_label("Cancel").click();
    h.run();
    settings(&mut h);
    h.run();
    assert!(h.query_all_by_label("Minimum cells").next().is_none());
    assert_eq!(fake.count("identify_with_maps"), 0);
    assert!(h.state().grid.changes.is_empty());
}

#[test]
fn related_search_requires_a_range_and_dimensions_without_asking_for_other_settings() {
    for selected in [false, true] {
        let (mut h, fake, _) = fixture();
        if selected {
            h.state_mut().grid.select_ranges(vec![0x200..0x210]);
        }
        settings(&mut h);
        h.run();
        h.get_by_role(egui::accesskit::Role::ComboBox).click();
        h.run();
        h.get_by_label("Related maps").click();
        h.run();
        assert!(h.query_all_by_label("Columns × rows").next().is_some());
        assert!(h.get_by_label("Scan").accesskit_node().is_disabled());
        h.get_by_role(egui::accesskit::Role::TextInput).click();
        h.run();
        h.get_by_role(egui::accesskit::Role::TextInput).type_text("4x2");
        h.run();
        assert_eq!(h.get_by_label("Scan").accesskit_node().is_disabled(), !selected);
        assert!(h.query_by_label_contains("selection or cursor changed").is_none());
        h.get_by_label("Advanced settings").click();
        h.run();
        assert!(h.query_all_by_label("Minimum cells").next().is_none());
        assert_eq!(fake.count("identify_with_maps"), 0);
    }
}

#[test]
fn missing_identification_service_cannot_turn_into_a_structural_scan() {
    let (mut h, fake, _) = fixture();
    h.state_mut().account = None;
    start(&mut h);
    finish(&mut h);
    assert!(!h.state().window.is_running());
    assert!(h.query_by_label("Upload and scan").is_none());
    assert_eq!(fake.count("identify_with_maps"), 0);
}

#[test]
fn one_explicit_upload_reviews_both_sets_and_undoes_together() {
    let (mut h, fake, _) = fixture();
    assert_eq!(fake.count("identify"), 0);
    submit(&mut h);
    h.get_by_label("Example · Q1");
    h.get_by_label_contains("R123");
    h.get_by_label_contains("1 confirmed map · 1 potential map");
    h.get_by_label("DTC table").click();
    h.step();
    h.step();
    h.get_by_label_contains("P0101");
    assert_eq!(fake.count("identify_with_maps"), 1);
    assert_eq!(fake.count("take_identification_maps"), 2);
    assert_eq!(h.state().project.pack_list().count(), 1);
    assert!(h.state().project.identity().is_none());
    finish(&mut h);
    let reopened = Project::open_read_only(h.state().project.root()).unwrap();
    assert_eq!(reopened.pack_list().count(), 3);
    let named = reopened.pack_list().find(|(p, _)| p.name == "Confirmed maps").unwrap().0;
    let potential = reopened.pack_list().find(|(p, _)| p.name == "Potential maps").unwrap().0;
    assert_ne!(named.owner, potential.owner);
    assert_ne!(named.pack_id, potential.pack_id);
    assert_eq!(named.display_name(), "Confirmed maps");
    assert_eq!(potential.display_name(), "Potential maps");
    assert!(!named.maps[0].potential);
    assert!(potential.maps[0].potential);
    assert_eq!(h.state().grid.changes.len(), 1);
    open_local(&mut h);
    h.get_by_label("P0101");
    assert_eq!(fake.count("identify"), 1);
    h.get_by_label("Close").click();
    h.step();
    h.step();
    h.state_mut().grid.undo();
    h.run();
    assert_eq!(h.state().project.pack_list().count(), 1);
}

#[test]
fn retry_only_repeats_identification_and_signout_discards_review() {
    let (mut h, fake, state) = fixture();
    let (detector, calls) = FakeDetector::new(answer(vec![ProposedMap::new("Additional map", 0x1900, 4, 2, Storage::U16LoHi)]));
    let mut registry = ServiceRegistry::new();
    registry.add_detector(extension(ID, "Lookup"), Arc::new(PublicLookup)).unwrap();
    registry.add_detector(extension("more", "More"), detector).unwrap();
    h.state_mut().window.provide_for_test(registry);
    if let Outcome::Matched { raw, .. } = &mut fake.identifications.lock().unwrap()[0] {
        raw["mapSetStates"]["possible"] = json!("unavailable");
        raw["mapOffers"].as_array_mut().unwrap().pop();
    }
    submit(&mut h);
    h.get_by_label_contains("Potential maps unavailable");
    assert_eq!(calls.lock().unwrap().calls, 1);
    assert_eq!(fake.count("identify_with_maps"), 1);
    h.get_by_label("Retry identification…").click();
    h.step();
    wait_for_review(&mut h);
    assert_eq!(fake.count("identify_with_maps"), 2);
    assert_eq!(calls.lock().unwrap().calls, 1);
    h.get_by_label("1 map");
    *state.lock().unwrap() = ProviderState::NeedsSignIn { message: "Signed out".into() };
    h.state_mut().window.provide_for_test(ServiceRegistry::new());
    h.step();
    assert!(!h.state().window.is_running());
    assert!(h.state().grid.changes.is_empty());
}

#[test]
fn changed_element_and_image_do_not_consume_the_identification_groups() {
    let (mut h, fake, _) = fixture();
    let s = h.state_mut();
    let original = fake.identifications.lock().unwrap().pop().unwrap();
    for field in ["elementId", "sha256"] {
        let mut outcome = original.clone();
        if let Outcome::Matched { raw, .. } = &mut outcome {
            raw[field] = json!("0".repeat(64));
        }
        s.window.queue_identification_maps(&outcome);
        s.window.review_identification_maps(&s.grid, &s.project, &s.account.as_ref().unwrap().services());
        assert!(!s.window.is_running());
    }
    assert_eq!(fake.count("take_identification_maps"), 0);
    assert_eq!(fake.count("identify"), 0);
    assert!(s.grid.changes.is_empty());
}

#[test]
fn conflicting_definitions_are_kept_in_full_and_signout_discards_the_open_review() {
    let (mut h, fake, state) = fixture();
    let mut other = found_table();
    other.factor = 2.0;
    other.folder = "Potential".into();
    let mut conflict = other.clone();
    conflict.factor = 3.0;
    fake.identification_offers.lock().unwrap().insert("shape".into(), answer(vec![other, conflict]).unwrap());
    submit(&mut h);
    h.get_by_label("Potential maps").click();
    h.step();
    h.step();
    h.get_by_label("3 maps");
    assert!(h.query_by_label("Select all").is_none());
    *state.lock().unwrap() = ProviderState::NeedsSignIn { message: "Signed out".into() };
    h.step();
    h.step();
    assert!(!h.state().window.is_running());
    assert!(h.state().grid.changes.is_empty());
    assert_eq!(h.state().project.pack_list().count(), 1);
}

#[test]
fn named_and_potential_entries_at_the_same_address_belong_to_independent_packs() {
    let (mut h, fake, _) = fixture();
    let mut structural = found_table();
    structural.name = "Possible structure".into();
    fake.identification_offers.lock().unwrap().insert("shape".into(), answer(vec![structural]).unwrap());
    submit(&mut h);
    h.get_by_label("2 maps");
    finish(&mut h);
    let reopened = Project::open_read_only(h.state().project.root()).unwrap();
    let packs = reopened.pack_list().map(|(p, _)| p).filter(|p| p.origin == Origin::Scan).collect::<Vec<_>>();
    assert_eq!(packs.len(), 2);
    assert_eq!(packs[0].maps[0].address, packs[1].maps[0].address);
    assert_ne!(packs[0].maps[0].potential, packs[1].maps[0].potential);
}

#[test]
fn sync_keeps_both_groups_whole_even_when_a_tab_is_filtered() {
    let (mut h, _, _) = fixture();
    submit(&mut h);
    h.get_by_label("Potential maps").click();
    h.step();
    h.step();
    assert!(h.query_by_label("Include Potential maps").is_none());
    assert!(h.query_by_label("Clear").is_none());
    h.get_by_role(egui::accesskit::Role::TextInput).click();
    h.run();
    h.get_by_role(egui::accesskit::Role::TextInput).type_text("no matching map");
    h.run();
    h.get_by_label("No matching maps.");
    finish(&mut h);
    let p = Project::open_read_only(h.state().project.root()).unwrap();
    for name in ["Confirmed maps", "Potential maps"] {
        let pack = p.pack_list().map(|(p, _)| p).find(|p| p.name == name).unwrap();
        assert!(pack.is_source());
        assert_eq!(pack.maps.len(), 1);
    }
}

#[test]
fn diagnostic_state_is_distinct_from_a_valid_empty_table() {
    for (status, expected) in [
        ("ready", "No DTC tables or codes were found"),
        ("not-built", "DTC tables are not yet supported"),
        ("unavailable", "DTC table unavailable"),
    ] {
        let (mut h, fake, _) = fixture();
        if let Outcome::Matched { raw, .. } = &mut fake.identifications.lock().unwrap()[0] {
            raw["mapSetStates"]["tables"] = json!(status);
            raw["tables"] = json!({"state":status, "maps":[], "dtcs":[]});
        }
        submit(&mut h);
        h.get_by_label("DTC table").click();
        h.step();
        h.step();
        h.get_by_label_contains(expected);
        assert_eq!(h.query_by_label("Retry identification…").is_some(), status == "unavailable");
        h.get_by_label("Cancel").click();
        h.step();
        h.step();
        assert!(h.state().grid.changes.is_empty());
    }
}

fn open_local(h: &mut Harness<'static, State>) {
    let s = h.state_mut();
    s.window.view_saved_table(&s.grid, Some(&s.project));
    h.step();
    h.step();
    h.get_by_label("Saved DTC table");
}

#[test]
fn dtc_only_scan_survives_a_fresh_read_only_editor_without_any_extension_or_upload() {
    let (mut h, fake, _) = fixture();
    if let Outcome::Matched { raw, .. } = &mut fake.identifications.lock().unwrap()[0] {
        raw.as_object_mut().unwrap().remove("mapOffers");
        raw.as_object_mut().unwrap().remove("mapOffer");
        raw["tables"]["providerId"] = json!("untrusted-reply");
        raw["tables"]["dtcs"] = json!([{
            "code": "00069", "group": "A", "state": "enabled", "source": "rules:bmw-mss",
            "row": 3, "address": 32, "length": 2, "maskAddress": 48
        }]);
    }
    submit(&mut h);
    h.get_by_label_contains("DTC table saved with the project");
    h.get_by_label("00069");
    assert!(h.query_by_label("Sync map packs").is_none());
    h.get_by_label("Close").click();
    h.step();
    h.step();

    // Recreate the document, the working image and every plugin window.
    let s = h.state_mut();
    s.project = Project::open_read_only(s.project.root()).unwrap();
    s.grid = HexGrid::new(Image::new(s.project.working(0).unwrap().to_vec()));
    s.account = None;
    s.window = PluginsWindow::detached();
    assert!(!s.window.can_detect());
    assert_eq!(s.project.pack_list().count(), 1);
    assert_eq!(s.project.diagnostic_provider().unwrap().as_deref(), Some(ID));
    open_local(&mut h);
    for value in ["00069", "enabled", "rules:bmw-mss", "0x20", "0x30"] {
        h.get_by_label(value);
    }
    assert_eq!(fake.count("identify"), 1);
    assert_eq!(fake.count("take_identification_maps"), 0);
    assert!(h.state().grid.changes.is_empty());

    let old = h.state_mut().grid.image.set_byte(0, 0x42).unwrap();
    h.step();
    h.step();
    assert!(h.query_by_label("00069").is_none());
    open_local(&mut h);
    h.get_by_label_contains("No DTC table is saved");
    assert!(h.query_by_label("00069").is_none());
    h.state_mut().grid.image.set_byte(0, old);
    h.step();
    h.step();
    open_local(&mut h);
    h.get_by_label("00069");
    assert_eq!(fake.count("identify"), 1);
}

#[test]
fn a_failed_refresh_cannot_replace_the_last_successful_report() {
    let (mut h, fake, _) = fixture();
    let mut unavailable = fake.identifications.lock().unwrap()[0].clone();
    if let Outcome::Matched { raw, .. } = &mut unavailable {
        raw["tables"] = json!({"state":"unavailable","dtcs":[],"maps":[]});
        raw["mapSetStates"]["tables"] = json!("unavailable");
    }
    submit(&mut h);
    h.get_by_label("Cancel").click();
    h.step();
    h.step();
    let path = h.state().project.root().join("diagnostics.json");
    let saved = std::fs::read(&path).unwrap();
    let text = std::str::from_utf8(&saved).unwrap();
    assert!(text.contains("P0101") && !text.contains("mapOffer") && !text.contains("identifiers"));
    fake.identifications.lock().unwrap().push(unavailable);
    submit(&mut h);
    h.get_by_label_contains("Tables unavailable");
    h.get_by_label("Close").click();
    h.step();
    h.step();
    assert_eq!(std::fs::read(path).unwrap(), saved);
    open_local(&mut h);
    h.get_by_label("P0101");
    assert_eq!(fake.count("identify_with_maps"), 2);
}

#[test]
fn a_wrong_image_or_memory_never_writes_a_diagnostic_report() {
    for field in ["elementId", "sha256"] {
        let (mut h, fake, _) = fixture();
        if let Outcome::Matched { raw, .. } = &mut fake.identifications.lock().unwrap()[0] {
            raw[field] = json!("0".repeat(64));
        }
        start(&mut h);
        finish(&mut h);
        assert_eq!(fake.count("identify_with_maps"), 1);
        assert!(!h.state().project.root().join("diagnostics.json").exists());
        assert_eq!(h.state().project.pack_list().count(), 1);
    }
}

#[test]
fn explicit_warning_when_project_cannot_save_the_diagnostics() {
    let (mut h, _, _) = fixture();
    let path = h.state().project.root().join("diagnostics.json");
    let newer = r#"{"schemaVersion":99,"entries":[]}"#;
    std::fs::write(&path, newer).unwrap();
    submit(&mut h);
    h.get_by_label_contains("Could not save the DTC table.");
    h.get_by_label("DTC table").click();
    h.step();
    h.step();
    h.get_by_label("P0101");
    assert_eq!(std::fs::read_to_string(path).unwrap(), newer);
}

#[test]
fn explicit_resync_clears_a_ready_empty_group_but_preserves_an_unavailable_one() {
    let (mut h, fake, _) = fixture();
    let mut revision = fake.identifications.lock().unwrap()[0].clone();
    submit(&mut h);
    finish(&mut h);
    let group = |name: &str| h.state().project.pack_list().map(|(pack, _)| pack).find(|p| p.name == name).unwrap().clone();
    let confirmed = group("Confirmed maps");
    let potential = group("Potential maps");
    if let Outcome::Matched { raw, .. } = &mut revision {
        raw["mapSetStates"]["possible"] = json!("unavailable");
        raw["mapOffers"] = json!([{"kind":"confirmed","count":0}]);
        raw.as_object_mut().unwrap().remove("mapOffer");
    }
    fake.identifications.lock().unwrap().push(revision);
    resync(&mut h, confirmed.owner.as_ref().unwrap());
    assert_eq!(fake.count("identify_with_maps"), 2);
    assert_eq!(fake.count("take_identification_maps"), 2);
    assert_eq!(h.state().project.pack(&potential.pack_id), Some(&potential));
    assert!(h.state().project.pack(&confirmed.pack_id).unwrap().maps.is_empty());
    h.state_mut().grid.undo();
    h.run();
    assert_eq!(h.state().project.pack(&confirmed.pack_id), Some(&confirmed));
}
