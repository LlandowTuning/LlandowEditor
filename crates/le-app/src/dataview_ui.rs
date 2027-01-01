//! The shared data-view controls (SPEC3 HEX-2, HEX-5): one toolbar and one
//! properties window over a [`DataView`]. The hex view uses them now and every
//! map view will use the same functions, so the buttons, labels and keys are
//! the same everywhere.
//!
//! Both work on a copy: they return true when the caller should apply it.

use eframe::egui::{self, Ui};
use le_core::DataMode;
use le_core::view::{Base, DataView, Show};
use le_ui::dialog;

use crate::grid::HexShading;

/// The shading switches' names and tips, the same on the ribbon and in the properties window.
pub(crate) const FADE_CODE: &str = "Fade program code";
pub(crate) const FADE_CODE_TIP: &str =
    "Draw bytes that look like program code paler, so tables stand out. It is a guess, for display only.";
pub(crate) const SHADE_VALUES: &str = "Value shading";
pub(crate) const SHADE_VALUES_TIP: &str =
    "Tint each cell from the smallest value on screen (blue) to the largest (red), so smooth tables show";
pub(crate) const COVERAGE: &str = "Show checksum coverage";
pub(crate) const COVERAGE_TIP: &str =
    "Shade the bytes the project's checksum blocks cover, and outline where the checksums are stored. For display only.";

/// One row: width, byte order, sign, base, and the four display toggles.
pub fn bar(ui: &mut Ui, view: &mut DataView) -> bool {
    let before = view.clone();
    let mode = view.mode;
    // In 8-bit the order buttons are off but still show the order 16 and 32 will use.
    let hilo = view.hilo();

    for (label, width, float, keys) in
        [("8", 1, false, "8-bit"), ("16", 2, false, "16-bit"), ("32", 4, false, "32-bit"), ("Float", 4, true, "32-bit float")]
    {
        let on = mode.width() == width && mode.is_float() == float;
        if ui.selectable_label(on, label).on_hover_text(format!("{keys} cells  (# or D cycles)")).clicked() {
            view.mode = DataMode::of(width, float, hilo);
        }
    }
    ui.add_enabled_ui(mode.width() > 1, |ui| {
        if ui.selectable_label(hilo, "HiLo").on_hover_text("High byte first, Motorola  (B swaps)").clicked() {
            view.mode = DataMode::of(mode.width(), mode.is_float(), true);
            view.prefer_hilo = true;
        }
        if ui.selectable_label(!hilo, "LoHi").on_hover_text("Low byte first, Intel  (B swaps)").clicked() {
            view.mode = DataMode::of(mode.width(), mode.is_float(), false);
            view.prefer_hilo = false;
        }
    });
    ui.add_enabled_ui(!mode.is_float(), |ui| {
        ui.checkbox(&mut view.signed, "Signed").on_hover_text("Read the top bit as a sign");
    });
    if ui.layout().main_wrap() {
        ui.end_row();
    } else {
        ui.separator();
    }
    for base in [Base::Binary, Base::Decimal, Base::Hex] {
        if ui.selectable_label(view.base == base, base.label()).clicked() {
            view.base = base;
        }
    }
    ui.separator();
    for (show, label, tip) in [
        (Show::Original, "Original", "Show the original values  (Shift+O)"),
        (Show::Difference, "Difference", "Show current minus original  (Shift+D)"),
        (Show::Percent, "%", "Show the change from the original in percent  (Shift+R)"),
    ] {
        if ui.selectable_label(view.show == show, label).on_hover_text(tip).clicked() {
            view.show = if view.show == show { Show::Current } else { show };
        }
    }
    let has_factor = view.factor != 1.0 || view.offset != 0.0;
    ui.add_enabled_ui(has_factor, |ui| {
        ui.selectable_label(view.ignore_factor, "Ignore factor")
            .on_hover_text("Show the stored number without factor and offset  (Shift+1)")
            .on_disabled_hover_text("No factor or offset is set (Alt+Enter)")
            .clicked()
            .then(|| view.ignore_factor = !view.ignore_factor);
    });
    *view != before
}

/// The properties window (`Alt+Enter`): everything in the bar, plus factor,
/// offset, precision, unit and column rescaling. It also has the hex view's
/// shading switches, changed in place.
pub fn window(ctx: &egui::Context, open: &mut bool, view: &mut DataView, shading: &mut HexShading, sample: Option<u32>) -> bool {
    let before = view.clone();
    let mut keep_open = *open;
    dialog::window(ctx, "View properties")
        .open(&mut keep_open)
        .collapsible(false)
        .resizable(false)
        .default_width(460.)
        .anchor(egui::Align2::RIGHT_TOP, egui::vec2(-20.0, crate::app::placing::tool_top(ctx)))
        .show(ctx, |ui| {
            ui.spacing_mut().item_spacing.y = 6.;
            dialog::heading(ui, "Cell format");
            ui.horizontal_wrapped(|ui| {
                bar(ui, view);
            });
            ui.checkbox(&mut view.rescale_columns, "Keep bytes per row when the width changes")
                .on_hover_text("16 columns of 8-bit become 8 columns of 16-bit");
            ui.separator();
            dialog::heading(ui, "Value scaling");
            egui::Grid::new("view-scale").num_columns(2).spacing([12.0, 6.0]).show(ui, |ui| {
                let factor = ui.label("Factor");
                ui.add(crate::spin::Spin::new(&mut view.factor).step(0.001).max_decimals(9)).labelled_by(factor.id);
                ui.end_row();
                let offset = ui.label("Offset");
                ui.add(crate::spin::Spin::new(&mut view.offset).step(1.0).max_decimals(9)).labelled_by(offset.id);
                ui.end_row();
                let decimals = ui.label("Decimals");
                ui.horizontal(|ui| {
                    let mut auto = view.precision.is_none();
                    if ui.checkbox(&mut auto, "auto").changed() {
                        view.precision = if auto { None } else { Some(view.digits() as u8) };
                    }
                    if let Some(p) = &mut view.precision {
                        ui.add(crate::spin::Spin::new(p).range(0..=9)).labelled_by(decimals.id);
                    }
                });
                ui.end_row();
                let unit = ui.label("Unit");
                ui.add(egui::TextEdit::singleline(&mut view.unit).desired_width(96.0)).labelled_by(unit.id);
                ui.end_row();
            });
            dialog::preview(ui, |ui| {
                if let Some(raw) = sample {
                    let stored = view.mode.number(raw, view.signed);
                    ui.horizontal_wrapped(|ui| {
                        ui.label("At the cursor");
                        ui.monospace(format!("{stored}  →  {} {}", view.format_value(raw), view.unit));
                    });
                }
                ui.weak("Decimal values use stored number × factor + offset. Hex and binary show the stored number.");
            });
            ui.separator();
            dialog::heading(ui, "Shading");
            ui.checkbox(&mut shading.fade_code, FADE_CODE).on_hover_text(FADE_CODE_TIP);
            ui.checkbox(&mut shading.shade_values, SHADE_VALUES).on_hover_text(SHADE_VALUES_TIP);
            ui.checkbox(&mut shading.checksum_coverage, COVERAGE).on_hover_text(COVERAGE_TIP);
            dialog::actions(ui, |ui| {
                if dialog::primary(ui, "Done", true).clicked() {
                    *open = false;
                }
                if dialog::secondary(ui, "Reset factor and offset", true).clicked() {
                    view.factor = 1.0;
                    view.offset = 0.0;
                    view.precision = None;
                    view.ignore_factor = false;
                }
            });
        });
    if ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
        keep_open = false;
    }
    *open &= keep_open;
    *view != before
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui_kittest::Harness;
    use egui_kittest::kittest::Queryable;

    #[test]
    fn the_properties_window_has_the_shading_switches() {
        let mut h = Harness::builder().with_size([900.0, 700.0]).build_ui_state(
            |ui, shading: &mut HexShading| {
                window(ui.ctx(), &mut true, &mut DataView::default(), shading, None);
            },
            HexShading::default(),
        );
        h.run();
        h.get_by_label(FADE_CODE).click();
        h.run();
        assert!(!h.state().fade_code);
    }

    #[test]
    fn the_bar_switches_width_order_base_and_toggles() {
        let mut h = Harness::builder().with_size([900.0, 60.0]).build_ui_state(
            |ui, view: &mut DataView| {
                ui.horizontal(|ui| {
                    bar(ui, view);
                });
            },
            DataView::default(),
        );
        h.get_by_label("16").click();
        h.run();
        assert_eq!(h.state().mode, DataMode::U16HiLo);
        h.get_by_label("LoHi").click();
        h.run();
        assert_eq!(h.state().mode, DataMode::U16LoHi);
        h.get_by_label("Float").click();
        h.run();
        assert_eq!(h.state().mode, DataMode::F32LoHi, "the byte order is kept");
        h.get_by_label("Dec").click();
        h.run();
        assert_eq!(h.state().base, Base::Decimal);
        h.get_by_label("Difference").click();
        h.run();
        assert_eq!(h.state().show, Show::Difference);
        h.get_by_label("%").click();
        h.run();
        assert_eq!(h.state().show, Show::Percent, "one display at a time");
        h.get_by_label("%").click();
        h.run();
        assert_eq!(h.state().show, Show::Current);
    }
}
