use super::*;
use crate::compare::link::Link;
use crate::windows::Other;
use crate::workspace::OpenEditor;
use eframe::egui;
use le_core::{DataMode, Image};

fn three() -> Windows {
    let ctx = egui::Context::default();
    let mut windows = Windows::new(crate::tests::app(&ctx));
    for id in 1..=3 {
        let mut app = crate::tests::app(&ctx);
        app.session.document = Some(OpenEditor { id, ..Default::default() });
        app.session.sync_position = true;
        windows.others.push(Other { id, app, closing: false, hovered: false, placement: Default::default() });
    }
    windows
}

fn cursors(w: &Windows) -> [usize; 3] {
    std::array::from_fn(|i| w.others[i].app.grid.cursor)
}

fn tops(w: &Windows) -> [usize; 3] {
    std::array::from_fn(|i| w.others[i].app.grid.top_offset())
}

#[test]
fn layout_changes_do_not_move_the_shared_byte_or_row_but_a_jump_still_leads() {
    let mut w = three();
    w.others[0].app.grid.jump(0x603);
    w.others[1].app.session.sync_offset = 2;
    w.sync_positions();
    w.others[1].app.grid.set_mode(DataMode::U32HiLo);
    w.sync_positions();
    assert_eq!(cursors(&w), [0x603, 0x604, 0x603]);
    w.others[1].app.grid.set_mode(DataMode::U8);
    w.sync_positions();
    assert_eq!(cursors(&w), [0x603, 0x605, 0x603]);

    w.others[0].app.grid.scroll_to_offset(0x320);
    w.sync_positions();
    w.others[1].app.grid.set_columns(13);
    w.sync_positions();
    assert_eq!(tops(&w), [0x320, 0x322 / 13 * 13, 0x320]);
    w.others[1].app.grid.set_columns(16);
    w.sync_positions();
    assert_eq!(tops(&w), [0x320; 3]);

    let grid = &mut w.others[1].app.grid;
    grid.set_mode(DataMode::U16HiLo);
    grid.jump(0x720);
    w.sync_positions();
    assert_eq!(cursors(&w), [0x71e, 0x720, 0x71e]);
}

#[test]
fn a_map_edge_drag_defers_the_latest_move_until_release() {
    let mut w = three();
    w.sync_positions();
    w.others[1].app.grid.edge_drag = Some(crate::grid::EdgeDrag { start: true, from: 0..8, step: 2, proposed: 2..8 });
    for at in [0x100, 0x140] {
        w.others[0].app.grid.jump(at);
        w.sync_positions();
        assert_eq!(cursors(&w), [at, 0, at]);
    }
    w.others[1].app.grid.edge_drag = None;
    w.sync_positions();
    assert_eq!(cursors(&w), [0x140; 3]);
}

#[test]
fn reloading_a_follower_clears_the_previous_images_highlight() {
    let mut w = three();
    w.others[0].app.grid.select_ranges(vec![0x10..0x30]);
    w.sync_positions();
    assert_eq!(w.others[1].app.grid.echo, [0x10..0x30]);
    w.others[1].app.grid.reload(vec![0; 0x20], vec![0; 0x20]);
    w.sync_positions();
    assert_eq!(w.others[1].app.grid.echo, [0x10..0x20]);
    w.others[1].app.session.sync_position = false;
    w.sync_positions();
    assert!(w.others[1].app.grid.echo.is_empty());
}

#[test]
fn a_cancelled_close_rejoins_with_the_current_selection() {
    let mut w = three();
    w.others[0].app.grid.select_ranges(vec![0x10..0x30]);
    w.sync_positions();
    w.others[1].closing = true;
    w.sync_positions();
    w.others[0].app.grid.select_ranges(vec![0x40..0x60]);
    w.others[1].closing = false;
    w.sync_positions();
    assert_eq!(w.others[1].app.grid.echo, [0x40..0x60]);
    w.others[0].app.grid.clear_selection();
    w.sync_positions();
    assert!(w.others[1].app.grid.echo.is_empty());
}

#[test]
fn a_selection_tracks_both_offsets_and_clears_without_a_cursor_move() {
    let mut w = three();
    w.others[0].app.session.sync_offset = 0x40;
    w.others[1].app.session.sync_offset = -0x20;
    w.others[0].app.grid.jump(0x100);
    w.sync_positions();
    w.others[0].app.grid.move_cursor(0x10f, true);
    w.sync_positions();
    assert_eq!(w.others[1].app.grid.echo, [0xa0..0xb0]);
    assert_eq!(w.others[2].app.grid.echo, [0xc0..0xd0]);
    w.sync_positions();
    assert!(w.others[0].app.grid.echo.is_empty(), "highlights never feed back");
    for follower in &w.others[1..] {
        assert!(!follower.app.grid.has_selection());
        assert!(follower.app.grid.edits.is_empty());
        assert_eq!(follower.app.grid.image.revision(), 0);
    }
    w.others[1].app.session.sync_offset = 0x20;
    w.sync_positions();
    assert_eq!(w.others[1].app.grid.echo, [0xe0..0xf0]);
    let before = cursors(&w);
    w.others[0].app.grid.clear_selection();
    w.sync_positions();
    assert_eq!(cursors(&w), before);
    assert!(w.others.iter().all(|o| o.app.grid.echo.is_empty()));
}

#[test]
fn echoes_clip_disjoint_ranges_and_cover_only_complete_cells_at_the_receiving_origin() {
    let mut w = three();
    w.others[0].app.grid.select_ranges(vec![0..4, 8..12, 29..36, 40..50]);
    let b = &mut w.others[1].app;
    b.grid = HexGrid::new(Image::new(vec![0; 32]));
    b.grid.set_mode(DataMode::U16HiLo);
    b.grid.set_origin(1);
    w.others[2].app.session.sync_offset = -10;
    w.sync_positions();
    assert_eq!(w.others[1].app.grid.echo, [1..5, 7..13, 29..31]);
    assert_eq!(w.others[2].app.grid.echo, [0..2, 19..26, 30..40]);
    w.others[1].app.session.sync_offset = i64::MIN;
    w.others[2].app.session.sync_offset = i64::MAX;
    w.sync_positions();
    assert!(w.others.iter().all(|o| o.app.grid.echo.is_empty()));
}

#[test]
fn local_selections_remain_independent_and_opt_out_removes_only_remote_highlights() {
    let mut w = three();
    w.others[0].app.grid.select_ranges(vec![0x20..0x30, 0x40..0x48]);
    w.others[1].app.grid.select_ranges(vec![0x28..0x38, 0x48..0x50]);
    w.others[2].app.session.sync_position = false;
    w.sync_positions();
    assert_eq!(w.others[0].app.grid.echo, [0x28..0x38, 0x48..0x50]);
    assert_eq!(w.others[1].app.grid.echo, [0x20..0x30, 0x40..0x48]);
    assert!(w.others[2].app.grid.echo.is_empty());
    w.others[2].app.session.sync_position = true;
    w.sync_positions();
    assert_eq!(w.others[2].app.grid.echo, [0x20..0x38, 0x40..0x50]);
    w.others[1].app.session.sync_position = false;
    w.sync_positions();
    assert!(w.others[0].app.grid.echo.is_empty());
    assert!(w.others[1].app.grid.echo.is_empty());
    assert_eq!(&*w.others[1].app.grid.selected_ranges(), &[0x28..0x38, 0x48..0x50]);
    assert_eq!(w.others[2].app.grid.echo, [0x20..0x30, 0x40..0x48]);
    w.others[0].app.session.sync_position = false;
    w.others[2].app.session.sync_position = false;
    w.sync_positions();
    assert!(w.others.iter().all(|o| o.app.grid.echo.is_empty()));
}

#[test]
fn connect_excludes_both_sides_and_preserves_an_unrelated_overlay() {
    let mut w = three();
    w.others[0].app.grid.move_cursor(15, true);
    w.sync_positions();
    assert_eq!(w.others[1].app.grid.echo, [0..16]);
    w.others[1].app.grid.echo = vec![0x88..0x90, 0x98..0xa0];
    w.link = Some(Link::new(1, 2));
    w.sync_positions();
    assert_eq!(w.others[1].app.grid.echo, [0x88..0x90, 0x98..0xa0]);
    assert!(w.others[2].app.grid.echo.is_empty());
    w.others[1].app.grid.echo.clear();
    w.link.as_mut().unwrap().connect = false;
    w.sync_positions();
    assert_eq!(w.others[1].app.grid.echo, [0..16]);
    assert_eq!(w.others[2].app.grid.echo, [0..16]);
}

#[test]
fn workspace_only_suggests_the_relative_offset_for_two_unfiltered_synced_editors() {
    let mut w = three();
    w.first.workspace.enabled = true;
    w.last_active = Some(1);
    w.others[0].app.session.sync_offset = -0x40;
    w.others[1].app.session.sync_offset = 0xC0;
    w.others[0].app.grid.jump(0x200);
    w.sync_positions();
    assert_eq!(cursors(&w), [0x200, 0x300, 0x240]);
    w.link_editors(1, 2);
    let link = w.link.as_ref().unwrap();
    assert!(!link.connect);
    assert_eq!(link.offset, 0);
    assert_eq!(link.sync_offset, Some(0x100));
    w.before_link(&crate::theme::Colours::LIGHT);
    assert_eq!(w.others[0].app.link.as_ref().unwrap().sync_offset, Some(0x100));
    assert_eq!(w.others[1].app.link.as_ref().unwrap().sync_offset, Some(-0x100));

    w.others[1].app.grid.set_row_filter(Some(vec![0x300..0x310]));
    w.others[0].app.grid.jump(0x400);
    w.sync_positions();
    w.before_link(&crate::theme::Colours::LIGHT);
    w.share_open_projects();
    let paused = &w.first.workspace.editors[1];
    assert!(paused.sync && paused.row_filter_active);
    assert_eq!(paused.offset, 0x300);
    assert_eq!(w.link.as_ref().unwrap().sync_offset, None);
    w.others[1].app.grid.set_row_filter(None);
    w.sync_positions();
    assert_eq!(cursors(&w), [0x400, 0x500, 0x440]);
    assert_eq!(w.sync_delta([2, 1]), Some(-0x100));
    w.others[1].app.session.sync_position = false;
    assert_eq!(w.sync_delta([1, 2]), None);
    w.others[1].app.session.sync_position = true;
    w.others[1].app.session.sync_offset = i64::MAX;
    assert_eq!(w.sync_delta([1, 2]), None);
    w.others[0].app.session.sync_offset = -1;
    assert_eq!(w.sync_delta([2, 1]), None, "the other side must also be able to express the difference");
}

#[test]
fn signed_offsets_follow_the_initial_active_editor_and_each_new_leader() {
    let mut w = three();
    w.last_active = Some(2);
    w.others[0].app.session.sync_offset = -0x20;
    w.others[1].app.session.sync_offset = 0x80;
    w.others[2].app.session.sync_offset = 0x140;
    w.others[1].app.grid.jump(0x200);
    w.sync_positions();
    assert_eq!(cursors(&w), [0x160, 0x200, 0x2c0]);
    w.others[2].app.grid.jump(0x510);
    w.sync_positions();
    assert_eq!(cursors(&w), [0x3b0, 0x450, 0x510]);
    assert_eq!(w.others[0].app.session.document.as_ref().unwrap().offset, 0x3b0);
    w.others[0].app.grid.jump(0x101);
    w.sync_positions();
    assert_eq!(cursors(&w), [0x101, 0x1a1, 0x261]);
}

#[test]
fn negative_global_coordinates_survive_clamping_and_stationary_offset_changes() {
    let mut w = three();
    w.last_active = Some(1);
    w.others[0].app.session.sync_offset = 0x80;
    w.others[1].app.session.sync_offset = 0xc0;
    w.others[2].app.session.sync_offset = -0x20;
    w.sync_positions();
    assert_eq!(cursors(&w), [0, 0x40, 0]);
    assert_eq!(w.positions.current.unwrap().cursor, -0x80);
    w.others[0].app.session.sync_offset = 0x100;
    w.sync_positions();
    assert_eq!(cursors(&w), [0x80, 0x40, 0]);
    w.others[2].app.session.sync_offset = 0x90;
    w.sync_positions();
    w.sync_positions();
    assert_eq!(cursors(&w), [0x80, 0x40, 0x10]);
    assert_eq!(w.positions.current.unwrap().cursor, -0x80);
}

#[test]
fn scrolling_from_a_clamped_member_translates_the_anchor_without_moving_cursors() {
    let mut w = three();
    for other in &mut w.others {
        other.app.grid.set_columns(16);
    }
    w.others[0].app.session.sync_offset = 0x40;
    w.others[1].app.session.sync_offset = -0x20;
    w.others[2].app.session.sync_offset = 0x60;
    w.sync_positions();
    assert_eq!(cursors(&w), [0, 0, 0x20]);
    w.others[0].app.grid.scroll_to_offset(0x600);
    w.sync_positions();
    assert_eq!(tops(&w), [0x600, 0x5a0, 0x620]);
    w.others[1].app.grid.scroll_to_offset(0x380);
    w.sync_positions();
    assert_eq!(tops(&w), [0x3e0, 0x380, 0x400]);
    assert_eq!(cursors(&w), [0, 0, 0x20]);
    w.others[1].app.session.sync_offset = 0x10;
    w.sync_positions();
    assert_eq!(tops(&w), [0x3e0, 0x3b0, 0x400]);
    assert_eq!(cursors(&w), [0, 0, 0x20]);
}

#[test]
fn extreme_offsets_clamp_to_complete_cells_and_never_feed_back() {
    let mut w = three();
    w.others[0].app.session.sync_offset = i64::MIN;
    w.others[0].app.grid.jump(0x123);
    let b = &mut w.others[1].app;
    b.grid = HexGrid::new(Image::new(vec![0; 32]));
    b.grid.set_mode(DataMode::U16HiLo);
    b.grid.set_origin(1);
    b.session.sync_offset = i64::MAX;
    w.others[2].app.session.sync_offset = i64::MIN;
    w.sync_positions();
    w.sync_positions();
    assert_eq!(cursors(&w), [0x123, 29, 0x123]);
    w.others[1].app.grid.jump(3);
    w.sync_positions();
    assert_eq!(cursors(&w), [0, 3, 0]);
    w.others[1].app.session.sync_offset = i64::MIN;
    w.sync_positions();
    assert_eq!(cursors(&w), [0, 1, 0]);
    w.others[2].app.session.sync_offset = i64::MAX;
    w.sync_positions();
    assert_eq!(cursors(&w), [0, 1, 3]);
}

#[test]
fn offset_changes_wait_for_pending_edits_and_connected_comparisons() {
    let mut w = three();
    w.others[0].app.grid.jump(0x400);
    w.sync_positions();
    w.others[1].app.tools.change.open = true;
    w.others[1].app.session.sync_offset = 0x30;
    w.sync_positions();
    assert_eq!(cursors(&w), [0x400; 3]);
    w.others[1].app.tools.change.open = false;
    w.sync_positions();
    assert_eq!(cursors(&w), [0x400, 0x430, 0x400]);
    w.link = Some(Link::new(1, 2));
    w.others[1].app.session.sync_offset = -0x30;
    w.others[2].app.grid.jump(0x500);
    w.sync_positions();
    assert_eq!(cursors(&w), [0x400, 0x430, 0x500]);
    w.link.as_mut().unwrap().connect = false;
    w.sync_positions();
    assert_eq!(cursors(&w), [0x500, 0x4d0, 0x500]);
}

#[test]
fn sync_moves_both_ways_without_changing_the_other_views_or_selection() {
    let mut w = three();
    w.last_active = Some(1);
    w.others[0].app.grid.jump(0x603);
    let b = &mut w.others[1].app;
    b.grid.set_columns(8);
    b.grid.set_mode(DataMode::U16HiLo);
    b.grid.set_zoom(1.5);
    b.grid.move_cursor(10, true);
    let selected = b.grid.selection();
    b.plot.span_cells = 70;
    w.sync_positions();
    let b = &w.others[1].app;
    assert_eq!(b.grid.cursor, 0x602);
    assert_eq!(b.grid.selection(), selected);
    assert_eq!((b.grid.columns, b.grid.view.mode, b.grid.zoom, b.plot.span_cells), (8, DataMode::U16HiLo, 1.5, 70));
    assert_eq!(w.others[2].app.grid.cursor, 0x603);
    w.sync_positions();
    assert_eq!(w.others[0].app.grid.cursor, 0x603);
    w.others[0].app.session.sync_position = false;
    w.others[2].app.grid.jump(0x921);
    w.sync_positions();
    assert_eq!(w.others[0].app.grid.cursor, 0x603);
    assert_eq!(w.others[1].app.grid.cursor, 0x920);
    w.others[0].app.session.sync_position = true;
    w.sync_positions();
    assert_eq!(w.others[0].app.grid.cursor, 0x921);
}

#[test]
fn scrolling_syncs_only_the_position_and_short_files_stop_at_their_last_cell() {
    let mut w = three();
    w.others[2].app.grid = HexGrid::new(Image::new(vec![0; 32]));
    w.sync_positions();
    w.others[1].app.grid.scroll_to_offset(0x600);
    w.sync_positions();
    assert_eq!(w.others[0].app.grid.top_offset(), 0x600);
    assert_eq!(w.others[0].app.grid.cursor, 0);
    w.others[1].app.grid.jump(0x830);
    w.sync_positions();
    assert_eq!(w.others[0].app.grid.cursor, 0x830);
    assert_eq!(w.others[2].app.grid.cursor, 31);
    assert!(w.others[2].app.grid.edits.is_empty());
}

#[test]
fn connect_and_unfinished_input_take_precedence_over_sync() {
    let mut w = three();
    w.link = Some(Link::new(1, 2));
    w.others[0].app.grid.jump(0x223);
    w.others[1].app.grid.jump(0x323);
    w.others[2].app.grid.jump(0x623);
    w.sync_positions();
    assert_eq!(w.others[0].app.grid.cursor, 0x223);
    assert_eq!(w.others[1].app.grid.cursor, 0x323);
    w.link.as_mut().unwrap().connect = false;
    let b = &mut w.others[1].app.grid;
    b.editing = true;
    b.type_nibble(0xA);
    b.edits.clear(); // The first nibble was submitted but the byte is unfinished.
    w.sync_positions();
    assert_eq!(w.others[0].app.grid.cursor, 0x623);
    let b = &mut w.others[1].app.grid;
    assert_eq!(b.cursor, 0x323);
    b.type_nibble(0xB);
    assert_eq!(b.image.data()[0x323], 0xAB);
    b.edits.clear();
    w.sync_positions();
    assert_eq!(w.others[1].app.grid.cursor, 0x324);
    assert_eq!(w.others[0].app.grid.cursor, 0x324);
    assert_eq!(w.others[2].app.grid.cursor, 0x324);
}
