use super::*;
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use le_core::maps::Origin;
use le_core::{DataMode, Image};

const BYTE: u8 = 0x99;

struct State {
    dialog: FindDialog,
    grid: HexGrid,
    packs: Vec<Pack>,
    generation: u64,
}

/// A map of four bytes in the memory "e".
fn map(name: &str, symbol: &str, address: u64) -> MapDef {
    let mut map = MapDef::new(name, "e", address, 4, 1, DataMode::U8);
    map.symbol = symbol.into();
    map
}

/// The byte sits twice in each of three maps, and once outside every map.
fn image() -> Vec<u8> {
    let mut bytes = vec![0u8; 512];
    for at in [0x10, 0x11, 0x20, 0x22, 0x30, 0x33, 0x80] {
        bytes[at] = BYTE;
    }
    bytes
}

fn packs() -> Vec<Pack> {
    let mut pack = Pack::new("Known", Origin::User);
    pack.maps.push(map("Boost target", "KFLDRL", 0x10));
    pack.maps.push(map("Boost limit", "LDRXN", 0x20));
    pack.maps.push(map("Torque", "KFMIRL", 0x30));
    vec![pack]
}

fn keys(pack: &Pack, maps: &[usize]) -> Vec<(String, String)> {
    maps.iter().map(|&i| (pack.pack_id.clone(), pack.maps[i].map_id.clone())).collect()
}

fn harness() -> Harness<'static, State> {
    let mut dialog = FindDialog::default();
    dialog.open();
    dialog.set_text("99");
    let mut grid = HexGrid::new(Image::new(image()));
    grid.view.mode = DataMode::U8;
    let mut h = crate::test_harness().with_size([1200.0, 1100.0]).with_context_setup(crate::theme::apply).build_ui_state(
        |ui, s: &mut State| {
            let packs: Vec<(&Pack, bool)> = s.packs.iter().map(|p| (p, true)).collect();
            s.dialog.set_pack_generation(Some(s.generation));
            s.dialog.show(ui.ctx(), &mut s.grid, &packs, &HashSet::new(), &[], Some("e"));
        },
        State { dialog, grid, packs: packs(), generation: 1 },
    );
    h.run();
    h.run();
    h
}

fn click(h: &mut Harness<'static, State>, label: &str) {
    h.get_by_label(label).click();
    h.run();
    h.run();
}

fn choose(h: &mut Harness<'static, State>) {
    let d = &mut h.state_mut().dialog;
    d.map_where = MapWhere::Inside;
    d.only_chosen = true;
    h.run();
    h.run();
}

fn hits(h: &Harness<'static, State>) -> Vec<usize> {
    h.state().grid.hits().to_vec()
}

#[test]
fn only_ticked_maps_are_searched_and_the_count_follows() {
    let mut h = harness();
    assert_eq!(hits(&h).len(), 7);
    h.get_by_role_and_label(egui::Role::ComboBox, "In maps").click();
    h.run();
    click(&mut h, "only inside chosen maps");
    assert!(hits(&h).is_empty(), "nothing is ticked yet");
    assert!(h.query_by_label("0 of 3 maps ticked").is_some());
    assert!(h.query_by_label("Tick the maps to search in.").is_some());

    click(&mut h, "Torque  KFMIRL   00000030");
    assert_eq!(hits(&h), [0x30, 0x33]);
    assert!(h.query_by_label("1 of 3 maps ticked").is_some());
    assert!(h.query_by_label("Tick the maps to search in.").is_none());
    click(&mut h, "Torque  KFMIRL   00000030");
    assert!(hits(&h).is_empty(), "unticked again");

    // Back to another choice, the ticks no longer narrow.
    h.get_by_role_and_label(egui::Role::ComboBox, "In maps").click();
    h.run();
    click(&mut h, "only inside maps");
    assert_eq!(hits(&h), [0x10, 0x11, 0x20, 0x22, 0x30, 0x33]);
    assert!(h.query_by_label("Filter maps").is_none());
}

#[test]
fn tick_all_shown_ticks_what_the_filter_lets_through() {
    let mut h = harness();
    choose(&mut h);
    h.state_mut().dialog.chosen.filter = "boost".into();
    h.run();
    assert!(h.query_by_label_contains("Torque  KFMIRL").is_none());
    click(&mut h, "Tick all shown");
    assert_eq!(hits(&h), [0x10, 0x11, 0x20, 0x22]);
    assert!(h.query_by_label("2 of 3 maps ticked").is_some());

    // The ticks outlast the filter that found them.
    h.state_mut().dialog.chosen.filter = "id:kfmirl".into();
    h.run();
    assert_eq!(hits(&h), [0x10, 0x11, 0x20, 0x22]);
    click(&mut h, "Tick all shown");
    assert!(h.query_by_label("3 of 3 maps ticked").is_some());
    assert_eq!(hits(&h).len(), 6);

    h.state_mut().dialog.chosen.filter = "nothing like this".into();
    h.run();
    assert!(h.query_by_label("No map matches the filter.").is_some());
    click(&mut h, "Untick all");
    assert!(h.query_by_label("0 of 3 maps ticked").is_some());
    assert!(hits(&h).is_empty());
}

#[test]
fn replace_all_changes_only_the_ticked_maps_in_one_undo_step() {
    let mut h = harness();
    choose(&mut h);
    let chosen = keys(&h.state().packs[0], &[0, 2]);
    h.state_mut().dialog.chosen.set(chosen, true);
    h.state_mut().dialog.replace_text = "42".into();
    h.run();
    assert_eq!(hits(&h), [0x10, 0x11, 0x30, 0x33]);
    click(&mut h, "Replace all");
    let data = h.state().grid.image.data();
    assert_eq!([data[0x10], data[0x11], data[0x30], data[0x33]], [0x42; 4]);
    assert_eq!([data[0x20], data[0x22], data[0x80]], [BYTE; 3], "not ticked, and no map at all");
    assert_eq!(h.state().grid.image.changed_bytes(), 4);
    assert_eq!(h.state().grid.changes.len(), 1);
    assert_eq!(h.state().grid.note.as_deref(), Some("replace 4 hits: 4 cells changed in 2 maps"));
    h.state_mut().grid.undo();
    assert_eq!(h.state().grid.image.data(), image());
}

#[test]
fn one_cell_in_one_map_is_counted_in_the_singular() {
    let mut h = harness();
    choose(&mut h);
    let chosen = keys(&h.state().packs[0], &[1]);
    h.state_mut().dialog.chosen.set(chosen, true);
    h.state_mut().dialog.set_text("99 00");
    h.state_mut().dialog.replace_text = "42 ?".into();
    h.state_mut().dialog.range_on = true;
    h.state_mut().dialog.range_from = "20".into();
    h.state_mut().dialog.range_to = "21".into();
    h.run();
    assert_eq!(hits(&h), [0x20]);
    click(&mut h, "Replace all");
    assert_eq!(h.state().grid.note.as_deref(), Some("replace 1 hit: 1 cell changed in 1 map"));
}

#[test]
fn a_tick_changed_before_replace_is_carried_out_writes_nothing() {
    let mut h = harness();
    choose(&mut h);
    let all = keys(&h.state().packs[0], &[0, 1, 2]);
    h.state_mut().dialog.chosen.set(all.clone(), true);
    h.state_mut().dialog.replace_text = "42".into();
    h.run();
    let s = h.state_mut();
    s.dialog.chosen.set([all[0].clone()], false);
    let maps = ShownMaps { packs: &[(&s.packs[0], true)], element: Some("e"), generation: Some(s.generation) };
    s.dialog.carry_out(&mut s.grid, &maps, &[], Asks { replace_all: true, ..Asks::default() });
    assert_eq!(s.grid.image.changed_bytes(), 0);
}

#[test]
fn the_maps_are_listed_once_until_they_or_the_filter_change() {
    let mut h = harness();
    assert_eq!(h.state().dialog.chosen.listings, 0, "not listed unless asked for");
    choose(&mut h);
    assert_eq!(h.state().dialog.chosen.listings, 1);
    let chosen = keys(&h.state().packs[0], &[0]);
    h.state_mut().dialog.chosen.set(chosen, true);
    h.run();
    assert_eq!(h.state().dialog.chosen.listings, 1, "a tick does not list again");
    h.state_mut().dialog.chosen.filter = "torque".into();
    h.run();
    assert_eq!(h.state().dialog.chosen.listings, 2);
    let s = h.state_mut();
    s.packs[0].maps.push(map("Added", "", 0x80));
    s.generation += 1;
    h.run();
    assert_eq!(h.state().dialog.chosen.listings, 3);
    assert!(h.query_by_label("1 of 4 maps ticked").is_some());
}

#[test]
fn a_file_without_maps_says_so() {
    let mut h = harness();
    h.state_mut().packs.clear();
    h.state_mut().generation += 1;
    choose(&mut h);
    assert!(h.query_by_label_contains("This file has no maps").is_some());
    assert!(h.query_by_label("0 of 0 maps ticked").is_some());
    assert!(h.query_by_label("Tick the maps to search in.").is_none());
}
