//! Keys typed one at a time into a map table: undo and redo, signed numbers,
//! and a key held to look at the Original.

use super::*;

/// A signed 4 × 1 map at 0x200 reading 10, 20, 30, 40, open with the keyboard.
fn open_signed() -> egui_kittest::Harness<'static, State> {
    let mut h = harness_seeded(|b| b[0x200..0x204].copy_from_slice(&[10, 20, 30, 40]));
    let s = h.state_mut();
    let mut map = MapDef::new("Offsets", &element_of(&s.project), 0x200, 4, 1, DataMode::U8);
    map.signed = true;
    let mut pack = Pack::new("Mine", Origin::User);
    pack.maps.push(map.clone());
    s.project.save_pack(pack.clone()).unwrap();
    s.maps.open_window(&pack.pack_id, &map.map_id);
    h.run();
    h.run();
    h
}

/// One keystroke's text, on frames of its own.
fn text(h: &mut egui_kittest::Harness<'static, State>, t: &str) {
    h.event(egui::Event::Text(t.into()));
    h.run();
    h.run();
}

fn key(h: &mut egui_kittest::Harness<'static, State>, modifiers: egui::Modifiers, k: Key) {
    h.key_press_modifiers(modifiers, k);
    h.run();
}

fn values(h: &egui_kittest::Harness<'static, State>) -> [i8; 4] {
    std::array::from_fn(|i| h.state().grid.image.data()[0x200 + i] as i8)
}

#[test]
fn ctrl_shift_z_redoes_in_a_map_table() {
    let mut h = open_signed();
    text(&mut h, "7");
    key(&mut h, egui::Modifiers::NONE, Key::Enter);
    key(&mut h, egui::Modifiers::NONE, Key::ArrowRight);
    text(&mut h, "8");
    key(&mut h, egui::Modifiers::NONE, Key::Enter);
    assert_eq!(values(&h), [7, 8, 30, 40]);
    key(&mut h, egui::Modifiers::COMMAND, Key::Z);
    assert_eq!(values(&h), [7, 20, 30, 40]);
    key(&mut h, egui::Modifiers::COMMAND | egui::Modifiers::SHIFT, Key::Z);
    assert_eq!(values(&h), [7, 8, 30, 40], "both edits are back");
}

/// Type a sign and then a digit as a person does, and check the value set and
/// that one undo brings back what was there before the sign.
fn signed_number(sign: &str, expected: i8) {
    let mut h = open_signed();
    text(&mut h, sign);
    text(&mut h, "5");
    assert_eq!(values(&h), [10, 20, 30, 40], "the step is taken back while the number is typed");
    key(&mut h, egui::Modifiers::NONE, Key::Enter);
    assert_eq!(values(&h), [expected, 20, 30, 40]);
    key(&mut h, egui::Modifiers::COMMAND, Key::Z);
    assert_eq!(values(&h), [10, 20, 30, 40]);
    assert!(!h.state().grid.changes.can_undo(), "no stray step is left");
}

#[test]
fn minus_then_a_digit_sets_a_negative_number() {
    signed_number("-", -5);
}

#[test]
fn plus_then_a_digit_sets_the_number() {
    signed_number("+", 5);
}

#[test]
fn another_key_after_a_sign_keeps_the_step() {
    let mut h = open_signed();
    text(&mut h, "-");
    assert_eq!(values(&h), [9, 20, 30, 40], "a sign alone steps at once");
    key(&mut h, egui::Modifiers::NONE, Key::ArrowRight);
    text(&mut h, "5");
    key(&mut h, egui::Modifiers::NONE, Key::Enter);
    assert_eq!(values(&h), [9, 5, 30, 40]);
    // The same cell again: a key that moves nothing also ends the sign.
    text(&mut h, "-");
    key(&mut h, egui::Modifiers::NONE, Key::Home);
    text(&mut h, "7");
    key(&mut h, egui::Modifiers::NONE, Key::Enter);
    assert_eq!(values(&h), [9, 7, 30, 40]);
    key(&mut h, egui::Modifiers::COMMAND, Key::Z);
    assert_eq!(values(&h), [9, 4, 30, 40]);
}

#[test]
fn only_the_last_of_several_signs_becomes_part_of_the_number() {
    let mut h = open_signed();
    text(&mut h, "-");
    text(&mut h, "-");
    assert_eq!(values(&h), [8, 20, 30, 40]);
    text(&mut h, "5");
    key(&mut h, egui::Modifiers::NONE, Key::Enter);
    assert_eq!(values(&h), [-5, 20, 30, 40]);
    key(&mut h, egui::Modifiers::COMMAND, Key::Z);
    assert_eq!(values(&h), [9, 20, 30, 40], "the value before the last sign");
    key(&mut h, egui::Modifiers::COMMAND, Key::Z);
    assert_eq!(values(&h), [10, 20, 30, 40]);
}

#[test]
fn a_held_peek_key_shows_the_original_in_a_map_window_until_it_is_let_go() {
    let mut h = open_signed();
    let map = h.state().project.pack_list().next().unwrap().0.maps[0].clone();
    let key =
        |pressed| egui::Event::Key { key: Key::O, physical_key: Some(Key::O), pressed, repeat: false, modifiers: egui::Modifiers::NONE };
    let shown = |h: &egui_kittest::Harness<'static, State>| h.state().maps.windows[0].show(&map);
    // The window's own choice is Difference, and stays that.
    h.state_mut().maps.windows[0].show_override = Some(Show::Difference);
    h.event(key(true));
    h.event(egui::Event::Text("o".into()));
    h.step();
    h.step();
    assert_eq!(shown(&h), Show::Original);
    assert_eq!(h.state().maps.windows[0].show_override, Some(Show::Difference));
    h.event(key(false));
    h.step();
    assert_eq!(shown(&h), Show::Difference);
    // The window loses the keyboard with the key down: no release arrives.
    h.event(key(true));
    h.step();
    assert_eq!(shown(&h), Show::Original);
    h.input_mut().focused = false;
    h.event(egui::Event::WindowFocused(false));
    h.step();
    assert_eq!(shown(&h), Show::Difference);
    assert_eq!(values(&h), [10, 20, 30, 40]);
}
