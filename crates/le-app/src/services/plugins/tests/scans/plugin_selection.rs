//! Structural scan with a plugin detector command. The selection is all the
//! command is asked to search and all it may answer for.
use super::*;
use egui::accesskit::Role;

/// Select `ranges` and open Structural scan.
fn open_sheet(h: &mut Harness<'static, State>, ranges: Vec<std::ops::Range<usize>>) {
    let ctx = h.ctx.clone();
    let s = h.state_mut();
    s.window.open = false;
    s.grid.select_ranges(ranges);
    s.window.want_structural_scan(&ctx, &s.grid, Some(&s.project));
    h.step();
    h.step();
}

/// Two short runs of 0xFF beside the long one the fixture has at 0x1000.
fn short_runs(data: &mut [u8]) {
    data[0x3000..0x3020].fill(0xFF);
    data[0x3800..0x3820].fill(0xFF);
}

fn ff_fixture(name: &str) -> Harness<'static, State> {
    let mut h = harness_with(name, &["ff-runs"], short_runs);
    h.state_mut().window.grant_everything();
    h.run();
    h
}

fn ff_addresses(h: &Harness<'static, State>) -> Vec<u64> {
    ff_pack(h).map(|p| p.maps.iter().map(|m| m.address).collect()).unwrap_or_default()
}

#[test]
fn a_plugin_detector_searches_the_selection_with_typed_values_and_keeps_its_other_finds() {
    let mut h = ff_fixture("plugin-selection");
    assert!(h.state().window.can_configure_scan(), "a ready detector command is enough for Structural scan");
    // Find maps: the whole file, with the default of 64 bytes, finds the long run only.
    start(&mut h);
    finish(&mut h);
    assert_eq!(ff_addresses(&h), [0x1000]);

    open_sheet(&mut h, vec![0x2FF0..0x3040]);
    h.get_by_label_contains("Local");
    h.get_by_role(Role::TextInput).click();
    h.run();
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    h.get_by_role(Role::TextInput).type_text("16");
    h.run();
    approve(&mut h);
    finish(&mut h);
    // The short run inside the selection is new. The one at 0x3800 was not
    // searched, and the long run found earlier stays in the pack.
    assert_eq!(ff_addresses(&h), [0x1000, 0x3000]);
    assert_eq!(h.state().grid.changes.len(), 2);
}

fn example_pack(h: &Harness<'static, State>) -> Option<Pack> {
    h.state().project.pack_list().find(|(p, _)| p.owner.as_deref() == Some("reversed-rows:Example maps")).map(|(p, _)| p.clone())
}

#[test]
fn a_map_proposed_outside_the_selection_fails_the_run_and_leaves_the_pack_alone() {
    let mut h = harness_with("plugin-outside-selection", &["reversed-rows"], |data| {
        data[0x10..0x16].copy_from_slice(&[0x03, 0xe8, 0x07, 0xd0, 0x0b, 0xb8]);
        data[0x20..0x2c].copy_from_slice(&[0, 50, 0, 51, 0, 30, 0, 31, 0, 10, 0, 11]);
    });
    h.state_mut().window.grant_everything();
    h.run();
    start(&mut h);
    finish(&mut h);
    let before = example_pack(&h).expect("Find maps finds the planted table");
    assert_eq!(before.maps[0].address, 0x20);

    // This detector ignores the ranges it is given and answers with its one map at 0x20.
    open_sheet(&mut h, vec![0x100..0x180]);
    approve(&mut h);
    finish(&mut h);
    assert_eq!(h.state().grid.note.as_deref(), Some("Scan failed. See scan details."));
    let problems = h.state().window.document.scan_status.as_ref().map(|(_, problems)| problems.clone()).unwrap_or_default();
    assert!(problems.iter().any(|p| p.contains("proposed a map outside the selection. Nothing was changed.")), "{problems:?}");
    assert_eq!(example_pack(&h), Some(before));
    assert_eq!(h.state().grid.changes.len(), 1, "only the Find maps step");
}

#[test]
fn a_plugin_detector_needs_a_selection_and_one_that_has_not_changed_since_the_sheet_opened() {
    let mut h = ff_fixture("plugin-selection-moved");
    open_sheet(&mut h, Vec::new());
    h.get_by_label("Select the bytes to search in the hex view.");
    assert!(h.get_by_label("Scan").accesskit_node().is_disabled());
    h.get_by_label("Cancel").click();
    h.step();
    h.step();

    open_sheet(&mut h, vec![0x2FF0..0x3040]);
    assert!(!h.get_by_label("Scan").accesskit_node().is_disabled());
    h.state_mut().grid.select_ranges(vec![0x1000..0x1100]);
    h.step();
    assert!(h.get_by_label("Scan").accesskit_node().is_disabled());
    h.get_by_label("The selection or cursor changed. Reopen Structural scan.");
    assert!(ff_pack(&h).is_none(), "nothing ran");
}

/// A native provider that can search a selection and records where it was sent.
struct Native(Arc<std::sync::Mutex<Vec<Vec<std::ops::Range<usize>>>>>);

impl MapDetector for Native {
    fn info(&self) -> DetectorInfo {
        DetectorInfo { id: "native-scan", name: "Native scan", pack: "Native maps", params: &[] }
    }
    fn supports_selection(&self) -> bool {
        true
    }
    fn uses_network(&self) -> bool {
        true
    }
    fn detect(&self, input: &DetectInput<'_>) -> Result<DetectOutput, String> {
        self.0.lock().unwrap().push(input.ranges.to_vec());
        Ok(DetectOutput::default())
    }
}

#[test]
fn the_native_provider_stays_the_first_choice_beside_a_plugin_detector() {
    let mut h = ff_fixture("plugin-beside-native");
    let calls = Arc::new(std::sync::Mutex::new(Vec::new()));
    let mut registry = ServiceRegistry::new();
    registry.add_detector(extension("native-scan", "Native scan"), Arc::new(Native(calls.clone()))).unwrap();
    h.state_mut().window.provide_for_test(registry);
    let chosen = vec![0x1000..0x1100];

    // Left as it opens, the sheet runs the native provider and not the plugin.
    open_sheet(&mut h, chosen.clone());
    approve(&mut h);
    finish(&mut h);
    assert_eq!(*calls.lock().unwrap(), std::slice::from_ref(&chosen));
    assert!(ff_pack(&h).is_none());

    // The list names both and says where each runs. The plugin has to be picked.
    open_sheet(&mut h, chosen);
    h.get_by_role(Role::ComboBox).click();
    h.run();
    assert!(h.query_all_by_label_contains("Online").next().is_some());
    h.get_by_label_contains("Local").click();
    h.run();
    approve(&mut h);
    finish(&mut h);
    assert_eq!(calls.lock().unwrap().len(), 1, "the native provider did not run again");
    assert_eq!(ff_addresses(&h), [0x1000]);
}
