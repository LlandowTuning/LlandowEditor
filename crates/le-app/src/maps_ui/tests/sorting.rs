//! Click a heading to sort: the Item summary and the Map manager's map table.
use super::*;

/// The texts in `column` as they stand in the window, from the top row down.
fn from_the_top<'a>(h: &egui_kittest::Harness<'static, State>, column: [&'a str; 3]) -> Vec<&'a str> {
    let mut placed = column.map(|text| (h.get_by_label(text).rect().top(), text));
    placed.sort_by(|a, b| a.0.total_cmp(&b.0));
    placed.into_iter().map(|(_, text)| text).collect()
}

#[test]
fn a_click_on_a_heading_sorts_the_item_summary_and_the_map_manager() {
    let mut h = harness();
    let s = h.state_mut();
    let element = element_of(&s.project);
    let mut pack = Pack::new("Pack", Origin::User);
    // Kept as Map 9, Map 10, Map 2. By name that is Map 2, Map 9, Map 10; by address Map 10, Map 2, Map 9.
    for (name, at) in [("Map 9", 0x3CCu64), ("Map 10", 0x1A4), ("Map 2", 0x2B8)] {
        pack.maps.push(MapDef::new(name, &element, at, 4, 2, DataMode::U8));
    }
    let id = pack.pack_id.clone();
    assert!(s.maps.change_packs(&mut s.project, "new pack", vec![(id.clone(), Some(pack))]));
    settle(s);
    s.maps.summary_open = true;
    h.run();
    h.run();

    // The Item summary, read by its Location column, which only it has.
    let summary = ["3CC", "1A4", "2B8"];
    assert_eq!(from_the_top(&h, summary), ["3CC", "1A4", "2B8"], "the order the maps are kept in");
    h.get_by_label("Item name").click();
    h.run();
    h.run();
    assert_eq!(from_the_top(&h, summary), ["2B8", "3CC", "1A4"], "Map 2, Map 9, Map 10: the numbers as numbers");
    h.get_by_label("Item name ▲").click();
    h.run();
    h.run();
    assert_eq!(from_the_top(&h, summary), ["1A4", "3CC", "2B8"], "the other way round");
    h.get_by_label("Item name ▼").click();
    h.run();
    h.run();
    assert_eq!(from_the_top(&h, summary), ["3CC", "1A4", "2B8"], "a third click: as kept again");
    assert!(h.query_by_label("Item name").is_some(), "and the arrow is gone");

    // The Map manager's map table, read by its Address column.
    let s = h.state_mut();
    s.maps.summary_open = false;
    s.maps.open_manager(Some(&id), None);
    h.run();
    h.run();
    let manager = ["000003CC", "000001A4", "000002B8"];
    assert_eq!(from_the_top(&h, manager), ["000003CC", "000001A4", "000002B8"]);
    h.get_by_label("Address").click();
    h.run();
    h.run();
    assert_eq!(from_the_top(&h, manager), ["000001A4", "000002B8", "000003CC"]);
    h.get_by_label("Address ▲").click();
    h.run();
    h.run();
    assert_eq!(from_the_top(&h, manager), ["000003CC", "000002B8", "000001A4"]);
}
