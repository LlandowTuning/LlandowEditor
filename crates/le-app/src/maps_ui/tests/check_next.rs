//! "Confirm and next" and "Dismiss and next" in a potential map's window.
use super::*;
use crate::maps_ui::check_next::next_potential;

#[test]
fn confirm_and_next_moves_to_the_next_potential_map_and_stops_at_the_last() {
    let mut h = harness();
    let s = h.state_mut();
    let element = element_of(&s.project);
    let mut pack = Pack::new("Found maps", Origin::User);
    // KF 1 is checked already: "next" passes it by.
    for (i, at) in [0x100u64, 0x180, 0x200, 0x280].into_iter().enumerate() {
        let mut m = MapDef::new(&format!("KF {i}"), &element, at, 4, 2, DataMode::U8);
        m.potential = i != 1;
        pack.maps.push(m);
    }
    let id = pack.pack_id.clone();
    let ids: Vec<String> = pack.maps.iter().map(|m| m.map_id.clone()).collect();
    assert_eq!(next_potential(&pack.maps, 0).map(|m| m.name.as_str()), Some("KF 2"));
    assert!(next_potential(&pack.maps, 3).is_none());
    assert!(s.maps.change_packs(&mut s.project, "new pack", vec![(id.clone(), Some(pack))]));
    settle(s);
    s.maps.open_window(&id, &ids[0]);
    h.run();
    let shown = |s: &State| s.maps.windows.iter().map(|w| w.map_id.clone()).collect::<Vec<_>>();

    // Confirm and next: KF 0 is checked as one undo step, and its window shows KF 2.
    h.get_by_label("Confirm and next").click();
    h.run();
    h.run();
    let s = h.state_mut();
    settle(s);
    assert_eq!(s.grid.changes.undo_label(), Some("confirm KF 0"));
    assert!(!s.project.pack(&id).unwrap().maps[0].potential);
    assert_eq!(shown(s), [ids[2].clone()]);
    assert_eq!(s.maps.picked(), Some((id.as_str(), ids[2].as_str())));

    // Dismiss and next: KF 2 is taken out, and the window shows KF 3 instead of closing.
    h.run();
    h.get_by_label("Dismiss and next").click();
    h.run();
    h.run();
    let s = h.state_mut();
    settle(s);
    assert_eq!(s.grid.changes.undo_label(), Some("dismiss KF 2"));
    assert_eq!(s.project.pack(&id).unwrap().dismissed.len(), 1);
    assert_eq!(shown(s), [ids[3].clone()]);

    // KF 3 is the last one: it is confirmed, the window stays on it and says so.
    h.run();
    h.get_by_label("Confirm and next").click();
    h.run();
    h.run();
    let s = h.state_mut();
    settle(s);
    assert_eq!(s.project.pack(&id).unwrap().potential_count(), 0);
    assert_eq!(shown(s), [ids[3].clone()]);
    h.run();
    assert!(h.query_by_label_contains("That was the last potential map in this pack.").is_some());
    assert!(h.query_by_label("Confirm and next").is_none(), "a checked map has no strip");

    // A detector's own pack is read-only: there a potential map is hidden, and the window goes on as well.
    let s = h.state_mut();
    let mut found = Pack::new("Detected", Origin::Scan);
    for (i, at) in [0x300u64, 0x380].into_iter().enumerate() {
        let mut m = MapDef::new(&format!("Found {i}"), &element, at, 4, 2, DataMode::U8);
        m.potential = true;
        found.maps.push(m);
    }
    let found_id = found.pack_id.clone();
    let found_ids: Vec<String> = found.maps.iter().map(|m| m.map_id.clone()).collect();
    assert!(s.maps.change_packs(&mut s.project, "detected", vec![(found_id.clone(), Some(found))]));
    settle(s);
    s.maps.windows.clear();
    s.maps.open_window(&found_id, &found_ids[0]);
    h.run();
    assert!(h.query_by_label("Confirm and next").is_none(), "confirming there is a copy, with its own dialog");
    h.get_by_label("Hide and next").click();
    h.run();
    h.run();
    let s = h.state_mut();
    settle(s);
    assert_eq!(s.project.pack(&found_id).unwrap().dismissed.len(), 1);
    assert_eq!(shown(s), [found_ids[1].clone()]);
}
