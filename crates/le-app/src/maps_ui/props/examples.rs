//! Scaling from examples: pairs of a stored number and the value it shows, the
//! line fitted to them, and how far each pair is from it.

use eframe::egui::{self, Ui};
use le_core::maps::fitting::{LineFit, fit_line};

const MAX_ROWS: usize = 50;

/// The pairs as typed. Rows left empty are not used.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Examples {
    pub(super) rows: Vec<[String; 2]>,
}

impl Default for Examples {
    fn default() -> Self {
        Self { rows: vec![Default::default(); 3] }
    }
}

impl Examples {
    /// The rows in use (their places in the list) and the line fitted to them.
    fn fit(&self) -> Result<(Vec<usize>, LineFit), String> {
        let number = |t: &str| t.trim().replace(',', ".").parse::<f64>().ok().filter(|v| v.is_finite());
        let (mut used, mut pairs) = (Vec::new(), Vec::new());
        for (i, [stored, value]) in self.rows.iter().enumerate() {
            if stored.trim().is_empty() && value.trim().is_empty() {
                continue;
            }
            let (Some(x), Some(y)) = (number(stored), number(value)) else {
                return Err(format!("Pair {} needs two numbers.", i + 1));
            };
            used.push(i);
            pairs.push((x, y));
        }
        if pairs.len() < 2 {
            return Err("Fill in two or more pairs.".into());
        }
        let fit = fit_line(&pairs).map_err(|e| format!("These pairs give no scaling: {e}."))?;
        Ok((used, fit))
    }

    /// Returns the factor and offset when the user takes them.
    pub(super) fn show(&mut self, ui: &mut Ui, unit: &str) -> Option<(f64, f64)> {
        egui::CollapsingHeader::new("Factor and offset from examples").show(ui, |ui| self.fields(ui, unit.trim())).body_returned.flatten()
    }

    fn fields(&mut self, ui: &mut Ui, unit: &str) -> Option<(f64, f64)> {
        let mut take = None;
        egui::Frame::group(ui.style()).show(ui, |ui| {
            ui.weak("Stored numbers and the values they should show. With more than two, the line that comes closest to them all is used.");
            let fit = self.fit();
            let largest = fit.as_ref().ok().and_then(|(_, f)| f.largest()).filter(|(_, e)| *e != 0.0).map(|(i, _)| i);
            let mut remove = None;
            let removable = self.rows.len() > 2;
            egui::Grid::new("scaling-examples").num_columns(5).spacing([8.0, 4.0]).show(ui, |ui| {
                ui.label("");
                for title in ["stored", "should show", "shows", "error"] {
                    ui.weak(title);
                }
                ui.end_row();
                for (i, [stored, value]) in self.rows.iter_mut().enumerate() {
                    let l = ui.label(format!("Pair {}", i + 1));
                    ui.add(egui::TextEdit::singleline(stored).desired_width(80.0)).labelled_by(l.id);
                    ui.add(egui::TextEdit::singleline(value).desired_width(80.0)).labelled_by(l.id);
                    let at = fit.as_ref().ok().and_then(|(used, f)| used.iter().position(|u| *u == i).map(|k| (k, f)));
                    if let Some((k, f)) = at {
                        let error = f.errors[k];
                        let wanted: f64 = value.trim().replace(',', ".").parse().unwrap_or_default();
                        ui.monospace(short(wanted + error, 7));
                        let text = egui::RichText::new(signed(error)).monospace();
                        ui.label(if largest == Some(k) { text.color(crate::theme::pal().warning()) } else { text });
                    } else {
                        ui.label("");
                        ui.label("");
                    }
                    if removable && ui.small_button("Remove").on_hover_text(format!("Remove pair {}", i + 1)).clicked() {
                        remove = Some(i);
                    }
                    ui.end_row();
                }
            });
            if let Some(i) = remove {
                self.rows.remove(i);
                return;
            }
            if ui.add_enabled(self.rows.len() < MAX_ROWS, egui::Button::new("Add a pair")).clicked() {
                self.rows.push(Default::default());
            }
            match fit {
                Ok((used, f)) => {
                    ui.monospace(format!("value = stored × {} + {}", f.factor, f.offset));
                    if let Some((k, error)) = f.largest() {
                        ui.label(if short(error, 3) == "0" {
                            "Every pair fits.".to_string()
                        } else {
                            format!("Largest error {} at pair {}", format!("{} {unit}", signed(error)).trim_end(), used[k] + 1)
                        });
                    }
                    if ui.button("Apply factor and offset").on_hover_text("Fill in the map's factor and offset").clicked() {
                        take = Some((f.factor, f.offset));
                    }
                }
                Err(e) if e.starts_with("Fill in") => {
                    ui.weak(e);
                }
                Err(e) => {
                    ui.colored_label(crate::theme::pal().warning(), e);
                }
            }
        });
        take
    }
}

/// `v` to so many significant digits; what rounding leaves behind is 0.
fn short(v: f64, digits: usize) -> String {
    if v.abs() < 1e-9 {
        return "0".into();
    }
    format!("{v:.*e}", digits.saturating_sub(1)).parse::<f64>().unwrap_or(v).to_string()
}

fn signed(v: f64) -> String {
    let text = short(v, 3);
    if text == "0" || text.starts_with('-') { text } else { format!("+{text}") }
}
