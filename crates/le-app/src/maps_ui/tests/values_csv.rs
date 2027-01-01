//! Map values as CSV, from a map window and from the list.
use super::*;
use crate::maps_ui::values_csv as export;

/// Two maps with a gain of a half, and one in another memory.
fn three_maps(h: &mut egui_kittest::Harness<'static, State>) -> (String, [MapDef; 3]) {
    let s = h.state_mut();
    // The project needs that other memory for the map to be saved.
    s.project = two_elements(&s.dir.join("mixed.ltproj"), s.grid.image.data());
    let element = element_of(&s.project);
    let mut first = MapDef::new("Fuel: main", &element, 0x200, 2, 1, DataMode::U8);
    first.factor = 0.5;
    first.precision = Some(1);
    let second = MapDef::new("Spark", &element, 0x202, 2, 1, DataMode::U8);
    let foreign = MapDef::new("Elsewhere", "second", 0x204, 2, 1, DataMode::U8);
    let mut pack = Pack::new("Mine", Origin::User);
    pack.maps = vec![first.clone(), second.clone(), foreign.clone()];
    let id = pack.pack_id.clone();
    assert!(s.maps.change_packs(&mut s.project, "new pack", vec![(id.clone(), Some(pack))]));
    h.run();
    (id, [first, second, foreign])
}

#[test]
fn list_maps_are_written_in_order_and_another_memorys_map_is_refused() {
    let mut h = harness_seeded(|b| b[0x200..0x204].copy_from_slice(&[3, 4, 5, 6]));
    let (pack, [first, second, foreign]) = three_maps(&mut h);
    let s = h.state();
    let ids = |maps: &[&MapDef]| maps.iter().map(|m| (pack.clone(), m.map_id.clone())).collect::<Vec<_>>();

    let (text, name) = export::list_text(&s.project, &s.grid, &ids(&[&first])).unwrap();
    assert_eq!(name, "Fuel_ main.csv");
    assert!(text.contains("\"Map\",\"Fuel: main\"") && text.ends_with("\"\",1.5,2.0\r\n"), "{text}");

    let (text, name) = export::list_text(&s.project, &s.grid, &ids(&[&first, &second])).unwrap();
    assert_eq!(name, "map values.csv");
    assert!(text.find("Fuel: main").unwrap() < text.find("Spark").unwrap());
    assert!(text.ends_with("\"\",5,6\r\n"), "{text}");

    let why = export::list_text(&s.project, &s.grid, &ids(&[&first, &foreign])).unwrap_err();
    assert_eq!(why, "\"Elsewhere\" is in another memory of the project. Show that memory to export it.");
    assert!(export::list_text(&s.project, &s.grid, &[]).is_err());
}

#[test]
fn a_window_writes_what_it_shows_and_offers_it_beside_the_copy_commands() {
    let mut h = harness_seeded(|b| b[0x200..0x202].copy_from_slice(&[3, 4]));
    let (pack, [first, ..]) = three_maps(&mut h);
    h.state_mut().maps.open_window(&pack, &first.map_id);
    h.run();
    h.state_mut().maps.windows[0].show_override = Some(Show::Difference);
    let s = h.state();
    let text = export::window_text(&first, &s.maps.windows[0], &s.grid.image);
    assert!(text.contains("\"Values\",\"Difference\"") && text.ends_with("\"\",0.0,0.0\r\n"), "{text}");

    h.get_by_label("More").click();
    h.run();
    h.get_by_label("Export as CSV…");
}

#[test]
fn a_rows_menu_offers_the_export() {
    let mut h = harness();
    three_maps(&mut h);
    h.get_by_label("Spark").click_secondary();
    h.run();
    h.get_by_label("Export values as CSV…");
}
