//! Shared Hex view controls. Window-specific actions and target selection
//! stay with the caller.
use super::{
    Action, Base, Cmd, DataView, Ico, Show, byte_order, current_original, egui, group, icon, key_hints, large, small, stack, width_button,
};
use crate::{
    grid::{self, HexGrid},
    plot::Plot2D,
};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Host {
    Editor,
    Compare,
}

pub(crate) fn zoom_controls(ui: &mut egui::Ui, zoom: f32, show_plot: bool, plot_all: bool, out: &mut Vec<Cmd>) {
    group(ui, "Hex zoom", |ui| {
        stack(ui, |ui| {
            if small(ui, icon::ZOOM_IN, "Zoom in", "Larger text, fewer rows  (Ctrl+wheel up)", false, zoom < crate::grid::ZOOM_MAX) {
                out.push(Cmd::ZoomIn);
            }
            if small(ui, icon::ZOOM_OUT, "Zoom out", "Smaller text, more on screen  (Ctrl+wheel down)", false, zoom > crate::grid::ZOOM_MIN)
            {
                out.push(Cmd::ZoomOut);
            }
            let pct = format!("{:.0}%", zoom * 100.0);
            if small(ui, icon::SYNC, &pct, "Back to 100%", false, zoom != 1.0) {
                out.push(Cmd::ZoomReset);
            }
        });
    });
    group(ui, "2D zoom", |ui| {
        stack(ui, |ui| {
            if small(
                ui,
                icon::ZOOM_IN,
                "Zoom in ",
                "Fewer cells across the 2D view, around the cursor  (Ctrl+wheel over it)",
                false,
                show_plot,
            ) {
                out.push(Cmd::PlotZoomIn);
            }
            if small(ui, icon::ZOOM_OUT, "Zoom out ", "More cells across the 2D view  (Ctrl+wheel over it)", false, show_plot && !plot_all)
            {
                out.push(Cmd::PlotZoomOut);
            }
            if small(ui, icon::CHART, "Whole file", "The whole file across the 2D view", false, show_plot && !plot_all) {
                out.push(Cmd::PlotWhole);
            }
        });
    });
}

pub(crate) fn format_controls(ui: &mut egui::Ui, v: &DataView, host: Host, out: &mut Vec<Cmd>) {
    width_controls(ui, v, host, out);
    number_controls(ui, v, host, out);
    display_controls(ui, v, out);
}

fn width_controls(ui: &mut egui::Ui, v: &DataView, host: Host, out: &mut Vec<Cmd>) {
    let hint = key_hints(ui);
    let (w, float) = (v.mode.width(), v.mode.is_float());
    group(ui, "Cell width", |ui| {
        for (label, width, fl, tip) in [
            ("8-bit", 1, false, "8-bit: one byte a cell"),
            ("16-bit", 2, false, "16-bit: two bytes a cell"),
            ("32-bit", 4, false, "32-bit: four bytes a cell"),
            ("Float", 4, true, "Float: 32-bit floating point"),
        ] {
            let tip = if host == Host::Editor { hint(Action::NextWidth, tip) } else { tip.to_string() };
            if width_button(ui, label, width, fl, &tip, w == width && float == fl, true) {
                out.push(Cmd::Width(width, fl));
            }
        }
    });
}

fn number_controls(ui: &mut egui::Ui, v: &DataView, host: Host, out: &mut Vec<Cmd>) {
    let (w, float) = (v.mode.width(), v.mode.is_float());
    group(ui, "Number", |ui| {
        stack(ui, |ui| {
            let hilo = v.hilo();
            if byte_order(ui, hilo, w > 1) {
                out.push(Cmd::HiLo(!hilo));
            }
            if small(ui, Ico::Badge("±"), "Signed", "Values below zero", v.signed, !float) {
                out.push(Cmd::Signed);
            }
        });
        stack(ui, |ui| {
            for (base, label, badge) in [(Base::Hex, "Hex", "0x"), (Base::Decimal, "Decimal", "10"), (Base::Binary, "Binary", "01")] {
                if small(ui, Ico::Badge(badge), label, "", v.base == base, true) {
                    out.push(Cmd::Base(base));
                }
            }
        });
        if host == Host::Editor
            && large(
                ui,
                icon::CALC,
                "View properties…",
                &key_hints(ui)(Action::ViewProperties, "Factor, offset, decimals and unit"),
                false,
                true,
            )
        {
            out.push(Cmd::ViewProperties);
        }
    });
}

fn display_controls(ui: &mut egui::Ui, v: &DataView, out: &mut Vec<Cmd>) {
    group(ui, "Show", |ui| {
        stack(ui, |ui| {
            if current_original(ui, v.show, true) {
                out.push(Cmd::Show(super::after_current_original(v.show)));
            }
            for (show, label, tip) in [
                (Show::Difference, "Difference", "Now minus this file's original"),
                (Show::Percent, "Difference %", "Change from this file's original in percent"),
            ] {
                if small(ui, icon::DIFF, label, tip, v.show == show, true) {
                    out.push(Cmd::Show(show));
                }
            }
        });
    });
}

/// Apply commands to each target's own view. Changing width on Both retains
/// the two byte orders even when they differ.
pub(crate) fn apply(cmd: &Cmd, grid: &mut HexGrid, plot: &mut Plot2D) {
    let mut update = |change: &dyn Fn(&mut DataView)| {
        let mut view = grid.view.clone();
        change(&mut view);
        grid.set_view(view);
    };
    match *cmd {
        Cmd::ZoomIn => grid.set_zoom(grid.zoom * grid::ZOOM_STEP),
        Cmd::ZoomOut => grid.set_zoom(grid.zoom / grid::ZOOM_STEP),
        Cmd::ZoomReset => grid.set_zoom(1.0),
        Cmd::Columns(n) => grid.set_columns(n),
        Cmd::RightPane(pane) => grid.right = pane,
        Cmd::PlotZoomIn => plot.zoom_at_cursor(0.5, grid),
        Cmd::PlotZoomOut => plot.zoom_at_cursor(2.0, grid),
        Cmd::PlotWhole => plot.zoom_at_cursor(1.0e9, grid),
        Cmd::Width(width, float) => update(&|v| v.mode = le_core::DataMode::of(width, float, v.hilo())),
        Cmd::HiLo(hilo) => update(&|v| {
            v.mode = le_core::DataMode::of(v.mode.width(), v.mode.is_float(), hilo);
            v.prefer_hilo = hilo;
        }),
        Cmd::Signed => update(&|v| v.signed = !v.signed),
        Cmd::Base(base) => update(&|v| v.base = base),
        Cmd::Show(show) => update(&|v| v.show = show),
        Cmd::PauseReference(paused) => grid.ask_reference_pause(paused),
        _ => debug_assert!(false, "not a Hex view command: {cmd:?}"),
    }
}
