//! The Smooth button's options. S always smooths fully in both directions.
use super::*;
use maps::SmoothOptions;

/// Kept in egui's memory, so every map window shares them until the editor closes.
fn options_id() -> egui::Id {
    egui::Id::unique("map-smooth-options")
}

pub(in crate::maps_ui) fn options(ctx: &egui::Context) -> SmoothOptions {
    ctx.data(|d| d.get_temp(options_id())).unwrap_or_default()
}

/// The options in words, for the button's tooltip.
pub(in crate::maps_ui) fn describe(o: &SmoothOptions) -> String {
    let along = match o.along {
        None => "both directions",
        Some(Along::Rows) => "along rows",
        Some(Along::Columns) => "along columns",
    };
    format!("{} %, {along}{}", o.strength, if o.keep_edges { ", edge cells kept" } else { "" })
}

pub(in crate::maps_ui) fn smooth(map: &MapDef, win: &mut MapWindow, grid: &mut HexGrid, options: &SmoothOptions) {
    let cells = maps::smooth_with(map, &grid.image, win.corners(), options);
    commit_values(map, win, grid, &cells, "smooth");
}

/// The options themselves. True when one changed.
pub(in crate::maps_ui) fn options_menu(ui: &mut Ui) -> bool {
    let before = options(ui.ctx());
    let mut o = before;
    ui.set_min_width(200.0);
    ui.strong("Smooth button");
    ui.horizontal(|ui| {
        let l = ui.label("Strength");
        ui.add(egui::Slider::new(&mut o.strength, 0.0..=100.0).step_by(1.0).suffix(" %")).labelled_by(l.id);
    });
    for (along, label, tip) in [
        (None, "Both directions", "Each cell towards all its neighbours"),
        (Some(Along::Rows), "Along rows only", "Each cell towards its left and right neighbours"),
        (Some(Along::Columns), "Along columns only", "Each cell towards the cells above and below"),
    ] {
        ui.radio_value(&mut o.along, along, label).on_hover_text(tip);
    }
    ui.checkbox(&mut o.keep_edges, "Keep edge cells").on_hover_text("Leave the outer cells of the selection as they are");
    if ui.add_enabled(o != SmoothOptions::default(), egui::Button::new("Reset options")).clicked() {
        o = SmoothOptions::default();
    }
    ui.weak("S always smooths at 100 % in both directions.");
    if o != before {
        ui.data_mut(|d| d.insert_temp(options_id(), o));
    }
    o != before
}
