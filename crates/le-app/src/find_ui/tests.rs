use super::*;
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use le_core::maps::Origin;
use le_core::view::{Base, DataView};
use le_core::{DataMode, Image};

struct State {
    dialog: FindDialog,
    grid: HexGrid,
    packs: Vec<Pack>,
    folded: HashSet<String>,
    elements: Vec<(String, Vec<u8>)>,
}

fn harness_with(grid: HexGrid, packs: Vec<Pack>) -> Harness<'static, State> {
    let mut dialog = FindDialog::default();
    dialog.open();
    let mut h = crate::test_harness().with_size([1200.0, 900.0]).with_context_setup(crate::theme::apply).build_ui_state(
        |ui, s: &mut State| {
            let packs: Vec<(&Pack, bool)> = s.packs.iter().map(|p| (p, true)).collect();
            let elements: Vec<_> =
                s.elements.iter().map(|(n, b)| Memory { id: n, name: n, working: b, original: b, original_id: "original" }).collect();
            s.dialog.show(ui.ctx(), &mut s.grid, &packs, &s.folded, &elements, Some("e"));
            s.grid.handle_keys(ui);
            s.grid.show(ui);
        },
        State { dialog, grid, packs, folded: HashSet::new(), elements: Vec::new() },
    );
    // A new window needs two frames before its widgets can be found.
    h.run();
    h.run();
    h
}

fn harness(bytes: Vec<u8>) -> Harness<'static, State> {
    harness_with(HexGrid::new(Image::new(bytes)), Vec::new())
}

fn search(h: &mut Harness<'static, State>, text: &str) {
    h.state_mut().dialog.set_text(text);
    h.run();
}

fn click(h: &mut Harness<'static, State>, label: &str) {
    h.get_by_label(label).click();
    h.run();
}

fn tab(h: &mut Harness<'static, State>, label: &str) {
    click(h, label);
    h.run();
}

#[test]
fn hex_tab_finds_as_you_type_then_steps_selects_and_replaces_in_one_undo() {
    let mut bytes = vec![0u8; 4096];
    for at in [100, 900, 3000] {
        bytes[at..at + 3].copy_from_slice(&[0xCA, 0xFE, 0x01]);
    }
    let mut h = harness(bytes.clone());
    tab(&mut h, "Hexadecimal");
    search(&mut h, "ca fe ??");
    assert_eq!(h.state().grid.hits(), &[100, 900, 3000]);
    assert_eq!(h.state().grid.hit_len, 3);
    click(&mut h, "Next ▶");
    assert_eq!(h.state().grid.cursor, 100);
    assert!(h.query_by_label_contains("Found at 00000064: hit 1 of 3").is_some());
    click(&mut h, "Next ▶");
    assert_eq!(h.state().grid.cursor, 900);
    click(&mut h, "◀ Previous");
    assert_eq!(h.state().grid.cursor, 100);

    h.state_mut().dialog.replace_text = "?? 00 7?".into();
    h.run();
    click(&mut h, "Replace all");
    for at in [100, 900, 3000] {
        assert_eq!(&h.state().grid.image.data()[at..at + 3], &[0xCA, 0x00, 0x71]);
    }
    assert!(h.state().grid.hits().is_empty(), "searched again: nothing left");
    assert_eq!(h.state().grid.changes.len(), 1, "replace all is one undo step");
    h.state_mut().grid.undo();
    h.run();
    assert_eq!(h.state().grid.image.data(), &bytes[..]);
    assert_eq!(h.state().grid.hits(), &[100, 900, 3000], "quick searches follow edits");

    click(&mut h, "Selection");
    let g = &h.state().grid;
    assert_eq!(g.full_selection().ranges(&g.layout()), vec![100..103, 900..903, 3000..3003]);
}

#[test]
fn hex_tab_range_original_and_selection() {
    let mut bytes = vec![0u8; 4096];
    for at in [100, 900, 3000] {
        bytes[at] = 0x5A;
    }
    let mut grid = HexGrid::new(Image::new(bytes));
    grid.image.set_byte(900, 0x00);
    let mut h = harness_with(grid, Vec::new());
    tab(&mut h, "Hexadecimal");
    search(&mut h, "5a");
    assert_eq!(h.state().grid.hits(), &[100, 3000]);
    h.state_mut().dialog.in_original = true;
    h.run();
    assert_eq!(h.state().grid.hits(), &[100, 900, 3000], "the original still has it");
    {
        let d = &mut h.state_mut().dialog;
        d.range_on = true;
        d.range_from = "200".into();
        d.range_to = "0xBB8".into();
    }
    h.run();
    assert_eq!(h.state().grid.hits(), &[900, 3000], "200..=BB8 (3000)");
    h.state_mut().dialog.range_to = "BB7".into();
    h.run();
    assert_eq!(h.state().grid.hits(), &[900]);
    h.state_mut().dialog.range_to = "zz".into();
    h.run();
    assert!(h.query_by_label_contains("two hex addresses").is_some());
    h.state_mut().dialog.range_on = false;
    h.state_mut().dialog.in_selection = true;
    h.state_mut().grid.sel.add_cells(vec![50..150]);
    h.run();
    assert_eq!(h.state().grid.hits(), &[100]);
}

#[test]
fn decimal_tab_uses_the_view_and_tolerance_then_replaces() {
    // 16-bit HiLo, factor 0.1: raw 250 shows 25.0.
    let mut bytes = vec![0u8; 2048];
    for (at, raw) in [(100usize, 250u16), (300, 252), (700, 250), (900, 400)] {
        DataMode::U16HiLo.encode(raw as u32, &mut bytes[at..at + 2]);
    }
    let mut grid = HexGrid::new(Image::new(bytes));
    grid.set_view(DataView { mode: DataMode::U16HiLo, base: Base::Decimal, factor: 0.1, ..DataView::default() });
    let mut h = harness_with(grid, Vec::new());
    tab(&mut h, "Decimal");
    assert!(h.query_by_label_contains("16-bit HiLo cells").is_some());
    search(&mut h, "25");
    assert_eq!(h.state().grid.hits(), &[100, 700]);
    h.state_mut().dialog.query.tolerance_up = 0.3;
    h.run();
    assert_eq!(h.state().grid.hits(), &[100, 300, 700]);
    click(&mut h, "Next ▶");
    assert_eq!(h.state().grid.cursor, 100);
    h.state_mut().dialog.replace_text = "30".into();
    h.run();
    click(&mut h, "Replace");
    assert_eq!(&h.state().grid.image.data()[100..102], &[0x01, 0x2C], "30.0 is raw 300");
    assert_eq!(h.state().grid.hits(), &[300, 700]);
    assert_eq!(h.state().grid.cursor, 300, "replace goes on to the next hit");
    click(&mut h, "Selection");
    let g = &h.state().grid;
    assert_eq!(g.full_selection().ranges(&g.layout()), vec![300..302, 700..702]);
}

#[test]
fn decimal_tab_finds_monotonic_runs_and_selects_them_whole() {
    let mut bytes = vec![0u8; 1024];
    for (i, b) in bytes[200..208].iter_mut().enumerate() {
        *b = i as u8 + 1;
    }
    let mut h = harness(bytes);
    tab(&mut h, "Decimal");
    h.state_mut().dialog.runs = true;
    h.state_mut().dialog.run_min = 5;
    h.run();
    // Every 0 → 1 step is a run of two; only the 0 1 2 … 8 one is five or more.
    assert_eq!(h.state().grid.hits(), &[199]);
    click(&mut h, "Selection");
    let g = &h.state().grid;
    assert_eq!(g.full_selection().ranges(&g.layout()), vec![199..208], "the whole run");
    assert!(h.query_by_label("Replace all").is_none(), "runs are not replaced");
}

#[test]
fn list_navigation_and_replace_use_exact_bytes_within_a_word() {
    for mode in [DataMode::U16HiLo, DataMode::U16LoHi, DataMode::U32HiLo, DataMode::U32LoHi] {
        let mut grid = HexGrid::new(Image::new(b"AA..A...".to_vec()));
        grid.set_mode(mode);
        let mut h = harness_with(grid, vec![]);
        tab(&mut h, "ASCII");
        search(&mut h, "A");
        h.state_mut().dialog.prefs.list = true;
        h.state_mut().dialog.replace_text = "B".into();
        h.run();
        h.get_by_label_contains("1  00000000").click();
        h.run();
        assert_eq!(h.state().grid.hit_at_cursor(), Some(0));
        click(&mut h, "Next ▶");
        assert_eq!(h.state().grid.cursor, 0);
        assert_eq!(h.state().grid.hit_at_cursor(), Some(1));
        click(&mut h, "Next ▶");
        assert_eq!(h.state().grid.hit_at_cursor(), Some(2));
        click(&mut h, "◀ Previous");
        click(&mut h, "◀ Previous");
        assert_eq!(h.state().grid.hit_at_cursor(), Some(0));
        click(&mut h, "Replace");
        assert_eq!(h.state().grid.image.data(), b"BA..A...");
        assert!(h.query_by_label_contains("Found at 00000001: hit 1 of 2").is_some());
        click(&mut h, "Replace");
        assert_eq!(h.state().grid.image.data(), b"BB..A...");
        assert_eq!(h.state().grid.cursor, 4);
        assert_eq!(h.state().grid.view.mode, mode);
    }
}

#[test]
fn replacing_a_later_byte_never_steps_back_to_an_earlier_byte_in_the_word() {
    let mut grid = HexGrid::new(Image::new(b".AAA....".to_vec()));
    grid.set_mode(DataMode::U32LoHi);
    let mut h = harness_with(grid, vec![]);
    tab(&mut h, "ASCII");
    search(&mut h, "A");
    h.state_mut().dialog.replace_text = "B".into();
    h.run();
    h.state_mut().grid.jump_hit(2);
    h.run();
    click(&mut h, "Replace");
    assert_eq!(h.state().grid.image.data(), b".ABA....");
    assert_eq!(h.state().grid.hit_at_cursor(), Some(1));
    click(&mut h, "Replace");
    assert_eq!(h.state().grid.image.data(), b".ABB....");
    assert_eq!(h.state().grid.hit_at_cursor(), None);
    click(&mut h, "◀ Previous");
    assert_eq!(h.state().grid.hit_at_cursor(), Some(0));
}

#[test]
fn hit_navigation_reveals_hidden_rows_and_manual_moves_release_the_byte_choice() {
    let mut grid = HexGrid::new(Image::new(vec![0; 256]));
    grid.set_mode(DataMode::U32HiLo);
    grid.set_columns(4);
    grid.set_origin(1);
    grid.set_hits(vec![1, 2, 3, 66], 1);
    grid.set_row_filter(Some(vec![1..5]));
    grid.jump_hit(3);
    assert!(grid.row_filter_active());
    assert_eq!((grid.cursor, grid.hit_at_cursor()), (1, Some(2)));
    grid.move_cursor(1, false);
    assert_eq!(grid.hit_at_cursor(), Some(0));
    grid.step_hit(true);
    assert_eq!(grid.hit_at_cursor(), Some(1));
    grid.step_hit(true);
    grid.step_hit(true);
    assert!(!grid.row_filter_active());
    assert_eq!((grid.cursor, grid.hit_at_cursor()), (65, Some(3)));
    grid.set_row_filter(Some(vec![1..5]));
    assert_ne!(grid.hit_at_cursor(), Some(3));
    grid.set_row_filter(None);
    grid.follow_position(65, 65, false);
    assert_eq!(grid.hit_at_cursor(), None);
}

#[test]
fn moving_to_another_hit_in_the_same_cell_cancels_a_pending_replace() {
    let mut grid = HexGrid::new(Image::new(b"AA..".to_vec()));
    grid.set_mode(DataMode::U16HiLo);
    let maps = ShownMaps { packs: &[], element: Some("e"), generation: None };
    let mut dialog = FindDialog { tab: Tab::Ascii, ..Default::default() };
    dialog.set_text("A");
    dialog.replace_text = "B".into();
    dialog.search_as_you_type(&mut grid, &maps, &[], false);
    grid.jump_hit(0);
    dialog.carry_out(&mut grid, &maps, &[], Asks { step: Some(true), replace_one: Some(0), ..Asks::default() });
    assert_eq!(grid.hit_at_cursor(), Some(1));
    assert_eq!(grid.image.data(), b"AA..");
    assert!(grid.changes.is_empty());
}

#[test]
fn ascii_replace_all_accepts_literal_spaces_and_is_undoable() {
    let mut h = harness(b"ABC..ABC".to_vec());
    tab(&mut h, "ASCII");
    search(&mut h, "ABC");
    h.state_mut().dialog.replace_text = "   ".into();
    h.run();
    click(&mut h, "Replace all");
    assert_eq!(h.state().grid.image.data(), b"   ..   ");
    h.state_mut().grid.undo();
    assert_eq!(h.state().grid.image.data(), b"ABC..ABC");
}

#[test]
fn ascii_tab_matches_case_replaces_and_filters_rows() {
    let mut bytes = vec![b'.'; 8192];
    for (at, t) in [(64usize, b"Bosch"), (4000, b"BOSCH"), (8000, b"bosch")] {
        bytes[at..at + 5].copy_from_slice(t);
    }
    let mut h = harness(bytes);
    tab(&mut h, "ASCII");
    search(&mut h, "bosch");
    assert_eq!(h.state().grid.hits(), &[64, 4000, 8000]);
    h.get_by_label("Match case").click();
    h.run();
    assert_eq!(h.state().grid.hits(), &[8000]);
    h.get_by_label("Match case").click();
    h.run();
    click(&mut h, "Next ▶");
    click(&mut h, "Next ▶");
    assert_eq!(h.state().grid.cursor, 4000);

    click(&mut h, "View filter");
    assert!(h.state().grid.row_filter_active());
    assert_eq!(h.state().grid.total_rows(), 3, "one row per hit");
    assert_eq!(h.state().grid.row_start(1), 4000);
    click(&mut h, "Show all rows");
    assert!(!h.state().grid.row_filter_active());

    h.state_mut().dialog.replace_text = "Denso".into();
    h.run();
    click(&mut h, "Replace all");
    assert_eq!(&h.state().grid.image.data()[4000..4005], b"Denso");
    assert!(h.state().grid.hits().is_empty());
}

#[test]
fn map_tab_finds_maps_and_picking_one_opens_it() {
    let mut pack = Pack::new("Stock", Origin::User);
    let mut boost = MapDef::new("Boost target", "e", 0x400, 16, 12, DataMode::U16HiLo);
    boost.symbol = "KFLDRL".into();
    boost.folder = "Boost/Limits".into();
    let mut ign = MapDef::new("Ignition base", "e", 0x800, 1, 1, DataMode::U8);
    ign.symbol = "ZWGRU".into();
    let boost_id = boost.map_id.clone();
    let mut other = MapDef::new("Ignition other", "other", 0x400, 1, 1, DataMode::U8);
    other.symbol = "KFLDRL".into();
    pack.maps = vec![boost, ign, other];
    let pack_id = pack.pack_id.clone();
    let mut h = harness_with(HexGrid::new(Image::new(vec![0; 4096])), vec![pack]);
    tab(&mut h, "Map list");
    search(&mut h, "kfldrl");
    assert!(h.query_by_label_contains("1 map found").is_some());
    h.get_by_label_contains("Boost target").click();
    h.run();
    assert_eq!(h.state_mut().dialog.open_map.take(), Some((pack_id.clone(), boost_id)));

    // Tables only, then also leaving out closed folders.
    search(&mut h, "i");
    assert!(h.query_by_label_contains("2 maps found").is_some());
    h.get_by_label("Tables (2-D)").click();
    h.run();
    assert!(h.query_by_label_contains("1 map found").is_some(), "the value is left");
    h.get_by_label("Tables (2-D)").click();
    h.run();
    h.state_mut().folded.insert(crate::maps_ui::list::folder_key(&pack_id, "Boost"));
    h.get_by_label("Also in closed folders").click();
    h.run();
    assert!(h.query_by_label_contains("1 map found").is_some(), "the boost map is folded away");
    assert!(h.query_by_label_contains("Boost target").is_none());
}

#[test]
fn inside_maps_restricts_the_hex_search() {
    let mut bytes = vec![0u8; 4096];
    for at in [0x400, 0x900, 0xC00] {
        bytes[at] = 0x99;
    }
    let mut pack = Pack::new("Stock", Origin::User);
    pack.maps = vec![
        MapDef::new("Table", "e", 0x400, 4, 4, DataMode::U8),
        MapDef::new("Curve", "e", 0x900, 8, 1, DataMode::U8),
        MapDef::new("Foreign", "other", 0xC00, 4, 4, DataMode::U8),
    ];
    let grid = HexGrid::new(Image::new(bytes));
    let presets = FindDialog::presets(&grid, &ShownMaps { packs: &[(&pack, true)], element: Some("e"), generation: None });
    assert!(!presets.iter().any(|(name, _)| name.contains("Foreign")));
    let mut h = harness_with(grid, vec![pack]);
    tab(&mut h, "Hexadecimal");
    search(&mut h, "99");
    assert_eq!(h.state().grid.hits(), &[0x400, 0x900, 0xC00]);
    h.state_mut().dialog.map_where = MapWhere::Inside;
    h.run();
    assert_eq!(h.state().grid.hits(), &[0x400, 0x900]);
    h.state_mut().dialog.map_shapes.table = false;
    h.run();
    assert_eq!(h.state().grid.hits(), &[0x900]);
    h.state_mut().dialog.map_where = MapWhere::Outside;
    h.run();
    assert_eq!(h.state().grid.hits(), &[0xC00]);
}

#[test]
fn bad_patterns_say_why_and_clear_the_hits() {
    let mut h = harness(vec![0xAB; 512]);
    search(&mut h, "ab");
    assert_eq!(h.state().grid.hits().len(), 512);
    search(&mut h, "ab xy");
    assert!(h.state().grid.hits().is_empty());
    assert!(h.query_by_label_contains("is not hex").is_some());
}

#[test]
fn a_view_filter_can_be_cleared_from_a_wider_scope() {
    let mut bytes = vec![0u8; 8192];
    (bytes[64], bytes[4000]) = (0x5A, 0x5A);
    let mut h = harness(bytes);
    search(&mut h, "5a");
    click(&mut h, "View filter");
    assert_eq!(h.state().grid.total_rows(), 2);
    // The hits belong to this window and go; the rows they left must not stay hidden for good.
    h.state_mut().dialog.across = Across::Windows;
    h.run();
    h.run();
    assert!(h.state().grid.hits().is_empty() && h.state().grid.row_filter_active());
    click(&mut h, "Show all rows");
    assert!(!h.state().grid.row_filter_active());
    assert!(h.query_by_label("Show all rows").is_none());
    // Clear does the same.
    h.state_mut().grid.set_row_filter(Some(vec![64..65]));
    h.run();
    click(&mut h, "Clear");
    assert!(!h.state().grid.row_filter_active());
    assert_eq!(h.state().dialog.text(), "");
}

#[test]
fn find_selection_searches_this_window_whatever_scope_was_left_on() {
    let mut bytes: Vec<u8> = (0..4096).map(|i| (i % 7) as u8).collect();
    bytes[2000..2004].copy_from_slice(&[0xDE, 0xAD, 0xBE, 0xEF]);
    let mut h = harness(bytes);
    h.state_mut().dialog.across = Across::Windows;
    h.run();
    h.state_mut().grid.sel.add_cells(vec![2000..2004]);
    let s = &mut *h.state_mut();
    s.dialog.open_on_selection(&mut s.grid);
    h.run();
    assert_eq!(h.state().dialog.across, Across::Here);
    assert_eq!(h.state().grid.hits(), &[2000], "found at once, as before the wider scopes");
}

#[test]
fn f3_steps_and_ctrl_alt_f_searches_the_selection() {
    let mut bytes: Vec<u8> = (0..4096).map(|i| (i % 7) as u8).collect();
    bytes[2000..2004].copy_from_slice(&[0xDE, 0xAD, 0xBE, 0xEF]);
    let mut h = harness(bytes);
    h.state_mut().grid.sel.add_cells(vec![2000..2004]);
    let s = &mut *h.state_mut();
    s.dialog.open_on_selection(&mut s.grid);
    assert_eq!(s.dialog.text(), "DE AD BE EF");
    h.run();
    assert_eq!(h.state().grid.hits(), &[2000]);
    h.state_mut().grid.move_cursor(0, false);
    let k = Key::F3;
    h.event(egui::Event::Key { key: k, physical_key: Some(k), pressed: true, repeat: false, modifiers: Modifiers::NONE });
    h.run();
    assert_eq!(h.state().grid.cursor, 2000);
}

#[test]
fn installed_hit_shortcuts_work_once_in_the_query_and_in_the_grid() {
    use crate::keymap::Binding;
    let mut h = harness(vec![0, 0xAA, 0, 0xAA, 0, 0xAA, 0, 0xAA]);
    h.get_by_label("F3 next · Shift+F3 previous · Ctrl+Alt+F finds the selection");
    let mut keys = Keymap::default();
    keys.set(KeyAction::FindNext, Binding::ctrl(Key::F7)).unwrap();
    keys.set(KeyAction::FindPrevious, Binding::ctrl_shift(Key::F7)).unwrap();
    keys.set(KeyAction::FindSelection, Binding::alt(Key::F8)).unwrap();
    keymap::install(&h.ctx, keys);
    h.run();
    h.get_by_label("Ctrl+F7 next · Ctrl+Shift+F7 previous · Alt+F8 finds the selection");
    search(&mut h, "AA");
    h.get_by_label_contains("4 hits · Next Ctrl+F7");
    assert!(h.ctx.text_edit_focused());
    h.key_press(Key::F3);
    h.key_press(Key::F7);
    h.run();
    assert_eq!(h.state().grid.cursor, 0);
    for typing in [true, false] {
        if !typing {
            h.ctx.memory_mut(|m| m.surrender_focus(m.focused().unwrap()));
        }
        for (modifiers, expected) in
            [(Modifiers::CTRL, 1), (Modifiers::CTRL, 3), (Modifiers::CTRL, 5), (Modifiers::CTRL | Modifiers::SHIFT, 3)]
        {
            assert_eq!(h.ctx.text_edit_focused(), typing);
            h.key_press_modifiers(modifiers, Key::F7);
            h.run();
            assert_eq!(h.state().grid.cursor, expected);
        }
        h.key_press_modifiers(Modifiers::SHIFT, Key::F3);
        h.run();
        assert_eq!(h.state().grid.cursor, 3);
        h.state_mut().grid.move_cursor(0, false);
        h.run();
    }
}

#[test]
fn bare_letters_still_type_and_unbound_shortcuts_show_the_query_fallbacks() {
    let mut h = harness(vec![0, 0xAA, 0xAA]);
    let mut keys = Keymap::default();
    keys.set(KeyAction::FindNext, keymap::Binding::key(Key::A)).unwrap();
    keymap::install(&h.ctx, keys);
    h.event(egui::Event::Text("AA".into()));
    h.run();
    assert_eq!(h.state().dialog.text(), "AA");
    assert_eq!(h.state().grid.cursor, 0);
    h.get_by_label_contains("Next A (grid), Enter (query)");
    let cleared =
        [KeyAction::FindNext, KeyAction::FindPrevious, KeyAction::FindSelection].into_iter().map(|a| (a.id().to_owned(), vec![])).collect();
    keymap::install(&h.ctx, Keymap::with_overrides(&cleared));
    search(&mut h, "");
    h.get_by_label("Enter (query) next · Shift+Enter (query) previous");
    search(&mut h, "AA");
    h.key_press(Key::Enter);
    h.run();
    assert_eq!(h.state().grid.cursor, 1);
}

#[test]
fn find_selection_uses_one_wildcard_per_skipped_cell() {
    for (mode, expected) in [(DataMode::U8, "11 22 ?? ?? 33 44"), (DataMode::U16HiLo, "1122 ???? 3344")] {
        let mut h = harness(vec![0x11, 0x22, 0xEE, 0xFF, 0x33, 0x44, 0x11, 0x22, 0, 0, 0x33, 0x44]);
        let s = h.state_mut();
        s.grid.set_mode(mode);
        s.grid.select_ranges(vec![0..2, 4..6]);
        s.dialog.open_on_selection(&mut s.grid);
        assert_eq!(s.dialog.text(), expected);
        h.run();
        assert_eq!(h.state().grid.hits(), &[0, 6]);
    }
}

#[test]
fn a_long_gap_cannot_silently_drop_the_last_selected_cells() {
    let mut h = harness(vec![0xAA; 128]);
    let s = h.state_mut();
    s.dialog.open = false;
    s.dialog.set_text("DE AD");
    s.grid.select_ranges(vec![0..2, 64..66]);
    s.dialog.open_on_selection(&mut s.grid);
    assert!(!s.dialog.open);
    assert_eq!(s.dialog.text(), "DE AD");
    assert!(s.grid.note.as_deref().unwrap().contains("64 cells"));
    s.grid.select_ranges(vec![0..2, 62..64]);
    s.dialog.open_on_selection(&mut s.grid);
    assert_eq!(s.dialog.text().split_whitespace().count(), 64);
    assert!(s.dialog.text().ends_with("?? AA AA"));
}

#[test]
fn without_live_search_enter_searches() {
    let mut bytes = vec![0u8; 512];
    bytes[300] = 0x42;
    let mut h = harness(bytes);
    h.state_mut().dialog.prefs.live = false;
    search(&mut h, "42");
    assert!(h.state().grid.hits().is_empty());
    assert!(h.query_by_label_contains("Enter searches").is_some());
    h.state_mut().grid.move_cursor(0, false);
    click(&mut h, "Next ▶");
    assert_eq!(h.state().grid.hits(), &[300]);
    assert_eq!(h.state().grid.cursor, 300);
}

#[test]
fn difference_tab_finds_changes_by_amount_and_direction_and_hits_become_markers() {
    let base: Vec<u8> = (0..256u16).flat_map(|v| (v * 10).to_be_bytes()).collect();
    let mut now = base.clone();
    // +5 at cell 3, -40 at cell 10, +200 at cell 20 (16-bit, high byte first).
    for (cell, delta) in [(3usize, 5i32), (10, -40), (20, 200)] {
        let v = (cell as i32 * 10 + delta) as u16;
        now[cell * 2..cell * 2 + 2].copy_from_slice(&v.to_be_bytes());
    }
    let mut grid = HexGrid::new(Image::with_baseline(base, now).unwrap());
    grid.set_mode(DataMode::U16HiLo);
    let mut h = harness_with(grid, Vec::new());
    tab(&mut h, "Difference");
    h.run();
    assert_eq!(h.state().grid.hits(), &[6, 20, 40], "every change");
    h.state_mut().dialog.diff.direction = Direction::Up;
    h.run();
    assert_eq!(h.state().grid.hits(), &[6, 40]);
    h.state_mut().dialog.diff.at_least = 10.0;
    h.run();
    assert_eq!(h.state().grid.hits(), &[40]);
    h.state_mut().dialog.diff.direction = Direction::Any;
    h.state_mut().dialog.diff_most_on = true;
    h.state_mut().dialog.diff_most = 100.0;
    h.run();
    assert_eq!(h.state().grid.hits(), &[20]);
    // Percent of the baseline: -40 of 100 is 40 %, +200 of 200 is 100 %.
    h.state_mut().dialog.diff = DiffQuery { percent: true, at_least: 50.0, ..DiffQuery::default() };
    h.state_mut().dialog.diff_most_on = false;
    h.run();
    assert_eq!(h.state().grid.hits(), &[40]);
    assert!(h.query_by_label("Replace all").is_none(), "nothing to replace on this tab");
    click(&mut h, "Markers");
    let (ranges, text) = h.state_mut().dialog.markers.take().expect("markers asked for");
    assert_eq!((ranges, text.as_str()), (vec![40..42], "difference"));
}

#[test]
fn hits_become_markers_and_every_element_can_be_searched() {
    let mut bytes = vec![0u8; 512];
    bytes[10] = 0x5A;
    bytes[300] = 0x5A;
    let mut h = harness(bytes.clone());
    let mut other = vec![0u8; 128];
    other[7] = 0x5A;
    h.state_mut().elements = vec![("Flash".into(), bytes), ("EEPROM".into(), other)];
    h.run();
    tab(&mut h, "Hexadecimal");
    search(&mut h, "5A");
    assert_eq!(h.state().grid.hits(), &[10, 300]);
    click(&mut h, "Markers");
    assert_eq!(h.state_mut().dialog.markers.take(), Some((vec![10..11, 300..301], "find: 5A".to_string())));
    assert!(h.query_by_label_contains("element \"EEPROM\"").is_none());
    click(&mut h, "every element");
    h.run();
    assert_eq!(h.state().grid.hits(), &[10, 300], "the hex view keeps its own element's hits");
    click(&mut h, "1 more in element \"EEPROM\"");
    h.run();
    click(&mut h, "Open EEPROM · 0x00000007");
    assert_eq!(h.state().dialog.open_hit, Some(("EEPROM".into(), 7)));
}

#[test]
fn review_replace_all_respects_the_new_selection_even_when_its_summary_matches() {
    let mut h = harness(vec![0xaa; 4096]);
    tab(&mut h, "Hexadecimal");
    h.state_mut().dialog.in_selection = true;
    h.state_mut().grid.select_ranges(vec![10..11, 20..21, 40..41]);
    search(&mut h, "aa");
    assert_eq!(h.state().grid.hits(), &[10, 20, 40]);
    h.state_mut().dialog.open = false;
    h.run();
    h.state_mut().grid.select_ranges(vec![10..11, 30..31, 40..41]);
    h.run();
    h.state_mut().dialog.open();
    h.state_mut().dialog.replace_text = "bb".into();
    h.run();
    h.run();
    click(&mut h, "Replace all");
    let changed: Vec<_> = h.state().grid.image.data().iter().enumerate().filter_map(|(i, &b)| (b == 0xbb).then_some(i)).collect();
    assert_eq!(changed, [10, 30, 40]);
}

#[test]
fn stale_results_are_unavailable_and_erase_clears_even_with_live_search_off() {
    let mut h = harness(vec![0xaa; 128]);
    search(&mut h, "aa");
    h.state_mut().dialog.prefs.live = false;
    search(&mut h, "bb");
    let s = h.state_mut();
    let maps = ShownMaps { packs: &[], element: Some("e"), generation: None };
    s.dialog.carry_out(&mut s.grid, &maps, &[], Asks { to_markers: true, filter_hits: true, select_hits: true, ..Asks::default() });
    assert!(s.dialog.markers.is_none());
    assert!(!s.grid.has_selection() && !s.grid.row_filter_active());
    search(&mut h, "");
    assert!(h.state().grid.hits().is_empty());
    assert!(h.state().dialog.last.is_none());
}

#[test]
fn a_selection_change_between_render_and_replace_cannot_write_or_add_undo() {
    let mut h = harness(vec![0xaa; 128]);
    h.state_mut().dialog.in_selection = true;
    h.state_mut().grid.select_ranges(vec![10..12]);
    search(&mut h, "aa");
    let s = h.state_mut();
    s.grid.select_ranges(vec![20..22]);
    s.dialog.replace_text = "bb".into();
    let maps = ShownMaps { packs: &[], element: Some("e"), generation: None };
    s.dialog.carry_out(&mut s.grid, &maps, &[], Asks { replace_all: true, ..Asks::default() });
    assert_eq!(s.grid.image.changed_bytes(), 0);
    assert_eq!(s.grid.changes.len(), 0);
}

#[test]
fn original_search_uses_each_marked_image_even_when_comparing_with_other_bytes() {
    let mut grid = HexGrid::new(Image::new(vec![0x5a, 0, 0, 0]));
    grid.compare_with(vec![0, 0x5a, 0, 0]);
    let maps = ShownMaps { packs: &[], element: Some("e"), generation: None };
    let mut elements = [
        Memory { id: "e", name: "EEPROM", working: &[0; 4], original: &[0, 0, 0x5a, 0], original_id: "first" },
        Memory { id: "f", name: "Flash", working: &[0x5a, 0, 0, 0], original: &[0, 0x5a, 0x5a, 0], original_id: "first" },
    ];
    let mut dialog = FindDialog::default();
    dialog.set_text("5a");
    dialog.in_original = true;
    dialog.search_as_you_type(&mut grid, &maps, &elements, false);
    assert_eq!(grid.hits(), &[2]);
    dialog.element_scope = ElementScope::All;
    dialog.search_as_you_type(&mut grid, &maps, &elements, false);
    assert_eq!(grid.hits(), &[2]);
    assert_eq!(dialog.elsewhere[0].id, "f");
    assert_eq!(dialog.elsewhere[0].offsets, [1, 2]);
    // A sibling editor can move the Original while this window is comparing.
    elements[0].original_id = "second";
    elements[0].original = &[0, 0, 0, 0x5a];
    dialog.search_as_you_type(&mut grid, &maps, &elements, false);
    assert_eq!(grid.hits(), &[3]);
    dialog.in_original = false;
    dialog.search_as_you_type(&mut grid, &maps, &elements, false);
    assert_eq!(grid.hits(), &[0]);
    assert_eq!(dialog.elsewhere[0].offsets, [0]);
}

#[test]
fn open_changed_maps_exclude_closed_unchanged_and_stale_edits() {
    let mut pack = Pack::new("Known", Origin::User);
    for i in 0..3 {
        pack.maps.push(MapDef::new("Map", "e", i, 1, 1, DataMode::U8));
    }
    let mut grid = HexGrid::new(Image::with_baseline(vec![0, 0xaa, 0], vec![0xaa; 3]).unwrap());
    grid.view.mode = DataMode::U8;
    let packs = [(&pack, true)];
    let maps = ShownMaps { packs: &packs, element: Some("e"), generation: None };
    let mut d = FindDialog::default();
    d.set_text("A?");
    d.replace_text = "B?".into();
    d.only_open = true;
    d.changes = ChangeScope::Changed;
    d.map_where = MapWhere::Inside;
    d.set_open_maps(pack.maps.iter().take(2).map(|m| (pack.pack_id.clone(), m.map_id.clone())).collect());
    d.search_as_you_type(&mut grid, &maps, &[], true);
    assert_eq!(grid.hits(), &[0]);
    grid.image.write(0, &[0xab]);
    d.carry_out(&mut grid, &maps, &[], Asks { replace_all: true, ..Asks::default() });
    assert!(d.stale);
    assert_eq!(grid.image.data(), &[0xab, 0xaa, 0xaa]);
    assert_eq!(grid.changes.len(), 0);
    d.search_as_you_type(&mut grid, &maps, &[], true);
    d.carry_out(&mut grid, &maps, &[], Asks { replace_all: true, ..Asks::default() });
    assert_eq!(grid.image.data(), &[0xbb, 0xaa, 0xaa]);
    assert_eq!(grid.changes.len(), 1);
}

#[test]
fn limited_replace_requires_the_listed_hits_action_and_undo_is_atomic() {
    let mut grid = HexGrid::new(Image::new(vec![0xaa; LIMIT + 1]));
    grid.view.mode = le_core::DataMode::U8;
    let maps = ShownMaps { packs: &[], element: Some("e"), generation: None };
    let mut d = FindDialog { tab: Tab::Hex, ..Default::default() };
    d.texts[d.tab as usize] = "AA".into();
    d.replace_text = "BB".into();
    let key = d.key(&mut grid, &maps, &[]);
    d.search(&mut grid, key, &[]);
    assert_eq!(grid.hits().len(), LIMIT);
    let outcome = d.last.as_mut().unwrap().as_mut().unwrap();
    let tail = outcome.omitted.as_mut().unwrap();
    tail.advance(outcome.compiled.as_ref().unwrap(), d.last_key.as_ref().unwrap(), grid.image.data());
    assert_eq!(tail.count, 1);
    for accepted in [false, true] {
        d.carry_out(&mut grid, &maps, &[], Asks { replace_all: true, limited_accepted: accepted, ..Asks::default() });
        assert_eq!(grid.image.changed_bytes(), if accepted { LIMIT } else { 0 });
    }
    assert_eq!(grid.image.data()[LIMIT], 0xaa);
    grid.undo();
    assert_eq!(grid.image.changed_bytes(), 0);
}
