use super::*;
use crate::app::report::printing_tests::pages;
use le_core::maps::{Origin, Pack};

/// A 2 × 3 byte map at 0x10 whose second cell was 2 and is now 9.
fn map_with_an_edit(dir: &std::path::Path) -> (Project, HexGrid, MapDef) {
    let mut bytes = vec![0u8; 1024];
    bytes[0x10..0x16].copy_from_slice(&[1, 2, 3, 4, 5, 6]);
    let mut p = crate::maps_ui::two_elements(&dir.join("print.ltproj"), &bytes);
    p.set_name("Print example").unwrap();
    let mut pack = Pack::new("Workshop", Origin::User);
    let mut map = MapDef::new("Boost target", &p.active_element().element_id, 0x10, 3, 2, le_core::DataMode::U8);
    map.unit = "mbar".into();
    pack.maps.push(map.clone());
    p.save_pack(pack).unwrap();
    p.write(0, 0x11, &[9]).unwrap();
    let g = crate::app::session::project_grid(&p, 1.);
    (p, g, map)
}

fn fact<'a>(s: &'a MapSheet, label: &str) -> &'a str {
    s.facts.iter().find(|f| f.0 == label).map_or("", |f| f.1.as_str())
}

#[test]
fn the_sheet_holds_the_table_as_the_window_shows_it() {
    let dir = tempfile::tempdir().unwrap();
    let (p, g, map) = map_with_an_edit(dir.path());
    let mut win = MapWindow::new("pack", &map.map_id);
    let s = sheet(&map, &mut win, &g, &p);
    assert_eq!((s.name.as_str(), s.columns, s.x.len(), s.y.len()), ("Boost target", 3, 3, 2));
    assert_eq!(s.cells.iter().map(|c| c.text.as_str()).collect::<Vec<_>>(), ["1", "9", "3", "4", "5", "6"]);
    assert_eq!(s.cells.iter().map(|c| c.changed).collect::<Vec<_>>(), [false, true, false, false, false, false]);
    assert!(s.cells.iter().all(|c| c.fill.is_some()), "coloured by value, as the window starts");
    assert_eq!((fact(&s, "Address"), fact(&s, "Unit"), fact(&s, "Showing")), ("10", "mbar", "Current values"));
    assert_eq!(fact(&s, "Project"), "Print example");
    assert!(fact(&s, "Version").ends_with("+ unsaved edits"), "{:?}", s.facts);
    let printed = pages(&s.pdf().unwrap());
    assert!(printed[0].iter().any(|l| l.ends_with("1 9 3")), "{:?}", printed[0]);

    // What the window shows and how it colours carry over.
    win.show_override = Some(Show::Difference);
    win.colours = CellColours::Change;
    let s = sheet(&map, &mut win, &g, &p);
    assert_eq!(s.cells[1].text, "+7");
    assert!(s.cells[1].fill.is_some() && s.cells[0].fill.is_none() && !s.cells[1].changed);
    assert!(fact(&s, "Showing").starts_with("Difference from "));
    // By percent change: the changed cell alone, and a small value that doubled is stronger than a large one that moved as far.
    win.colours = CellColours::Percent;
    let s = sheet(&map, &mut win, &g, &p);
    assert!(s.cells[1].fill.is_some() && s.cells[0].fill.is_none() && !s.cells[1].changed);
    let strength = |raw, original| shading::percent_tint(&map, raw, original, 100.0).map(|tint| tint.a());
    assert!(strength(4, 2) > strength(202, 200) && strength(202, 200).is_some() && strength(7, 7).is_none());
    win.colours = CellColours::Off;
    let s = sheet(&map, &mut win, &g, &p);
    assert!(s.cells.iter().all(|c| c.fill.is_none()) && s.cells[1].changed);
}

#[test]
fn print_in_a_map_window_opens_the_print_window_and_closing_the_map_drops_it() {
    let dir = tempfile::tempdir().unwrap();
    let (p, g, map) = map_with_an_edit(dir.path());
    let pack = p.pack_list().next().unwrap().0.pack_id.clone();
    let mut maps = MapsUi::new();
    let mut win = MapWindow::new(&pack, &map.map_id);
    win.requests.request(WindowRequest::Print);
    maps.windows.push(win);
    let ctx = egui::Context::default();
    let draw = |maps: &mut MapsUi| {
        let mut out = ctx.run_ui(Default::default(), |ui| maps.print_window(ui.ctx(), &p, &g));
        // Nothing draws it: the font texture is dropped unused.
        out.textures_delta.clear();
    };
    draw(&mut maps);
    assert_eq!(maps.print.as_ref().map(|a| a.map_id.as_str()), Some(map.map_id.as_str()));
    draw(&mut maps);
    assert!(maps.print.is_some());
    maps.windows.clear();
    draw(&mut maps);
    assert!(maps.print.is_none());
}
