use super::*;
use maps::selection_fill::{self, Cell, Fill};

#[derive(Default, Clone, PartialEq)]
struct Inputs {
    weighted: bool,
    formula: String,
    adjustments: [String; 4],
    percent: bool,
    original: bool,
}

impl Inputs {
    fn operation(&self) -> Result<Fill<'_>, String> {
        if !self.weighted {
            return Ok(Fill::Formula(self.formula.trim()));
        }
        let mut adjustments = [0.; 4];
        for (value, text) in adjustments.iter_mut().zip(&self.adjustments) {
            if !text.trim().is_empty() {
                *value = text.trim().replace(',', ".").parse::<f64>().map_err(|_| "Enter a number for each adjustment.")?;
            }
        }
        Ok(Fill::Weighted { adjustments, percent: self.percent, from_original: self.original })
    }
}

struct Review {
    target: HeldEdit,
    cells: Vec<Cell>,
    allow_clipped: bool,
}

#[derive(Default)]
pub(in crate::maps_ui) struct FillPanel {
    inputs: Inputs,
    initial_focus_given: bool,
    review: Option<Review>,
    problem: Option<String>,
}

pub(in crate::maps_ui) fn fill_box(ui: &mut Ui, map: &MapDef, win: &mut MapWindow, grid: &mut HexGrid) -> bool {
    let Some(mut panel) = win.fill.take() else { return false };
    if panel.review.as_ref().is_some_and(|p| !p.target.current(map, win, grid)) {
        panel.review = None;
        panel.problem = Some(EXPIRED.into());
    }
    let mut closed = false;
    let mut apply = false;
    let mut took = false;
    egui::Frame::group(ui.style()).show(ui, |ui| {
        let previous = panel.inputs.clone();
        let input = &mut panel.inputs;
        ui.horizontal_wrapped(|ui| {
            ui.strong("Fill selection");
            ui.selectable_value(&mut input.weighted, false, "Formula");
            ui.selectable_value(&mut input.weighted, true, "Weighted corners");
            closed = ui.button("Cancel fill").clicked();
        });
        if input.weighted {
            ui.weak("Adjust the four corners. Blank means zero. Values between them follow the axis spacing.");
            let maps::Edges { top: r0, left: c0, bottom: r1, right: c1 } = win.corners().edges();
            ui.horizontal_wrapped(|ui| {
                for (i, label) in ["Top left", "Top right", "Bottom left", "Bottom right"].into_iter().enumerate() {
                    let enabled = (i % 2 == 0 || c1 > c0) && (i < 2 || r1 > r0);
                    let l = ui.label(label);
                    ui.add_enabled(enabled, egui::TextEdit::singleline(&mut input.adjustments[i]).hint_text("0").desired_width(51.))
                        .labelled_by(l.id);
                }
                ui.checkbox(&mut input.percent, "Percent");
                ui.checkbox(&mut input.original, "From Original");
            });
        } else {
            ui.weak("Use X, Y, row, col, current, original, original_x and original_y. Row and column start at 1. Original uses the marked version.");
            let l = ui.label("Fill formula");
            let field =
                ui.add(egui::TextEdit::singleline(&mut input.formula).hint_text("X + Y").desired_width(f32::INFINITY)).labelled_by(l.id);
            if !panel.initial_focus_given || previous.weighted {
                field.request_focus();
                panel.initial_focus_given = true;
            }
        }
        if *input != previous {
            panel.review = None;
            panel.problem = None;
            took = true;
        }
        if ui.add_enabled(win.writable, egui::Button::new("Preview fill")).clicked() {
            took = true;
            panel.problem = None;
            panel.review = None;
            match input.operation().and_then(|fill| selection_fill::preview(map, &grid.image, win.corners(), fill)) {
                Ok(p) => {
                    panel.review =
                        Some(Review { target: HeldEdit::new(map, win, grid, None, p.proposal), cells: p.cells, allow_clipped: false })
                }
                Err(problem) => panel.problem = Some(problem),
            }
        }
        if let Some(problem) = &panel.problem {
            ui.colored_label(ui.visuals().warn_fg_color, problem);
        }
        if let Some(review) = &mut panel.review {
            let p = &review.target.proposal;
            ui.label(p.summary());
            egui::ScrollArea::both().id_salt("fill_preview").max_height(92.).show_rows(
                ui,
                ui.text_style_height(&egui::TextStyle::Monospace),
                review.cells.len(),
                |ui, rows| {
                    for i in rows {
                        let c = &review.cells[i];
                        let rounded = if c.stored == c.requested { String::new() } else { format!(" (stored as {})", c.stored) };
                        ui.monospace(format!(
                            "R{} C{}   X {}   Y {}   Original X {}   Original Y {}   Original {}   Current {} → {}{rounded}",
                            c.row, c.column, c.x, c.y, c.original_x, c.original_y, c.original, c.current, c.requested
                        ));
                    }
                },
            );
            if p.clamped > 0 {
                ui.checkbox(&mut review.allow_clipped, format!("Allow clipping {} values", p.clamped));
            }
            let enabled = !p.is_empty() && (p.clamped == 0 || review.allow_clipped);
            apply = ui.add_enabled(enabled, egui::Button::new("Apply fill")).clicked();
        }
    });
    if apply && let Some(review) = panel.review.take() {
        if review.target.current(map, win, grid) {
            win.confirm = None;
            win.pending = None;
            win.paste_review = None;
            grid.changes.seal();
            win.commit_cells(grid, review.target.proposal);
        } else {
            win.note = Some(EXPIRED.into());
        }
        return true;
    }
    if !closed {
        win.fill = Some(panel);
    }
    closed || took
}
