//! The joined map window: an edit that crosses from one part into the next,
//! and a part that may not be written.

use super::*;
use le_core::maps::join::{Kind, Record};

/// Two blocks of 2 rows by 3 columns that no one map covers, joined below
/// each other and open as one table of 4 rows.
pub(super) fn two_halves(lock_lower: bool) -> egui_kittest::Harness<'static, State> {
    let mut h = harness_seeded(|bytes| {
        bytes[0x100..0x106].copy_from_slice(&[1, 2, 3, 4, 5, 6]);
        bytes[0x300..0x306].copy_from_slice(&[7, 8, 9, 10, 11, 12]);
    });
    let s = h.state_mut();
    let element = element_of(&s.project);
    let mut pack = Pack::new("Ignition", Origin::User);
    pack.maps.push(MapDef::new("Upper half", &element, 0x100, 3, 2, DataMode::U8));
    let mut lower = MapDef::new("Lower half", &element, 0x300, 3, 2, DataMode::U8);
    lower.read_only = lock_lower;
    pack.maps.push(lower);
    s.project.save_pack(pack.clone()).unwrap();
    let members = pack.maps.iter().map(|m| (pack.pack_id.clone(), m.map_id.clone())).collect();
    s.maps.open_joined(Record { name: "Ignition, both halves".into(), kind: Kind::Rows, members, value: None });
    h.run();
    h
}

#[test]
fn typing_a_value_over_two_parts_writes_both_and_one_undo_takes_it_back() {
    let mut h = two_halves(false);
    h.get_by_label_contains("2 maps below each other");
    let s = h.state_mut();
    let before = s.grid.image.data().to_vec();
    // The last row of the upper part and the first row of the lower one.
    let win = s.maps.joined.window(0);
    win.anchor = Some((1, 0));
    win.cursor = (2, 2);
    win.entry = "50".into();
    win.apply_entry(&mut s.grid);
    assert_eq!(win.note, None);
    let mut expected = before.clone();
    expected[0x103..0x106].fill(50);
    expected[0x300..0x303].fill(50);
    assert_eq!(s.grid.image.data(), &expected, "the six cells typed over, and no other byte");
    assert_eq!(s.grid.changes.len(), 1, "one undo step for both parts");
    h.run();
    // The cursor cell is the lower part's first row, third column.
    h.get_by_label_contains("R3 C3 · 50 · Lower half · 0x302");
    h.state_mut().grid.undo();
    assert_eq!(h.state().grid.image.data(), &before);
}

#[test]
fn a_locked_part_makes_the_table_read_only_and_says_which() {
    let mut h = two_halves(true);
    h.get_by_label_contains("Read-only: Lower half is locked");
    let s = h.state_mut();
    let before = s.grid.image.data().to_vec();
    // A cell of the part that is not locked: the whole table is refused all the same.
    let win = s.maps.joined.window(0);
    win.entry = "50".into();
    win.apply_entry(&mut s.grid);
    assert!(win.note.as_deref().is_some_and(|note| note.contains("Lower half is locked")), "{:?}", win.note);
    assert_eq!(s.grid.image.data(), &before);
    assert!(!s.grid.changes.can_undo());
}
