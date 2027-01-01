//! The data inspector: a panel showing the bytes at the hex view's cursor as
//! every type at once. It only reads, and only a few bytes, so it asks again
//! each frame and keeps nothing.

use le_core::inspect::{self, Kind};

use crate::grid::HexGrid;
use crate::*;

pub(crate) const TIP: &str = "Show or hide the bytes at the cursor read as every type at once";

/// One type, its value in the view's byte order and in the other one. An 8-bit
/// type, the bits and the text have no byte order, so only the first is set.
#[derive(Debug, PartialEq)]
pub(crate) struct Row {
    pub name: &'static str,
    pub now: [Option<String>; 2],
    /// The same readings of the baseline, where they differ.
    pub was: [Option<String>; 2],
    ordered: bool,
}

/// The panel's rows at `at`. `hilo` is the byte order of the first column.
pub(crate) fn rows(data: &[u8], baseline: &[u8], at: usize, hilo: bool, base: le_core::view::Base) -> Vec<Row> {
    let row = |name, ordered: bool, read: &dyn Fn(&[u8], bool) -> Option<String>| {
        let columns = |bytes: &[u8]| [read(bytes, hilo), if ordered { read(bytes, !hilo) } else { None }];
        let now = columns(data);
        let mut was = columns(baseline);
        for (was, now) in was.iter_mut().zip(&now) {
            if was == now {
                *was = None;
            } else if was.is_none() {
                // The baseline's byte does not print where the current one does.
                *was = Some("—".into());
            }
        }
        Row { name, now, was, ordered }
    };
    let mut out: Vec<Row> =
        Kind::ALL.iter().map(|&k| row(k.label(), k.width() > 1, &|bytes, hilo| inspect::number(bytes, at, k, hilo, base))).collect();
    out.push(row("Binary", false, &|bytes, _| inspect::bits(bytes, at)));
    out.push(row("Text", false, &|bytes, _| inspect::text(bytes, at)));
    out
}

/// One value: a click copies it. A dash stands for a value that cannot be read.
fn value(ui: &mut egui::Ui, name: &str, text: Option<&String>, weak: bool) {
    let Some(text) = text else {
        ui.weak("—");
        return;
    };
    let mut shown = egui::RichText::new(text).monospace();
    if weak {
        shown = shown.weak();
    }
    let response = ui.add(egui::Button::new(shown).frame(false).wrap_mode(egui::TextWrapMode::Extend)).on_hover_text("Click to copy");
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, format!("{name}: {text}")));
    if response.clicked() {
        ui.ctx().copy_text(text.clone());
    }
}

/// Draw the panel at the right edge. Returns true when its close button is used.
pub(crate) fn show(ui: &mut egui::Ui, grid: &HexGrid) -> bool {
    let mut close = false;
    egui::Panel::right("data-inspector").resizable(true).default_size(340.).show(ui, |ui| {
        ui.horizontal(|ui| {
            ui.strong("Data inspector");
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let button = ui.small_button("Close");
                button.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, "Close data inspector"));
                close = button.clicked();
            });
        });
        let at = grid.cursor;
        ui.monospace(format!("offset {at:08X}"));
        ui.separator();
        let hilo = grid.view.hilo();
        let order = |hilo| if hilo { "HiLo" } else { "LoHi" };
        let columns = [order(hilo), order(!hilo)];
        let rows = rows(grid.image.data(), grid.image.baseline(), at, hilo, grid.view.base);
        egui::ScrollArea::both().auto_shrink([false, false]).show(ui, |ui| {
            egui::Grid::new("data-inspector-values").num_columns(3).striped(true).spacing([14.0, 3.0]).show(ui, |ui| {
                ui.label("");
                for column in columns {
                    ui.weak(column);
                }
                ui.end_row();
                for row in &rows {
                    let name = |column: usize| if row.ordered { format!("{} {}", row.name, columns[column]) } else { row.name.to_string() };
                    let count = if row.ordered { 2 } else { 1 };
                    ui.label(row.name);
                    for (column, now) in row.now.iter().take(count).enumerate() {
                        value(ui, &name(column), now.as_ref(), false);
                    }
                    ui.end_row();
                    if row.was.iter().any(Option::is_some) {
                        let label = grid.image.baseline_label();
                        ui.weak(format!("  {}", label.to_lowercase()));
                        for (column, was) in row.was.iter().take(count).enumerate() {
                            match was {
                                Some(was) => value(ui, &format!("{label} {}", name(column)), Some(was), true),
                                None => {
                                    ui.label("");
                                }
                            }
                        }
                        ui.end_row();
                    }
                }
            });
        });
    });
    close
}

impl EditorWindow {
    pub(crate) fn data_inspector(&mut self, ui: &mut egui::Ui) {
        if self.settings.data_inspector_open && show(ui, &self.grid) {
            self.toggle_data_inspector();
        }
    }

    pub(crate) fn toggle_data_inspector(&mut self) {
        self.settings.data_inspector_open = !self.settings.data_inspector_open;
        self.settings.save();
    }
}

#[cfg(test)]
mod tests;
