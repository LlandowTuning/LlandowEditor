//! "Preview selection": what it opens with, that looking writes nothing, and
//! what it hands to the new-map form.
use super::*;
use crate::maps_ui::preview::Tab;
use le_core::selection::Mode;

type Ui = egui_kittest::Harness<'static, State>;

fn select(h: &mut Ui, range: std::ops::Range<usize>) {
    let grid = &mut h.state_mut().grid;
    grid.columns = 16;
    grid.clear_selection();
    grid.sel.mode = Mode::Consecutive;
    grid.sel.add_cells(vec![range]);
}

fn preview(range: std::ops::Range<usize>) -> Ui {
    let mut h = harness();
    select(&mut h, range);
    let s = h.state_mut();
    s.maps.preview_selection(&s.grid);
    h.run_steps(3);
    h
}

#[test]
fn nothing_opens_without_a_selection() {
    let mut h = harness();
    let s = h.state_mut();
    s.maps.preview_selection(&s.grid);
    assert!(s.maps.preview.is_none());
}

#[test]
fn every_view_draws_the_selection_and_writes_nothing() {
    let mut h = preview(0x100..0x130);
    let bytes = h.state().grid.image.data().to_vec();
    h.get_by_label("48 bytes selected · 3 rows × 16 columns");
    h.get_by_label_contains("00000100");
    for tab in [Tab::Curve, Tab::Surface, Tab::Slices, Tab::Table] {
        h.state_mut().maps.preview.as_mut().unwrap().tab = tab;
        h.run_steps(3);
        assert!(h.state().maps.preview.is_some(), "{tab:?}");
    }
    let s = h.state();
    assert_eq!(s.grid.image.data(), bytes);
    assert_eq!(s.project.pack_list().count(), 0);
}

#[test]
fn a_width_keeps_the_bytes_of_a_row_and_the_columns_redraw() {
    let mut h = preview(0x100..0x130);
    h.get_by_label("16 bit").click();
    h.run_steps(3);
    h.get_by_label("48 bytes selected · 3 rows × 8 columns");
    h.state_mut().maps.preview.as_mut().unwrap().columns = 5;
    h.run_steps(3);
    h.get_by_label("48 bytes selected · 4 rows × 5 columns");
    h.get_by_label("The last 4 values do not fill a row and are left out.");
}

#[test]
fn define_as_map_fills_the_new_map_form_with_the_shape_shown() {
    let mut h = preview(0x100..0x130);
    h.get_by_label("16 bit").click();
    h.run_steps(3);
    h.get_by_label("LoHi").click();
    h.get_by_label("Signed").click();
    h.run_steps(3);
    h.get_by_label("Define as map").click();
    h.run_steps(3);
    let s = h.state();
    assert!(s.maps.preview.is_none());
    let form = s.maps.form.as_ref().expect("the form is open");
    let map = form.map().unwrap();
    assert_eq!((map.address, map.columns, map.rows, map.storage, map.signed), (0x100, 8, 3, DataMode::U16LoHi, true));
    assert_eq!(form.editing, None);
    assert_eq!(s.project.pack_list().count(), 0, "nothing is saved until the form is");
}

#[test]
fn another_image_closes_the_preview() {
    let mut h = preview(0x100..0x130);
    h.state_mut().grid.session = crate::app::document::ImageSession::new();
    h.run_steps(2);
    assert!(h.state().maps.preview.is_none());
}

#[test]
fn the_hex_menu_offers_the_preview_only_with_a_selection() {
    let mut h = harness();
    let at = egui::pos2(700.0, 200.0);
    let right_click = |h: &mut Ui| {
        h.hover_at(at);
        for pressed in [true, false] {
            h.event(egui::Event::PointerButton { pos: at, button: egui::PointerButton::Secondary, pressed, modifiers: Default::default() });
        }
        h.run_steps(3);
    };
    right_click(&mut h);
    assert_eq!(h.query_all_by_label("Preview selection").count(), 0);
    h.key_press(egui::Key::Escape);
    h.run_steps(3);
    select(&mut h, 0..4096);
    h.run_steps(2);
    right_click(&mut h);
    h.get_by_label("Preview selection").click();
    h.run_steps(3);
    assert_eq!(h.state().grid.request, Some(crate::grid::Request::PreviewSelection));
}
