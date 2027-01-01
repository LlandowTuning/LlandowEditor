//! Maps of one shape side by side, with one cursor.
//!
//! The per-gear or per-cylinder copies of a map are looked at together: each
//! map is a small table in one window, and the cursor and the selection stand
//! on the same cells in all of them. The status line gives the cursor cell's
//! value in every map with the smallest and the largest, and the cells that do
//! not hold the same value everywhere can be tinted.
//!
//! A typed value changes only the map the cursor is in. Every map keeps the
//! edit state of a map window of its own that is never drawn, so an entry is
//! proposed, checked and committed exactly as a map window does it: read-only
//! maps, locked ranges, clipping, undo and "Keep in step" behave the same.
//!
//! Which maps are shown is for the session only: nothing is saved.

use std::collections::BTreeSet;

use super::list::MapIndex;
use super::selection_tools::Tools;
use super::table_edit::{accept_pending, apply_entry, group_review, refresh_target};
use super::*;
use crate::app::document::ImageSession;
use crate::selection_look::{Sides, hue_on, ink_on};
use crate::theme::pal;
use le_ui::dialog;

/// More tables than this do not fit a screen side by side.
pub(super) const LIMIT: usize = 8;

/// The room between two maps.
const GAP: f32 = 14.0;
/// The line with a map's name over its table.
const NAME_H: f32 = 20.0;
const ROW_H: f32 = 18.0;
const STATUS_H: f32 = 20.0;
const PAD: f32 = 2.0;

/// A pack ID and a map ID.
type MapId = (String, String);

/// What a map window knows about its map's bank group.
#[derive(Default)]
pub(super) struct GroupAsk {
    /// A bank group holds the window's map. Set before the window is drawn.
    pub member: bool,
    /// "Group side by side" was pressed.
    pub asked: bool,
}

/// In a map window's toolbar, while a bank group holds its map.
pub(super) fn group_button(ui: &mut Ui, win: &mut MapWindow) -> bool {
    if !win.group_side.member {
        return false;
    }
    let tip = "Show the maps of this map's bank group side by side, with one cursor";
    win.group_side.asked = ui.button("Group side by side").on_hover_text(tip).clicked();
    win.group_side.asked
}

#[derive(Default)]
pub(super) struct SideBySide {
    view: Option<View>,
    /// Maps chosen in the list, opened once the list no longer borrows the project.
    ask: Option<Vec<MapId>>,
}

impl SideBySide {
    /// The window has the keyboard, so the hex view leaves the keys alone.
    pub(super) fn has_keys(&self) -> bool {
        self.view.as_ref().is_some_and(|v| v.focused)
    }

    /// In a map's menu in the list, while it is one of several selected maps.
    pub(super) fn menu(&mut self, ui: &mut Ui, key: MapIndex, selection: &BTreeSet<MapIndex>, packs: &[(&Pack, bool)]) {
        if selection.len() < 2 || !selection.contains(&key) {
            return;
        }
        let tip = "The selected maps in one window, with one cursor. They must have the same rows and columns.";
        if ui.button("Open side by side").on_hover_text(tip).clicked() {
            let id = |&(pi, mi): &MapIndex| {
                let (pack, _) = packs.get(pi)?;
                Some((pack.pack_id.clone(), pack.maps.get(mi)?.map_id.clone()))
            };
            self.ask = Some(selection.iter().filter_map(id).collect());
            ui.close();
        }
    }

    /// Show these maps, or say why they cannot be shown together.
    fn open(&mut self, project: &Project, ids: &[MapId], group: Option<&str>) -> Result<(), String> {
        let maps = chosen(project, ids)?;
        let shape = shape_of(maps[0].1);
        let cols = maps.iter().map(|(pack, map)| MapWindow::new(&pack.pack_id, &map.map_id)).collect();
        self.view = Some(View {
            cols,
            shape,
            group: group.map(str::to_owned),
            active: 0,
            cursor: (0, 0),
            anchor: None,
            mark: self.view.as_ref().is_some_and(|v| v.mark),
            focused: true,
            focus_entry: false,
            raise: true,
            reveal: false,
            layout: None,
        });
        Ok(())
    }
}

fn shape_of(map: &MapDef) -> (usize, usize) {
    (map.rows as usize, map.columns as usize)
}

/// The maps as their packs define them now, when they can stand side by side.
/// The error is what the user is told.
fn chosen<'a>(project: &'a Project, ids: &[MapId]) -> Result<Vec<(&'a Pack, &'a MapDef)>, String> {
    let mut maps: Vec<(&Pack, &MapDef)> = Vec::new();
    for (pack_id, map_id) in ids {
        let found = project.pack(pack_id).and_then(|pack| Some((pack, pack.map(map_id)?)));
        let Some((pack, map)) = found else {
            return Err("Not opened side by side: one of the maps is missing. Select the maps again.".into());
        };
        if !maps.iter().any(|(p, m)| p.pack_id == pack.pack_id && m.map_id == map.map_id) {
            maps.push((pack, map));
        }
    }
    if maps.len() < 2 {
        return Err("Not opened side by side: select two or more maps of one shape.".into());
    }
    if maps.len() > LIMIT {
        return Err(format!("Not opened side by side: {} maps are too many. Up to {LIMIT} maps fit side by side.", maps.len()));
    }
    let element = &project.active_element().element_id;
    if let Some((_, other)) = maps.iter().find(|(_, m)| &m.element_id != element) {
        return Err(format!("Not opened side by side: {} belongs to another element than the one shown.", other.name));
    }
    let first = maps[0].1;
    // Columns by rows, as the list shows a table's size.
    let size = |m: &MapDef| format!("{}×{}", m.columns, m.rows);
    if let Some((_, other)) = maps.iter().find(|(_, m)| shape_of(m) != shape_of(first)) {
        return Err(format!(
            "Not opened side by side: {} is {} and {} is {}. The maps must have the same rows and columns.",
            first.name,
            size(first),
            other.name,
            size(other)
        ));
    }
    Ok(maps)
}

/// The open window.
struct View {
    /// One per map: the edit state of a map window that is never drawn. Its
    /// cursor and selection are always this view's.
    cols: Vec<MapWindow>,
    /// Rows and columns of every map shown.
    shape: (usize, usize),
    /// The bank group the maps were taken from.
    group: Option<String>,
    /// The map the cursor is in: the one a typed value changes.
    active: usize,
    cursor: (usize, usize),
    anchor: Option<(usize, usize)>,
    /// "Mark where they differ".
    mark: bool,
    focused: bool,
    /// Give the entry line the keyboard on the next frame.
    focus_entry: bool,
    raise: bool,
    /// Scroll the cursor cell into view: it was moved by a key.
    reveal: bool,
    layout: Option<Layout>,
}

/// What the tables need that is not worked out every frame.
struct Layout {
    /// The working image and its revision, and the definitions' generation.
    key: (ImageSession, u64, u64),
    blocks: Vec<Block>,
    /// For every cell, row by row: the maps do not all hold the same value there.
    differ: Vec<bool>,
    width: f32,
    char_w: f32,
}

/// One map's table: where it stands and its axis texts.
struct Block {
    name: String,
    left: f32,
    head_w: f32,
    cell_w: f32,
    width: f32,
    x: Vec<String>,
    y: Vec<String>,
}

impl Layout {
    fn new(ctx: &egui::Context, maps: &[(&Pack, &MapDef)], image: &le_core::Image, key: (ImageSession, u64, u64)) -> Self {
        let font = FontId::monospace(12.0);
        let char_w = ctx.fonts_mut(|f| f.glyph_width(&font, '0'));
        let one_pack = maps.iter().all(|(pack, _)| pack.pack_id == maps[0].0.pack_id);
        let mut left = 0.0;
        let mut blocks = Vec::new();
        for (pack, map) in maps {
            let texts = |dir, digits| -> Vec<String> {
                map.axis_values(dir, image).iter().enumerate().map(|(i, &v)| map.axis_text(dir, i, v, digits)).collect()
            };
            let x = texts(maps::AxisDir::X, map.x_axis.digits());
            let y = texts(maps::AxisDir::Y, map.y_axis.digits());
            let chars = |texts: &[String]| texts.iter().map(|t| t.chars().count()).max().unwrap_or(1);
            let cell_w = (map.cell_chars(Show::Current).max(chars(&x)).max(3) as f32 + 1.5) * char_w;
            let head_w = (chars(&y).max(3) as f32 + 1.5) * char_w;
            let width = head_w + map.columns as f32 * cell_w;
            let name = if one_pack { map.name.clone() } else { format!("{} · {}", pack.name, map.name) };
            blocks.push(Block { name, left, head_w, cell_w, width, x, y });
            left += width + GAP;
        }
        let (rows, cols) = shape_of(maps[0].1);
        let value = |map: &MapDef, r, c| map.raw_at(image, r, c).map(|raw| map.value_of(raw));
        let same = |a: Option<f64>, b: Option<f64>| match (a, b) {
            (Some(a), Some(b)) => a == b || (a.is_nan() && b.is_nan()),
            (None, None) => true,
            _ => false,
        };
        let mut differ = Vec::with_capacity(rows * cols);
        for r in 0..rows {
            for c in 0..cols {
                let first = value(maps[0].1, r, c);
                differ.push(maps[1..].iter().any(|(_, map)| !same(first, value(map, r, c))));
            }
        }
        Layout { key, blocks, differ, width: left - GAP, char_w }
    }

    /// The map and the cell at a place in the tables, counted from their top left.
    fn hit(&self, pos: Vec2) -> Option<(usize, (usize, usize))> {
        let at = self.blocks.iter().position(|b| (b.left + b.head_w..b.left + b.width).contains(&pos.x))?;
        (pos.y >= NAME_H + ROW_H).then(|| (at, self.cell_in(at, pos)))
    }

    /// The cell of one map nearest to a place, for a drag that leaves the table.
    fn cell_in(&self, at: usize, pos: Vec2) -> (usize, usize) {
        let b = &self.blocks[at];
        let row = ((pos.y - NAME_H - ROW_H) / ROW_H).max(0.0) as usize;
        let col = ((pos.x - b.left - b.head_w) / b.cell_w).max(0.0) as usize;
        (row.min(b.y.len().saturating_sub(1)), col.min(b.x.len().saturating_sub(1)))
    }
}

/// What the window asks of the maps panel after a frame.
#[derive(Default)]
struct Outcome {
    closed: bool,
    /// Open this map in a window of its own.
    open_map: Option<MapId>,
}

impl View {
    /// Put the cursor on a cell of one map; it then stands on that cell in
    /// every map. `extend` keeps the other corner of the selection.
    fn place(&mut self, map: usize, cell: (usize, usize), extend: bool) {
        let map = map.min(self.cols.len() - 1);
        let cell = (cell.0.min(self.shape.0 - 1), cell.1.min(self.shape.1 - 1));
        let anchor = if extend { self.anchor.or(Some(self.cursor)) } else { None };
        if (map, cell, anchor) != (self.active, self.cursor, self.anchor) {
            // A value being typed was meant for the cells left behind.
            self.forget_drafts();
        }
        (self.active, self.cursor, self.anchor) = (map, cell, anchor);
        self.sync();
    }

    /// Every map's own state shows this view's cursor and selection.
    fn sync(&mut self) {
        for win in &mut self.cols {
            win.cursor = self.cursor;
            win.anchor = self.anchor;
        }
    }

    fn forget_drafts(&mut self) {
        for win in &mut self.cols {
            win.entry.clear();
            win.entry_target = None;
            win.confirm = None;
            win.pending = None;
            win.note = None;
        }
    }

    /// The maps as defined now, each with its edit state made ready as a map
    /// window's is before its controls run. `None` when they can no longer
    /// stand side by side.
    fn prepare<'a>(&mut self, project: &'a Project, grid: &HexGrid, tools: &Tools) -> Option<Vec<(&'a Pack, &'a MapDef)>> {
        let ids: Vec<MapId> = self.cols.iter().map(|w| (w.pack_id.clone(), w.map_id.clone())).collect();
        let maps = chosen(project, &ids).ok().filter(|maps| maps.len() == ids.len() && shape_of(maps[0].1) == self.shape)?;
        self.sync();
        for (win, (pack, map)) in self.cols.iter_mut().zip(&maps) {
            win.settle_picked(self.shape.0, self.shape.1);
            win.in_step.refresh(tools, project, pack, map);
            win.refresh_axis_guard(map, project);
            refresh_target(map, win, grid, project);
        }
        Some(maps)
    }

    /// Enter on the entry line: the typed value goes to the selected cells of
    /// the map the cursor is in, the way a map window commits it.
    fn apply(&mut self, map: &MapDef, grid: &mut HexGrid) {
        let win = &mut self.cols[self.active];
        if win.stale_entry(map, grid).is_some() {
            win.entry.clear();
            win.entry_target = None;
            win.confirm = None;
            win.note = Some("The map changed while the value was typed. Type it again.".into());
            return;
        }
        win.op = EntryOp::Set;
        let (revision, said) = (grid.image.revision(), grid.note.clone());
        apply_entry(map, win, grid);
        if win.note.is_some() || win.confirm.is_some() || win.pending.is_some() {
            // Refused, or waiting for a second Enter or for the group's review.
            return;
        }
        win.entry.clear();
        win.entry_target = None;
        if grid.image.revision() == revision && grid.note != said {
            // The hex view refused it (a locked range, a checksum review): say so here too.
            win.note.clone_from(&grid.note);
        }
    }

    fn show(&mut self, ctx: &egui::Context, project: &Project, grid: &mut HexGrid, tools: &Tools) -> Outcome {
        let mut out = Outcome::default();
        let Some(maps) = self.prepare(project, grid, tools) else {
            out.closed = true;
            return out;
        };
        let key = (grid.session, grid.image.revision(), project.pack_generation());
        if self.layout.as_ref().is_none_or(|l| l.key != key) {
            self.layout = Some(Layout::new(ctx, &maps, &grid.image, key));
        }
        let width = self.layout.as_ref().map_or(0.0, |l| l.width);
        let size = Vec2::new((width + 40.0).clamp(440.0, 1000.0), (NAME_H + ROW_H * (self.shape.0 + 1) as f32 + 120.0).min(620.0));
        let mut open = true;
        let window = dialog::window(ctx, "Side by side").open(&mut open).resizable(true).default_size(size).min_size([320.0, 160.0]);
        let shown = window.show(ctx, |ui| self.contents(ui, &maps, grid, &mut out));
        out.closed |= !open;
        let Some(shown) = shown else { return out };
        let layer = shown.response.layer_id;
        if std::mem::take(&mut self.raise) {
            ctx.move_to_top(layer);
        }
        // The keyboard is this window's from a press on it until a press elsewhere.
        if let Some(pos) = ctx.input(|i| i.pointer.primary_pressed().then(|| i.pointer.interact_pos()).flatten()) {
            self.focused = ctx.layer_id_at(pos) == Some(layer);
        }
        out
    }

    fn contents(&mut self, ui: &mut Ui, maps: &[(&Pack, &MapDef)], grid: &mut HexGrid, out: &mut Outcome) {
        let map = maps[self.active].1;
        ui.horizontal_wrapped(|ui| {
            if let Some(group) = &self.group {
                ui.weak(group);
            }
            ui.checkbox(&mut self.mark, "Mark where they differ")
                .on_hover_text("Tint the cells that do not hold the same value in every map shown");
            ui.separator();
            if self.cols[self.active].writable {
                ui.label(format!("Set in {}", map.name)).on_hover_text(
                    "A typed value changes only the map the cursor is in. Click a map, or press Ctrl+Left or Ctrl+Right, to move to it.",
                );
                self.entry_field(ui, map, grid);
            } else {
                ui.weak(format!("{} is read-only", map.name));
            }
            if ui.button("Open map").on_hover_text("Open the map the cursor is in, in a window of its own").clicked() {
                let win = &self.cols[self.active];
                out.open_map = Some((win.pack_id.clone(), win.map_id.clone()));
            }
        });
        self.review(ui, map, grid);
        if self.focused && !ui.ctx().text_edit_focused() {
            self.keys(ui, maps, grid);
        }
        let height = (ui.available_height() - STATUS_H - ui.spacing().item_spacing.y).max(ROW_H * 3.0);
        let Some(layout) = self.layout.take() else { return };
        let total = Vec2::new(layout.width, NAME_H + ROW_H * (self.shape.0 + 1) as f32);
        egui::ScrollArea::both().auto_shrink(false).max_height(height).show_viewport(ui, |ui, viewport| {
            let (rect, response) = ui.allocate_exact_size(total, Sense::click_and_drag());
            if std::mem::take(&mut self.reveal) {
                let block = &layout.blocks[self.active];
                let (r, c) = self.cursor;
                let at = rect.min + Vec2::new(block.left + block.head_w + c as f32 * block.cell_w, NAME_H + ROW_H * (r + 1) as f32);
                ui.scroll_to_rect(Rect::from_min_size(at, Vec2::new(block.cell_w, ROW_H)), None);
            }
            self.paint(ui, rect, viewport, &layout, maps, grid);
            let Some(pos) = response.interact_pointer_pos().map(|p| p - rect.min) else { return };
            let shift = ui.input(|i| i.modifiers.shift);
            if response.double_clicked() {
                if let Some((at, cell)) = layout.hit(pos) {
                    self.place(at, cell, false);
                    self.start_entry(maps[at].1, grid, None);
                }
            } else if response.is_pointer_button_down_on() && ui.input(|i| i.pointer.primary_pressed()) {
                if let Some((at, cell)) = layout.hit(pos) {
                    self.place(at, cell, shift);
                }
            } else if response.dragged_by(egui::PointerButton::Primary) {
                self.place(self.active, layout.cell_in(self.active, pos), true);
            }
        });
        ui.add(egui::Label::new(self.status(maps, &grid.image)).truncate().selectable(false));
        self.layout = Some(layout);
    }

    /// The entry line: a value for the selected cells of the map the cursor is in.
    fn entry_field(&mut self, ui: &mut Ui, map: &MapDef, grid: &mut HexGrid) {
        let id = egui::Id::unique("side-by-side-entry");
        let opening = std::mem::take(&mut self.focus_entry);
        if opening {
            // The next frame's text goes after what was typed to open the line.
            egui::TextEdit::store_state(ui.ctx(), id, Default::default());
            ui.memory_mut(|m| m.request_focus(id));
        }
        let win = &mut self.cols[self.active];
        let r = ui.add(egui::TextEdit::singleline(&mut win.entry).id(id).desired_width(92.0).hint_text("value, Enter"));
        r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::TextInput, true, "Side by side entry"));
        if r.changed() {
            if win.entry_target.is_none() || win.entry.trim().is_empty() {
                win.bind_entry(map, grid);
            }
            win.confirm = None;
            win.note = None;
        }
        if (r.lost_focus() || opening && !r.has_focus()) && ui.input(|i| i.key_pressed(Key::Enter)) {
            ui.input_mut(|i| i.events.retain(|e| !matches!(e, egui::Event::Text(_))));
            self.apply(map, grid);
        }
    }

    /// Open the entry line with `typed`, or with the cursor cell's value to type over.
    fn start_entry(&mut self, map: &MapDef, grid: &HexGrid, typed: Option<&str>) {
        let win = &mut self.cols[self.active];
        if !win.writable {
            win.note = Some("This map is read-only.".into());
            return;
        }
        let Some(text) =
            typed.map(str::to_owned).or_else(|| map.raw_at(&grid.image, win.cursor.0, win.cursor.1).map(|raw| map.format_value(raw)))
        else {
            return;
        };
        win.op = EntryOp::Set;
        win.entry = text;
        win.bind_entry(map, grid);
        win.confirm = None;
        win.note = None;
        self.focus_entry = true;
    }

    /// A refusal, and an edit that waits: for a second Enter when it would
    /// clip, or for the bank group's list when the map is kept in step.
    fn review(&mut self, ui: &mut Ui, map: &MapDef, grid: &mut HexGrid) {
        let win = &mut self.cols[self.active];
        if let Some(note) = &win.note {
            ui.colored_label(ui.visuals().warn_fg_color, note);
        }
        if win.pending.is_some() && group_review(ui, map, win, grid).is_none() {
            ui.horizontal(|ui| {
                if ui.button("Apply anyway").clicked() {
                    accept_pending(map, win, grid);
                }
                if ui.button("Leave it").clicked() {
                    win.pending = None;
                    win.note = None;
                }
            });
        }
        if win.pending.is_none() && win.confirm.is_none() && win.entry_target.is_none() && !win.entry.is_empty() && win.note.is_some() {
            // A group edit that was applied or left: the entry is done with.
            win.entry.clear();
        }
    }

    /// The keys of the tables, while no text field has the keyboard.
    fn keys(&mut self, ui: &mut Ui, maps: &[(&Pack, &MapDef)], grid: &mut HexGrid) {
        let (moves, turn, shift, typed, undo, redo, esc, enter) = ui.input_mut(|i| {
            let ctrl = i.modifiers.command || i.modifiers.ctrl;
            let n = |k: Key| i.num_presses(k) as i64;
            let across = n(Key::ArrowRight) - n(Key::ArrowLeft);
            let moves = if ctrl { (0, 0) } else { (n(Key::ArrowDown) - n(Key::ArrowUp), across) };
            let typed: String =
                i.events.iter().filter_map(|e| if let egui::Event::Text(t) = e { Some(t.as_str()) } else { None }).collect();
            // Redo first: a shortcut without Shift also matches when Shift is held.
            let redo = ctrl
                && (i.consume_key(egui::Modifiers::COMMAND | egui::Modifiers::SHIFT, Key::Z)
                    || i.consume_key(egui::Modifiers::COMMAND, Key::Y));
            let undo = ctrl && i.consume_key(egui::Modifiers::COMMAND, Key::Z);
            let typed = if ctrl { String::new() } else { typed };
            (
                moves,
                if ctrl { across } else { 0 },
                i.modifiers.shift,
                typed,
                undo,
                redo,
                i.key_pressed(Key::Escape),
                i.key_pressed(Key::Enter),
            )
        });
        if moves != (0, 0) {
            let to = |at: usize, by: i64| (at as i64 + by).max(0) as usize;
            self.place(self.active, (to(self.cursor.0, moves.0), to(self.cursor.1, moves.1)), shift);
            self.reveal = true;
        }
        if turn != 0 {
            // On to the map beside this one. The selection stays where it is.
            let at = (self.active as i64 + turn).clamp(0, self.cols.len() as i64 - 1) as usize;
            if at != self.active {
                self.forget_drafts();
                self.active = at;
                self.reveal = true;
            }
        }
        let map = maps[self.active].1;
        if esc {
            self.forget_drafts();
            self.anchor = None;
            self.sync();
        }
        if undo {
            grid.undo();
        }
        if redo {
            grid.redo();
        }
        let number = |c: char| c.is_ascii_digit() || matches!(c, '.' | ',' | '-' | '+');
        if let Some(at) = typed.find(number) {
            self.start_entry(map, grid, Some(&typed[at..]));
            if ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, Key::Enter)) {
                self.focus_entry = false;
                self.apply(map, grid);
            } else {
                ui.ctx().request_repaint();
            }
        } else if enter && self.cols[self.active].confirm.is_some() {
            // The second Enter on a value that clips.
            self.apply(map, grid);
        }
    }

    /// Where the cursor is, the smallest and the largest value there, and the
    /// value in every map.
    fn status(&self, maps: &[(&Pack, &MapDef)], image: &le_core::Image) -> String {
        let (r, c) = self.cursor;
        let cells: Vec<_> = maps
            .iter()
            .filter_map(|(_, map)| {
                let raw = map.raw_at(image, r, c)?;
                Some((map.name.as_str(), map.value_of(raw), map.format_value(raw)))
            })
            .collect();
        let mut text = format!("Row {}, column {}", r + 1, c + 1);
        let by_value = |a: &&(&str, f64, String), b: &&(&str, f64, String)| a.1.total_cmp(&b.1);
        if let (Some(low), Some(high)) = (cells.iter().min_by(by_value), cells.iter().max_by(by_value)) {
            text.push_str(&format!("  ·  min {}  ·  max {}", low.2.trim(), high.2.trim()));
        }
        for (name, _, shown) in &cells {
            text.push_str(&format!("  ·  {name} {}", shown.trim()));
        }
        text
    }

    /// The tables. Only the rows and columns in view are drawn.
    fn paint(&self, ui: &Ui, rect: Rect, viewport: Rect, layout: &Layout, maps: &[(&Pack, &MapDef)], grid: &HexGrid) {
        let (rows, cols) = self.shape;
        let p = pal();
        let visuals = ui.visuals();
        let painter = ui.painter_at(rect.intersect(ui.clip_rect()));
        let font = FontId::monospace(12.0);
        let top = NAME_H + ROW_H;
        let first_row = (((viewport.min.y - top) / ROW_H).floor().max(0.0) as usize).min(rows);
        let last_row = (((viewport.max.y - top) / ROW_H).ceil().max(0.0) as usize).min(rows);
        let sel_fill = visuals.panel_fill.blend(grid.colours.selection);
        let differs = visuals.warn_fg_color.gamma_multiply(0.3);
        let area = self.cols[self.active].corners().edges();
        let mut text = String::new();
        for (at, (block, (_, map))) in layout.blocks.iter().zip(maps).enumerate() {
            if block.left + block.width < viewport.min.x || block.left > viewport.max.x {
                continue;
            }
            let active = at == self.active;
            let origin = rect.min + Vec2::new(block.left, 0.0);
            let whole = Rect::from_min_size(origin, Vec2::new(block.width, top + rows as f32 * ROW_H));
            let name = painter.with_clip_rect(whole.intersect(painter.clip_rect()));
            let ink = if active { p.ink } else { p.muted };
            name.text(origin + Vec2::new(3.0, 2.0), Align2::LEFT_TOP, &block.name, FontId::proportional(12.5), ink);
            if active {
                let under = origin.y + NAME_H - 1.5;
                painter.hline(origin.x..=origin.x + block.width, under, Stroke::new(if self.focused { 2.0 } else { 1.0 }, p.accent));
            }
            let head = origin + Vec2::new(0.0, NAME_H);
            painter.rect_filled(Rect::from_min_size(head, Vec2::new(block.width, ROW_H)), 0.0, visuals.faint_bg_color);
            painter.rect_filled(Rect::from_min_size(head, Vec2::new(block.head_w, whole.bottom() - head.y)), 0.0, visuals.faint_bg_color);
            let local = viewport.min.x - block.left - block.head_w;
            let first_col = ((local / block.cell_w).floor().max(0.0) as usize).min(cols);
            let last_col = ((((viewport.max.x - block.left - block.head_w) / block.cell_w).ceil().max(0.0)) as usize).min(cols);
            let right = |c: usize| head.x + block.head_w + (c as f32 + 1.0) * block.cell_w - layout.char_w * 0.75;
            let axis = |on: bool| if on { visuals.text_color() } else { visuals.weak_text_color() };
            for c in first_col..last_col {
                if let Some(caption) = block.x.get(c) {
                    painter.text(Pos2::new(right(c), head.y + PAD), Align2::RIGHT_TOP, caption, font.clone(), axis(c == self.cursor.1));
                }
            }
            for r in first_row..last_row {
                let y = head.y + (r as f32 + 1.0) * ROW_H;
                if let Some(caption) = block.y.get(r) {
                    let x = head.x + block.head_w - layout.char_w * 0.75;
                    painter.text(Pos2::new(x, y + PAD), Align2::RIGHT_TOP, caption, font.clone(), axis(r == self.cursor.0));
                }
                for c in first_col..last_col {
                    let Some(raw) = map.raw_at(&grid.image, r, c) else { continue };
                    let original = map.original_raw_at(&grid.image, r, c).unwrap_or(raw);
                    let cell =
                        Rect::from_min_size(Pos2::new(head.x + block.head_w + c as f32 * block.cell_w, y), Vec2::new(block.cell_w, ROW_H));
                    let selected = (area.top..=area.bottom).contains(&r) && (area.left..=area.right).contains(&c);
                    let marked = self.mark && layout.differ.get(r * cols + c).copied().unwrap_or(false);
                    if selected {
                        painter.rect_filled(cell, 0.0, sel_fill);
                        if marked {
                            // The tint stays as a strip before the value.
                            painter.rect_filled(cell.with_max_x(cell.left() + 3.0), 0.0, visuals.warn_fg_color);
                        }
                        let sides = Sides { top: r == area.top, right: c == area.right, bottom: r == area.bottom, left: c == area.left };
                        sides.paint(&painter, cell, 1.0, if active { p.accent } else { p.muted });
                        if (r, c) == self.cursor {
                            let line = if active && self.focused { 2.0 } else { 1.0 };
                            Sides::ALL.paint(&painter, cell.shrink(1.0), line, if active { p.accent } else { p.muted });
                        }
                    } else if marked {
                        painter.rect_filled(cell.shrink(0.5), 0.0, differs);
                    }
                    map.shown_cell(Show::Current, raw, original, &mut text);
                    let colour = match (raw != original, selected) {
                        (true, true) => hue_on(grid.colours.changed, sel_fill),
                        (true, false) => grid.colours.changed,
                        (false, true) => ink_on(visuals.text_color(), sel_fill),
                        (false, false) => visuals.text_color(),
                    };
                    let at = Pos2::new(cell.right() - layout.char_w * 0.75, cell.top() + PAD);
                    painter.text(at, Align2::RIGHT_TOP, &text, font.clone(), colour);
                }
            }
        }
    }
}

impl MapsUi {
    /// Open what the list or a map window asked for, and draw the window.
    pub(super) fn side_by_side_window(&mut self, ctx: &egui::Context, project: &Project, grid: &mut HexGrid) {
        if let Some(ids) = self.side_by_side.ask.take()
            && let Err(why) = self.side_by_side.open(project, &ids, None)
        {
            self.problem = Some(why);
        }
        let mut asked = None;
        for w in &mut self.windows {
            if std::mem::take(&mut w.group_side.asked) {
                asked = Some((w.pack_id.clone(), w.map_id.clone(), w.cursor));
            }
        }
        if let Some((pack_id, map_id, cursor)) = asked {
            let opened = match self.selection_tools.group_of(&pack_id, &map_id) {
                Some((group, ids)) => self.side_by_side.open(project, &ids, Some(&format!("Bank group {group}"))).map(|()| ids),
                None => Err("Not opened side by side: no bank group holds this map any more.".into()),
            };
            match (opened, &mut self.side_by_side.view) {
                (Ok(ids), Some(view)) => {
                    // The cursor starts where it stood in the map window.
                    let at = ids.iter().position(|(p, m)| *p == pack_id && *m == map_id).unwrap_or(0);
                    view.place(at, cursor, false);
                }
                (Err(why), _) => self.problem = Some(why),
                _ => {}
            }
        }
        let Some(mut view) = self.side_by_side.view.take() else { return };
        // The maps kept in step are worked out from the groups, also while no map window is open.
        self.selection_tools.reload_groups(project);
        let out = view.show(ctx, project, grid, &self.selection_tools);
        if let Some((pack, map)) = out.open_map {
            self.open_window(&pack, &map);
            view.focused = false;
        }
        if view.focused {
            // One window has the keyboard.
            self.focus = None;
        }
        if !out.closed {
            self.side_by_side.view = Some(view);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use le_core::{DataMode, Image};

    /// Three 2×2 maps of bytes at 0, 8 and 16, shown side by side.
    fn three() -> (tempfile::TempDir, Project, HexGrid, View, Vec<u8>) {
        let folder = tempfile::tempdir().unwrap();
        let mut bytes = vec![0u8; 64];
        for at in [0, 8, 16] {
            bytes[at..at + 4].copy_from_slice(&[10, 20, 30, 40]);
        }
        let mut project = Project::create(&folder.path().join("Side.ltproj"), "Side", bytes.clone()).unwrap();
        let mut pack = Pack::new("Torque maps", Origin::User);
        for bank in 0..3 {
            pack.maps.push(MapDef::new(&format!("Torque bank {}", bank + 1), &element_of(&project), bank * 8, 2, 2, DataMode::U8));
        }
        let ids: Vec<MapId> = pack.maps.iter().map(|m| (pack.pack_id.clone(), m.map_id.clone())).collect();
        project.save_pack(pack).unwrap();
        let mut side = SideBySide::default();
        side.open(&project, &ids, None).unwrap();
        (folder, project, HexGrid::new(Image::new(bytes.clone())), side.view.unwrap(), bytes)
    }

    #[test]
    fn the_cursor_and_the_selection_of_one_map_are_those_of_every_map() {
        let (_folder, _project, _grid, mut view, _) = three();
        view.place(1, (1, 0), false);
        assert_eq!(view.active, 1);
        assert!(view.cols.iter().all(|w| w.cursor == (1, 0) && w.anchor.is_none()));
        // A drag or Shift with an arrow keeps the other corner, in every map alike.
        view.place(1, (0, 1), true);
        for win in &view.cols {
            assert_eq!((win.cursor, win.anchor), ((0, 1), Some((1, 0))));
            assert_eq!(win.selected().count(), 4);
        }
        // A cell past the edge is the last one.
        view.place(2, (9, 9), false);
        assert!(view.active == 2 && view.cols.iter().all(|w| w.cursor == (1, 1)));
    }

    #[test]
    fn a_typed_value_changes_only_the_map_the_cursor_is_in_and_one_undo_takes_it_back() {
        let (_folder, project, mut grid, mut view, before) = three();
        let tools = Tools::default();
        view.place(1, (0, 1), false);
        let maps = view.prepare(&project, &grid, &tools).unwrap();
        let map = maps[1].1;
        view.start_entry(map, &grid, Some("99"));
        view.apply(map, &mut grid);
        let mut expected = before.clone();
        expected[9] = 99;
        assert_eq!(grid.image.data(), &expected, "{:?}", view.cols[1].note);
        assert!(view.cols[1].entry.is_empty());
        assert_eq!(grid.changes.len(), 1);
        grid.undo();
        assert_eq!(grid.image.data(), &before);
    }

    #[test]
    fn the_window_draws_the_maps_and_the_status_line() {
        use egui_kittest::kittest::Queryable;
        let (_folder, project, mut grid, mut view, _) = three();
        let tools = Tools::default();
        view.mark = true;
        view.place(2, (1, 1), false);
        let mut h = egui_kittest::Harness::builder().with_size([900.0, 500.0]).build_ui(move |ui| {
            view.show(ui.ctx(), &project, &mut grid, &tools);
        });
        h.run_steps(3);
        h.get_by_label("Mark where they differ");
        h.get_by_label_contains("Set in Torque bank 3");
        h.get_by_label_contains("Row 2, column 2  ·  min 40  ·  max 40  ·  Torque bank 1 40");
    }

    #[test]
    fn maps_of_another_shape_and_too_many_maps_are_refused_with_the_reason() {
        let (_folder, mut project, _grid, _view, _) = three();
        let mut pack = project.pack_list().next().unwrap().0.clone();
        let element = element_of(&project);
        pack.maps.push(MapDef::new("Curve", &element, 32, 4, 1, DataMode::U8));
        for n in 0..LIMIT {
            pack.maps.push(MapDef::new(&format!("More {n}"), &element, 40, 2, 2, DataMode::U8));
        }
        project.save_pack(pack.clone()).unwrap();
        let id = |i: usize| (pack.pack_id.clone(), pack.maps[i].map_id.clone());
        let mut side = SideBySide::default();
        let why = side.open(&project, &[id(0), id(3)], None).unwrap_err();
        assert!(why.contains("Torque bank 1 is 2×2") && why.contains("Curve is 4×1"), "{why}");
        let all: Vec<MapId> = (0..pack.maps.len()).filter(|&i| i != 3).map(id).collect();
        let why = side.open(&project, &all, None).unwrap_err();
        assert!(why.contains("11 maps are too many"), "{why}");
        assert!(side.open(&project, &[id(0)], None).is_err() && side.view.is_none());
    }
}
