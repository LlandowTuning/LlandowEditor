//! The differences list (`U` / `Ctrl+U`, SPEC3 HEX-9): every changed run,
//! kept in step with the hex view. The run under the cursor is highlighted
//! and scrolled into view; clicking a run jumps there and selects it.

use eframe::egui::{self, RichText};
use le_ui::dialog;

use crate::grid::HexGrid;
mod cells;

#[derive(Default)]
pub struct DiffList {
    pub open: bool,
    cells: cells::Cells,
    individual: bool,
    /// Saving the changes as a file and applying such a file.
    pub changes: crate::compare::changes_file::ChangesFileUi,
    /// The run the list last scrolled to, so it follows the cursor without
    /// fighting the user's own scrolling.
    followed: Option<usize>,
}

impl DiffList {
    pub fn toggle(&mut self) {
        self.open = !self.open;
        self.followed = None;
    }

    pub fn show(&mut self, ctx: &egui::Context, grid: &mut HexGrid) {
        if !self.open {
            return;
        }
        let mode = grid.view.mode;
        let w = mode.width();
        let cursor = grid.cursor;
        let (count, bytes, here) = {
            let d = grid.diffs();
            // The run holding any byte of the cursor cell.
            let here = (cursor..cursor + w).find_map(|o| d.index_at(o));
            (d.len(), d.bytes(), here)
        };
        let mut open = true;
        let mut clicked = None;
        let (mut save_changes, mut apply_changes) = (false, false);
        dialog::window(ctx, "Differences")
            .open(&mut open)
            .default_size([512.0, 420.0])
            .anchor(egui::Align2::RIGHT_BOTTOM, egui::vec2(-24.0, -40.0))
            .show(ctx, |ui| {
                ui.horizontal_wrapped(|ui| {
                    if grid.row_filter_active() {
                        if ui.button("Show all rows").on_hover_text("Every row of the hex view again").clicked() {
                            grid.set_row_filter(None);
                        }
                    } else if count > 0
                        && ui
                            .button("Only rows with differences")
                            .on_hover_text("Hide the hex view's rows that hold no difference")
                            .clicked()
                    {
                        grid.show_difference_rows();
                    }
                    save_changes = count > 0
                        && ui
                            .button("Save changes as a file…")
                            .on_hover_text("Write the changed runs to a file that can be applied to another project or on another computer")
                            .clicked();
                    apply_changes = ui
                        .button("Apply changes from a file…")
                        .on_hover_text("Review a file of saved changes against this file, then apply the runs that fit")
                        .clicked();
                });
                if let Some(problem) = &self.changes.problem {
                    crate::kit::notice(ui, crate::chrome::icon::WARNING, ui.visuals().error_fg_color, problem);
                }
                if count == 0 {
                    ui.weak("Nothing has changed.");
                    return;
                }
                dialog::heading(
                    ui,
                    &format!(
                        "{count} changed run{}, {bytes} byte{}, against {}",
                        if count == 1 { "" } else { "s" },
                        if bytes == 1 { "" } else { "s" },
                        grid.image.baseline_label()
                    ),
                );
                ui.horizontal(|ui| {
                    ui.selectable_value(&mut self.individual, false, "Byte runs");
                    ui.selectable_value(&mut self.individual, true, "Cells and thresholds");
                });
                if self.individual {
                    self.cells.show(ui, grid);
                    return;
                }
                ui.label(RichText::new("E first · V previous · N next · L last").weak());
                ui.separator();
                let row_h = (ui.text_style_height(&egui::TextStyle::Monospace) + 4.0).max(ui.spacing().interact_size.y);
                let stride = row_h + ui.spacing().item_spacing.y;
                let mut area = egui::ScrollArea::vertical().auto_shrink([false, false]);
                if let Some(at) = here
                    && here != self.followed
                {
                    // Keep the cursor's run in view, a few rows down from the top.
                    area = area.vertical_scroll_offset(at.saturating_sub(3) as f32 * stride);
                    self.followed = here;
                }
                area.show_rows(ui, row_h, count, |ui, rows| {
                    for i in rows {
                        let r = grid.diffs().runs()[i].clone();
                        // The first cell of the run, in the view's format.
                        let cell = grid.align(r.start);
                        let (was, now) = (grid.image.read_baseline(cell, mode), grid.image.read(cell, mode));
                        let values = match (was, now) {
                            (Some(a), Some(b)) => format!("{} → {}", grid.view.format_value(a), grid.view.format_value(b)),
                            _ => String::new(),
                        };
                        let text = format!("{:>5}  {:08X}  {:>5} B  {values}", i + 1, r.start, r.len());
                        let selected = here == Some(i);
                        if ui
                            .add(
                                egui::Button::selectable(selected, RichText::new(&text).monospace())
                                    .truncate()
                                    .min_size(egui::vec2(ui.available_width(), row_h)),
                            )
                            .on_hover_text(text)
                            .clicked()
                        {
                            clicked = Some(r.clone());
                        }
                    }
                });
            });
        if save_changes {
            self.changes.start_save(grid);
        }
        if apply_changes {
            self.changes.pick(grid);
        }
        if let Some(r) = clicked {
            grid.jump(r.start);
            // Select the whole run, widened to whole cells.
            let start = grid.align(r.start);
            let end = grid.align(r.end - 1) + w;
            grid.sel.add_cells(vec![start..end.min(grid.image.len())]);
            self.followed = grid.diffs().index_at(r.start);
        }
        // Closed with its button or U again; Esc stays with the hex view (it clears the selection).
        if !open {
            self.open = false;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui_kittest::Harness;
    use egui_kittest::kittest::Queryable;

    #[test]
    fn the_list_filters_the_rows_and_shows_them_all_again() {
        let mut grid = HexGrid::new(le_core::Image::new(vec![0; 4096]));
        grid.image.write(0x40, &[1]);
        let mut h = Harness::builder()
            .with_size([900.0, 700.0])
            .build_ui_state(|ui, (list, grid): &mut (DiffList, HexGrid)| list.show(ui.ctx(), grid), (DiffList::default(), grid));
        h.state_mut().0.open = true;
        h.run();
        h.get_by_label("Only rows with differences").click();
        h.run();
        assert!(h.state().1.difference_rows_only());
        assert_eq!(h.state().1.total_rows(), 1);
        h.get_by_label("Show all rows").click();
        h.run();
        assert!(!h.state().1.row_filter_active());
    }
}
