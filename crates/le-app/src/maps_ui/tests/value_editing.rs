//! Paste special, replacing a breakpoint and the smoothing options, driven
//! through the map window.

use super::*;

/// A 5 × 3 map at 0x200 with X at 0x20, open in a window. Its unit is a ratio
/// so that percentages are allowed.
fn open_map(h: &mut egui_kittest::Harness<'static, State>) -> MapDef {
    let s = h.state_mut();
    let mut map = MapDef::new("Fuel", &element_of(&s.project), 0x200, 5, 3, DataMode::U8);
    map.unit = "ratio".into();
    map.x_axis.source =
        maps::AxisSource::Memory { address: 0x20, storage: DataMode::U8, signed: false, factor: 1., offset: 0., formula: None };
    let mut pack = Pack::new("Mine", Origin::User);
    pack.maps.push(map.clone());
    s.project.save_pack(pack.clone()).unwrap();
    s.maps.open_window(&pack.pack_id, &map.map_id);
    h.run();
    map
}

fn seeded() -> egui_kittest::Harness<'static, State> {
    harness_seeded(|b| {
        b[0x20..0x25].copy_from_slice(&[0, 10, 20, 30, 100]);
        b[0x200..0x205].copy_from_slice(&[0, 10, 20, 50, 120]);
        b[0x205..0x20A].copy_from_slice(&[5, 5, 5, 15, 85]);
        b[0x20A..0x20F].copy_from_slice(&[40, 200, 40, 40, 40]);
    })
}

fn more(h: &mut egui_kittest::Harness<'static, State>, item: &str) {
    h.get_by_label("More").click();
    h.run();
    h.get_by_label_contains(item).click();
    h.run();
}

fn undo(h: &mut egui_kittest::Harness<'static, State>) {
    h.key_press_modifiers(egui::Modifiers::COMMAND, Key::Z);
    h.run();
}

fn cells(h: &egui_kittest::Harness<'static, State>, range: std::ops::Range<usize>) -> Vec<u8> {
    h.state().grid.image.data()[range].to_vec()
}

#[test]
fn paste_special_previews_a_plain_block_and_applies_the_chosen_mode_once() {
    let mut h = seeded();
    open_map(&mut h);
    let before = h.state().grid.image.data().to_vec();
    more(&mut h, "Paste special…");
    h.event(egui::Event::Paste("5\t-5\t200".into()));
    h.run();
    // Replace is the default, and -5 does not fit an unsigned cell.
    h.get_by_label("Allow clipping 1 values to the storage range");
    h.get_all_by_label("Add").last().unwrap().click();
    h.run();
    h.get_by_label("R1 C2   10 → 5");
    assert!(h.query_by_label_contains("Allow clipping").is_none());
    assert_eq!(h.state().grid.image.data(), before, "a preview writes nothing");
    h.get_by_label("Only where higher").click();
    h.run();
    h.get_by_label("Paste values only").click();
    h.run();
    assert_eq!(cells(&h, 0x200..0x205), [5, 10, 200, 50, 120]);
    assert_eq!(h.state().grid.changes.len(), 1);
    undo(&mut h);
    assert_eq!(h.state().grid.image.data(), before);

    // The command holds for one paste. The next Ctrl+V replaces directly.
    h.event(egui::Event::Paste("7".into()));
    h.run();
    assert!(h.state().maps.windows[0].paste_review.is_none());
    assert_eq!(cells(&h, 0x200..0x201), [7]);
}

#[test]
fn paste_special_with_no_text_on_the_clipboard_says_so_and_is_not_inherited() {
    let mut h = seeded();
    open_map(&mut h);
    more(&mut h, "Paste special…");
    assert!(h.state().maps.windows[0].paste_special.is_some());
    // Nothing arrives, as with a picture on the clipboard. The wait has passed:
    h.state_mut().maps.windows[0].paste_special = Some(0.0);
    h.run();
    let win = &h.state().maps.windows[0];
    assert!(win.paste_special.is_none());
    assert!(win.note.as_ref().unwrap().contains("no text on the clipboard"));
    // A later Ctrl+V is a plain paste again.
    h.event(egui::Event::Paste("7".into()));
    h.run();
    assert!(h.state().maps.windows[0].paste_review.is_none());
    assert_eq!(cells(&h, 0x200..0x201), [7]);
}

#[test]
fn ctrl_shift_v_opens_the_preview_and_adding_to_the_original_does_not_stack() {
    let mut h = seeded();
    open_map(&mut h);
    for _ in 0..2 {
        // The clipboard is asked for, and arrives as a paste of its own.
        h.key_press_modifiers(egui::Modifiers::COMMAND | egui::Modifiers::SHIFT, Key::V);
        h.run();
        h.event(egui::Event::Paste("3\t4".into()));
        h.run();
        h.get_by_label("Add to Original").click();
        h.run();
        h.get_by_label("Paste values only").click();
        h.run();
        assert_eq!(cells(&h, 0x200..0x203), [3, 14, 20]);
        h.key_press(Key::Escape);
        h.run();
    }
    assert_eq!(h.state().grid.changes.len(), 1, "the second paste had nothing to change");
}

#[test]
fn a_table_with_headings_leaves_the_axes_alone_unless_it_replaces() {
    let mut h = seeded();
    open_map(&mut h);
    let axis = cells(&h, 0x20..0x25);
    h.event(egui::Event::Paste("\t0\t12\n0\t50\t10".into()));
    h.run();
    h.get_by_label("Paste values and axes");
    // The toolbar's Percent view comes first and shares the name.
    h.get_all_by_label("Percent").last().unwrap().click();
    h.run();
    assert!(h.query_by_label("Paste values and axes").is_none());
    h.get_by_label("Paste values only").click();
    h.run();
    assert_eq!(cells(&h, 0x200..0x203), [0, 11, 20]);
    assert_eq!(cells(&h, 0x20..0x25), axis);
}

#[test]
fn percentages_from_a_map_in_another_unit_paste_only_as_percent() {
    let mut h = seeded();
    let map = open_map(&mut h);
    let s = h.state_mut();
    let win = &mut s.maps.windows[0];
    table_edit::paste_special(&map, win, &s.grid, "10\t10", Some("Copied values use %.".into()));
    h.run();
    h.get_by_label("Copied values use %.");
    h.get_by_label("Paste values only").click();
    h.run();
    assert!(!h.state().grid.changes.can_undo());
    h.get_all_by_label("Percent").last().unwrap().click();
    h.run();
    assert!(h.query_by_label("Copied values use %.").is_none());
    h.get_by_label("Paste values only").click();
    h.run();
    assert_eq!(cells(&h, 0x200..0x202), [0, 11]);
}

#[test]
fn replacing_a_ranked_breakpoint_shows_the_error_and_is_one_undo_step() {
    let mut h = seeded();
    open_map(&mut h);
    let before = h.state().grid.image.data().to_vec();
    more(&mut h, "Resample…");
    h.get_by_label("Rank breakpoints by reconstruction error").click();
    h.run();
    // Column 4 (30) ranks first. Without it the widest gap is 20 to 100.
    h.get_all_by_label("Replace breakpoint…").next().unwrap().click();
    h.run();
    let text = |h: &mut egui_kittest::Harness<'static, State>, t: &str| {
        h.state_mut().maps.windows[0].resample.as_mut().unwrap().replace.as_mut().unwrap().text = t.into();
        h.run();
    };
    assert_eq!(h.state().maps.windows[0].resample.as_ref().unwrap().replace.as_ref().unwrap().text, "60", "the widest gap");
    h.get_by_label_contains("Largest error");
    h.get_by_label_contains("Old and new values");
    text(&mut h, "10");
    h.get_by_label_contains("is a breakpoint already");
    h.get_by_label("Apply").click();
    h.run();
    assert_eq!(h.state().grid.image.data(), before);
    text(&mut h, "70");
    h.get_by_label_contains("New breakpoint stored as 70");
    assert_eq!(h.state().grid.image.data(), before, "a preview writes nothing");
    h.get_by_label("Apply").click();
    h.run();
    assert!(h.state().maps.windows[0].resample.is_none(), "applied and closed");
    assert_eq!(cells(&h, 0x20..0x25), [0, 10, 20, 70, 100]);
    assert_ne!(cells(&h, 0x200..0x20F), before[0x200..0x20F]);
    assert!(h.state().grid.changes.undo_label().unwrap().starts_with("replace X breakpoint"));
    assert_eq!(h.state().grid.changes.len(), 1);
    undo(&mut h);
    assert_eq!(h.state().grid.image.data(), before, "one undo takes back axis and values");
}

#[test]
fn a_replacement_is_worked_out_again_only_when_the_text_or_the_bytes_change() {
    use egui_kittest::kittest::NodeT;
    let mut h = seeded();
    open_map(&mut h);
    more(&mut h, "Resample…");
    h.get_by_label("Rank breakpoints by reconstruction error").click();
    h.run();
    h.get_all_by_label("Replace breakpoint…").next().unwrap().click();
    h.run();
    // Several frames after each change: how often it was worked out so far, and the error shown.
    let frames = |h: &mut egui_kittest::Harness<'static, State>| {
        h.run_steps(5);
        let shown = h.get_by_label_contains("Largest error").accesskit_node();
        let shown = shown.label().or(shown.value()).unwrap();
        (h.state().maps.windows[0].resample.as_ref().unwrap().replace.as_ref().unwrap().builds, shown)
    };
    let (first, before) = frames(&mut h);
    assert_eq!(frames(&mut h), (first, before), "nothing changed");

    h.state_mut().maps.windows[0].resample.as_mut().unwrap().replace.as_mut().unwrap().text = "70".into();
    let (count, typed) = frames(&mut h);
    assert_eq!(count, first + 1, "other text");
    assert!(typed.contains("stored as 70"), "{typed}");

    // A cell of the row the largest error is in.
    h.state_mut().grid.image.write(0x203, &[250]);
    let (count, edited) = frames(&mut h);
    assert_eq!(count, first + 2, "other cells");
    assert_ne!(edited, typed);

    // Other bytes at the same revision, as when another file takes this one's place.
    let image = &mut h.state_mut().grid.image;
    let mut data = image.data().to_vec();
    data[0x203] = 50;
    let revision = image.revision();
    *image = Image::new(data);
    image.bump_revision(revision);
    assert_eq!(frames(&mut h), (first + 3, typed), "another file");
}

#[test]
fn a_replacement_is_refused_after_its_axis_changed() {
    let mut h = seeded();
    open_map(&mut h);
    more(&mut h, "Resample…");
    h.get_by_label("Rank breakpoints by reconstruction error").click();
    h.run();
    h.get_all_by_label("Replace breakpoint…").next().unwrap().click();
    h.run();
    h.state_mut().grid.image.write(0x20, &[1, 11, 21, 31, 101]);
    h.run();
    h.get_by_label_contains("The axis changed");
    h.get_by_label("Keep this breakpoint").click();
    h.run();
    assert!(h.state().maps.windows[0].resample.as_ref().unwrap().replace.is_none());
}

#[test]
fn smoothing_options_apply_to_the_button_while_s_smooths_as_before() {
    let mut h = seeded();
    let map = open_map(&mut h);
    let win = &mut h.state_mut().maps.windows[0];
    win.anchor = Some((0, 0));
    win.cursor = (2, 2);
    h.run();
    let before = h.state().grid.image.data().to_vec();
    let corners = h.state().maps.windows[0].corners();
    let plain = {
        let mut image = Image::new(before.clone());
        let p = map.propose_values(&image, &maps::smooth(&map, &image, corners), "smooth").unwrap();
        le_core::edit::History::default().apply(&mut image, p);
        image.data().to_vec()
    };
    h.get_by_label("Smooth").click();
    h.run();
    assert_eq!(h.state().grid.image.data(), plain, "the button starts out the same as S");
    undo(&mut h);

    h.get_by_label("Smoothing options").click();
    h.run();
    h.get_by_label("Along rows only").click();
    h.run();
    h.get_by_label("Keep edge cells").click();
    h.run();
    h.key_press(Key::Escape);
    h.run();
    let win = &mut h.state_mut().maps.windows[0];
    win.anchor = Some((1, 1));
    win.cursor = (1, 3);
    h.run();
    h.get_by_label("Smooth").click();
    h.run();
    assert_eq!(cells(&h, 0x206..0x209), [5, 8, 15], "(5 + 2 × 5 + 15) / 4 is 7.5, and ties go to even");
    undo(&mut h);
    assert_eq!(h.state().grid.image.data(), before);

    let win = &mut h.state_mut().maps.windows[0];
    win.anchor = Some((0, 0));
    win.cursor = (2, 2);
    h.run();
    h.event(egui::Event::Text("s".into()));
    h.run();
    assert_eq!(h.state().grid.image.data(), plain, "S ignores the options");
}
