//! The joined map window: several maps shown and edited as one table.
//!
//! The parts stay ordinary maps. `le_core::maps::join` checks that they fit
//! together and gives a plain definition of the joined size with a small image
//! of the joined cells; every number here is read and changed through that
//! definition, so this window has no conversion or rounding of its own. A
//! change is worked out on the joined cells, turned into the same change on the
//! bytes of the file, checked against the breakpoints that lie in each part,
//! and handed to the hex view's one undo history. So one edit is one undo step
//! however many parts it touches, and only the cells that change are written.
//!
//! The parts and what guards them are looked up again when the definitions,
//! the bank groups or the project's write access change; the joined cells are
//! gathered again when the bytes change. Nothing is worked out per frame.
//!
//! This file holds the state, the edits and the keys; the drawing of the table
//! is in `joined/table.rs`.

use le_core::Image;
use le_core::maps::join::{self, Joined, Kind, Record};

use super::selection_tools::Tools;
use super::table_edit::{AxisGuard, ends_sign, take_back};
use super::*;
use crate::app::document::{DocumentStamp, ImageSession};
use crate::maps_ui::icons::{self as icons, Icon};

mod block;
mod table;

/// The open joined tables, and which of them has the keyboard.
#[derive(Default)]
pub(super) struct JoinedWindows {
    list: Vec<JoinedWindow>,
    focus: Option<u64>,
    /// Counts the windows opened, to key each one.
    serial: u64,
    /// The map window that had the keyboard when last looked. Another one
    /// since then means the keyboard was given to a map window.
    map_focus: Option<u64>,
}

impl JoinedWindows {
    /// A joined table has the keyboard, so the hex view leaves the keys alone.
    pub(super) fn has_keys(&self) -> bool {
        self.focus.is_some()
    }

    #[cfg(test)]
    pub(super) fn window(&mut self, at: usize) -> &mut JoinedWindow {
        &mut self.list[at]
    }
}

/// What the parts were looked up for: the image, the memory shown, the
/// definitions, the bank groups and whether the project may be written.
type PartsKey = (ImageSession, usize, u64, u64, bool);

/// The parts of a join as the packs define them now.
struct Parts {
    /// The memory the parts must lie in.
    element: String,
    defs: Vec<MapDef>,
    /// The breakpoints of other maps that lie in each part's cells.
    guards: Vec<AxisGuard>,
    /// Why nothing at all may be written, naming the part that says so.
    closed: Option<String>,
    /// Which part is locked. Its cells can still be put back to the original, as in its own window.
    locked: Option<String>,
}

impl Parts {
    fn find(record: &Record, project: &Project, tools: &Tools) -> Result<Parts, String> {
        let mut parts = Parts {
            element: project.active_element().element_id.clone(),
            defs: Vec::new(),
            guards: Vec::new(),
            closed: (!project.is_writable()).then(|| "This project is open read-only.".to_string()),
            locked: None,
        };
        for (pack_id, map_id) in &record.members {
            let (pack, _) = project.pack_list().find(|(pack, on)| *on && pack.pack_id == *pack_id).ok_or("Missing or disabled pack.")?;
            let map = pack.with_table(pack.map(map_id).ok_or("Missing map.")?);
            if parts.closed.is_none() {
                if pack.is_source() {
                    parts.closed = Some(format!("{} is in the source pack {}, which is never written.", map.name, pack.name));
                } else if let Some(kept) = tools.kept_in_step(pack_id, map_id).first() {
                    // Its group must see every change first, and that review is in the map's own window.
                    parts.closed = Some(format!("{} is kept in step by {}. Change it in its own window.", map.name, kept.group));
                }
            }
            if parts.locked.is_none() && map.locked().is_some() {
                parts.locked = Some(if map.read_only {
                    format!("{} is locked. Untick read-only in its Properties to change this table.", map.name)
                } else {
                    format!("The formula of {} has no way back to a stored number.", map.name)
                });
            }
            parts.guards.push(AxisGuard::new(&map, project));
            parts.defs.push(map);
        }
        Ok(parts)
    }

    /// Why the table is read-only, if it is.
    fn read_only(&self) -> Option<&str> {
        self.closed.as_deref().or(self.locked.as_deref())
    }
}

/// The parts put together, with the joined cells as they are in the image now.
pub(super) struct Table {
    joined: Joined,
    /// The joined cells alone, for the joined definition to read.
    image: Image,
    x: Vec<f64>,
    y: Vec<f64>,
    /// The longest breakpoint text of each axis, in characters.
    x_chars: usize,
    y_chars: usize,
}

impl Table {
    fn build(record: &Record, parts: &Parts, real: &Image) -> Result<Table, String> {
        let defs: Vec<&MapDef> = parts.defs.iter().collect();
        let joined = Joined::build(&record.name, record.kind, record.value.as_ref(), &defs, &parts.element, real)?;
        let image = joined.image(real).ok_or(join::EXPIRED)?;
        let def = joined.def();
        let texts = |dir, values: &[f64]| {
            let digits = def.axis(dir).digits();
            values.iter().enumerate().map(|(i, &v)| def.axis_text(dir, i, v, digits).chars().count()).max().unwrap_or(1)
        };
        let (x, y) = (def.axis_values(maps::AxisDir::X, &image), def.axis_values(maps::AxisDir::Y, &image));
        let (x_chars, y_chars) = (texts(maps::AxisDir::X, &x), texts(maps::AxisDir::Y, &y));
        Ok(Table { joined, image, x, y, x_chars, y_chars })
    }
}

/// A typed change that would clip, waiting for a second Enter.
struct Held {
    selection: Selection,
    op: Op,
    /// The change, on the joined cells.
    change: Proposal,
}

/// A lone `+` or `-` stepped the selection at once, but may yet prove to be
/// the sign of a number being typed (as in a map window).
struct Sign {
    sign: char,
    selection: Selection,
    /// The step as it was written to the file, when it changed anything.
    written: Option<(DocumentStamp, Proposal)>,
}

/// The cursor cell and the other corner of the selected block.
type Selection = ((usize, usize), Option<(usize, usize)>);

/// One open joined table.
pub(super) struct JoinedWindow {
    record: Record,
    serial: u64,
    /// Asked to come to the front.
    raise: bool,
    pub(super) cursor: (usize, usize),
    pub(super) anchor: Option<(usize, usize)>,
    /// The cursor was moved by a key: bring its cell into sight.
    reveal: bool,
    show: Show,
    op: EntryOp,
    pub(super) entry: String,
    focus_entry: bool,
    /// The entry was refused, or would clip and waits for a second Enter.
    pub(super) note: Option<String>,
    confirm: Option<Held>,
    /// Pasted, interpolated or smoothed values that would clip, waiting for "Apply anyway".
    pending: Option<block::Pending>,
    sign: Option<Sign>,
    /// The parts, or why they cannot be found.
    parts: Option<(PartsKey, Result<Parts, String>)>,
    /// The joined table for an image revision, or why the parts do not fit together.
    table: Option<(u64, Result<Table, String>)>,
}

impl JoinedWindow {
    fn new(record: Record, serial: u64) -> JoinedWindow {
        JoinedWindow {
            record,
            serial,
            raise: false,
            cursor: (0, 0),
            anchor: None,
            reveal: false,
            show: Show::Current,
            op: EntryOp::Set,
            entry: String::new(),
            focus_entry: false,
            note: None,
            confirm: None,
            pending: None,
            sign: None,
            parts: None,
            table: None,
        }
    }

    fn id(&self) -> egui::Id {
        egui::Id::unique(("joined", self.serial))
    }

    fn selection(&self) -> Selection {
        (self.cursor, self.anchor)
    }

    fn corners(&self) -> maps::Corners {
        let a = self.anchor.unwrap_or(self.cursor);
        maps::Corners::new(maps::CellPos::new(a.0, a.1), maps::CellPos::new(self.cursor.0, self.cursor.1))
    }

    fn edges(&self) -> maps::Edges {
        self.corners().edges()
    }

    fn selected(&self) -> Vec<(usize, usize)> {
        let e = self.edges();
        (e.top..=e.bottom).flat_map(|r| (e.left..=e.right).map(move |c| (r, c))).collect()
    }

    /// Look the parts up again when the definitions, the bank groups or the
    /// write access changed, and gather the joined cells again when the bytes did.
    fn refresh(&mut self, project: &Project, grid: &HexGrid, tools: &Tools) {
        let key = (grid.session, grid.element_index, project.pack_generation(), tools.groups_revision(), project.is_writable());
        if self.parts.as_ref().is_none_or(|(k, _)| *k != key) {
            self.parts = Some((key, Parts::find(&self.record, project, tools)));
            self.table = None;
        }
        self.gather(grid);
    }

    /// The joined cells of the image as it is now. Also called between two
    /// edits of one frame, so that the second starts from the first's bytes.
    fn gather(&mut self, grid: &HexGrid) {
        let revision = grid.image.revision();
        if self.table.as_ref().is_some_and(|(r, _)| *r == revision) {
            return;
        }
        let built = match &self.parts {
            Some((_, Ok(parts))) => Table::build(&self.record, parts, &grid.image),
            Some((_, Err(why))) => Err(why.clone()),
            None => return,
        };
        if let Ok(table) = &built {
            let def = table.joined.def();
            let last = (def.rows as usize - 1, def.columns as usize - 1);
            self.cursor = (self.cursor.0.min(last.0), self.cursor.1.min(last.1));
            self.anchor = self.anchor.map(|(r, c)| (r.min(last.0), c.min(last.1)));
        }
        self.table = Some((revision, built));
        // It was worked out on bytes or parts that are no longer the ones shown.
        if self.confirm.take().is_some() | self.pending.take().is_some() {
            self.note = Some(join::EXPIRED.into());
        }
    }

    fn ready(&self) -> Result<(&Parts, &Table), String> {
        match (&self.parts, &self.table) {
            (Some((_, Ok(parts))), Some((_, Ok(table)))) => Ok((parts, table)),
            (Some((_, Err(why))), _) | (_, Some((_, Err(why)))) => Err(why.clone()),
            _ => Err(join::EXPIRED.into()),
        }
    }

    /// What `op` would do to the selected cells, worked out on the joined cells.
    fn propose(&mut self, grid: &HexGrid, op: &Op) -> Result<Proposal, String> {
        // Another edit takes the place of one that waits for "Apply anyway".
        self.pending = None;
        self.gather(grid);
        let (parts, table) = self.ready()?;
        if let Some(why) = &parts.closed {
            return Err(why.clone());
        }
        // Said here, so that the part is named and not the joined table.
        if let Some(why) = parts.locked.as_ref().filter(|_| *op != Op::Original) {
            return Err(why.clone());
        }
        table.joined.def().propose(&table.image, self.selected(), op)
    }

    /// A change of the joined cells as the same change of the file: each byte
    /// goes to the part that owns it, and no part may have a breakpoint of
    /// another map moved by it.
    fn real(&self, grid: &HexGrid, change: &Proposal) -> Result<Proposal, String> {
        let (parts, table) = self.ready()?;
        let real = table.joined.proposal(change, &grid.image)?;
        for guard in &parts.guards {
            guard.check(&real)?;
        }
        Ok(real)
    }

    /// Write a change worked out on the joined cells, as one undo step. The
    /// written change is given back when the bytes changed.
    fn commit(&mut self, grid: &mut HexGrid, change: &Proposal) -> Option<Proposal> {
        let real = match self.real(grid, change) {
            Ok(real) => real,
            Err(why) => {
                self.note = Some(why);
                return None;
            }
        };
        let revision = grid.image.revision();
        grid.commit(real.clone());
        if grid.image.revision() == revision {
            // Nothing to change, or refused by a protected range or held for
            // a checksum review: then the hex view says which.
            self.note = if real.is_empty() { None } else { grid.note.clone() };
            return None;
        }
        self.note = None;
        Some(real)
    }

    /// A step or another edit straight from a key or a button.
    fn run(&mut self, grid: &mut HexGrid, op: &Op) {
        self.confirm = None;
        match self.propose(grid, op) {
            Ok(change) => {
                self.commit(grid, &change);
            }
            Err(why) => self.note = Some(why),
        }
    }

    /// What the entry line asks of the selected cells. Set with exactly the
    /// text the cursor cell shows gives that cell's stored number, as in a map window.
    fn typed_op(&self) -> Result<Op, String> {
        let (_, table) = self.ready()?;
        let def = table.joined.def();
        if self.op == EntryOp::Set {
            let shown =
                def.raw_at(&table.image, self.cursor.0, self.cursor.1).filter(|&raw| def.format_value(raw).trim() == self.entry.trim());
            if let Some(raw) = shown.or_else(|| def.raw_for_text(&self.entry)) {
                return Ok(Op::SetRaw(raw));
            }
        }
        entry_op(self.op, &self.entry)
    }

    /// Apply the entry line to the selected cells. A result that clips is
    /// reported first and needs a second Enter.
    pub(super) fn apply_entry(&mut self, grid: &mut HexGrid) {
        self.gather(grid);
        let confirmed = self.confirm.take();
        let op = match self.typed_op() {
            Ok(op) => op,
            Err(why) => {
                self.note = Some(why);
                return;
            }
        };
        let proposal = self.propose(grid, &op);
        if let Some(held) = confirmed {
            // Worked out again from the cells as they are now: only the very
            // same change is what the first Enter showed.
            if held.selection == self.selection() && held.op == op && proposal.as_ref().ok() == Some(&held.change) {
                self.commit(grid, &held.change);
            } else {
                self.note = Some(join::EXPIRED.into());
            }
            return;
        }
        match proposal {
            Ok(change) if change.clamped > 0 => {
                self.note = Some(format!(
                    "{} of {} cells would be clipped to the type's range. Enter again to apply anyway, Esc to leave it.",
                    change.clamped, change.cells
                ));
                self.confirm = Some(Held { selection: self.selection(), op, change });
            }
            Ok(change) => {
                self.commit(grid, &change);
            }
            Err(why) => self.note = Some(why),
        }
    }

    fn step_by_sign(&mut self, grid: &mut HexGrid, sign: char) {
        self.confirm = None;
        match self.propose(grid, &Op::Step(if sign == '-' { -1 } else { 1 })) {
            Ok(change) => {
                let written = self.commit(grid, &change).map(|real| (DocumentStamp::capture(grid, None), real));
                self.sign = Some(Sign { sign, selection: self.selection(), written });
            }
            Err(why) => self.note = Some(why),
        }
    }

    /// The sign waiting for its number, with its step taken back.
    fn take_sign(&mut self, grid: &mut HexGrid) -> Option<char> {
        let Sign { sign, selection, written } = self.sign.take()?;
        if selection != self.selection() {
            return None;
        }
        if let Some((stamp, real)) = written
            && stamp.matches(grid, None)
        {
            take_back(grid, real);
        }
        Some(sign)
    }

    /// Keys for the joined table that has the keyboard.
    fn keys(&mut self, ui: &mut Ui, grid: &mut HexGrid) {
        let Ok((_, table)) = self.ready() else { return };
        let def = table.joined.def();
        let (rows, cols) = (def.rows as usize, def.columns as usize);
        let coarse_by = match def.step_op(1, true) {
            Op::Step(by) => by,
            _ => 1,
        };
        let (moves, shift, ctrl, typed, undo, redo, all, esc) = ui.input_mut(|i| {
            if i.events.iter().take_while(|e| !matches!(e, egui::Event::Text(_))).any(ends_sign) {
                self.sign = None;
            }
            let ctrl = i.modifiers.command || i.modifiers.ctrl;
            let n = |k: Key| i.num_presses(k) as i64;
            let moves = if ctrl { (0, 0) } else { (n(Key::ArrowDown) - n(Key::ArrowUp), n(Key::ArrowRight) - n(Key::ArrowLeft)) };
            let typed: String =
                i.events.iter().filter_map(|e| if let egui::Event::Text(t) = e { Some(t.as_str()) } else { None }).collect();
            // Redo first: a shortcut without Shift also matches when Shift is held.
            let redo = ctrl
                && (i.consume_key(egui::Modifiers::COMMAND | egui::Modifiers::SHIFT, Key::Z)
                    || i.consume_key(egui::Modifiers::COMMAND, Key::Y));
            let undo = ctrl && i.consume_key(egui::Modifiers::COMMAND, Key::Z);
            let all = ctrl && i.consume_key(egui::Modifiers::COMMAND, Key::A);
            (moves, i.modifiers.shift, ctrl, typed, undo, redo, all, i.key_pressed(Key::Escape))
        });
        let (copy, paste) = ui.input(|i| {
            let paste = i.events.iter().find_map(|e| if let egui::Event::Paste(text) = e { Some(text.clone()) } else { None });
            (i.events.iter().any(|e| matches!(e, egui::Event::Copy)), paste)
        });
        if moves != (0, 0) {
            if shift && self.anchor.is_none() {
                self.anchor = Some(self.cursor);
            } else if !shift {
                self.anchor = None;
            }
            self.cursor = (
                (self.cursor.0 as i64 + moves.0).clamp(0, rows as i64 - 1) as usize,
                (self.cursor.1 as i64 + moves.1).clamp(0, cols as i64 - 1) as usize,
            );
            self.reveal = true;
            self.confirm = None;
        }
        if all {
            self.anchor = Some((0, 0));
            self.cursor = (rows - 1, cols - 1);
            self.confirm = None;
        }
        if esc {
            self.anchor = None;
            self.note = None;
            self.confirm = None;
            self.pending = None;
        }
        if copy {
            self.copy(ui.ctx(), false);
        }
        if let Some(text) = paste {
            self.paste(grid, &text);
            return;
        }
        // The entry field gave the keyboard back on the first Enter, so the second one arrives here.
        if self.confirm.is_some() && ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, Key::Enter)) {
            self.apply_entry(grid);
            return;
        }
        if undo {
            grid.undo();
        }
        if redo {
            grid.redo();
        }
        if ctrl {
            // Ctrl with + or - takes a coarse step.
            let coarse = ui.input_mut(|i| {
                let mut n = 0;
                for k in [Key::Plus, Key::Equals] {
                    n += i.consume_key(egui::Modifiers::COMMAND, k) as i64
                        + i.consume_key(egui::Modifiers::COMMAND | egui::Modifiers::SHIFT, k) as i64;
                }
                n - i.consume_key(egui::Modifiers::COMMAND, Key::Minus) as i64
            });
            if coarse != 0 {
                self.run(grid, &Op::Step(coarse_by * coarse));
            }
            return;
        }
        if ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, Key::F11)) {
            self.run(grid, &Op::Original);
        }
        // A frame can hold several keystrokes. Once one of them opens the
        // entry, the rest of the text belongs to it.
        let number = |c: char| c.is_ascii_digit() || matches!(c, '.' | ',');
        for (i, ch) in typed.char_indices() {
            let rest = &typed[i + ch.len_utf8()..];
            // A sign typed just before a number, in an earlier frame, belongs to it.
            let sign = if number(ch) { self.take_sign(grid) } else { None };
            self.sign = None;
            let (op, value) = match ch {
                '=' => (EntryOp::Set, rest),
                '*' => (EntryOp::Multiply, rest),
                '%' => (EntryOp::Percent, rest),
                'r' | 'R' => (EntryOp::Round, rest),
                'l' | 'L' => (EntryOp::Limit, rest),
                '+' | '-' if rest.starts_with(number) => (EntryOp::Set, &typed[i..]),
                c if number(c) => (EntryOp::Set, &typed[i..]),
                '+' | '-' => {
                    self.step_by_sign(grid, ch);
                    continue;
                }
                'i' | 'I' => {
                    self.interpolate(grid, self.shortcut());
                    continue;
                }
                's' | 'S' => {
                    self.smooth(grid, &Default::default());
                    continue;
                }
                _ => continue,
            };
            self.op = op;
            self.entry = sign.into_iter().chain(value.chars()).collect();
            self.confirm = None;
            self.note = None;
            if ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, Key::Enter)) {
                self.apply_entry(grid);
            } else {
                self.focus_entry = true;
                ui.ctx().request_repaint();
            }
            break;
        }
    }

    /// "R3 C5 · value · part · 0x4A26": the cursor cell, the part it belongs
    /// to and where in the file it is stored.
    fn status(&self, show: Show) -> Option<String> {
        let (parts, table) = self.ready().ok()?;
        let (def, (r, c)) = (table.joined.def(), self.cursor);
        let owner = table.joined.owner(r, c)?;
        let raw = def.raw_at(&table.image, r, c)?;
        let mut value = String::new();
        def.shown_cell(show, raw, def.original_raw_at(&table.image, r, c).unwrap_or(raw), &mut value);
        let unit = if show == Show::Percent { "%" } else { def.unit.trim() };
        let name = |part: usize| parts.defs.get(part).map_or("", |p| p.name.as_str());
        // A number of high and low bytes lies in both parts.
        let part = if table.joined.kind() == Kind::Bytes { format!("{} + {}", name(0), name(1)) } else { name(owner.part).to_string() };
        let places: Vec<_> = table.joined.real_ranges(r, c).iter().map(|range| format!("0x{:X}", range.start)).collect();
        Some(format!("R{} C{} · {} · {part} · {}", r + 1, c + 1, format!("{value} {unit}").trim(), places.join(" + ")))
    }

    /// The window's contents. Gives back the part whose own window was asked for.
    fn ui(&mut self, ui: &mut Ui, grid: &mut HexGrid, focused: bool) -> Option<usize> {
        let (parts, table) = match self.ready() {
            Ok(ready) => ready,
            Err(why) => {
                ui.colored_label(ui.visuals().warn_fg_color, format!("This joined table cannot be shown. {why}"));
                ui.weak("Its parts stay separate maps in the list.");
                return None;
            }
        };
        let def = table.joined.def();
        let percent = def.check_percentage_display().err();
        let how = match table.joined.kind() {
            Kind::Rows => "below each other",
            Kind::Columns => "side by side",
            Kind::Bytes => "as high and low bytes",
        };
        let unit = if def.unit.trim().is_empty() { String::new() } else { format!(" · {}", def.unit.trim()) };
        ui.weak(format!("{} maps {how} · {}{unit} · a view: the parts stay separate maps", parts.defs.len(), def.size_text()));
        let read_only = parts.read_only().map(str::to_owned);
        let (closed, baseline) = (parts.closed.is_some(), grid.image.baseline_label());
        let part = table.joined.owner(self.cursor.0, self.cursor.1).map(|owner| owner.part);
        if percent.is_some() && self.show == Show::Percent {
            self.show = Show::Difference;
        }
        // A held peek key shows the Original or the difference while it is down.
        let show = focused.then(|| crate::peek::held(ui.ctx())).flatten().unwrap_or(self.show);
        if let Some(why) = &read_only {
            egui::Frame::new().fill(ui.visuals().faint_bg_color).inner_margin(egui::Margin::symmetric(6, 3)).show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.weak(format!("Read-only: {why}"));
            });
        }

        let mut apply = false;
        let mut asked: Option<Op> = None;
        ui.horizontal_wrapped(|ui| {
            for (kind, icon, name, tip) in [
                (Show::Current, Icon::Now, "Current", "The values now"),
                (Show::Original, Icon::Original, baseline, "The values in the display baseline"),
                (Show::Difference, Icon::Difference, "Difference", "Now minus display baseline"),
                (Show::Percent, Icon::Percent, "Percent", "Change from display baseline, in percent"),
            ] {
                let off = percent.as_deref().filter(|_| kind == Show::Percent);
                let button = ui.add_enabled_ui(off.is_none(), |ui| icons::toggle(ui, icon, name, tip, show == kind)).inner;
                if button.on_disabled_hover_text(off.unwrap_or_default()).clicked() {
                    self.show = kind;
                }
            }
            ui.separator();
            ui.add_enabled_ui(!closed, |ui| {
                for op in [EntryOp::Set, EntryOp::Add, EntryOp::Multiply, EntryOp::Percent, EntryOp::Round, EntryOp::Limit] {
                    if ui.selectable_label(self.op == op, op.label()).on_hover_text(op.tip()).clicked() {
                        self.op = op;
                        self.confirm = None;
                    }
                }
                let entry_id = egui::Id::unique(("joined-entry", self.serial));
                let opening = std::mem::take(&mut self.focus_entry);
                if opening {
                    // Take the next frame's text at the end of the new value.
                    egui::TextEdit::store_state(ui.ctx(), entry_id, Default::default());
                    ui.memory_mut(|m| m.request_focus(entry_id));
                }
                let field = ui
                    .add(egui::TextEdit::singleline(&mut self.entry).id(entry_id).desired_width(90.0).hint_text(self.op.hint()))
                    .on_hover_text(self.op.tip());
                field.widget_info(|| egui::WidgetInfo::labeled(egui::Role::TextInput, true, "Joined table entry"));
                if field.changed() {
                    self.confirm = None;
                    self.note = None;
                }
                if (field.lost_focus() || opening && !field.has_focus()) && ui.input(|i| i.key_pressed(Key::Enter)) {
                    // The field took the digits that came with the Enter.
                    ui.input_mut(|i| i.events.retain(|e| !matches!(e, egui::Event::Text(_))));
                    apply = true;
                }
                ui.separator();
                if icons::button(ui, Icon::Minus, "Step down", "One step down  (-)").clicked() {
                    asked = Some(Op::Step(-1));
                }
                if icons::button(ui, Icon::Plus, "Step up", "One step up  (+)").clicked() {
                    asked = Some(Op::Step(1));
                }
                if icons::button(ui, Icon::Restore, "Restore original", "Put the selected cells back to the Original  (F11)").clicked() {
                    asked = Some(Op::Original);
                }
            });
        });
        self.block_tools(ui, grid, read_only.is_some());
        match &self.note {
            // Not a refusal: said quietly.
            Some(note) if note.starts_with(block::COPIED) => {
                ui.weak(note);
            }
            Some(note) => {
                ui.colored_label(ui.visuals().warn_fg_color, note);
            }
            None => {}
        }
        self.held_values(ui, grid);
        let mut open_part = None;
        ui.horizontal(|ui| {
            if ui
                .add_enabled(part.is_some(), egui::Button::new("Open part"))
                .on_hover_text("Open the cursor cell's map in its own window")
                .clicked()
            {
                open_part = part;
            }
            if let Some(status) = self.status(show) {
                ui.add(egui::Label::new(egui::RichText::new(status).monospace()).truncate());
            }
        });
        ui.separator();

        let reveal = std::mem::take(&mut self.reveal);
        let Ok((_, table)) = self.ready() else { return open_part };
        let look = table::Look {
            table,
            show,
            cursor: self.cursor,
            area: self.edges(),
            focused,
            changed: grid.colours.changed,
            selection: grid.colours.selection,
            reveal,
        };
        let hit = table::show(ui, &look);
        if let Some((cell, started, shift)) = hit.select {
            if started && !shift {
                self.anchor = Some(cell);
            } else if started && shift && self.anchor.is_none() {
                self.anchor = Some(self.cursor);
            }
            self.cursor = cell;
            self.confirm = None;
        }
        if let Some((r, c)) = hit.edit.filter(|_| !closed)
            && let Ok((_, table)) = self.ready()
            && let Some(raw) = table.joined.def().raw_at(&table.image, r, c)
        {
            // A double-click starts the entry with the cell's value, to type over.
            self.entry = table.joined.def().format_value(raw);
            (self.cursor, self.anchor, self.op, self.focus_entry) = ((r, c), None, EntryOp::Set, true);
        }
        if apply {
            self.apply_entry(grid);
        } else if let Some(op) = asked {
            self.run(grid, &op);
        } else if focused && !ui.ctx().text_edit_focused() {
            self.keys(ui, grid);
        }
        open_part
    }
}

impl MapsUi {
    /// Show the maps `record` names as one table, in a window of its own. The
    /// record says which maps, in which order, and how they are put together;
    /// nothing is saved by opening it. A record that is open already is
    /// brought to the front.
    pub(crate) fn open_joined(&mut self, record: Record) {
        let all = &mut self.joined;
        let serial = match all.list.iter_mut().find(|w| w.record == record) {
            Some(win) => {
                win.raise = true;
                win.serial
            }
            None => {
                all.serial += 1;
                all.list.push(JoinedWindow::new(record, all.serial));
                all.serial
            }
        };
        all.focus = Some(serial);
        // One table has the keyboard at a time.
        (self.focus, all.map_focus) = (None, None);
    }

    /// The joined tables, drawn after the map windows.
    pub(super) fn joined_windows(&mut self, ctx: &egui::Context, project: &Project, grid: &mut HexGrid) {
        if self.joined.list.is_empty() {
            return;
        }
        let mut all = std::mem::take(&mut self.joined);
        // A part that is kept in step with a bank group is not written from here.
        self.selection_tools.reload_groups(project);
        if self.focus != all.map_focus {
            all.map_focus = self.focus;
            if self.focus.is_some() {
                all.focus = None;
            }
        }
        if ctx.input(|i| i.pointer.primary_pressed()) {
            // The window under the pointer takes the keyboard; a press anywhere else gives it up.
            let under = ctx.input(|i| i.pointer.interact_pos()).and_then(|at| ctx.layer_id_at(at));
            all.focus = all.list.iter().find(|w| under.is_some_and(|layer| layer.id == w.id())).map(|w| w.serial);
        }
        let mut open_part = None;
        all.list.retain_mut(|win| {
            win.refresh(project, grid, &self.selection_tools);
            let focused = all.focus == Some(win.serial);
            let title = if win.record.name.trim().is_empty() { "Joined table".to_string() } else { win.record.name.trim().to_string() };
            let mut open = true;
            let shown = egui::Window::new(&title)
                .id(win.id())
                .open(&mut open)
                .default_size([640.0, 420.0])
                .min_size([420.0, 220.0])
                .show(ctx, |ui| win.ui(ui, grid, focused));
            if std::mem::take(&mut win.raise) {
                ctx.move_to_top(egui::LayerId::new(egui::Order::Middle, win.id()));
            }
            if let Some(part) = shown.and_then(|r| r.inner).flatten() {
                open_part = win.record.members.get(part).cloned();
            }
            open
        });
        if all.focus.is_some_and(|f| !all.list.iter().any(|w| w.serial == f)) {
            all.focus = None;
        }
        if all.focus.is_some() {
            (self.focus, all.map_focus) = (None, None);
        }
        self.joined = all;
        if let Some((pack_id, map_id)) = open_part {
            self.open_window(&pack_id, &map_id);
        }
    }
}
