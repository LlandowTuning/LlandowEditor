//! Two raw files become one normal project image. Never use source paths
//! from a project as export destinations.

use std::path::PathBuf;

use eframe::egui;
use le_core::formats::chips::{ChipLayout, Order};
use le_core::project::{fsio, model::MAX_ELEMENT_BYTES};
use le_ui::dialog;

use crate::EditorWindow;
use crate::chrome::icon;
use crate::kit;

mod export;
#[cfg(test)]
mod tests;
pub(crate) use export::Split;

const LAYOUT: &str = "twoChipLayout";
const HIGH_SOURCE: &str = "highChipImportSource";

pub(crate) struct Source {
    pub high: PathBuf,
    pub layout: ChipLayout,
    /// LOW then HIGH. Conversion takes the buffers, leaving only metadata for project creation.
    pub data: [Vec<u8>; 2],
}

impl Source {
    pub fn record(&self, properties: &mut std::collections::BTreeMap<String, String>) {
        // The regular import source records LOW. Project properties travel with
        // the Original and are preserved by version switches and project imports.
        properties.insert(HIGH_SOURCE.into(), le_core::project::versions::import_source_path(&self.high));
        properties.insert(LAYOUT.into(), serde_json::to_string(&self.layout).expect("numeric chip layout"));
    }
}

struct Chip {
    path: PathBuf,
    resolved: PathBuf,
    data: Vec<u8>,
}

impl Chip {
    fn read(path: PathBuf) -> Result<Self, String> {
        if !path.is_file() {
            return Err(format!("Choose a regular file for {}.", path.display()));
        }
        let resolved = path.canonicalize().map_err(|e| format!("Could not open {}. {e}", path.display()))?;
        let data =
            fsio::read_bounded(&resolved, MAX_ELEMENT_BYTES as u64).map_err(|e| format!("Could not read {}. {e}", path.display()))?;
        if data.is_empty() {
            return Err(format!("{} is empty.", path.display()));
        }
        Ok(Self { path, resolved, data })
    }
}

pub(crate) struct Import {
    root: PathBuf,
    low: Option<Chip>,
    high: Option<Chip>,
    order: Order,
    problem: Option<String>,
}

enum Action {
    Cancel,
    Combine(PathBuf, Source),
}

impl Import {
    pub fn new(root: PathBuf) -> Self {
        Self { root, low: None, high: None, order: Order::default(), problem: None }
    }

    fn layout(&self) -> Result<ChipLayout, &'static str> {
        let (Some(low), Some(high)) = (&self.low, &self.high) else { return Err("Choose both chip files.") };
        if low.resolved == high.resolved {
            return Err("Choose a different file for each chip.");
        }
        let layout = ChipLayout { order: self.order, low_len: low.data.len(), high_len: high.data.len() };
        layout.size()?;
        Ok(layout)
    }

    fn pick(ui: &mut egui::Ui, label: &str, chip: &mut Option<Chip>, problem: &mut Option<String>) {
        if kit::command(ui, icon::FOLDER_OPEN, &format!("Choose {label}…"), false, true).clicked()
            && let Some(path) = rfd::FileDialog::new().set_title(format!("Choose the raw {label} chip file")).pick_file()
        {
            match Chip::read(path) {
                Ok(c) => {
                    *chip = Some(c);
                    *problem = None;
                }
                Err(e) => {
                    *chip = None;
                    *problem = Some(e);
                }
            }
        }
        ui.allocate_ui_with_layout(egui::vec2(220.0, 20.0), egui::Layout::left_to_right(egui::Align::Center), |ui| {
            ui.set_width(220.0);
            if let Some(c) = chip {
                ui.add(egui::Label::new(c.path.file_name().unwrap_or_default().to_string_lossy()).truncate())
                    .on_hover_text(c.path.display().to_string());
            } else {
                ui.weak("No file selected");
            }
        });
        ui.label(chip.as_ref().map(|c| format!("{} bytes", c.data.len())).unwrap_or_default());
        ui.end_row();
    }

    fn show(&mut self, ctx: &egui::Context) -> Option<Action> {
        let mut result = None;
        let mut open = true;
        dialog::window(ctx, "New from LOW/HIGH files")
            .open(&mut open)
            .default_width(540.0)
            .default_pos(ctx.content_rect().center() - egui::vec2(240.0, 200.0))
            .collapsible(false)
            .resizable(false)
            .show(ctx, |ui| {
                ui.label("Choose two raw binary files to edit as a single image.");
                ui.add_space(6.0);
                egui::Grid::new("chip-paths").num_columns(3).spacing([12.0, 6.0]).show(ui, |ui| {
                    Self::pick(ui, "LOW", &mut self.low, &mut self.problem);
                    Self::pick(ui, "HIGH", &mut self.high, &mut self.problem);
                });
                if kit::command(ui, icon::SWITCH, "Swap files", false, true).clicked() {
                    std::mem::swap(&mut self.low, &mut self.high);
                }
                ui.separator();
                dialog::heading(ui, "Byte order in the editor");
                for order in Order::ALL {
                    ui.radio_value(&mut self.order, order, order.label());
                }
                ui.separator();
                let layout = self.layout();
                if let Some(error) = &self.problem {
                    kit::notice(ui, icon::WARNING, ui.visuals().error_fg_color, error);
                } else if let Ok(l) = layout {
                    ui.label(format!("Combined image · {} bytes. Review the conversion next.", l.low_len + l.high_len));
                } else if let Err(why) = layout {
                    ui.label(why);
                }
                ui.weak("Export can split the edited image using the same order and sizes.");
                dialog::actions(ui, |ui| {
                    if dialog::secondary(ui, "Cancel", true).clicked() {
                        result = Some(Action::Cancel);
                    }
                    if dialog::primary(ui, "Combine files", layout.is_ok()).clicked()
                        && let Ok(layout) = layout
                        && let (Some(low), Some(high)) = (self.low.take(), self.high.take())
                    {
                        result = Some(Action::Combine(low.path, Source { high: high.path, layout, data: [low.data, high.data] }));
                    }
                });
            });
        if open { result } else { Some(Action::Cancel) }
    }
}

impl EditorWindow {
    pub(crate) fn chip_dialog(&mut self, ctx: &egui::Context) {
        let Some(action) = self.tools.chips.as_mut().and_then(|import| import.show(ctx)) else { return };
        let root = self.tools.chips.take().unwrap().root;
        if let Action::Combine(low, source) = action {
            self.begin_incoming(vec![low], crate::services::converting::Purpose::New { root, destination: None, chips: Some(source) });
        }
    }
}
