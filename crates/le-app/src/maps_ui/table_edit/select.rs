//! Small selection tools of a map's table: the inverse of the selection, the
//! cells whose value lies in a typed range, and the cells that were changed.
//! The commands of the other small tools are kept here too, so that the menus,
//! the keys and the command palette reach them all in one way.
//!
//! What they find is seldom a block, so the cells are kept one by one
//! ("picked"). While there are picked cells they are the selection: a typed
//! value, a step and a restore change them, a copy takes them with the gaps
//! between them masked, and the status bar counts them. Tools that need a
//! block (interpolating, smoothing, filling, pasting several values) work from
//! the cursor's cell, as they do when nothing else is selected. Moving the
//! cursor or selecting a block puts the picked cells away.
use super::*;
use std::collections::BTreeSet;

/// Cells of a table as (row, column), in reading order.
pub(in crate::maps_ui) type Cells = BTreeSet<(usize, usize)>;

/// What the small tools keep for one map window.
#[derive(Default)]
pub(in crate::maps_ui) struct SelectState {
    picked: Option<Picked>,
    /// Counts the picked sets, so that an edit prepared for one is never applied to another.
    serial: u64,
    form: Option<ValueForm>,
    /// A whole axis being typed or pasted.
    pub(super) axis: Option<axis_line::AxisLine>,
    /// Asked for from the command palette, and carried out when the window is drawn.
    command: Option<TableCommand>,
    /// The window shows a table (not the card of a single value).
    table: bool,
}

struct Picked {
    cells: Cells,
    /// Where the cursor was put when they were picked. Once it is elsewhere,
    /// or a block is selected, they are no longer the selection.
    cursor: (usize, usize),
    /// The definitions they were picked in: another size has other cells.
    generation: u64,
    serial: u64,
}

/// What is selected: the block, and which picked cells when there are any.
/// An edit that waits for a second step keeps it, to tell whether it still applies.
#[derive(Clone, Copy, PartialEq, Debug)]
pub(in crate::maps_ui) struct Selection {
    pub(in crate::maps_ui) corners: maps::Corners,
    /// The serial of the picked set, and how many cells it has.
    picked: Option<(u64, usize)>,
}

impl Selection {
    /// How many cells were picked one by one; `None` for a block.
    pub(in crate::maps_ui) fn picked_cells(self) -> Option<usize> {
        self.picked.map(|(_, cells)| cells)
    }
}

impl MapWindow {
    /// The cells picked one by one, while they are the selection.
    pub(in crate::maps_ui) fn picked(&self) -> Option<&Cells> {
        let p = self.select.picked.as_ref()?;
        (self.anchor.is_none() && self.cursor == p.cursor && self.edit_generation == p.generation).then_some(&p.cells)
    }

    pub(in crate::maps_ui) fn selection(&self) -> Selection {
        let serial = self.select.picked.as_ref().map_or(0, |p| p.serial);
        Selection { corners: self.corners(), picked: self.picked().map(|cells| (serial, cells.len())) }
    }

    /// Put the picked cells away: the cursor's cell or block is the selection again.
    pub(in crate::maps_ui) fn drop_picked(&mut self) {
        self.select.picked = None;
    }

    /// Called once a frame, before anything reads the selection. Picked cells
    /// that stopped being the selection are forgotten for good, so that a
    /// cursor coming back to where it was does not bring them back.
    pub(in crate::maps_ui) fn settle_picked(&mut self, rows: usize, cols: usize) {
        self.select.table = rows * cols > 1;
        if self.picked().is_none_or(|cells| cells.iter().any(|&(r, c)| r >= rows || c >= cols)) {
            self.select.picked = None;
        }
    }

    /// Make `cells` the selection, with the cursor on one of them.
    fn pick(&mut self, cells: Cells) {
        let Some(&first) = cells.first() else { return };
        // A second Enter was asked for the cells selected before.
        self.confirm = None;
        self.copy_marks.clear();
        if !cells.contains(&self.cursor) {
            self.cursor = first;
            self.reveal_search_cursor = true;
        }
        self.anchor = None;
        self.select.serial += 1;
        self.select.picked = Some(Picked { cells, cursor: self.cursor, generation: self.edit_generation, serial: self.select.serial });
    }

    /// What "Add to selection" keeps. A cursor alone is where the next edit
    /// goes, not a selection the user made.
    fn kept_selection(&self) -> Cells {
        if self.picked().is_some() || self.anchor.is_some_and(|a| a != self.cursor) { self.selected().collect() } else { Cells::new() }
    }
}

/// Which sides of a picked cell have no picked neighbour, for its outline.
pub(in crate::maps_ui) fn picked_sides(picked: &Cells, r: usize, c: usize) -> crate::selection_look::Sides {
    let free = |cell: Option<(usize, usize)>| cell.is_none_or(|cell| !picked.contains(&cell));
    crate::selection_look::Sides {
        top: free(r.checked_sub(1).map(|r| (r, c))),
        right: free(Some((r, c + 1))),
        bottom: free(Some((r + 1, c))),
        left: free(c.checked_sub(1).map(|c| (r, c))),
    }
}

fn all_cells(map: &MapDef) -> impl Iterator<Item = (usize, usize)> + use<> {
    let (rows, cols) = (map.rows as usize, map.columns as usize);
    (0..rows).flat_map(move |r| (0..cols).map(move |c| (r, c)))
}

/// The cells whose current value lies from `min` to `max`, both included; a
/// side left out has no limit. A cell counts by the number it shows as well as
/// by its exact value, so that typing what the table shows finds the cell.
fn cells_in_range(map: &MapDef, image: &le_core::Image, min: Option<f64>, max: Option<f64>) -> Cells {
    let digits = map.digits();
    let inside = |v: f64| min.is_none_or(|m| v >= m) && max.is_none_or(|m| v <= m);
    all_cells(map)
        .filter(|&(r, c)| map.value_at(image, r, c).is_some_and(|v| inside(v) || format!("{v:.digits$}").parse::<f64>().is_ok_and(inside)))
        .collect()
}

/// The cells the table marks as changed: those that differ from what it compares with.
fn changed_cells(map: &MapDef, image: &le_core::Image) -> Cells {
    all_cells(map)
        .filter(|&(r, c)| map.raw_at(image, r, c).is_some_and(|raw| map.original_raw_at(image, r, c).is_some_and(|was| was != raw)))
        .collect()
}

/// The range typed into the form: either side may be left empty.
fn typed_range(from: &str, to: &str) -> Result<(Option<f64>, Option<f64>), String> {
    let side = |text: &str| -> Result<Option<f64>, String> {
        let text = text.trim();
        if text.is_empty() {
            return Ok(None);
        }
        text.replace(',', ".").parse::<f64>().ok().filter(|v| v.is_finite()).map(Some).ok_or(format!("\"{text}\" is not a number"))
    };
    let (min, max) = (side(from)?, side(to)?);
    match (min, max) {
        (None, None) => Err("Type a lowest or a highest value.".into()),
        (Some(a), Some(b)) if a > b => Err(format!("{a} is above {b}")),
        _ => Ok((min, max)),
    }
}

fn count(cells: usize) -> String {
    format!("{cells} cell{}", if cells == 1 { "" } else { "s" })
}

/// Select `found`, with what was selected before when `add`. With nothing
/// found the selection stays as it is, and `none` says so.
fn select_found(win: &mut MapWindow, mut found: Cells, add: bool, none: &str) -> Result<(), String> {
    if found.is_empty() {
        return Err(none.to_owned());
    }
    let new = found.len();
    if add {
        found.extend(win.kept_selection());
    }
    let added = if found.len() == new { String::new() } else { format!(", {new} of them found now") };
    win.note = Some(format!("{} selected{added} · Esc clears", count(found.len())));
    win.pick(found);
    Ok(())
}

fn invert(map: &MapDef, win: &mut MapWindow) {
    let rest: Cells = all_cells(map).filter(|&(r, c)| !win.is_selected(r, c)).collect();
    if let Err(e) = select_found(win, rest, false, "Every cell is selected, so there is nothing left to select.") {
        win.note = Some(e);
    }
}

fn select_changed(map: &MapDef, win: &mut MapWindow, image: &le_core::Image, add: bool) -> Result<(), String> {
    let none = format!("No cell differs from the {}.", image.baseline_label());
    select_found(win, changed_cells(map, image), add, &none)
}

/// A small tool of the table, as a menu, a key or the command palette asks for it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TableCommand {
    /// Select every cell that is not selected, and none that is.
    Invert,
    /// Open the form that selects cells by their value.
    SelectValues,
    /// Select the cells that differ from what the table compares with.
    SelectChanged,
    /// Put the breakpoints of an axis on the clipboard, as its headings show them.
    CopyAxis(maps::AxisDir),
    /// Open the line that sets all breakpoints of an axis.
    SetAxis(maps::AxisDir),
    /// Paste the clipboard, as Ctrl+V does.
    Paste,
}

impl TableCommand {
    /// The commands with their names in the command palette.
    pub(crate) const PALETTE: &[(&str, TableCommand)] = &[
        ("Map window: Invert selection", TableCommand::Invert),
        ("Map window: Select values in a range", TableCommand::SelectValues),
        ("Map window: Select changed cells", TableCommand::SelectChanged),
        ("Map window: Copy X axis", TableCommand::CopyAxis(maps::AxisDir::X)),
        ("Map window: Copy Y axis", TableCommand::CopyAxis(maps::AxisDir::Y)),
        ("Map window: Set X axis from a line of breakpoints", TableCommand::SetAxis(maps::AxisDir::X)),
        ("Map window: Set Y axis from a line of breakpoints", TableCommand::SetAxis(maps::AxisDir::Y)),
        ("Map window: Paste", TableCommand::Paste),
    ];

    pub(in crate::maps_ui) fn run(self, ctx: &egui::Context, map: &MapDef, win: &mut MapWindow, grid: &HexGrid) {
        match self {
            Self::Invert => invert(map, win),
            Self::SelectValues => win.select.form.get_or_insert_default().focus = true,
            Self::SelectChanged => {
                if let Err(e) = select_changed(map, win, &grid.image, false) {
                    win.note = Some(e);
                }
            }
            Self::CopyAxis(dir) => axis_line::copy_axis(ctx, map, win, &grid.image, dir),
            Self::SetAxis(dir) => axis_line::open(map, win, &grid.image, dir),
            Self::Paste if win.writable => win.request_paste(ctx, false),
            Self::Paste => win.note = Some("This map is read-only.".into()),
        }
    }
}

/// Carry out what the command palette asked of this window. True when there was something.
pub(in crate::maps_ui) fn run_asked(ctx: &egui::Context, map: &MapDef, win: &mut MapWindow, grid: &HexGrid) -> bool {
    let Some(command) = win.select.command.take() else { return false };
    if map.cells() > 1 {
        command.run(ctx, map, win, grid);
    }
    true
}

impl MapsUi {
    /// The map window a command from outside is meant for: the one with the
    /// keyboard, or the one that last had it.
    fn active_table(&self) -> Option<usize> {
        let active = self.focus.or(self.last_table);
        self.windows.iter().position(|w| w.open && w.select.table && Some(w.serial) == active)
    }

    /// Whether a map's table is there for a command from the palette.
    pub(crate) fn has_active_table(&self) -> bool {
        self.active_table().is_some()
    }

    /// Hand a command from the palette to the map window in use, which comes
    /// forward and takes the keyboard back.
    pub(crate) fn table_command(&mut self, command: TableCommand) {
        let Some(at) = self.active_table() else { return };
        let win = &mut self.windows[at];
        win.select.command = Some(command);
        win.raise = true;
        self.focus = Some(win.serial);
    }
}

/// The selection tools, for the toolbar's menu and the table's right-click menu.
pub(in crate::maps_ui) fn select_menu(ui: &mut Ui, map: &MapDef, win: &mut MapWindow, grid: &HexGrid) -> bool {
    let mut chosen = None;
    if ui
        .add(egui::Button::new("Invert selection").shortcut_text("Ctrl+I"))
        .on_hover_text("Select every cell that is not selected now")
        .clicked()
    {
        chosen = Some(TableCommand::Invert);
    }
    if ui.button("Select values…").on_hover_text("Select the cells whose value lies in a range you type").clicked() {
        chosen = Some(TableCommand::SelectValues);
    }
    let tip = format!("Select the cells that differ from the {}", grid.image.baseline_label());
    if ui.button("Select changed cells").on_hover_text(tip).clicked() {
        chosen = Some(TableCommand::SelectChanged);
    }
    let Some(command) = chosen else { return false };
    command.run(ui.ctx(), map, win, grid);
    true
}

/// The "Select values" form: a range, both ends included.
#[derive(Default)]
struct ValueForm {
    from: String,
    to: String,
    add: bool,
    /// Give the first field the keyboard.
    focus: bool,
    note: Option<String>,
}

/// The form over the table that selects cells by value. True when it has the
/// keyboard or took a click.
pub(in crate::maps_ui) fn select_box(ui: &mut Ui, map: &MapDef, win: &mut MapWindow, grid: &HexGrid) -> bool {
    let Some(mut form) = win.select.form.take() else { return false };
    let (mut took, mut close, mut by_value, mut changed) = (false, false, false, false);
    egui::Frame::new().fill(crate::theme::pal().checked).corner_radius(4.0).inner_margin(egui::Margin::same(6)).show(ui, |ui| {
        ui.horizontal_wrapped(|ui| {
            let label = ui.label("Select values from");
            let from = ui.add(egui::TextEdit::singleline(&mut form.from).desired_width(64.0).hint_text("lowest")).labelled_by(label.id);
            if std::mem::take(&mut form.focus) {
                from.request_focus();
            }
            let label = ui.label("to");
            let to = ui.add(egui::TextEdit::singleline(&mut form.to).desired_width(64.0).hint_text("highest")).labelled_by(label.id);
            if !map.unit.trim().is_empty() {
                ui.weak(map.unit.trim());
            }
            if from.changed() || to.changed() {
                form.note = None;
            }
            let typing = from.has_focus() || to.has_focus();
            let left = from.lost_focus() || to.lost_focus();
            took |= typing || left;
            let (enter, escape) = ui.input_mut(|i| {
                if left {
                    // Enter returns the keyboard to the table, which must not
                    // take what was typed here in the same frame as an entry.
                    i.events.retain(|e| !matches!(e, egui::Event::Text(_)));
                }
                // Esc closes the form. The table would also clear the selection on it.
                (left && i.key_pressed(Key::Enter), (typing || left) && i.consume_key(egui::Modifiers::NONE, Key::Escape))
            });
            ui.checkbox(&mut form.add, "Add to selection").on_hover_text("Keep what is selected and add the cells found");
            let tip = "Select the cells whose value now lies in the range. Both ends count.";
            by_value = ui.button("Select").on_hover_text(tip).clicked() || enter;
            let tip = format!("Select the cells that differ from the {}", grid.image.baseline_label());
            changed = ui.button("Select changed cells").on_hover_text(tip).clicked();
            close = ui.button("Close").clicked() || escape;
        });
        if let Some(note) = &form.note {
            ui.colored_label(ui.visuals().warn_fg_color, note);
        } else {
            ui.weak("Both ends count. Leave one empty for no limit.");
        }
    });
    if by_value || changed {
        took = true;
        let done = if changed {
            select_changed(map, win, &grid.image, form.add)
        } else {
            typed_range(&form.from, &form.to).and_then(|(min, max)| {
                let found = cells_in_range(map, &grid.image, min, max);
                select_found(win, found, form.add, "No cell holds a value in this range. The selection stays as it is.")
            })
        };
        form.note = done.err();
    }
    if !close {
        win.select.form = Some(form);
    }
    took || close
}

#[cfg(test)]
mod tests {
    use super::*;
    use le_core::{DataMode, Image};

    /// 3 columns by 2 rows, shown with one decimal: 1.0 1.2 1.3 / 2.0 2.6 25.5.
    fn example() -> (MapDef, HexGrid, MapWindow) {
        let mut map = MapDef::new("Table", "e", 0, 3, 2, DataMode::U8);
        map.factor = 0.1;
        map.precision = Some(1);
        let win = MapWindow::new("p", &map.map_id);
        (map, HexGrid::new(Image::new(vec![10, 12, 13, 20, 26, 255])), win)
    }

    #[test]
    fn a_typed_range_picks_exactly_the_cells_inside_with_both_ends() {
        let (map, grid, mut win) = example();
        let image = &grid.image;
        let range = |from: &str, to: &str| typed_range(from, to).map(|(min, max)| cells_in_range(&map, image, min, max));
        assert_eq!(range("1,2", "2").unwrap(), Cells::from([(0, 1), (0, 2), (1, 0)]), "both ends, and a decimal comma");
        assert_eq!(range("", "1.2").unwrap(), Cells::from([(0, 0), (0, 1)]));
        assert_eq!(range("2.6", "").unwrap(), Cells::from([(1, 1), (1, 2)]));
        assert!(range("3", "4").unwrap().is_empty());
        assert_eq!(range("2", "1").unwrap_err(), "2 is above 1");
        assert!(range("", " ").unwrap_err().contains("lowest or a highest"));
        assert!(range("abc", "").unwrap_err().contains("not a number"));

        // Nothing found leaves the selection alone.
        win.anchor = Some((0, 0));
        win.cursor = (0, 1);
        assert!(select_found(&mut win, Cells::new(), false, "none").is_err());
        assert_eq!((win.anchor, win.cursor, win.picked()), (Some((0, 0)), (0, 1), None));
        // Adding keeps a block, but not a lone cursor.
        select_found(&mut win, Cells::from([(1, 2)]), true, "none").unwrap();
        assert_eq!(win.selected().collect::<Vec<_>>(), [(0, 0), (0, 1), (1, 2)]);
        assert!(copied::sparse(&map, &win, image, false).unwrap().ends_with("\tx\nx\tx\t25.5\n"), "a copy masks the gaps");
        win.anchor = None;
        win.cursor = (1, 1);
        select_found(&mut win, Cells::from([(0, 2)]), true, "none").unwrap();
        assert_eq!(win.selected().collect::<Vec<_>>(), [(0, 2)]);
        assert_eq!(win.cursor, (0, 2), "the cursor goes to a picked cell");
    }

    #[test]
    fn edits_reach_only_the_picked_cells_and_a_moved_cursor_puts_them_away() {
        let (map, mut grid, mut win) = example();
        win.anchor = Some((0, 0));
        win.cursor = (1, 1);
        invert(&map, &mut win);
        assert_eq!(win.selected().collect::<Vec<_>>(), [(0, 2), (1, 2)]);
        assert!(win.is_selected(1, 2) && !win.is_selected(0, 0));
        run(&map, &mut win, &mut grid, Op::Set(5.0));
        assert_eq!(grid.image.data(), [10, 12, 50, 20, 26, 50]);
        assert_eq!(grid.changes.len(), 1, "one undo step");
        select_changed(&map, &mut win, &grid.image, false).unwrap();
        assert_eq!(win.selected().collect::<Vec<_>>(), [(0, 2), (1, 2)]);

        // An entry typed for one set of cells is not applied to another without a review.
        win.entry = "7".into();
        win.bind_entry(&map, &grid);
        invert(&map, &mut win);
        assert!(win.stale_entry(&map, &grid).is_some());
        assert_eq!(win.selected().count(), 4);

        // The cursor moves: its cell alone is selected, also when it comes back.
        let cursor = win.cursor;
        win.cursor = (1, 1);
        win.settle_picked(2, 3);
        win.cursor = cursor;
        assert_eq!(win.selected().collect::<Vec<_>>(), [cursor]);

        // Inverting everything leaves nothing to select.
        win.anchor = Some((0, 0));
        win.cursor = (1, 2);
        invert(&map, &mut win);
        assert!(win.note.as_deref().unwrap().contains("nothing left"));
        assert_eq!(win.selected().count(), 6);
    }
}
