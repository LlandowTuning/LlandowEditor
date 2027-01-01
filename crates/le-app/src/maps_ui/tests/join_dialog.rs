//! "Join as one table…" and "Joined maps…": a join is saved, listed, opened
//! and forgotten, and one the core refuses cannot be saved.

use super::*;
use egui_kittest::kittest::NodeT;
use le_core::maps::join::Kind;
use le_core::maps::join::file::{FILE, Joins};

/// Two blocks that no one map covers, each a map of 2 rows, selected in the
/// map list. The lower one lies at the smaller address.
fn two_selected(lower_columns: u32) -> egui_kittest::Harness<'static, State> {
    let mut h = harness();
    let s = h.state_mut();
    let element = element_of(&s.project);
    let mut pack = Pack::new("Ignition", Origin::User);
    pack.maps.push(MapDef::new("Upper half", &element, 0x300, 3, 2, DataMode::U8));
    pack.maps.push(MapDef::new("Lower half", &element, 0x100, lower_columns, 2, DataMode::U8));
    s.project.save_pack(pack).unwrap();
    h.run();
    h.get_by_label("Upper half").click();
    h.run();
    h.get_by_label("Lower half").click_modifiers(egui::Modifiers::CTRL);
    h.run();
    h.get_by_label("Join as one table…").click();
    h.run();
    h
}

#[test]
fn a_saved_join_is_listed_opened_and_forgotten() {
    let mut h = two_selected(3);
    // By address at first, whatever the order in the pack.
    h.get_by_label_contains("1. Lower half (100h)");
    h.get_by_label_contains("4 rows × 3 columns");
    assert!(h.get_by_label("Save and open").accesskit_node().is_disabled(), "a join without a name is not saved");
    h.get_by_label("Join name").click();
    h.run();
    h.get_by_label("Join name").type_text("Ignition, both halves");
    h.run();
    h.get_by_label("Save and open").click();
    h.run();
    h.run();
    let s = h.state_mut();
    let saved = Joins::read(&s.project).unwrap();
    let pack = s.project.pack_list().next().unwrap().0;
    let member = |at: usize| (pack.pack_id.clone(), pack.maps[at].map_id.clone());
    assert_eq!(saved.joins.len(), 1);
    assert_eq!(
        (saved.joins[0].name.as_str(), saved.joins[0].kind, &saved.joins[0].members, &saved.joins[0].value),
        ("Ignition, both halves", Kind::Rows, &vec![member(1), member(0)], &None),
        "the order shown is the order saved"
    );
    // It opened as a table, which is closed again here to open it from the list.
    assert_eq!(s.maps.joined.window(0).cursor, (0, 0));
    s.maps.joined = Default::default();
    h.run();
    h.get_by_label("Joined maps…").click();
    h.run();
    h.get_by_label_contains("2 maps below each other");
    h.get_by_label("Open").click();
    h.run();
    h.run();
    assert_eq!(h.state_mut().maps.joined.window(0).cursor, (0, 0));

    h.get_by_label("Joined maps…").click();
    h.run();
    h.get_by_label("Forget…").click();
    h.run();
    // Asked first, and nothing is written until the answer.
    assert_eq!(Joins::read(&h.state().project).unwrap(), saved);
    h.get_by_label("Forget join").click();
    h.run();
    h.run();
    let s = h.state();
    let file: serde_json::Value = serde_json::from_slice(&std::fs::read(s.project.root().join(FILE)).unwrap()).unwrap();
    assert_eq!(file, serde_json::json!({ "schemaVersion": 1, "joins": [] }));
    assert_eq!(s.project.pack_list().next().unwrap().0.maps.len(), 2, "the maps themselves stay");
}

#[test]
fn the_reason_a_join_is_refused_is_shown_and_save_is_off() {
    let mut h = two_selected(2);
    h.get_by_label("Join name").click();
    h.run();
    h.get_by_label("Join name").type_text("Ignition");
    h.run();
    // The core's own words: the second part against the first, in the order shown.
    h.get_by_label("Upper half has 3 columns, Lower half has 2.");
    assert!(h.get_by_label("Save and open").accesskit_node().is_disabled());
    assert!(h.get_by_label("Open without saving").accesskit_node().is_disabled());
    assert!(!h.state().project.root().join(FILE).exists(), "nothing is written by looking");
}
