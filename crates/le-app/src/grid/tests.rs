use super::*;
use eframe::egui::{Event, Key, Modifiers};
use egui_kittest::Harness;

fn harness(len: usize) -> Harness<'static, HexGrid> {
    let bytes: Vec<u8> = (0..len).map(|i| (i % 251) as u8).collect();
    let mut h = crate::test_harness().with_size([1000.0, 600.0]).build_ui_state(
        |ui, grid: &mut HexGrid| {
            grid.handle_keys(ui);
            grid.show(ui);
        },
        HexGrid::new(Image::new(bytes)),
    );
    h.run();
    h
}

fn type_text(h: &mut Harness<'static, HexGrid>, text: &str) {
    h.event(Event::Text(text.into()));
    h.run();
}

fn press(h: &mut Harness<'static, HexGrid>, key: Key) {
    h.key_press(key);
    h.run();
}

#[test]
fn a_row_filter_shows_only_those_rows_and_arrows_skip_the_rest() {
    let mut h = harness(64 * 1024);
    let bpr = h.state().bytes_per_row();
    // Hits on rows 2, 2 (again), 40 and one spanning rows 100-101.
    let ranges = vec![2 * bpr + 1..2 * bpr + 3, 2 * bpr + 5..2 * bpr + 6, 40 * bpr..40 * bpr + 1, 101 * bpr - 1..101 * bpr + 1];
    h.state_mut().set_row_filter(Some(ranges));
    h.run();
    let g = h.state();
    assert!(g.row_filter_active());
    assert_eq!(g.total_rows(), 4);
    assert_eq!((0..4).map(|r| g.row_start(r)).collect::<Vec<_>>(), [2, 40, 100, 101].iter().map(|r| (r * bpr) as i64).collect::<Vec<_>>());
    assert_eq!(g.row_of(40 * bpr + 3), 1);
    assert_eq!(g.row_of(10 * bpr), 1, "a hidden row: the next shown one");
    assert!(g.row_start(4) >= g.image.len() as i64, "past the last shown row is past the end");
    h.state_mut().move_cursor((2 * bpr + 3) as i64, false);
    press(&mut h, Key::ArrowDown);
    assert_eq!(h.state().cursor, 40 * bpr + 3, "down goes to the next shown row, same column");
    press(&mut h, Key::ArrowDown);
    press(&mut h, Key::ArrowUp);
    assert_eq!(h.state().cursor, 40 * bpr + 3);
    // A wider row regroups the same bytes.
    h.state_mut().set_columns(32);
    let g = h.state();
    assert_eq!(g.total_rows(), 3, "rows 1, 20 and 50 of 32 bytes");
    h.state_mut().set_row_filter(None);
    assert_eq!(h.state().total_rows(), 64 * 1024 / 32);
}

#[test]
fn screen_selection_and_shift_arrows_skip_hidden_bytes() {
    let mut h = harness(65536);
    h.state_mut().set_columns(16);
    h.state_mut().set_row_filter(Some(vec![640..642, 32..34]));
    h.run();
    assert_eq!(h.state().cursor, 32);
    h.key_press_modifiers(Modifiers::COMMAND, Key::A);
    h.run();
    let g = h.state_mut();
    assert_eq!(g.target_ranges(), [32..48, 640..656]);
    assert_eq!(g.selected_cells(), 32);
    let before = g.image.data().to_vec();
    g.run_op(Op::SetRaw(1), Source::Current);
    assert_eq!(&g.image.data()[48..640], &before[48..640]);
    assert_eq!(&g.image.data()[656..], &before[656..]);
    g.undo();
    assert_eq!(g.image.data(), before);
    g.move_cursor(47, false);
    key(&mut h, Modifiers::SHIFT, Key::ArrowRight);
    assert_eq!(h.state().cursor, 640);
    assert_eq!(h.state().target_ranges(), [47..48, 640..641]);
    h.state_mut().set_row_filter(None);
    assert_eq!(h.state().target_ranges(), [47..48, 640..641]);
}

#[test]
fn filtered_typing_navigation_and_edit_guards_respect_row_boundaries() {
    let mut h = harness(4096);
    h.state_mut().set_columns(16);
    h.state_mut().set_row_filter(Some(vec![32..34, 640..642]));
    h.state_mut().move_cursor(47, false);
    press(&mut h, Key::ArrowRight);
    assert_eq!(h.state().cursor, 640);
    press(&mut h, Key::ArrowLeft);
    let g = h.state_mut();
    assert_eq!(g.cursor, 47);
    g.type_nibble(10);
    g.type_nibble(11);
    assert_eq!(g.cursor, 640);
    assert_eq!(g.image.data()[47], 0xAB);
    g.move_cursor(48, false);
    assert!(!g.cursor_visible());
    assert!(g.target_ranges().is_empty());
    g.type_nibble(15);
    g.run_op(Op::Step(1), Source::Current);
    assert_eq!(g.image.data()[48], 48);
    g.move_cursor(655, false);
    press(&mut h, Key::ArrowRight);
    assert_eq!(h.state().cursor, 655);
    key(&mut h, Modifiers::CTRL, Key::Home);
    assert_eq!(h.state().cursor, 32);
    key(&mut h, Modifiers::CTRL, Key::End);
    assert_eq!(h.state().cursor, 655);
}

#[test]
fn filtered_screen_excludes_padding_and_an_incomplete_final_word() {
    let mut h = harness(42);
    let g = h.state_mut();
    g.set_mode(DataMode::U16HiLo);
    g.set_columns(4);
    g.set_origin(5);
    g.set_row_filter(Some(vec![0..1, 39..42]));
    h.run();
    key(&mut h, Modifiers::CTRL, Key::A);
    assert_eq!(h.state().target_ranges(), [1..5, 37..41]);
    assert_eq!(h.state().selected_cells(), 4);
}

#[test]
fn arrow_keys_move_the_cursor() {
    let mut h = harness(4096);
    press(&mut h, Key::ArrowDown);
    assert_eq!(h.state().cursor, 16);
    press(&mut h, Key::ArrowRight);
    press(&mut h, Key::ArrowRight);
    assert_eq!(h.state().cursor, 18);
    press(&mut h, Key::ArrowUp);
    assert_eq!(h.state().cursor, 2);
    press(&mut h, Key::ArrowLeft);
    press(&mut h, Key::ArrowLeft);
    press(&mut h, Key::ArrowLeft);
    assert_eq!(h.state().cursor, 0, "the cursor stops at the start");
    press(&mut h, Key::End);
    assert_eq!(h.state().cursor, 15);
    press(&mut h, Key::Home);
    assert_eq!(h.state().cursor, 0);
}

#[test]
fn ctrl_end_goes_to_the_last_cell_and_scrolls_there() {
    let mut h = harness(100_000);
    h.key_press_modifiers(Modifiers::CTRL, Key::End);
    h.run();
    assert_eq!(h.state().cursor, 99_999);
    assert!(h.state().scroll_px > 0.0);
    assert!(h.state().cell_center(99_999).is_some(), "the cursor row is in view");
    h.key_press_modifiers(Modifiers::CTRL, Key::Home);
    h.run();
    assert_eq!(h.state().cursor, 0);
    assert_eq!(h.state().scroll_px, 0.0);
}

#[test]
fn page_down_moves_one_screen() {
    let mut h = harness(100_000);
    let page = h.state().visible_rows() * 16;
    assert!(page >= 16 * 10, "a 600 px window shows more than ten rows");
    press(&mut h, Key::PageDown);
    assert_eq!(h.state().cursor, page);
    press(&mut h, Key::PageUp);
    assert_eq!(h.state().cursor, 0);
}

#[test]
fn shift_extends_and_plain_move_clears_the_selection() {
    let mut h = harness(4096);
    press(&mut h, Key::ArrowRight);
    h.key_press_modifiers(Modifiers::SHIFT, Key::ArrowDown);
    h.run();
    h.key_press_modifiers(Modifiers::SHIFT, Key::ArrowRight);
    h.run();
    assert_eq!(h.state().anchor, Some(1));
    assert_eq!(h.state().selection(), (1, 18));
    press(&mut h, Key::ArrowLeft);
    assert_eq!(h.state().anchor, None);
    assert_eq!(h.state().selection(), (17, 17));
}

#[test]
fn letters_are_commands_until_edit_mode() {
    let mut h = harness(4096);
    type_text(&mut h, "m");
    assert_eq!(h.state().columns, 17);
    type_text(&mut h, "w");
    type_text(&mut h, "w");
    assert_eq!(h.state().columns, 15);
    type_text(&mut h, "#");
    assert_eq!(h.state().view.mode, DataMode::U16HiLo);
    type_text(&mut h, "b");
    assert_eq!(h.state().view.mode, DataMode::U16LoHi);
    type_text(&mut h, "#");
    assert_eq!(h.state().view.mode, DataMode::U32LoHi);
    type_text(&mut h, "#");
    assert_eq!(h.state().view.mode, DataMode::F32LoHi, "then float");
    type_text(&mut h, "#");
    assert_eq!(h.state().view.mode, DataMode::U8);
    assert_eq!(h.state().image.changed_bytes(), 0, "no command wrote to the image");
}

#[test]
fn typing_hex_in_edit_mode_overwrites_bytes() {
    let mut h = harness(4096);
    press(&mut h, Key::ArrowRight);
    press(&mut h, Key::Enter);
    assert!(h.state().editing);
    // 'b' is a command outside edit mode; here it must be the digit B.
    type_text(&mut h, "b");
    assert_eq!(h.state().image.data()[1], 0xB1, "high nibble replaced, low nibble kept");
    assert_eq!(h.state().cursor, 1, "the cursor waits for the second digit");
    type_text(&mut h, "7");
    assert_eq!(h.state().image.data()[1], 0xB7);
    assert_eq!(h.state().cursor, 2, "then it advances");
    type_text(&mut h, "zm");
    assert_eq!(h.state().columns, 16, "non-hex letters do nothing while editing");
    assert_eq!(h.state().view.mode, DataMode::U8);
    assert_eq!(h.state().image.changed_bytes(), 1);
    // Each changed byte is handed on for the project journal, in order.
    let original = h.state().image.baseline()[1];
    let first = 0xB0 | (original & 0x0F);
    let expected: Vec<(usize, Vec<u8>)> =
        [(1, first), (1, 0xB7)].into_iter().filter(|&(_, v)| v != original).map(|(o, v)| (o, vec![v])).collect();
    let actual: Vec<_> = h.state().edits.iter().flat_map(|e| &e.patches).map(|p| (p.offset, p.after.clone())).collect();
    assert_eq!(actual, expected);
    assert_eq!(h.state().changes.len(), 1, "both nibbles of one byte are one undo step");
    h.state_mut().undo();
    assert_eq!(h.state().image.data()[1], original);
    assert_eq!(h.state().image.len(), 4096, "editing never changes the length");
    press(&mut h, Key::Escape);
    assert!(!h.state().editing);
}

#[test]
fn refusing_merged_edits_undo_and_redo_preserves_the_previous_history() {
    use le_core::project::Project;
    let dir = crate::services::extensions::tests::TempDir::new("refused-grid");
    let path = dir.0.join("test.ltproj");
    let mut writer = Project::create(&path, "test", vec![0; 4]).unwrap();
    let mut maps = crate::maps_ui::MapsUi::new();
    let mut grid = HexGrid::new(Image::new(vec![0; 4]));
    grid.type_nibble(10);
    grid.submit_edits(Some(&mut writer), &mut maps).unwrap();
    writer.flush().unwrap();
    let mut reader = Project::open_read_only(&path).unwrap();
    grid.type_nibble(11);
    grid.type_nibble(12);
    assert!(grid.submit_edits(Some(&mut reader), &mut maps).is_err());
    assert_eq!(grid.image.data(), &[0xa0, 0, 0, 0]);
    assert_eq!(grid.changes.len(), 1);
    assert!(!grid.changes.can_redo());
    grid.undo();
    assert!(grid.submit_edits(Some(&mut reader), &mut maps).is_err());
    assert_eq!(grid.image.data(), &[0xa0, 0, 0, 0]);
    assert!(grid.changes.can_undo() && !grid.changes.can_redo());
    grid.undo();
    grid.submit_edits(Some(&mut writer), &mut maps).unwrap();
    writer.flush().unwrap();
    let mut reader = Project::open_read_only(&path).unwrap();
    grid.redo();
    assert!(grid.submit_edits(Some(&mut reader), &mut maps).is_err());
    assert_eq!(grid.image.data(), &[0; 4]);
    assert!(!grid.changes.can_undo() && grid.changes.can_redo());
    grid.commit(Proposal::bytes(&grid.image, 2, &[9], "alternate").unwrap());
    assert!(grid.submit_edits(Some(&mut reader), &mut maps).is_err());
    assert!(!grid.changes.can_undo() && grid.changes.can_redo());
    grid.redo();
    grid.submit_edits(Some(&mut writer), &mut maps).unwrap();
    assert_eq!(writer.working(0).unwrap(), &[0xa0, 0, 0, 0]);
}

#[test]
fn rejected_or_unchanged_edits_do_not_replace_the_last_successful_operation() {
    use le_core::project::Project;
    let dir = crate::services::extensions::tests::TempDir::new("repeat-grid");
    let path = dir.0.join("test.ltproj");
    let mut project = Project::create(&path, "test", vec![0; 4]).unwrap();
    let mut maps = crate::maps_ui::MapsUi::new();
    let mut grid = HexGrid::new(Image::new(vec![0; 4]));
    grid.run_op(Op::SetRaw(7), Source::Current);
    grid.submit_edits(Some(&mut project), &mut maps).unwrap();
    project.flush().unwrap();
    let mut reader = Project::open_read_only(&path).unwrap();
    grid.run_op(Op::SetRaw(97), Source::Current);
    grid.run_op(Op::SetRaw(88), Source::Current);
    assert!(grid.submit_edits(Some(&mut reader), &mut maps).is_err());
    grid.move_cursor(1, false);
    grid.run_op(Op::SetRaw(0), Source::Current);
    grid.repeat();
    assert_eq!(grid.image.data(), [7, 7, 0, 0]);
}

#[test]
fn stale_batch_cancels_dependent_edits_and_shows_the_projects_bytes() {
    let dir = crate::services::extensions::tests::TempDir::new("stale-grid");
    let mut project = le_core::project::Project::create(&dir.0.join("test.ltproj"), "test", vec![0, 0, 1]).unwrap();
    let mut maps = crate::maps_ui::MapsUi::new();
    let mut grid = HexGrid::new(Image::new(vec![0; 3]));
    let parts = [0, 2].map(|i| Proposal::bytes(&grid.image, i, &[2], "part").unwrap());
    grid.commit(edit::join("both", parts.into()).unwrap());
    grid.commit(Proposal::bytes(&grid.image, 1, &[9], "dependent").unwrap());
    grid.compare_with(vec![8; 3]);
    assert!(grid.submit_edits(Some(&mut project), &mut maps).is_err());
    assert_eq!(project.submitted(), 0);
    assert_eq!(grid.image.data(), project.working(0).unwrap());
    assert_eq!(grid.image.data(), &[0, 0, 1]);
    assert!(!grid.changes.can_undo() && !grid.changes.can_redo());
    assert!(grid.edits.is_empty());
}

#[test]
fn failed_definition_undo_stays_available_for_retry() {
    use le_core::maps::{Origin, Pack};
    use le_core::project::Project;
    let dir = crate::services::extensions::tests::TempDir::new("pack-grid");
    let path = dir.0.join("test.ltproj");
    let mut writer = Project::create(&path, "test", vec![0; 4]).unwrap();
    let pack = Pack::new("First", Origin::User);
    let id = pack.pack_id.clone();
    writer.save_pack(pack.clone()).unwrap();
    let mut reader = Project::open_read_only(&path).unwrap();
    let mut maps = crate::maps_ui::MapsUi::new();
    let mut grid = HexGrid::new(Image::new(vec![0; 4]));
    grid.changes.record_packs("create", vec![edit::PackChange { pack_id: id.clone(), before: None, after: Some(pack) }]);
    grid.undo();
    assert!(grid.submit_edits(Some(&mut reader), &mut maps).is_err());
    assert_eq!(grid.changes.undo_label(), Some("create"));
    assert!(reader.pack(&id).is_some() && maps.problem.is_some());
    grid.undo();
    grid.submit_edits(Some(&mut writer), &mut maps).unwrap();
    assert!(writer.pack(&id).is_none() && maps.problem.is_none());
    assert_eq!(grid.changes.redo_label(), Some("create"));
}

#[test]
fn edit_mode_is_refused_outside_8_bit() {
    let mut h = harness(4096);
    type_text(&mut h, "#");
    press(&mut h, Key::Enter);
    assert!(!h.state().editing);
    assert_eq!(h.state().request, Some(Request::Change(ChangeTab::Set)), "Enter asks for a value instead");
    type_text(&mut h, "f");
    assert_eq!(h.state().image.changed_bytes(), 0);
}

#[test]
fn width_change_realigns_the_cursor() {
    let mut h = harness(4096);
    for _ in 0..3 {
        press(&mut h, Key::ArrowRight);
    }
    assert_eq!(h.state().cursor, 3);
    type_text(&mut h, "#");
    assert_eq!(h.state().cursor, 2, "aligned down to a 16-bit cell");
    press(&mut h, Key::ArrowRight);
    assert_eq!(h.state().cursor, 4);
    press(&mut h, Key::ArrowDown);
    assert_eq!(h.state().cursor, 4 + 32, "a 16-column row is 32 bytes in 16-bit mode");
}

#[test]
fn clicking_a_cell_moves_the_cursor_and_dragging_selects() {
    let mut h = harness(4096);
    let target = h.state().cell_center(16 * 3 + 5).expect("visible");
    h.hover_at(target);
    h.drag_at(target);
    h.run();
    h.drop_at(target);
    h.run();
    assert_eq!(h.state().cursor, 16 * 3 + 5);
    assert_eq!(h.state().anchor, None);

    let end = h.state().cell_center(16 * 5 + 8).expect("visible");
    h.drag_at(target);
    h.run();
    h.hover_at(end);
    h.run();
    h.drop_at(end);
    h.run();
    assert_eq!(h.state().selection(), (16 * 3 + 5, 16 * 5 + 8));
}

#[test]
fn shift_click_extends_from_the_cursor() {
    let mut h = harness(4096);
    press(&mut h, Key::ArrowDown);
    let target = h.state().cell_center(16 * 4 + 2).expect("visible");
    h.hover_at(target);
    h.run();
    let button =
        |pressed| Event::PointerButton { pos: target, button: eframe::egui::PointerButton::Primary, pressed, modifiers: Modifiers::SHIFT };
    h.event_modifiers(button(true), Modifiers::SHIFT);
    h.run();
    h.event_modifiers(button(false), Modifiers::SHIFT);
    h.run();
    assert_eq!(h.state().selection(), (16, 16 * 4 + 2));
}

#[test]
fn dragging_the_scrollbar_scrolls_without_moving_the_cursor() {
    let mut h = harness(1 << 20);
    let x = h.state().scrollbar_x();
    let top = h.state().view_top;
    h.hover_at(Pos2::new(x, top + 5.0));
    h.run();
    h.drag_at(Pos2::new(x, top + 5.0));
    h.run();
    h.hover_at(Pos2::new(x, 580.0));
    h.run();
    h.drop_at(Pos2::new(x, 580.0));
    h.run();
    assert!(h.state().scroll_px > 0.9 * h.state().max_scroll(), "dragged to the bottom");
    assert_eq!(h.state().cursor, 0);
    assert_eq!(h.state().anchor, None);
}

#[test]
fn only_visible_rows_are_laid_out() {
    // 64 MiB: millions of rows. The frame must still cost the same as a small file.
    let mut h = harness(64 << 20);
    h.state_mut().scroll_by(1.0e7);
    h.run();
    let rows = h.state().total_rows();
    assert_eq!(rows, (64 << 20) / 16);
    assert!(h.state().scroll_px > 9.0e6, "scroll position keeps its precision far down the file");
    let shapes: usize = h.output().shapes.len();
    assert!(shapes < 5_000, "painted {shapes} shapes; expected only the visible rows");
}

fn ctrl(h: &mut Harness<'static, HexGrid>, mods: Modifiers, key: Key) {
    h.key_press_modifiers(mods, key);
    h.run();
}

#[test]
fn ctrl_page_keys_jump_a_block_and_ctrl_arrows_only_scroll() {
    let mut h = harness(8 << 20);
    ctrl(&mut h, Modifiers::CTRL, Key::PageDown);
    assert_eq!(h.state().cursor, BLOCK);
    ctrl(&mut h, Modifiers::CTRL, Key::PageDown);
    ctrl(&mut h, Modifiers::CTRL, Key::PageUp);
    assert_eq!(h.state().cursor, BLOCK);
    let scroll = h.state().scroll_px;
    ctrl(&mut h, Modifiers::CTRL, Key::ArrowDown);
    ctrl(&mut h, Modifiers::CTRL, Key::ArrowDown);
    assert_eq!(h.state().cursor, BLOCK, "the cursor stays put");
    assert!((h.state().scroll_px - scroll - 2.0 * h.state().row_h as f64).abs() < 1e-6, "two rows down");
    ctrl(&mut h, Modifiers::CTRL, Key::ArrowUp);
    assert!((h.state().scroll_px - scroll - h.state().row_h as f64).abs() < 1e-6);
}

#[test]
fn bookmarks_set_with_ctrl_shift_and_jump_with_ctrl() {
    let mut h = harness(8 << 20);
    ctrl(&mut h, Modifiers::CTRL, Key::PageDown);
    ctrl(&mut h, Modifiers::CTRL | Modifiers::SHIFT, Key::Num3);
    assert_eq!(h.state().bookmarks.get(3), Some(BLOCK));
    assert!(h.state().bookmarks.changed, "the app is told to save it");
    // On most layouts Shift+1 arrives as "!"; the physical key still says 1.
    ctrl(&mut h, Modifiers::CTRL, Key::End);
    h.event(Event::Key {
        key: Key::Exclamationmark,
        physical_key: Some(Key::Num1),
        pressed: true,
        repeat: false,
        modifiers: Modifiers::CTRL | Modifiers::SHIFT,
    });
    h.run();
    assert_eq!(h.state().bookmarks.get(1), Some((8 << 20) - 1));

    ctrl(&mut h, Modifiers::CTRL, Key::Home);
    ctrl(&mut h, Modifiers::CTRL, Key::Num3);
    assert_eq!(h.state().cursor, BLOCK);
    assert!(h.state().cell_center(BLOCK).is_some(), "the bookmark is in view");
    ctrl(&mut h, Modifiers::CTRL, Key::Num1);
    assert_eq!(h.state().cursor, (8 << 20) - 1);
    ctrl(&mut h, Modifiers::CTRL, Key::Num5);
    assert_eq!(h.state().cursor, (8 << 20) - 1, "an empty bookmark goes nowhere");
    assert!(h.state().note.as_deref().unwrap().contains("not set"));
}

#[test]
fn alt_left_goes_back_through_jumps_and_alt_right_forward() {
    let mut h = harness(8 << 20);
    h.state_mut().jump(0x40_0000);
    h.run();
    let row = h.state().cell_center(0x40_0000).expect("the target is in view").y;
    assert!(row > h.state().view_top + 2.0 * h.state().row_h, "shown below the top, with context above");
    h.state_mut().jump(0x10);
    h.run();
    ctrl(&mut h, Modifiers::ALT, Key::ArrowLeft);
    assert_eq!(h.state().cursor, 0x40_0000);
    ctrl(&mut h, Modifiers::ALT, Key::ArrowLeft);
    assert_eq!(h.state().cursor, 0);
    ctrl(&mut h, Modifiers::ALT, Key::ArrowLeft);
    assert_eq!(h.state().cursor, 0, "nothing earlier");
    ctrl(&mut h, Modifiers::ALT, Key::ArrowRight);
    assert_eq!(h.state().cursor, 0x40_0000);
    assert_eq!(h.state().history.recent().collect::<Vec<_>>(), vec![0x40_0000, 0]);
}

#[test]
fn a_whole_8_mib_file_can_be_walked_by_keyboard() {
    let len = 8 << 20;
    let mut h = harness(len);
    ctrl(&mut h, Modifiers::CTRL, Key::End);
    assert_eq!(h.state().cursor, len - 1);
    press(&mut h, Key::Home);
    assert_eq!(h.state().cursor, len - 16);
    press(&mut h, Key::PageUp);
    assert!(h.state().cell_center(h.state().cursor).is_some());
    for _ in 0..4 {
        ctrl(&mut h, Modifiers::CTRL, Key::PageUp);
    }
    let expected = len - 16 - h.state().visible_rows() * 16 - 4 * BLOCK;
    assert_eq!(h.state().cursor, expected);
    assert!(h.state().cell_center(expected).is_some(), "the view follows every move");
    ctrl(&mut h, Modifiers::CTRL, Key::Home);
    assert_eq!((h.state().cursor, h.state().scroll_px), (0, 0.0));
}

#[test]
fn shift_letters_toggle_the_display_and_never_edit() {
    use le_core::view::Show;
    let mut h = harness(4096);
    let shift = |h: &mut Harness<'static, HexGrid>, key: Key, text: &str| {
        h.event_modifiers(
            Event::Key { key, physical_key: Some(key), pressed: true, repeat: false, modifiers: Modifiers::SHIFT },
            Modifiers::SHIFT,
        );
        h.event_modifiers(Event::Text(text.into()), Modifiers::SHIFT);
        h.run();
    };
    shift(&mut h, Key::D, "D");
    assert_eq!(h.state().view.show, Show::Difference);
    assert_eq!(h.state().view.mode, DataMode::U8, "Shift+D is not the width key");
    shift(&mut h, Key::R, "R");
    assert_eq!(h.state().view.show, Show::Percent);
    shift(&mut h, Key::O, "O");
    assert_eq!(h.state().view.show, Show::Original);
    shift(&mut h, Key::O, "O");
    assert_eq!(h.state().view.show, Show::Current);
    shift(&mut h, Key::Num1, "!");
    assert!(h.state().view.ignore_factor);
    assert_eq!(h.state().image.changed_bytes(), 0);
}

#[test]
fn a_held_peek_key_shows_the_original_and_then_the_toggled_view_again() {
    use le_core::view::Show;
    let mut h = harness(4096);
    let key = |pressed| Event::Key { key: Key::O, physical_key: Some(Key::O), pressed, repeat: false, modifiers: Modifiers::NONE };
    let seen = |h: &Harness<'static, HexGrid>| (h.state().painted_show, h.state().view.show);
    // The toggles say Difference, and they go on saying it.
    h.state_mut().view.show = Show::Difference;
    h.event(key(true));
    h.event(Event::Text("o".into()));
    h.step();
    assert_eq!(seen(&h), (Show::Original, Show::Difference));
    h.step();
    assert_eq!(seen(&h), (Show::Original, Show::Difference), "for as long as the key is down");
    h.event(key(false));
    h.step();
    assert_eq!(seen(&h), (Show::Difference, Show::Difference));
    // The window loses the keyboard with the key down: no release arrives.
    h.event(key(true));
    h.step();
    assert_eq!(seen(&h), (Show::Original, Show::Difference));
    h.input_mut().focused = false;
    h.event(Event::WindowFocused(false));
    h.step();
    assert_eq!(seen(&h), (Show::Difference, Show::Difference));
    // While bytes are typed in place, a letter is data.
    h.input_mut().focused = true;
    h.state_mut().view.show = Show::Current;
    h.key_press(Key::Enter);
    h.step();
    assert!(h.state().editing);
    h.event(key(true));
    h.step();
    assert_eq!(seen(&h), (Show::Current, Show::Current));
    assert_eq!(h.state().image.changed_bytes(), 0);
}

#[test]
fn shift_with_a_hex_letter_types_the_digit_while_editing() {
    let mut h = harness(4096);
    press(&mut h, Key::Enter);
    assert!(h.state().editing);
    for _ in 0..2 {
        h.event_modifiers(
            Event::Key { key: Key::F, physical_key: Some(Key::F), pressed: true, repeat: false, modifiers: Modifiers::SHIFT },
            Modifiers::SHIFT,
        );
        h.event_modifiers(Event::Text("F".into()), Modifiers::SHIFT);
        h.run();
    }
    assert_eq!(h.state().image.data()[0], 0xFF, "Shift+F is the digit F, not a command");
    assert_eq!(h.state().note, None, "no command ran");
}

#[test]
fn hex_typing_only_in_plain_8_bit_hex() {
    let mut h = harness(4096);
    let mut view = h.state().view.clone();
    view.base = le_core::view::Base::Decimal;
    h.state_mut().set_view(view);
    h.run();
    press(&mut h, Key::Enter);
    assert!(!h.state().editing, "decimal cells are not typed nibble by nibble");
    assert_eq!(h.state().request, Some(Request::Change(ChangeTab::Set)), "a value is asked for instead");
}

#[test]
fn rescaling_keeps_bytes_per_row() {
    let mut h = harness(4096);
    let mut view = h.state().view.clone();
    view.rescale_columns = true;
    view.mode = DataMode::U16HiLo;
    h.state_mut().set_view(view);
    h.run();
    assert_eq!((h.state().columns, h.state().bytes_per_row()), (8, 16));
    let mut view = h.state().view.clone();
    view.rescale_columns = false;
    view.mode = DataMode::U32HiLo;
    h.state_mut().set_view(view);
    assert_eq!(h.state().columns, 8, "kept when the option is off");
}

#[test]
fn decimal_cells_are_drawn_and_fit() {
    let mut h = harness(8 << 20);
    let mut view = h.state().view.clone();
    view.mode = DataMode::U16HiLo;
    view.base = le_core::view::Base::Decimal;
    view.signed = true;
    view.factor = 0.01;
    h.state_mut().set_view(view);
    h.run();
    h.state_mut().scroll_by(1.0e6);
    h.run();
    let shapes = h.output().shapes.len();
    assert!(shapes < 5_000, "only visible rows are painted: {shapes}");
}

#[test]
fn a_table_at_an_odd_offset_is_aligned_in_a_few_keys() {
    // A 12-column table of 16-bit values starts at 0x1235, an odd offset.
    let len = 8 << 20;
    let start = 0x1235;
    let mut h = harness(len);
    h.state_mut().jump(start);
    h.run();
    ctrl(&mut h, Modifiers::CTRL, Key::J);
    type_text(&mut h, "#");
    for _ in 0..4 {
        type_text(&mut h, "w");
    }
    let g = h.state();
    assert_eq!((g.view.mode, g.columns), (DataMode::U16HiLo, 12));
    assert_eq!(g.cursor, start, "the cursor stays on the table, even at an odd offset");
    for row in 0..5 {
        let first = start + row * 24;
        assert_eq!(g.row_start(g.row_of(first)), first as i64, "row {row} of the table starts a grid row");
    }
    let left = g.cell_center(start).unwrap().x;
    assert_eq!(g.cell_center(start + 24).unwrap().x, left, "and its next row is right below");
    // Arrows step whole 16-bit cells, still on odd offsets.
    let mut h = h;
    press(&mut h, Key::ArrowRight);
    assert_eq!(h.state().cursor, start + 2);
    press(&mut h, Key::ArrowDown);
    assert_eq!(h.state().cursor, start + 2 + 24);
    press(&mut h, Key::Home);
    assert_eq!(h.state().cursor, start + 24, "Home goes to the start of the table row");
}

#[test]
fn ctrl_arrows_move_the_row_edges_one_cell() {
    let mut h = harness(4096);
    ctrl(&mut h, Modifiers::CTRL, Key::ArrowRight);
    ctrl(&mut h, Modifiers::CTRL, Key::ArrowRight);
    let g = h.state();
    assert_eq!(g.origin, 2);
    assert_eq!(g.row_start(0), -14, "rows start at 2, so the first row is mostly padding");
    assert_eq!(g.row_start(1), 2);
    assert_eq!(g.cursor, 0, "the cursor and bytes stay where they are");
    assert_eq!(g.total_rows(), 4096 / 16 + 1);
    ctrl(&mut h, Modifiers::CTRL, Key::ArrowLeft);
    ctrl(&mut h, Modifiers::CTRL, Key::ArrowLeft);
    ctrl(&mut h, Modifiers::CTRL, Key::ArrowLeft);
    assert_eq!(h.state().origin, 15, "moving left past 0 wraps within a row");
    type_text(&mut h, "z");
    assert_eq!((h.state().origin, h.state().columns), (0, DEFAULT_COLUMNS));
    assert_eq!(h.state().row_start(1), 16);
}

/// Turn the wheel `notches` up (or down, negative) over the middle of the view.
/// The view can take as many frames as the harness allows by itself, so the overview
/// classes arriving from their thread would be one too many: wait it out.
fn wheel(h: &mut Harness<'static, HexGrid>, notches: f32, modifiers: Modifiers) {
    h.hover_at(Pos2::new(300.0, 300.0));
    crate::tests::settled(h);
    h.event(Event::MouseWheel {
        unit: eframe::egui::MouseWheelUnit::Line,
        delta: Vec2::new(0.0, notches),
        phase: eframe::egui::TouchPhase::Move,
        source: eframe::egui::MouseWheelSource::Unknown,
        modifiers,
    });
    crate::tests::settled(h);
    crate::tests::settled(h);
}

#[test]
fn shift_wheel_steps_the_values_and_alt_wheel_zooms() {
    let mut h = harness(1 << 20);
    h.state_mut().move_cursor(5, false);
    crate::tests::settled(&mut h);
    let before = h.state().image.data()[5];
    wheel(&mut h, 1.0, Modifiers::SHIFT);
    let by = h.state().image.data()[5] - before;
    assert!(by > 0, "a notch up is a step up");
    assert_eq!(h.state().scroll_px, 0.0, "and the view stays where it is");
    wheel(&mut h, 1.0, Modifiers::SHIFT);
    assert_eq!(h.state().image.data()[5], before + 2 * by);
    wheel(&mut h, -1.0, Modifiers::SHIFT);
    assert_eq!(h.state().image.data()[5], before + by);
    assert_eq!(h.state().image.data()[4], 4, "only the cursor cell");
    // The steps are one undo step, as held `+` is.
    h.state_mut().undo();
    assert_eq!(h.state().image.data()[5], before);

    wheel(&mut h, 1.0, Modifiers::ALT);
    assert!(h.state().zoom > 1.0, "Alt+wheel up is larger text");
    assert_eq!(h.state().scroll_px, 0.0);
    wheel(&mut h, -2.0, Modifiers::ALT);
    assert!(h.state().zoom < 1.0);
    assert_eq!(h.state().image.data()[5], before, "zooming changes no value");

    // The wheel alone still scrolls.
    for _ in 0..4 {
        crate::tests::settled(&mut h);
    }
    wheel(&mut h, -3.0, Modifiers::NONE);
    assert!(h.state().scroll_px > 0.0);
}

#[test]
fn zoom_changes_the_text_size_and_keeps_the_top_row() {
    let mut h = harness(1 << 20);
    h.run();
    let (row_h, cell_w) = (h.state().row_h, h.state().cell_w);
    h.state_mut().scroll_px = 100.0 * row_h as f64;
    h.run();
    let top = h.state().top_offset();
    h.state_mut().set_zoom(0.5);
    h.run();
    assert!(h.state().row_h < row_h * 0.7, "smaller rows");
    assert!(h.state().cell_w < cell_w * 0.7, "narrower cells");
    assert_eq!(h.state().top_offset(), top, "the same row at the top");
    h.state_mut().set_zoom(10.0);
    assert_eq!(h.state().zoom, ZOOM_MAX);
    h.state_mut().set_zoom(1.02);
    assert_eq!(h.state().zoom, 1.0, "close to 100% snaps to it");
    // The cell under a cell's centre is that cell, with the narrower gaps.
    h.run();
    let p = h.state().cell_center(top + 0x35).unwrap();
    h.event(Event::PointerMoved(p));
    h.event(Event::PointerButton { pos: p, button: eframe::egui::PointerButton::Primary, pressed: true, modifiers: Modifiers::NONE });
    h.event(Event::PointerButton { pos: p, button: eframe::egui::PointerButton::Primary, pressed: false, modifiers: Modifiers::NONE });
    h.run();
    assert_eq!(h.state().cursor, top + 0x35);
}

/// A touch tap, or a click made by a program, arrives whole in one frame: the pointer
/// was somewhere else (or nowhere) the frame before.
#[test]
fn a_click_that_arrives_whole_in_one_frame_moves_the_cursor() {
    let button =
        |pos, pressed| Event::PointerButton { pos, button: eframe::egui::PointerButton::Primary, pressed, modifiers: Modifiers::NONE };
    for hover_first in [None, Some(16 * 9 + 1)] {
        let mut h = harness(4096);
        if let Some(elsewhere) = hover_first {
            let far = h.state().cell_center(elsewhere).expect("visible");
            h.hover_at(far);
            h.run();
        }
        let target = h.state().cell_center(16 * 3 + 5).expect("visible");
        h.input_mut().events.extend([Event::PointerMoved(target), button(target, true), button(target, false)]);
        h.run();
        assert_eq!(h.state().cursor, 16 * 3 + 5, "pointer first at {hover_first:?}");
        assert_eq!(h.state().anchor, None, "a click, not a one-cell selection");
        assert!(!h.state().selecting);
    }
}

#[test]
fn changing_columns_keeps_the_origin_byte_at_the_left_edge() {
    let mut h = harness(4096);
    h.state_mut().set_origin(0x105);
    h.run();
    for columns in [7, 13, 16, 32] {
        h.state_mut().set_columns(columns);
        let g = h.state();
        assert_eq!(g.row_start(g.row_of(0x105)), 0x105, "{columns} columns");
    }
}

#[test]
fn dragging_the_divider_sets_the_column_count() {
    let mut h = harness(4096);
    let x = h.state().divider_x;
    let y = h.state().view_top + 100.0;
    let cell = h.state().cell_w;
    h.hover_at(Pos2::new(x, y));
    h.run();
    h.drag_at(Pos2::new(x, y));
    h.run();
    h.hover_at(Pos2::new(x - 4.0 * cell, y));
    h.run();
    h.drop_at(Pos2::new(x - 4.0 * cell, y));
    h.run();
    assert_eq!(h.state().columns, 12);
    assert_eq!(h.state().anchor, None, "dragging the divider selects nothing");
}

#[test]
fn the_right_pane_can_show_bars_or_nothing() {
    for pane in [RightPane::Bars, RightPane::None] {
        let mut h = harness(8 << 20);
        h.state_mut().right = pane;
        h.run();
        let shapes = h.output().shapes.len();
        assert!(shapes < 5_000, "{pane:?}: {shapes} shapes");
        // Clicking where the pane would be still lands on a cell, not off the row.
        let p = Pos2::new(h.state().divider_x + 20.0, h.state().view_top + 30.0);
        h.hover_at(p);
        h.drag_at(p);
        h.run();
        h.drop_at(p);
        h.run();
        assert!(h.state().cursor < 4 * 16);
    }
}

fn drag(h: &mut Harness<'static, HexGrid>, from: Pos2, to: Pos2, mods: Modifiers) {
    h.hover_at(from);
    h.run();
    let button = |pos, pressed| Event::PointerButton { pos, button: eframe::egui::PointerButton::Primary, pressed, modifiers: mods };
    h.event_modifiers(button(from, true), mods);
    h.run();
    h.event_modifiers(Event::PointerMoved(to), mods);
    h.run();
    h.event_modifiers(button(to, false), mods);
    h.run();
}

fn key(h: &mut Harness<'static, HexGrid>, mods: Modifiers, key: Key) {
    h.event_modifiers(Event::Key { key, physical_key: Some(key), pressed: true, repeat: false, modifiers: mods }, mods);
    h.run();
}

#[test]
fn a_saved_clash_cannot_toggle_logical_addresses_and_selection_together() {
    use crate::keymap::{Action, Keymap, install};
    let mut h = harness(4096);
    let saved = [(Action::SelectionMode.id().to_owned(), vec!["Ctrl+Shift+A".to_string()])].into();
    install(&h.ctx, Keymap::with_overrides(&saved));
    let mode = h.state().sel.mode;
    let logical = h.state().marks.logical;
    key(&mut h, Modifiers::COMMAND | Modifiers::SHIFT, Key::A);
    assert_ne!(h.state().marks.logical, logical);
    assert_eq!(h.state().sel.mode, mode);
}

#[test]
fn grid_commands_work_once_after_swapping_between_key_and_text_bindings() {
    use crate::keymap::{Action, Binding, Keymap, install};
    use le_core::selection::Mode;
    let mut h = harness(4096);
    let mut keys = Keymap::default();
    keys.set(Action::MoreColumns, Binding::ctrl(Key::H)).unwrap();
    keys.set(Action::SelectionMode, Binding::key(Key::H)).unwrap();
    keys.set(Action::StepUp, Binding::shift(Key::Q)).unwrap();
    keys.set(Action::Find, Binding::key(Key::T)).unwrap();
    install(&h.ctx, Keymap::with_overrides(&keys.overrides()));
    let columns = h.state().columns;
    key(&mut h, Modifiers::COMMAND, Key::H);
    assert_eq!(h.state().columns, columns + 1);
    assert_eq!(h.state().sel.mode, Mode::Consecutive);
    type_text(&mut h, "m");
    assert_eq!(h.state().columns, columns + 1, "the previous shortcut is free");
    type_text(&mut h, "h");
    assert_eq!(h.state().sel.mode, Mode::Rectangle);
    type_text(&mut h, "t");
    assert_eq!(h.state_mut().request.take(), Some(Request::Find));
    h.event_modifiers(
        Event::Key { key: Key::Q, physical_key: Some(Key::Q), pressed: true, repeat: false, modifiers: Modifiers::SHIFT },
        Modifiers::SHIFT,
    );
    h.event_modifiers(Event::Text("Q".into()), Modifiers::SHIFT);
    h.run();
    assert_eq!(h.state().image.data()[0], 1, "one step for a key event with text");
}

#[test]
fn remapped_grid_commands_leave_focused_text_entry_alone() {
    use crate::keymap::{Action, Binding, Keymap, install};
    let mut h = crate::test_harness().build_ui_state(
        |ui, (grid, text): &mut (HexGrid, String)| {
            let label = ui.label("Text");
            ui.text_edit_singleline(text).labelled_by(label.id).request_focus();
            grid.handle_keys(ui);
        },
        (HexGrid::new(Image::new(vec![0; 4096])), String::new()),
    );
    let mut keys = Keymap::default();
    keys.set(Action::MoreColumns, Binding::ctrl(Key::H)).unwrap();
    keys.set(Action::StepUp, Binding::key(Key::H)).unwrap();
    install(&h.ctx, keys);
    h.run();
    assert!(h.ctx.text_edit_focused());
    let columns = h.state().0.columns;
    h.key_press_modifiers(Modifiers::COMMAND, Key::H);
    h.run();
    h.event(Event::Text("h".into()));
    h.run();
    assert_eq!(h.state().1, "h");
    assert_eq!(h.state().0.columns, columns);
    assert_eq!(h.state().0.image.changed_bytes(), 0);
}

#[test]
fn a_dragged_selection_is_reread_in_every_mode_and_survives_scrolling() {
    use le_core::selection::Mode;
    let mut h = harness(1 << 20);
    let (a, b) = (h.state().cell_center(16 + 6).unwrap(), h.state().cell_center(48 + 2).unwrap());
    drag(&mut h, a, b, Modifiers::NONE);
    let ranges = |h: &Harness<'static, HexGrid>| h.state().full_selection().ranges(&h.state().layout());
    assert_eq!(ranges(&h), vec![22..51], "consecutive");
    key(&mut h, Modifiers::CTRL | Modifiers::SHIFT, Key::M);
    assert_eq!(h.state().sel.mode, Mode::Rectangle);
    assert_eq!(ranges(&h), vec![18..23, 34..39, 50..55]);
    key(&mut h, Modifiers::CTRL | Modifiers::SHIFT, Key::M);
    assert_eq!(ranges(&h), vec![16..64], "rows");
    key(&mut h, Modifiers::CTRL | Modifiers::SHIFT, Key::M);
    assert_eq!(h.state().selected_cells(), 5 * (1 << 20) / 16, "columns run the whole file");
    // Scrolling far away and back keeps it.
    h.state_mut().scroll_by(1.0e6);
    h.run();
    h.state_mut().scroll_by(-1.0e6);
    h.run();
    assert_eq!(h.state().selected_cells(), 5 * (1 << 20) / 16);
    assert!(h.state().cell_center(48 + 2).is_some());
}

#[test]
fn ctrl_drag_adds_blocks_and_delete_clears_with_restore() {
    let mut h = harness(4096);
    let c = |h: &Harness<'static, HexGrid>, o| h.state().cell_center(o).unwrap();
    let (a, b) = (c(&h, 0), c(&h, 3));
    drag(&mut h, a, b, Modifiers::NONE);
    let (a, b) = (c(&h, 32), c(&h, 35));
    drag(&mut h, a, b, Modifiers::CTRL);
    let ranges = |h: &Harness<'static, HexGrid>| h.state().full_selection().ranges(&h.state().layout());
    assert_eq!(ranges(&h), vec![0..4, 32..36]);
    key(&mut h, Modifiers::NONE, Key::Delete);
    assert!(!h.state().has_selection());
    key(&mut h, Modifiers::CTRL | Modifiers::SHIFT, Key::R);
    assert_eq!(ranges(&h), vec![0..4, 32..36], "restored");
    // Insert adds the cursor cell to what is there.
    press(&mut h, Key::ArrowDown);
    assert!(!h.state().has_selection(), "a plain move clears");
    key(&mut h, Modifiers::NONE, Key::Insert);
    press(&mut h, Key::ArrowRight);
    assert!(!h.state().has_selection(), "and clears again");
}

#[test]
fn select_changes_then_only_up_or_down_and_drop_filters() {
    let mut h = harness(4096);
    let (b5, b9) = (h.state().image.baseline()[5], h.state().image.baseline()[9]);
    h.state_mut().image.set_byte(5, b5.wrapping_add(1));
    h.state_mut().image.set_byte(9, b9.wrapping_sub(1));
    h.run();
    let ranges = |h: &Harness<'static, HexGrid>| h.state().full_selection().ranges(&h.state().layout());
    key(&mut h, Modifiers::ALT | Modifiers::SHIFT, Key::D);
    assert_eq!(ranges(&h), vec![5..6, 9..10]);
    assert_eq!(h.state().view.show, le_core::view::Show::Current, "Alt+Shift+D is not the difference toggle");
    key(&mut h, Modifiers::ALT | Modifiers::SHIFT, Key::D);
    assert_eq!(ranges(&h), vec![5..6], "only increased");
    key(&mut h, Modifiers::ALT | Modifiers::SHIFT, Key::D);
    assert_eq!(ranges(&h), vec![9..10], "only decreased");
    // Select a row, then drop the unchanged cells and the decreased one.
    key(&mut h, Modifiers::ALT | Modifiers::SHIFT, Key::D);
    h.state_mut().sel.clear();
    h.state_mut().sel.add_cells(vec![0..16]);
    key(&mut h, Modifiers::CTRL | Modifiers::ALT, Key::Num0);
    assert_eq!(ranges(&h), vec![5..6, 9..10]);
    key(&mut h, Modifiers::CTRL | Modifiers::ALT, Key::Minus);
    assert_eq!(ranges(&h), vec![5..6]);
}

#[test]
fn the_address_column_selects_whole_rows() {
    let mut h = harness(4096);
    let x = h.state().hex_x - 40.0;
    let y = |h: &Harness<'static, HexGrid>, o| h.state().cell_center(o).unwrap().y;
    let (from, to) = (Pos2::new(x, y(&h, 16)), Pos2::new(x, y(&h, 48)));
    drag(&mut h, from, to, Modifiers::NONE);
    assert_eq!(h.state().full_selection().ranges(&h.state().layout()), vec![16..64]);
    assert_eq!(h.state().cursor, 48);
    key(&mut h, Modifiers::CTRL, Key::A);
    let (lo, hi) = h.state().selection();
    assert_eq!(lo, 0);
    assert_eq!(hi + 1, h.state().visible_rows() * 16, "Ctrl+A selects the screen");
}

#[test]
fn save_and_load_are_left_to_the_app() {
    let mut h = harness(4096);
    key(&mut h, Modifiers::CTRL, Key::W);
    assert_eq!(h.state_mut().request.take(), Some(Request::SaveSelection));
    assert_eq!(h.state().columns, 16, "Ctrl+W is not W");
    key(&mut h, Modifiers::CTRL, Key::R);
    assert_eq!(h.state_mut().request.take(), Some(Request::LoadSelection));
    h.state_mut().select_ranges(vec![100..110, 2000..2001]);
    assert_eq!(h.state().selected_cells(), 11);
    assert_eq!(h.state().cursor, 100, "a loaded selection is shown");
}

#[test]
fn plus_minus_step_the_selection_and_ctrl_z_undoes() {
    let mut h = harness(4096);
    let start = h.state().image.data().to_vec();
    h.state_mut().sel.add_cells(vec![16..20]);
    type_text(&mut h, "+++");
    let now: Vec<u8> = h.state().image.data()[16..20].to_vec();
    let want: Vec<u8> = start[16..20].iter().map(|&b| b.saturating_add(3)).collect();
    assert_eq!(now, want);
    assert_eq!(h.state().changes.len(), 1, "holding + is one undo step");
    type_text(&mut h, "-");
    assert_eq!(h.state().changes.len(), 1);
    key(&mut h, Modifiers::CTRL, Key::Z);
    assert_eq!(h.state().image.data(), &start[..]);
    key(&mut h, Modifiers::CTRL, Key::Y);
    assert_ne!(h.state().image.data(), &start[..]);
    key(&mut h, Modifiers::CTRL | Modifiers::SHIFT, Key::Z);
    assert_eq!(h.state().note.as_deref(), Some("nothing to redo"));
    // Ctrl+- steps 100 and is not a zoom or a selection filter.
    key(&mut h, Modifiers::CTRL, Key::Minus);
    assert_eq!(h.state().image.data()[16], start[16].saturating_add(2).saturating_sub(100));
    assert_eq!(h.state().selected_cells(), 4);
}

#[test]
fn interpolate_original_and_repeat() {
    let mut h = harness(4096);
    // The test data is a ramp; bend it so interpolating has work to do.
    h.state_mut().image.write(32, &[0]);
    h.state_mut().image.write(37, &[100]);
    h.state_mut().image.write(64, &[0]);
    h.state_mut().image.write(67, &[30]);
    h.state_mut().sel.add_cells(vec![33..37]);
    type_text(&mut h, "i");
    assert_eq!(&h.state().image.data()[33..37], &[20, 40, 60, 80]);
    // F9 repeats it on another selection.
    h.state_mut().sel.clear();
    h.state_mut().sel.add_cells(vec![65..67]);
    key(&mut h, Modifiers::NONE, Key::F9);
    assert_eq!(&h.state().image.data()[65..67], &[10, 20]);
    assert_eq!(h.state().changes.len(), 2);
    // F11 puts the selected cells back to the original; the bent neighbours stay.
    h.state_mut().sel.add_cells(vec![33..37]);
    key(&mut h, Modifiers::NONE, Key::F11);
    assert_eq!(&h.state().image.data()[33..37], &h.state().image.baseline()[33..37]);
    assert_eq!(h.state().image.changed_bytes(), 4);
}

#[test]
fn change_keys_open_the_dialog() {
    let mut h = harness(4096);
    type_text(&mut h, "=");
    assert_eq!(h.state_mut().request.take(), Some(Request::Change(ChangeTab::Set)));
    type_text(&mut h, "%");
    assert_eq!(h.state_mut().request.take(), Some(Request::Change(ChangeTab::Percent)));
    key(&mut h, Modifiers::CTRL | Modifiers::ALT, Key::R);
    assert_eq!(h.state_mut().request.take(), Some(Request::Change(ChangeTab::Round)));
    assert_eq!(h.state().view.show, Show::Current, "not the Shift+R percent toggle");
}

#[test]
fn a_16_bit_decimal_value_goes_in_as_typed() {
    let mut h = harness(4096);
    let mut view = DataView { mode: DataMode::U16HiLo, base: le_core::view::Base::Decimal, factor: 0.5, ..DataView::default() };
    view.precision = Some(1);
    h.state_mut().set_view(view);
    h.state_mut().move_cursor(8, false);
    let raw = h.state().view.parse("1000.5", 0).unwrap();
    h.state_mut().run_op(Op::SetRaw(raw), Source::Current);
    assert_eq!(&h.state().image.data()[8..10], &2001u16.to_be_bytes());
    let patch = &h.state().edits.last().unwrap().patches[0];
    assert_eq!((patch.offset, patch.after.as_slice()), (8, &2001u16.to_be_bytes()[..]));
}

#[test]
fn e_v_n_l_step_through_differences() {
    let mut h = harness(1 << 20);
    for (o, v) in [(100, 1u8), (101, 2), (5000, 3), (700_000, 4)] {
        h.state_mut().image.write(o, &[v]);
    }
    h.run();
    type_text(&mut h, "e");
    assert_eq!(h.state().cursor, 100);
    assert!(h.state().note.as_deref().unwrap().starts_with("difference 1 of 3, 2 bytes"));
    type_text(&mut h, "n");
    assert_eq!(h.state().cursor, 5000);
    type_text(&mut h, "n");
    assert_eq!(h.state().cursor, 700_000);
    assert!(h.state().cell_center(700_000).is_some(), "the jump brings it into view");
    type_text(&mut h, "n");
    assert_eq!(h.state().note.as_deref(), Some("no later difference from the Original"));
    type_text(&mut h, "v");
    assert_eq!(h.state().cursor, 5000);
    type_text(&mut h, "l");
    assert_eq!(h.state().cursor, 700_000);
    // Alt+Left goes back: a difference jump is in the position history.
    key(&mut h, Modifiers::ALT, Key::ArrowLeft);
    assert_eq!(h.state().cursor, 5000);
}

#[test]
fn a_width_change_keeps_the_byte_order_and_the_cursor_row() {
    let mut h = harness(1 << 19);
    h.state_mut().set_mode(DataMode::U16LoHi);
    h.state_mut().jump(0x1E92E);
    h.run();
    let y = h.state().cell_center(0x1E92E).expect("in view").y;
    // 8-bit and back with the D key: LoHi is remembered.
    // 16 → 32 → Float → 8, keeping LoHi throughout.
    type_text(&mut h, "d");
    type_text(&mut h, "d");
    type_text(&mut h, "d");
    assert_eq!(h.state().view.mode, DataMode::U8);
    type_text(&mut h, "d");
    assert_eq!(h.state().view.mode, DataMode::U16LoHi, "the byte order is kept through 8-bit");
    // And straight to 8-bit: the cursor stays on screen, on the same row height.
    h.state_mut().set_mode(DataMode::U8);
    h.run();
    let at = h.state().cell_center(0x1E92E).expect("the cursor is still in view");
    assert!((at.y - y).abs() < 1.0, "same height on screen: {} vs {y}", at.y);
    let hilo = h.state().view.hilo();
    h.state_mut().set_mode(DataMode::of(2, false, hilo));
    h.run();
    assert_eq!(h.state().view.mode, DataMode::U16LoHi);
    assert!((h.state().cell_center(0x1E92E).unwrap().y - y).abs() < 1.0);
}

#[test]
fn stepping_in_16_bit_never_sticks_on_a_run_inside_a_cell() {
    let mut h = harness(4096);
    h.state_mut().set_mode(DataMode::U16HiLo);
    h.state_mut().image.write(11, &[0xEE]); // low byte of the cell at 10
    h.state_mut().image.write(40, &[0xEE]);
    h.run();
    type_text(&mut h, "n");
    assert_eq!(h.state().cursor, 10);
    type_text(&mut h, "n");
    assert_eq!(h.state().cursor, 40, "not stuck at 10");
    type_text(&mut h, "v");
    assert_eq!(h.state().cursor, 10);
}

#[test]
fn differences_follow_edits_and_undo() {
    let mut h = harness(4096);
    assert!(h.state_mut().diffs().is_empty());
    h.state_mut().sel.add_cells(vec![64..68]);
    type_text(&mut h, "+");
    assert_eq!(h.state_mut().diffs().runs(), &[64..68]);
    key(&mut h, Modifiers::CTRL, Key::Z);
    assert!(h.state_mut().diffs().is_empty());
    type_text(&mut h, "n");
    assert_eq!(h.state().note.as_deref(), Some("no differences from the Original"));
}

#[test]
fn shift_click_on_the_overview_bar_finds_the_nearest_difference() {
    let len = 1 << 20;
    let mut h = harness(len);
    let target = len / 2 + 300;
    h.state_mut().image.write(target, &[0x00]);
    h.state_mut().image.write(target + 1, &[0x01]);
    h.run();
    let x = h.state().scrollbar_x();
    let top = h.state().view_top;
    let height = h.state().view_h;
    let y = top + height * (target as f32 / len as f32);
    let p = Pos2::new(x, y);
    h.hover_at(p);
    h.run();
    let button =
        |pressed| Event::PointerButton { pos: p, button: eframe::egui::PointerButton::Primary, pressed, modifiers: Modifiers::SHIFT };
    h.event_modifiers(button(true), Modifiers::SHIFT);
    h.run();
    h.event_modifiers(button(false), Modifiers::SHIFT);
    h.run();
    assert_eq!(h.state().cursor, target);
    assert!(h.state().cell_center(target).is_some());
}

#[test]
fn the_overview_is_classified_off_the_ui_thread() {
    let mut h = harness(64 * 1024);
    let classes = h.state_mut().wait_for_classes();
    assert_eq!(classes.len(), 64 * 1024 / le_core::overview::BLOCK);
    // The harness bytes are a ramp: data, not code.
    assert!(classes.iter().all(|&c| c == Class::Data));
    h.run();
    let (colours, _, _) = h.state_mut().track_rows(100);
    assert!(colours.iter().all(|c| *c == Some(Class::Data)));
}

#[test]
fn hex_restore_keys_keep_the_marked_original_distinct_from_the_reference() {
    let mut h = harness(4096);
    h.state_mut().set_sources(&vec![80; 4096], vec![90; 4096], true);
    key(&mut h, Modifiers::SHIFT, Key::F11);
    assert_eq!(h.state().image.data()[0], 90);
    key(&mut h, Modifiers::NONE, Key::F11);
    assert_eq!(h.state().image.data()[0], 80);
    h.state_mut().set_sources(&vec![80; 4096], vec![90; 4096], false);
    key(&mut h, Modifiers::SHIFT, Key::F11);
    assert_eq!(h.state().image.data()[0], 80);
    assert_eq!(h.state().changes.len(), 2);
}

#[test]
fn paste_decimal_column_keeps_its_rows_and_can_be_read_as_hex_instead() {
    let mut grid = HexGrid::new(Image::new(vec![0; 256]));
    grid.set_view(DataView { base: le_core::view::Base::Decimal, ..Default::default() });
    grid.set_columns(16);
    grid.image.set_byte(0, 10);
    grid.image.set_byte(16, 20);
    grid.select_ranges(vec![0..1, 16..17]);
    let text = grid.copy_text(ClipFormat::Tsv);
    assert_eq!(text, "10\n20");
    grid.start_paste_at(text.clone(), 0x40);
    let preview = grid.marks.paste.as_ref().unwrap().result.as_ref().unwrap();
    assert_eq!((preview.format, preview.rows, preview.columns), (ClipFormat::Tsv, 2, 1));
    assert_eq!(preview.writes, [(0x40, vec![10]), (0x50, vec![20])]);
    grid.apply_paste();
    assert_eq!(&grid.image.data()[0x40..0x42], &[10, 0]);
    assert_eq!(grid.image.data()[0x50], 20);
    grid.undo();
    assert_eq!(&grid.image.data()[0x40..=0x50], &[0; 17]);

    grid.start_paste_at(text, 0x40);
    grid.reparse_paste(ClipFormat::Hex);
    grid.apply_paste();
    assert_eq!(&grid.image.data()[0x40..0x42], &[0x10, 0x20]);
    assert_eq!(grid.image.data()[0x50], 0);
}

#[test]
fn a_single_copied_hex_byte_keeps_its_format_only_while_the_text_matches() {
    let mut h = harness(256);
    h.state_mut().set_view(DataView { base: le_core::view::Base::Decimal, ..Default::default() });
    h.state_mut().move_cursor(0x10, false);
    h.key_press_modifiers(Modifiers::COMMAND | Modifiers::SHIFT, Key::C);
    h.run();
    assert_eq!(h.state().marks.copied.as_deref(), Some("10"));
    h.state_mut().move_cursor(0x40, false);
    for (text, format, expected) in [("10", ClipFormat::Hex, 16), ("20", ClipFormat::Tsv, 20), ("10", ClipFormat::Tsv, 10)] {
        h.event(Event::Paste(text.into()));
        h.run();
        let g = h.state_mut();
        assert_eq!(g.marks.paste.as_ref().unwrap().format, format);
        g.apply_paste();
        assert_eq!(g.image.data()[0x40], expected);
    }
}

#[test]
fn paste_preview_and_apply_follow_the_current_byte_order() {
    use egui_kittest::kittest::Queryable;
    let mut grid = HexGrid::new(Image::new(vec![0; 256]));
    grid.set_mode(DataMode::U16HiLo);
    grid.start_paste_at("{0x1234}".into(), 0x40);
    let mut h = crate::test_harness().with_size([860., 600.]).build_ui_state(|ui, g: &mut HexGrid| g.paste_window(ui.ctx()), grid);
    h.run();
    h.get_by_label("00000040  →  12 34");
    h.state_mut().set_mode(DataMode::U16LoHi);
    h.run();
    h.get_by_label("00000040  →  34 12");
    assert_eq!(h.state().image.changed_bytes(), 0);
    h.get_by_label("Apply").click();
    h.run();
    let g = h.state_mut();
    assert_eq!(g.image.read(0x40, g.view.mode), Some(0x1234));
    g.undo();
    assert_eq!(g.image.changed_bytes(), 0);
}

#[test]
fn a_paste_can_add_to_the_cells_as_one_undo_step() {
    use egui_kittest::kittest::Queryable;
    let mut grid = HexGrid::new(Image::new(vec![100; 256]));
    grid.set_view(DataView { base: le_core::view::Base::Decimal, ..Default::default() });
    grid.start_paste_at("5\t-5".into(), 0x40);
    let mut h = crate::test_harness().with_size([860., 600.]).build_ui_state(|ui, g: &mut HexGrid| g.paste_window(ui.ctx()), grid);
    h.run();
    h.get_by_label_contains("outside");
    h.get_by_label("How").click();
    h.run();
    h.get_by_label("Add").click();
    h.run();
    h.get_by_label("2 cells will change");
    assert_eq!(h.state().image.changed_bytes(), 0);
    h.get_by_label("Apply").click();
    h.run();
    let g = h.state_mut();
    assert_eq!(&g.image.data()[0x40..0x43], &[105, 95, 100]);
    assert_eq!(g.changes.undo_label(), Some("paste, adding"));
    g.undo();
    assert_eq!(g.image.changed_bytes(), 0);
    // Bytes to write as they are have nothing to add.
    g.start_paste_at("5\t5".into(), 0x40);
    g.set_paste_mode(le_core::maps::paste::Mode::Add);
    g.reparse_paste(ClipFormat::Hex);
    assert_eq!(g.marks.paste.as_ref().unwrap().mode, le_core::maps::paste::Mode::Replace);
}

#[test]
fn stale_paste_requires_review_after_view_layout_or_data_changes() {
    let mut g = HexGrid::new(Image::new(vec![0; 256]));
    g.set_mode(DataMode::U16HiLo);
    g.start_paste_at("{0x1234}".into(), 0x40);
    g.set_mode(DataMode::U16LoHi);
    g.apply_paste();
    assert_eq!(g.image.changed_bytes(), 0);
    assert_eq!(g.marks.paste.as_ref().unwrap().result.as_ref().unwrap().writes, [(0x40, vec![0x34, 0x12])]);
    g.set_mode(DataMode::U8);
    g.apply_paste();
    assert_eq!(g.image.changed_bytes(), 0);
    assert!(g.marks.paste.as_ref().unwrap().result.is_err());

    g.set_columns(16);
    g.start_paste_at("10\n20".into(), 0x40);
    g.set_columns(8);
    g.apply_paste();
    assert_eq!(g.image.changed_bytes(), 0);
    assert_eq!(g.marks.paste.as_ref().unwrap().result.as_ref().unwrap().writes, [(0x40, vec![0x10]), (0x48, vec![0x20])]);
    g.image.set_byte(0x40, 99);
    g.apply_paste();
    assert_eq!(g.image.data()[0x40], 99);
    g.apply_paste();
    assert_eq!((g.image.data()[0x40], g.image.data()[0x48], g.image.data()[0x50]), (0x10, 0x20, 0));
}

#[test]
fn pending_paste_cannot_cross_hidden_rows_or_survive_an_image_reload() {
    let mut g = HexGrid::new(Image::new(vec![0; 256]));
    g.set_columns(16);
    g.start_paste_at("10\n20".into(), 0x40);
    g.set_row_filter(Some(vec![0x40..0x41, 0x60..0x61]));
    g.apply_paste();
    assert!(g.marks.paste.as_ref().unwrap().result.as_ref().unwrap_err().contains("hidden rows"));
    assert_eq!(g.image.changed_bytes(), 0);
    g.set_row_filter(None);
    g.apply_paste();
    assert!(g.marks.paste.as_ref().unwrap().result.is_ok());
    g.reload(vec![0; 8], vec![0; 8]);
    assert!(g.marks.paste.is_none());
    g.apply_paste();
    assert_eq!(g.image.changed_bytes(), 0);
}

#[test]
fn edited_data_expires_find_navigation_highlights_and_ticks() {
    let mut g = HexGrid::new(Image::new(vec![0, 0xaa, 0, 0xaa]));
    g.set_hits(vec![1, 3], 1);
    g.commit(le_core::edit::Proposal::bytes(&g.image, 1, &[0], "edit").unwrap());
    g.step_hit(true);
    assert_eq!(g.cursor, 0);
    assert!(g.note.as_deref().unwrap().contains("search again"));
    assert!(g.hits().is_empty());
    assert!(g.overview_strip(4).2.iter().all(|b| !*b));
    g.set_hits(vec![3], 1);
    g.step_hit(true);
    assert_eq!(g.cursor, 3);
    g.set_search_hits(vec![1, 3], 1, true);
    g.undo();
    assert_eq!(g.hits(), [1, 3]);
}

#[test]
fn jumps_reveal_filtered_destinations_and_use_origin_aligned_history() {
    let mut g = HexGrid::new(Image::new(vec![0; 128]));
    g.move_cursor(64, false);
    g.set_bookmark(1);
    g.move_cursor(0, false);
    g.set_row_filter(Some(vec![0..5]));
    g.go_to_bookmark(1);
    assert_eq!(g.cursor, 64);
    assert!(g.row_shown(g.cursor));
    g.set_row_filter(Some(vec![64..69]));
    g.back();
    assert_eq!(g.cursor, 0);
    assert!(g.row_shown(g.cursor));
    for mode in [DataMode::U16HiLo, DataMode::U16LoHi] {
        g.set_mode(mode);
        g.set_origin(1);
        g.move_cursor(3, false);
        g.jump(2);
        assert_eq!(g.cursor, 1);
        g.back();
        assert_eq!(g.cursor, 3);
        g.forward();
        assert_eq!(g.cursor, 1);
    }
}

#[test]
fn only_rows_with_differences_shows_them_and_nothing_else() {
    let mut h = harness(64 * 1024);
    let g = h.state_mut();
    g.show_difference_rows();
    assert!(!g.row_filter_active(), "nothing differs: every row stays");
    assert_eq!(g.note.as_deref(), Some("no differences from the original to show"));
    for at in [0x20, 0x25, 0x402, 0x90F, 0x910] {
        let old = g.image.data()[at];
        g.image.write(at, &[old ^ 0x80]);
    }
    g.show_difference_rows();
    assert_eq!(g.note.as_deref(), Some("showing only the 4 rows with differences from the original"));
    assert!(g.difference_rows_only());
    assert_eq!((0..4).map(|r| g.row_start(r)).collect::<Vec<_>>(), [0x20, 0x400, 0x900, 0x910]);
    assert_eq!(g.cursor, 0x20, "the cursor moves to a row that is shown");
    // The rules of any filtered view: paste refuses hidden rows.
    g.start_paste_at("10\n20".into(), 0x400);
    assert!(g.marks.paste.as_ref().unwrap().result.as_ref().unwrap_err().contains("hidden rows"));
    g.marks.paste = None;
    // Stepping through the differences keeps the filter.
    g.step_difference(DiffStep::Last);
    assert_eq!(g.cursor, 0x90F);
    assert!(g.row_filter_active());
    g.set_row_filter(None);
    assert!(!g.difference_rows_only());
    assert_eq!(g.total_rows(), 64 * 1024 / 16);
}

#[test]
fn a_difference_in_a_row_already_shown_leaves_the_selection_and_the_scroll_alone() {
    let mut h = harness(4096);
    for at in [0x20, 0x300, 0x500] {
        h.state_mut().image.write(at, &[0xEE]);
    }
    h.state_mut().show_difference_rows();
    h.run();
    let g = h.state_mut();
    g.move_cursor(0x21, false);
    g.move_cursor(0x23, true);
    assert_eq!(g.selection(), (0x21, 0x23));
    // A value in the selected row changes: no row is added.
    g.image.write(0x22, &[0xEE]);
    h.run();
    let g = h.state_mut();
    assert!(g.difference_rows_only());
    g.move_cursor(0x22, true);
    assert_eq!(g.selection(), (0x21, 0x22), "the selection being made goes on from its anchor");
    // A change in a hidden row does add one, and then the selection is fixed as it is.
    g.image.write(0x400, &[0xEE]);
    h.run();
    let g = h.state_mut();
    assert_eq!((0..g.total_rows()).map(|r| g.row_start(r)).collect::<Vec<_>>(), [0x20, 0x300, 0x400, 0x500]);
    assert_eq!(g.selection(), (0x21, 0x22));
}

#[test]
fn the_find_filter_and_the_difference_filter_replace_each_other() {
    let mut h = harness(4096);
    h.state_mut().image.write(0x20, &[0xEE]);
    let g = h.state_mut();
    g.show_difference_rows();
    assert!(g.difference_rows_only());
    // As Find's View filter does.
    g.set_row_filter(Some(vec![0x300..0x301]));
    assert!(g.row_filter_active() && !g.difference_rows_only());
    g.image.write(0x500, &[0xEE]);
    h.run();
    let g = h.state_mut();
    assert_eq!((0..g.total_rows()).map(|r| g.row_start(r)).collect::<Vec<_>>(), [0x300], "later edits do not add rows to another filter");
    g.show_difference_rows();
    assert_eq!((0..g.total_rows()).map(|r| g.row_start(r)).collect::<Vec<_>>(), [0x20, 0x500]);
}

#[test]
fn rows_changed_later_join_the_difference_filter_and_restored_ones_stay() {
    let mut h = harness(4096);
    h.state_mut().image.write(0x20, &[0xEE]);
    h.state_mut().show_difference_rows();
    h.state_mut().move_cursor(0x20, false);
    // As a map window would, on a row that is hidden.
    h.state_mut().image.write(0x300, &[0xEE]);
    h.run();
    let shown = |g: &HexGrid| (0..g.total_rows()).map(|r| g.row_start(r)).collect::<Vec<_>>();
    assert_eq!(shown(h.state()), [0x20, 0x300]);
    h.state_mut().image.write(0x20, &[0x20]);
    h.run();
    assert_eq!(shown(h.state()), [0x20, 0x300], "a row does not vanish under the cursor");
    h.state_mut().show_difference_rows();
    assert_eq!(shown(h.state()), [0x300]);
}

#[test]
fn the_difference_filter_follows_the_reference() {
    let original = vec![0u8; 256];
    let mut data = original.clone();
    data[0x10] = 1;
    let mut g = HexGrid::new(Image::with_baseline(original.clone(), data.clone()).unwrap());
    g.show_difference_rows();
    assert_eq!((g.total_rows(), g.row_start(0)), (1, 0x10));
    let mut reference = data.clone();
    reference[0x80] = 9;
    reference[0xA0] = 9;
    g.set_sources(&original, reference, true);
    assert_eq!((g.total_rows(), g.row_start(0), g.row_start(1)), (2, 0x80, 0xA0));
    assert_eq!(g.note.as_deref(), Some("showing only the 2 rows with differences from the reference"));
    g.set_sources(&original, data, true);
    assert!(!g.row_filter_active(), "the same bytes: every row again");
    // Another kind of filter is not replaced by a new reference.
    g.set_row_filter(Some(vec![0..1]));
    g.set_sources(&original, original.clone(), false);
    assert_eq!((g.total_rows(), g.row_start(0)), (1, 0));
}
