//! Colours and tooltips of value table entries in the map window.
use super::*;

type Ui = egui_kittest::Harness<'static, State>;

const ORANGE: Color32 = Color32::from_rgb(0xFF, 0x88, 0x00);

/// A map open in its window, with a value table typed as in the Map manager.
fn open(columns: u32, lines: &str) -> Ui {
    let mut h = harness_seeded(|b| b[0x200..0x204].copy_from_slice(&[1, 2, 3, 7]));
    let s = h.state_mut();
    let mut pack = Pack::new("Set", Origin::User);
    let mut map = MapDef::new("State", &element_of(&s.project), 0x200, columns, 1, DataMode::U8);
    map.value_table = Some("states".into());
    let ids = (pack.pack_id.clone(), map.map_id.clone());
    pack.maps.push(map);
    let entries = le_core::valuetable::parse_entries(lines).unwrap();
    pack.value_tables.push(maps::ValueTable { entries, ..maps::ValueTable::new("states", "States") });
    s.project.save_pack(pack).unwrap();
    s.maps.open_window(&ids.0, &ids.1);
    h.run();
    h.run();
    h
}

/// Cells filled with exactly this colour.
fn filled(h: &Ui, colour: Color32) -> Vec<Rect> {
    let shapes = h.output().shapes.iter();
    shapes.filter_map(|s| if let egui::Shape::Rect(r) = &s.shape { (r.fill == colour).then_some(r.rect) } else { None }).collect()
}

#[test]
fn a_cell_takes_its_colour_and_tooltip_from_the_table() {
    let mut h = open(4, "1..6 = Gear {value}\n7 #FF8800 \"Stays in gear {value}\" = Limp");
    let cells = filled(&h, ORANGE);
    assert_eq!(cells.len(), 1, "only the cell that holds 7");
    assert!(h.query_by_label("Stays in gear 7").is_none());
    h.hover_at(cells[0].center());
    h.run_steps(60);
    assert!(h.query_all_by_label("Stays in gear 7").next().is_some());
    // Colouring by change, or not at all, is not mixed with the table's colours.
    for colours in [window::CellColours::Change, window::CellColours::Off] {
        h.state_mut().maps.windows[0].colours = colours;
        h.run();
        assert!(filled(&h, ORANGE).is_empty(), "{colours:?}");
    }
}

#[test]
fn a_selected_cell_keeps_a_strip_of_its_colour() {
    let mut h = open(4, "7 #FF8800 = Limp");
    let whole = filled(&h, ORANGE)[0];
    let win = &mut h.state_mut().maps.windows[0];
    (win.anchor, win.cursor) = (Some((0, 2)), (0, 3));
    h.run();
    let strip = filled(&h, ORANGE)[0];
    assert!(strip.width() < whole.width() / 2.0 && strip.right() == whole.right() + 0.5, "{strip:?} {whole:?}");
}

#[test]
fn a_single_value_shows_them_too() {
    let mut h = open(1, "1 #FF8800 \"Hold the brake\" = Ready");
    h.get_by_label("Ready").hover();
    h.run_steps(60);
    h.get_by_label("Hold the brake");
}
