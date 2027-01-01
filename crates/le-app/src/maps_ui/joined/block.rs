//! Copy, paste, interpolate and smooth in the joined table.
//!
//! Each of them is the map window's own command, worked out by the same core
//! functions on the joined definition and the joined cells. So a line is drawn
//! and a block is pasted across the place where one part ends and the next
//! begins, and the result goes the one way every edit of this window goes: to
//! the bytes of the parts, past their breakpoint guards, into one undo step.
//!
//! The breakpoints of a joined table belong to its parts, so a paste brings
//! values only: text with axis headings is refused.

use le_core::maps::SmoothOptions;

use super::*;
use crate::maps_ui::table_edit::smoothing;

/// How a note about a copy begins. It is not a refusal, so it is said quietly.
pub(super) const COPIED: &str = "copied ";

const HEADINGS: &str = "not pasted: the clipboard has axis headings. A joined table takes values only. Copy the values without axes, or paste the breakpoints in a part's own window.";

const BY_POSITION: &str = "The joined breakpoints do not rise or fall throughout, so the cells were spaced evenly.";

/// Worked-out values of which some would clip, waiting for "Apply anyway".
pub(super) struct Pending {
    selection: Selection,
    /// The change, on the joined cells.
    change: Proposal,
}

/// Which way a line is drawn between the outer cells of the selection.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(in crate::maps_ui) enum Interpolate {
    Horizontal,
    Vertical,
    Both,
}

impl JoinedWindow {
    /// The table, when it may be written: else why not, naming the part.
    fn open(&self) -> Result<&Table, String> {
        let (parts, table) = self.ready()?;
        match parts.read_only() {
            Some(why) => Err(why.to_owned()),
            None => Ok(table),
        }
    }

    /// Copy the selected block as text for a spreadsheet or a map window, in
    /// the form a map window copies.
    pub(in crate::maps_ui) fn copy(&mut self, ctx: &egui::Context, with_axes: bool) {
        let Ok((_, table)) = self.ready() else { return };
        let def = table.joined.def();
        let text = maps::to_text(def, &table.image, self.corners(), with_axes);
        ctx.copy_text(text);
        let area = self.edges();
        let unit = if def.unit.trim().is_empty() { String::new() } else { format!(" ({})", def.unit.trim()) };
        let axes = if with_axes { " with their axes" } else { "" };
        self.note = Some(format!("{COPIED}{} × {} values{unit}{axes}", area.right - area.left + 1, area.bottom - area.top + 1));
    }

    /// What pasting `text` at the selection would change, on the joined cells.
    fn pasted(&self, text: &str) -> Result<Proposal, String> {
        let table = self.open()?;
        let (def, corners) = (table.joined.def(), self.corners());
        let refused = |why: String| format!("not pasted: {why}");
        match maps::paste::prepare(def, &table.image, corners, text).map_err(refused)? {
            Some(review) if review.headers => Err(HEADINGS.into()),
            // A block with cells left out (x or blank): those cells stay as they are.
            Some(review) => Ok(review.values_only),
            None => {
                let rows = maps::parse_table(text).map_err(refused)?;
                let selected = self.selected();
                let cells = match rows.as_slice() {
                    // One copied number goes into every selected cell, as in a map window.
                    [row] if row.len() == 1 && selected.len() > 1 => {
                        selected.iter().map(|&(r, c)| (def.cell_offset(r, c), row[0])).collect()
                    }
                    _ => maps::paste_cells(def, corners, &rows).map_err(refused)?,
                };
                def.propose_values(&table.image, &cells, "paste")
            }
        }
    }

    /// Paste values from the cursor cell on, or onto a selected block of the
    /// same size. One undo step, whichever parts it reaches.
    pub(in crate::maps_ui) fn paste(&mut self, grid: &mut HexGrid, text: &str) {
        self.start(grid);
        let change = self.pasted(text);
        self.settle(grid, change);
    }

    /// The direction the I key takes: across when three columns are selected, else down.
    pub(super) fn shortcut(&self) -> Interpolate {
        let area = self.edges();
        if area.right - area.left >= 2 { Interpolate::Horizontal } else { Interpolate::Vertical }
    }

    /// The interpolated values, and whether an axis that was used had to be
    /// taken as evenly spaced.
    fn interpolated(&self, how: Interpolate) -> Result<(Proposal, bool), String> {
        let table = self.open()?;
        let (def, image, corners) = (table.joined.def(), &table.image, self.corners());
        let (cells, label) = match how {
            Interpolate::Horizontal => (maps::interpolate(def, image, corners, Along::Rows)?, "interpolate horizontally"),
            Interpolate::Vertical => (maps::interpolate(def, image, corners, Along::Columns)?, "interpolate vertically"),
            Interpolate::Both => (maps::interpolate_both(def, image, corners)?, "interpolate in both directions"),
        };
        let evenly = |along, breakpoints: &Vec<f64>| def.positions(along, image) != *breakpoints;
        let by_position = (how != Interpolate::Vertical && evenly(Along::Rows, &table.x))
            || (how != Interpolate::Horizontal && evenly(Along::Columns, &table.y));
        Ok((def.propose_values(image, &cells, label)?, by_position))
    }

    /// Put the cells between the outer cells of the selection on a straight
    /// line, spaced by the joined breakpoints.
    pub(in crate::maps_ui) fn interpolate(&mut self, grid: &mut HexGrid, how: Interpolate) {
        self.start(grid);
        let (change, by_position) = match self.interpolated(how) {
            Ok((change, by_position)) => (Ok(change), by_position),
            Err(why) => (Err(why), false),
        };
        if self.settle(grid, change) && by_position {
            self.note = Some(match self.note.take() {
                Some(note) => format!("{note} {BY_POSITION}"),
                None => BY_POSITION.into(),
            });
        }
    }

    /// Move each selected cell towards its neighbours, those in another part too.
    pub(in crate::maps_ui) fn smooth(&mut self, grid: &mut HexGrid, options: &SmoothOptions) {
        self.start(grid);
        let change = self.open().and_then(|table| {
            let def = table.joined.def();
            let cells = maps::smooth_with(def, &table.image, self.corners(), options);
            def.propose_values(&table.image, &cells, "smooth")
        });
        self.settle(grid, change);
    }

    /// Before a command: nothing older waits, and the cells are those of the file now.
    fn start(&mut self, grid: &HexGrid) {
        (self.confirm, self.pending) = (None, None);
        self.gather(grid);
    }

    /// Write worked-out values, or hold them when some would clip. True when
    /// they were written or are held.
    fn settle(&mut self, grid: &mut HexGrid, change: Result<Proposal, String>) -> bool {
        match change {
            Ok(change) if change.clamped > 0 => {
                self.note = Some(format!("{}: {} cells would be clipped to the type's range.", change.label, change.clamped));
                self.pending = Some(Pending { selection: self.selection(), change });
                true
            }
            Ok(change) if change.is_empty() => {
                self.note = Some(format!("{}: no cell changes", change.label));
                false
            }
            Ok(change) => self.commit(grid, &change).is_some(),
            Err(why) => {
                self.note = Some(why);
                false
            }
        }
    }

    /// "Apply anyway": write the held values, clipped. They were worked out on
    /// the cells shown; when the bytes changed since, they were dropped already.
    pub(in crate::maps_ui) fn apply_pending(&mut self, grid: &mut HexGrid) {
        let Some(held) = self.pending.take() else { return };
        if held.selection == self.selection() {
            self.commit(grid, &held.change);
        } else {
            self.note = Some(join::EXPIRED.into());
        }
    }

    /// The buttons for the selected block.
    pub(super) fn block_tools(&mut self, ui: &mut Ui, grid: &mut HexGrid, read_only: bool) {
        let area = self.edges();
        let (wide, tall) = (area.right - area.left >= 2, area.bottom - area.top >= 2);
        ui.horizontal_wrapped(|ui| {
            if !read_only {
                let tip = "Interpolate horizontally, vertically or in both directions by the joined breakpoints";
                let button = icons::button(ui, Icon::Interpolate, "Interpolate", tip);
                egui::Popup::menu(&button).show(|ui| {
                    for (how, enabled, label, tip) in [
                        (
                            Interpolate::Horizontal,
                            wide,
                            "Horizontal",
                            "Select at least three columns. Keep the first and last cells of each row.",
                        ),
                        (
                            Interpolate::Vertical,
                            tall,
                            "Vertical",
                            "Select at least three rows. Keep the first and last cells of each column.",
                        ),
                        (
                            Interpolate::Both,
                            wide && tall,
                            "Both directions",
                            "Select at least 3 × 3 cells. Keep the four corners and fill the edges and interior using both axes.",
                        ),
                    ] {
                        let mut item = egui::Button::new(label);
                        if enabled && how == self.shortcut() {
                            item = item.shortcut_text("I");
                        }
                        if ui.add_enabled(enabled, item).on_hover_text(tip).on_disabled_hover_text(tip).clicked() {
                            self.interpolate(grid, how);
                        }
                    }
                });
                let options = smoothing::options(ui.ctx());
                let tip = if options == SmoothOptions::default() {
                    "Smooth: each selected cell towards its neighbours  (S)".to_owned()
                } else {
                    format!("Smooth: each selected cell towards its neighbours ({})", smoothing::describe(&options))
                };
                if icons::button(ui, Icon::Smooth, "Smooth", &tip).clicked() {
                    self.smooth(grid, &options);
                }
                let button = icons::button(ui, Icon::Next, "Smoothing options", "Strength, direction and edges for the Smooth button");
                egui::Popup::menu(&button).close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside).show(smoothing::options_menu);
                icons::separator(ui);
            }
            if icons::button(ui, Icon::Copy, "Copy", "Copy the selected values, for a spreadsheet or a map window  (Ctrl+C)").clicked() {
                self.copy(ui.ctx(), false);
            }
            if ui.button("Copy with axes").on_hover_text("Copy the selected values with their breakpoints as headings").clicked() {
                self.copy(ui.ctx(), true);
            }
            if !read_only && icons::button(ui, Icon::Paste, "Paste", "Paste values at the cursor cell  (Ctrl+V)").clicked() {
                // The clipboard arrives as a paste event, which the table's keys take.
                ui.ctx().send_viewport_cmd(egui::ViewportCommand::RequestPaste);
            }
        });
    }

    /// Values that would clip, with "Apply anyway" and "Leave it".
    pub(super) fn held_values(&mut self, ui: &mut Ui, grid: &mut HexGrid) {
        let Some(held) = &self.pending else { return };
        if held.selection != self.selection() {
            // They were worked out for other cells.
            (self.pending, self.note) = (None, None);
            return;
        }
        ui.horizontal(|ui| {
            if ui.button("Apply anyway").clicked() {
                self.apply_pending(grid);
            } else if ui.button("Leave it").clicked() {
                (self.pending, self.note) = (None, None);
            }
        });
    }
}
