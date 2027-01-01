use super::*;
use crate::app::document::DocumentStamp;

mod axis_line;
pub(super) use axis_line::{axis_box, axis_menu};
mod breakpoints;
pub(super) use breakpoints::ReplaceForm;
mod copied;
pub(super) use copied::copy_menu;
mod fill;
pub(super) use fill::{FillPanel, fill_box};
mod in_step;
pub(super) use in_step::{InStep, review as group_review, strip as in_step_strip};
mod paste;
pub(super) use paste::{PasteReview, paste_box, paste_item, paste_special};
mod select;
pub(crate) use select::TableCommand;
pub(super) use select::{SelectState, Selection, picked_sides, run_asked, select_box, select_menu};
pub(super) mod smoothing;

/// Keep the displayed definition. An unrelated pack edit need not
/// interrupt typing, but a new conversion at the same address matters.
pub(super) struct EntryTarget {
    session: crate::app::document::ImageSession,
    element: usize,
    pack_id: String,
    definition: MapDef,
    scale: String,
    selection: Selection,
}

impl MapWindow {
    pub(super) fn bind_entry(&mut self, map: &MapDef, grid: &HexGrid) {
        self.entry_target = (!self.entry.trim().is_empty()).then(|| {
            Box::new(EntryTarget {
                session: grid.session,
                element: grid.element_index,
                pack_id: self.pack_id.clone(),
                definition: map.clone(),
                scale: self.units.scale().to_owned(),
                selection: self.selection(),
            })
        });
    }

    pub(super) fn stale_entry(&self, map: &MapDef, grid: &HexGrid) -> Option<&EntryTarget> {
        self.entry_target.as_deref().filter(|t| {
            t.session != grid.session
                || t.element != grid.element_index
                || t.pack_id != self.pack_id
                || t.selection != self.selection()
                || t.scale != self.units.scale()
                || t.definition != *map
                // MapDef equality intentionally ignores resolved value tables.
                || t.definition.table.0 != map.table.0
        })
    }

    fn commit_entry(&mut self, grid: &mut HexGrid, proposal: Proposal) {
        self.commit_cells(grid, proposal);
        if self.note.is_none() {
            self.entry_target = None;
        }
    }
}

impl EntryTarget {
    pub(super) fn describe(map: &MapDef, selection: Selection, scale: &str) -> String {
        let maps::Edges { top, left, bottom, right } = selection.corners.edges();
        let at = map.cell_offset(top, left);
        let size = match selection.picked_cells() {
            Some(cells) => format!(" ({cells} picked cells)"),
            None if top == bottom && left == right => String::new(),
            None => format!(" ({}×{})", right - left + 1, bottom - top + 1),
        };
        format!("0x{at:X}{size} · {scale} {} · {}", map.unit, map.formula_text())
    }

    pub(super) fn original(&self) -> String {
        Self::describe(&self.definition, self.selection, &self.scale)
    }
}

/// The image session and revision identify the bytes. The pack generation
/// identifies the definitions and the window supplies its live selection.
/// Switching units or moving to another map also drops both confirmations.
pub(super) struct HeldEdit {
    document: DocumentStamp,
    element: usize,
    generation: u64,
    map_id: String,
    selection: Selection,
    op: Option<Op>,
    proposal: Proposal,
    /// The edit also writes the other maps of a bank group kept in step.
    group: Option<in_step::Review>,
}

impl HeldEdit {
    fn new(map: &MapDef, win: &MapWindow, grid: &HexGrid, op: Option<Op>, proposal: Proposal) -> Self {
        Self {
            document: DocumentStamp::capture(grid, None),
            element: grid.element_index,
            generation: win.edit_generation,
            map_id: map.map_id.clone(),
            selection: win.selection(),
            op,
            proposal,
            group: None,
        }
    }

    fn current(&self, map: &MapDef, win: &MapWindow, grid: &HexGrid) -> bool {
        win.writable
            && self.element == grid.element_index
            && self.generation == win.edit_generation
            && self.map_id == map.map_id
            && self.selection == win.selection()
            && self.document.matches(grid, None)
            && map.check_writable().is_ok()
    }
}

/// A lone `+` or `-` stepped the selection at once, but it may yet prove to be
/// the sign of a number being typed. Any other input forgets it.
pub(super) struct SignStep {
    sign: char,
    /// Whether the step changed any byte, so that there is something to take back.
    changed: bool,
    step: HeldEdit,
}

/// Whether an input event means a sign typed before it was only a step.
pub(super) fn ends_sign(event: &egui::Event) -> bool {
    match event {
        egui::Event::Key { key, pressed: true, modifiers, .. } => {
            let part_of_a_number = matches!(
                key,
                Key::Minus
                    | Key::Plus
                    | Key::Equals
                    | Key::Period
                    | Key::Comma
                    | Key::Num0
                    | Key::Num1
                    | Key::Num2
                    | Key::Num3
                    | Key::Num4
                    | Key::Num5
                    | Key::Num6
                    | Key::Num7
                    | Key::Num8
                    | Key::Num9
                    | Key::ShiftLeft
                    | Key::ShiftRight
            );
            modifiers.command || modifiers.ctrl || modifiers.alt || !part_of_a_number
        }
        egui::Event::PointerButton { pressed: true, .. } => true,
        egui::Event::MouseWheel { .. } | egui::Event::Copy | egui::Event::Cut | egui::Event::Paste(_) => true,
        _ => false,
    }
}

fn step_by_sign(map: &MapDef, win: &mut MapWindow, grid: &mut HexGrid, sign: char) {
    match map.propose(&grid.image, win.selected(), &Op::Step(if sign == '-' { -1 } else { 1 })) {
        Ok(p) => {
            let revision = grid.image.revision();
            win.commit_cells(grid, p.clone());
            let changed = grid.image.revision() != revision;
            win.sign = Some(SignStep { sign, changed, step: HeldEdit::new(map, win, grid, None, p) });
        }
        Err(e) => win.note = Some(e),
    }
}

/// The sign waiting for its number, with its step taken back.
fn take_sign(map: &MapDef, win: &mut MapWindow, grid: &mut HexGrid) -> Option<char> {
    let SignStep { sign, changed, step } = win.sign.take()?;
    if step.map_id != map.map_id || step.selection != win.selection() {
        return None;
    }
    if changed && step.current(map, win, grid) {
        take_back(grid, step.proposal);
    }
    Some(sign)
}

pub(super) fn take_back(grid: &mut HexGrid, step: Proposal) {
    let note = grid.note.take();
    grid.undo();
    // Repeated steps are joined into one undo step, so undo may have gone back
    // further than the last of them. Put the earlier ones back.
    let patches: Vec<_> = step
        .patches
        .iter()
        .filter_map(|p| {
            let now = grid.image.data().get(p.offset..p.offset + p.before.len())?;
            (now != p.before).then(|| le_core::edit::Patch { offset: p.offset, before: now.to_vec(), after: p.before.clone() })
        })
        .collect();
    if !patches.is_empty() {
        grid.commit(Proposal { patches, merge_key: None, ..step });
    }
    grid.note = note;
}

/// Cached for the table's current definition. Even a hidden pack can read
/// these values as breakpoints. Keep strided and embedded axes separate.
pub(super) struct AxisGuard {
    cells: maps::CellLayout,
    users: Vec<(String, Vec<std::ops::Range<usize>>)>,
}

impl AxisGuard {
    pub(super) fn new(map: &MapDef, project: &Project) -> Self {
        let mut users = Vec::new();
        let span = map.extent();
        for (pack, _) in project.pack_list() {
            for other in pack.maps.iter().filter(|m| m.element_id == map.element_id) {
                for dir in [maps::AxisDir::X, maps::AxisDir::Y] {
                    let axis = other.axis(dir);
                    if !axis.is_stored() || axis.extent(other.axis_len(dir)).is_some_and(|r| r.start >= span.end || r.end <= span.start) {
                        continue;
                    }
                    let mut ranges = other.axis_ranges(dir);
                    ranges.retain(|r| r.start < span.end && span.start < r.end);
                    if !ranges.is_empty() {
                        users.push((format!("{} · {} ({} axis)", pack.name, other.name, dir.label()), ranges));
                    }
                }
            }
        }
        Self { cells: map.cell_layout(), users }
    }

    /// As in batch edits, reject the whole proposal if a value changes a
    /// breakpoint. Explicitly reviewed axis writes are outside the cell layout.
    pub(super) fn check(&self, proposal: &Proposal) -> Result<(), String> {
        let mut affected = Vec::new();
        for (name, ranges) in &self.users {
            let hit = ranges.iter().any(|range| {
                let i = proposal.patches.partition_point(|p| p.offset + p.after.len() <= range.start);
                proposal.patches[i..].iter().take_while(|p| p.offset < range.end).any(|p| {
                    let mut overlap = range.start.max(p.offset)..range.end.min(p.offset + p.after.len());
                    overlap.any(|at| p.before[at - p.offset] != p.after[at - p.offset] && self.cells.contains(at))
                })
            });
            if hit {
                affected.push(name.as_str());
            }
        }
        if affected.is_empty() {
            return Ok(());
        }
        Err(format!(
            "Edit blocked. These cells change breakpoints in {}. Click the affected axis in its map to review shared breakpoints.",
            affected.join(", ")
        ))
    }
}

impl MapWindow {
    pub(super) fn refresh_axis_guard(&mut self, map: &MapDef, project: &Project) {
        if self.axis_guard.is_none() || self.edit_generation != project.pack_generation() {
            self.axis_guard = Some(AxisGuard::new(map, project));
        }
    }

    pub(super) fn check_cells(&self, p: Proposal) -> Result<Proposal, String> {
        if let Some(guard) = &self.axis_guard {
            guard.check(&p)?;
        }
        Ok(p)
    }

    pub(super) fn commit_cells(&mut self, grid: &mut HexGrid, proposal: Proposal) {
        match self.check_cells(proposal) {
            // A map kept in step with its bank group waits for that group's review.
            Ok(p) => {
                if let Some(p) = self.keep_in_step(grid, p) {
                    grid.commit(p);
                    self.note = None;
                }
            }
            Err(e) => self.note = Some(e),
        }
    }
}

const EXPIRED: &str = "The edit target changed. Preview the change again.";

pub(super) fn refresh_target(map: &MapDef, win: &mut MapWindow, grid: &HexGrid, project: &Project) {
    // Permission belongs to the pack, independent of the selected display
    // scale. A stale window must not inherit write access from its last map.
    win.writable = project.is_writable() && project.pack(&win.pack_id).is_some_and(|pack| !pack.is_source());
    if !win.writable {
        if win.entry_target.is_none() {
            win.entry.clear();
        }
        win.focus_entry = false;
        win.axis_edit = None;
        win.resample = None;
        win.fill = None;
        win.dragging = None;
        win.surface.cancel();
    }
    if win.edit_generation != project.pack_generation() {
        win.copy_marks.clear();
        win.edit_generation = project.pack_generation();
        win.scale = None;
        win.axis_edit = None;
        win.resample = None;
        win.dragging = None;
    }
    if win.confirm.iter().chain(&win.pending).any(|edit| !edit.current(map, win, grid))
        || win.paste_review.as_ref().is_some_and(|review| !review.target.current(map, win, grid))
    {
        win.confirm = None;
        win.pending = None;
        win.paste_review = None;
        if win.entry_target.is_none() {
            win.entry.clear();
        }
        win.note = Some(EXPIRED.into());
    }
}

pub(super) fn accept_pending(map: &MapDef, win: &mut MapWindow, grid: &mut HexGrid) {
    if let Some(edit) = win.pending.take() {
        if !edit.current(map, win, grid) {
            win.note = Some(EXPIRED.into());
            return;
        }
        match edit.group {
            Some(review) => review.apply(win, grid, edit.proposal),
            None => win.commit_cells(grid, edit.proposal),
        }
    }
}

/// Commands offered by the toolbar, the context menu and keyboard shortcuts.
pub(super) enum TableAction {
    Copy,
    CopyWithAxes,
    Restore,
    RestoreReference,
    Interpolate(Interpolation),
    Smooth,
    SelectAll,
}

impl TableAction {
    pub(super) fn apply(self, ui: &Ui, map: &MapDef, win: &mut MapWindow, grid: &mut HexGrid) {
        match self {
            Self::Copy => copy(ui, map, win, grid, false),
            Self::CopyWithAxes => copy(ui, map, win, grid, true),
            Self::Restore => run(map, win, grid, Op::Original),
            Self::RestoreReference => run(map, win, grid, Op::Reference),
            Self::Interpolate(direction) => interpolate(map, win, grid, direction),
            Self::Smooth => smoothing::smooth(map, win, grid, &Default::default()),
            Self::SelectAll => {
                win.copy_marks.clear();
                win.anchor = Some((0, 0));
                win.cursor = (map.rows as usize - 1, map.columns as usize - 1);
            }
        }
    }
}

/// Keys for a focused map table.
pub(super) fn table_keys(ui: &mut Ui, map: &MapDef, win: &mut MapWindow, grid: &mut HexGrid) {
    let (rows, cols) = (map.rows as usize, map.columns as usize);
    let mut clip = (false, None);
    let (moves, shift, ctrl, typed, undo, redo, all, esc) = ui.input_mut(|i| {
        // Looked at before any shortcut is taken out of the events. What follows
        // the typed text in the same frame, such as Enter, is not in between.
        if i.events.iter().take_while(|e| !matches!(e, egui::Event::Text(_))).any(ends_sign) {
            win.sign = None;
        }
        let ctrl = i.modifiers.command || i.modifiers.ctrl;
        let n = |k: Key| i.num_presses(k) as i64;
        let moves = if ctrl { (0, 0) } else { (n(Key::ArrowDown) - n(Key::ArrowUp), n(Key::ArrowRight) - n(Key::ArrowLeft)) };
        let typed: String = i.events.iter().filter_map(|e| if let egui::Event::Text(t) = e { Some(t.as_str()) } else { None }).collect();
        let copy = i.events.iter().any(|e| matches!(e, egui::Event::Copy));
        let paste = i.events.iter().find_map(|e| if let egui::Event::Paste(t) = e { Some(t.clone()) } else { None });
        clip = (copy, paste);
        // Redo first: a shortcut without Shift also matches when Shift is held.
        let redo = ctrl
            && (i.consume_key(egui::Modifiers::COMMAND | egui::Modifiers::SHIFT, Key::Z)
                || i.consume_key(egui::Modifiers::COMMAND, Key::Y));
        let undo = ctrl && i.consume_key(egui::Modifiers::COMMAND, Key::Z);
        let all = ctrl && i.consume_key(egui::Modifiers::COMMAND, Key::A);
        let esc = i.key_pressed(Key::Escape);
        if i.consume_key(egui::Modifiers::ALT, Key::Enter) {
            win.requests.request(WindowRequest::Properties);
        }
        // On to the pack's previous or next map, in this window.
        if i.consume_key(egui::Modifiers::NONE, Key::PageUp) {
            win.step = -1;
        }
        if i.consume_key(egui::Modifiers::NONE, Key::PageDown) {
            win.step = 1;
        }
        (moves, i.modifiers.shift, ctrl, typed, undo, redo, all, esc)
    });
    if moves != (0, 0) {
        win.copy_marks.clear();
        win.drop_picked();
        if shift && win.anchor.is_none() {
            win.anchor = Some(win.cursor);
        } else if !shift {
            win.anchor = None;
        }
        win.cursor = (
            (win.cursor.0 as i64 + moves.0).clamp(0, rows as i64 - 1) as usize,
            (win.cursor.1 as i64 + moves.1).clamp(0, cols as i64 - 1) as usize,
        );
        win.confirm = None;
    }
    if all {
        TableAction::SelectAll.apply(ui, map, win, grid);
    }
    if ui.input_mut(|i| i.consume_key(egui::Modifiers::COMMAND, Key::I)) {
        TableCommand::Invert.run(ui.ctx(), map, win, grid);
    }
    if esc {
        win.copy_marks.clear();
        win.drop_picked();
        win.anchor = None;
        win.note = None;
        win.confirm = None;
        win.pending = None;
        win.paste_review = None;
    }
    if clip.0 {
        TableAction::Copy.apply(ui, map, win, grid);
    }
    if !win.writable {
        return;
    }
    if let Some(text) = clip.1 {
        let copied = ui.data(|data| data.get_temp::<CopiedMap>(egui::Id::unique("map-clipboard")));
        let warning = copied.and_then(|c| c.unit_warning(map, &text));
        if win.take_paste_special(ui.input(|i| i.time)) {
            paste_special(map, win, grid, &text, warning);
        } else if let Some(warning) = warning {
            win.pending = None;
            win.confirm = None;
            win.paste_review = None;
            win.note = Some(warning);
        } else {
            paste(map, win, grid, &text);
        }
    } else if win.paste_special_lapsed(ui.input(|i| i.time)) {
        win.note = Some("Paste special found no text on the clipboard. Copy the values first.".into());
    }
    // Only a plain Ctrl+V brings the clipboard with it, so ask for it.
    if ui.input_mut(|i| i.consume_key(egui::Modifiers::COMMAND | egui::Modifiers::SHIFT, Key::V)) {
        win.request_paste(ui.ctx(), true);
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
            run(map, win, grid, map.step_op(coarse, true));
        }
        return;
    }
    if ui.input_mut(|i| i.consume_key(egui::Modifiers::SHIFT, Key::F11)) {
        TableAction::RestoreReference.apply(ui, map, win, grid);
    } else if ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, Key::F11)) {
        TableAction::Restore.apply(ui, map, win, grid);
    }
    // A frame can contain several keystrokes, in one or more text events.
    // Once a shortcut opens the entry, the entire remainder belongs to it.
    let number = |c: char| c.is_ascii_digit() || matches!(c, '.' | ',');
    for (i, ch) in typed.char_indices() {
        let rest = &typed[i + ch.len_utf8()..];
        // A sign typed just before a number, in an earlier frame, belongs to it.
        let sign = if number(ch) { take_sign(map, win, grid) } else { None };
        win.sign = None;
        let (op, value) = match ch {
            '=' => (EntryOp::Set, rest),
            '*' => (EntryOp::Multiply, rest),
            '%' => (EntryOp::Percent, rest),
            'r' | 'R' => (EntryOp::Round, rest),
            'l' | 'L' => (EntryOp::Limit, rest),
            // A lone sign still steps the selection immediately.
            '+' | '-' if rest.starts_with(number) => (EntryOp::Set, &typed[i..]),
            c if number(c) => (EntryOp::Set, &typed[i..]),
            _ => {
                match ch {
                    'i' | 'I' => TableAction::Interpolate(Interpolation::shortcut(win)).apply(ui, map, win, grid),
                    's' | 'S' => TableAction::Smooth.apply(ui, map, win, grid),
                    '+' | '-' => step_by_sign(map, win, grid, ch),
                    _ => {}
                }
                continue;
            }
        };
        win.op = op;
        win.entry = sign.into_iter().chain(value.chars()).collect();
        win.bind_entry(map, grid);
        win.confirm = None;
        win.note = None;
        if ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, Key::Enter)) {
            apply_entry(map, win, grid);
        } else {
            win.focus_entry = true;
            ui.ctx().request_repaint();
        }
        break;
    }
}

/// What the entry line asks of the selected cells. Set with exactly the text
/// the cursor cell shows (what opening it for editing fills in) gives that
/// cell's stored number: the text is rounded, so reading it as a number could
/// store a neighbour. Any other text is taken at its word.
pub(super) fn typed_op(map: &MapDef, win: &MapWindow, image: &le_core::Image) -> Result<Op, String> {
    if win.op == EntryOp::Set {
        let shown = map.raw_at(image, win.cursor.0, win.cursor.1).filter(|&raw| map.format_value(raw).trim() == win.entry.trim());
        // A named number (number-to-text) may be typed by its name.
        if let Some(raw) = shown.or_else(|| map.raw_for_text(&win.entry)) {
            return Ok(Op::SetRaw(raw));
        }
    }
    entry_op(win.op, &win.entry)
}

/// Apply the entry line to the selected cells. Clipping is reported first and
/// needs a second Enter (MAP-6).
pub(super) fn apply_entry(map: &MapDef, win: &mut MapWindow, grid: &mut HexGrid) {
    if win.stale_entry(map, grid).is_some() {
        // The warning stays visible until the user reviews or replaces the entry.
        win.confirm = None;
        return;
    }
    let op = match typed_op(map, win, &grid.image) {
        Ok(op) => op,
        Err(e) => {
            win.note = Some(e);
            return;
        }
    };
    let confirmed = win.confirm.take();
    win.pending = None;
    win.paste_review = None;
    if !win.writable {
        win.note = Some("This map is read-only.".into());
        return;
    }
    let proposal = map.propose(&grid.image, win.selected(), &op);
    if let Some(edit) = confirmed {
        // Rebuild from the current conversion and selection before accepting
        // the second Enter. A different operation needs a fresh confirmation.
        if edit.current(map, win, grid) && edit.op.as_ref() == Some(&op) && proposal.as_ref().ok() == Some(&edit.proposal) {
            win.commit_entry(grid, edit.proposal);
        } else {
            win.note = Some(EXPIRED.into());
        }
        return;
    }
    match proposal {
        Ok(p) if p.clamped > 0 => {
            win.note = Some(format!(
                "{} of {} cells would be clipped to the type's range. Enter again to apply anyway, Esc to leave it.",
                p.clamped, p.cells
            ));
            win.confirm = Some(HeldEdit::new(map, win, grid, Some(op), p));
        }
        Ok(p) => win.commit_entry(grid, p),
        Err(e) => win.note = Some(e),
    }
}

/// Open the breakpoint editor, with every map that reads the same bytes.
pub(super) fn start_axis_edit(
    map: &MapDef,
    win: &mut MapWindow,
    grid: &HexGrid,
    others: &[(&str, &MapDef)],
    dir: maps::AxisDir,
    index: usize,
) {
    let axis = map.axis(dir);
    let Some(view) = axis.view() else {
        win.note =
            Some(format!("The {} axis is not read from the file, so it has no bytes to change. Change it in Properties.", dir.label()));
        return;
    };
    let Some(at) = map.axis_offset(dir, index) else { return };
    // A cumulative edit may compensate the next word in address order.
    let mut ranges = vec![at..at + view.mode.width()];
    if axis.cumulative() {
        let next = if axis.backwards ^ map.axis_mirrored(dir) { index.checked_sub(1) } else { Some(index + 1) };
        if let Some(at) = next.filter(|&i| i < map.axis_len(dir)).and_then(|i| map.axis_offset(dir, i)) {
            ranges.push(at..at + view.mode.width());
        }
    }
    let mut users = Vec::new();
    for &(pack, m) in others {
        if m.element_id == map.element_id {
            for d in [maps::AxisDir::X, maps::AxisDir::Y] {
                if m.axis_ranges(d).iter().any(|r| ranges.iter().any(|b| r.start < b.end && b.start < r.end)) {
                    users.push(format!("{pack}: {} ({} axis)", m.name, d.label()));
                }
            }
        }
    }
    let value = map.axis_values(dir, &grid.image).get(index).copied().unwrap_or(f64::NAN);
    let text = if value.is_finite() { value.to_string() } else { String::new() };
    win.axis_edit = Some(AxisEdit {
        dir,
        index,
        text,
        users,
        document: DocumentStamp::capture(grid, None),
        allow_unordered: false,
        note: None,
        focus: true,
    });
}

fn axis_plan(map: &MapDef, edit: &AxisEdit, grid: &HexGrid) -> Result<maps::AxisPlan, String> {
    if !edit.document.matches(grid, None) {
        return Err("Image changed. Reopen this breakpoint to edit its current value.".into());
    }
    map.check_writable()?;
    let value: f64 = edit.text.trim().replace(',', ".").parse().map_err(|_| format!("“{}” is not a number", edit.text.trim()))?;
    let shared = if edit.users.len() > 1 { format!(", shared by {} maps", edit.users.len()) } else { String::new() };
    let label = format!("{} axis {} of {}{shared}", edit.dir.label(), edit.index + 1, map.name);
    map.plan_axis(edit.dir, &grid.image, &[(edit.index, value)], label)
}

/// Show each overlapping map in its own units, including any compensated
/// neighbours interpreted as direct words by a different definition.
fn shared_effects(ui: &mut Ui, project: &Project, element: &str, image: &le_core::Image, plan: &maps::AxisPlan) -> bool {
    let mut unordered = false;
    for (pack, _) in project.pack_list() {
        for map in pack.maps.iter().filter(|m| m.element_id == element) {
            for dir in [maps::AxisDir::X, maps::AxisDir::Y] {
                let overlaps = map
                    .axis_ranges(dir)
                    .iter()
                    .any(|r| plan.proposal.patches.iter().any(|p| p.offset < r.end && r.start < p.offset + p.after.len()));
                if !overlaps {
                    continue;
                }
                let old = map.axis_values(dir, image);
                let new = plan.shared_values(map, dir, image);
                let mut changes = old.iter().zip(&new).enumerate().filter(|(_, (a, b))| a != b);
                let Some((i, (from, to))) = changes.next() else {
                    continue;
                };
                let count = changes.count();
                let extra = if count == 0 { String::new() } else { format!(" and {count} more") };
                ui.label(format!(
                    "{} · {} · {} {}   {from} to {to} {}{extra}",
                    pack.name,
                    map.name,
                    dir.label(),
                    i + 1,
                    map.axis(dir).unit
                ));
                unordered |=
                    !new.iter().all(|v| v.is_finite()) || !(new.windows(2).all(|w| w[0] < w[1]) || new.windows(2).all(|w| w[0] > w[1]));
            }
        }
    }
    unordered
}

/// The breakpoint editor, above the table. True when it took the keyboard or a click.
pub(super) fn axis_edit_box(ui: &mut Ui, map: &MapDef, win: &mut MapWindow, grid: &mut HexGrid, project: &Project) -> bool {
    let Some(edit) = &mut win.axis_edit else { return false };
    let mut apply = false;
    let mut took = false;
    let mut close = false;
    egui::Frame::new().fill(crate::theme::pal().checked).corner_radius(4.0).inner_margin(egui::Margin::same(6)).show(ui, |ui| {
        ui.horizontal(|ui| {
            ui.label(format!("{} axis, breakpoint {}:", edit.dir.label(), edit.index + 1));
            let field = ui.add(egui::TextEdit::singleline(&mut edit.text).desired_width(90.0).hint_text("value"));
            if edit.focus {
                field.request_focus();
                edit.focus = false;
            }
            if field.has_focus() {
                took = true;
            }
            let enter = field.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
            if field.changed() {
                edit.allow_unordered = false;
                edit.note = None;
            }
            apply = win.writable && (ui.add_enabled(win.writable, egui::Button::new("Apply")).clicked() || enter);
            if ui.button("Cancel").clicked() || ui.input(|i| i.key_pressed(Key::Escape)) {
                close = true;
            }
        });
        match axis_plan(map, edit, grid) {
            Ok(plan) if plan.proposal.is_empty() => {
                ui.weak("No stored bytes change.");
            }
            Ok(plan) => {
                let i = edit.index;
                let axis = map.axis(edit.dir);
                ui.label(format!("Stored value {} {}", plan.values[i], axis.unit));
                if axis.cumulative() {
                    let view = axis.view().unwrap();
                    let mut words: Vec<_> = plan
                        .words
                        .iter()
                        .enumerate()
                        .map(|(index, &raw)| {
                            let at = map.axis_offset(edit.dir, index).unwrap();
                            (at, view.mode.number(raw, view.signed))
                        })
                        .collect();
                    words.sort_by_key(|w| w.0);
                    let pos = words.iter().position(|w| Some(w.0) == map.axis_offset(edit.dir, i)).unwrap();
                    let nearby = &words[pos.saturating_sub(1)..(pos + 2).min(words.len())];
                    let list: Vec<_> = nearby.iter().map(|(_, value)| value.to_string()).collect();
                    ui.monospace(format!("Encoded from 0x{:X}   {}", nearby[0].0, list.join(", ")));
                }
                let shared_warning = edit.users.len() > 1
                    && egui::ScrollArea::vertical()
                        .id_salt("shared-breakpoints")
                        .max_height(80.)
                        .show(ui, |ui| shared_effects(ui, project, &map.element_id, &grid.image, &plan))
                        .inner;
                if !plan.ordered() || shared_warning {
                    ui.colored_label(
                        ui.visuals().warn_fg_color,
                        "A listed axis would have invalid, duplicate or out-of-order breakpoints.",
                    );
                    ui.checkbox(&mut edit.allow_unordered, "Allow unordered breakpoints on the listed maps");
                    apply &= edit.allow_unordered;
                }
            }
            Err(e) => {
                ui.colored_label(ui.visuals().warn_fg_color, e);
            }
        }
        if apply && !close {
            took = true;
            match apply_axis_value(map, edit, grid) {
                Ok(()) => close = true,
                Err(e) => edit.note = Some(e),
            }
        }
        let n = edit.users.len();
        if n > 1 {
            ui.strong(format!("{n} map axes read the affected storage"));
            egui::ScrollArea::vertical().id_salt("axis-users").max_height(64.).show(ui, |ui| {
                for u in &edit.users {
                    ui.label(u);
                }
            });
        } else {
            ui.weak("Only this map reads this breakpoint.");
        }
        if let Some(note) = &edit.note {
            ui.colored_label(ui.visuals().warn_fg_color, note);
        }
    });
    if close {
        win.axis_edit = None;
    }
    took
}

/// Write the typed breakpoint, as one undo step named after the axis.
pub(super) fn apply_axis_value(map: &MapDef, edit: &AxisEdit, grid: &mut HexGrid) -> Result<(), String> {
    let plan = axis_plan(map, edit, grid)?;
    if !plan.proposal.is_empty() && !plan.ordered() && !edit.allow_unordered {
        return Err("Review the breakpoint order and confirm before applying.".into());
    }
    let p = plan.proposal;
    if !p.is_empty() {
        grid.changes.seal();
        grid.commit(p);
    }
    Ok(())
}

#[test]
fn unchanged_or_unconfirmed_breakpoint_keeps_the_original_word() {
    let mut grid = HexGrid::new(le_core::Image::new(vec![100, 123, 140, 0, 0, 0]));
    let mut map = MapDef::new("A", "e", 3, 3, 1, le_core::DataMode::U8);
    map.x_axis.precision = Some(0);
    map.x_axis.source =
        maps::AxisSource::Memory { address: 0, storage: le_core::DataMode::U8, signed: false, factor: 0.1, offset: 0., formula: None };
    let mut win = MapWindow::new("p", &map.map_id);
    start_axis_edit(&map, &mut win, &grid, &[("Mine", &map)], maps::AxisDir::X, 1);
    let edit = win.axis_edit.as_mut().unwrap();
    assert_eq!(edit.text, "12.3");
    apply_axis_value(&map, edit, &mut grid).unwrap();
    assert_eq!(grid.image.data()[1], 123);
    edit.text = "14".into();
    assert!(apply_axis_value(&map, edit, &mut grid).unwrap_err().contains("order"));
    assert!(grid.changes.undo_label().is_none());
    assert_eq!(grid.image.data()[1], 123);
}

#[test]
fn cumulative_preview_lists_even_a_user_of_only_the_compensating_word_and_undo_restores_both() {
    let mut grid = HexGrid::new(le_core::Image::new(vec![100, 10, 20, 1, 2, 3, 4]));
    let mut map = MapDef::new("Source", "e", 3, 3, 1, le_core::DataMode::U8);
    let axis = |address| maps::AxisSource::Memory {
        address,
        storage: le_core::DataMode::U8,
        signed: false,
        factor: 1.,
        offset: 0.,
        formula: None,
    };
    map.x_axis.source = axis(0);
    map.x_axis.encoding = maps::AxisEncoding::Add;
    let mut other = MapDef::new("Other", "e", 6, 1, 1, le_core::DataMode::U8);
    other.x_axis.source = axis(2);
    let mut win = MapWindow::new("p", &map.map_id);
    let dir = maps::AxisDir::X;
    start_axis_edit(&map, &mut win, &grid, &[("A", &map), ("B", &other)], dir, 1);
    let edit = win.axis_edit.as_mut().unwrap();
    assert_eq!(edit.users, ["A: Source (X axis)", "B: Other (X axis)"]);
    edit.text = "115".into();
    let plan = axis_plan(&map, edit, &grid).unwrap();
    assert_eq!(plan.words, [100, 15, 15]);
    assert_eq!(plan.shared_values(&other, dir, &grid.image), [15.]);
    assert_eq!(grid.image.data()[..3], [100, 10, 20]);
    apply_axis_value(&map, edit, &mut grid).unwrap();
    assert_eq!(map.axis_values(dir, &grid.image), [100., 115., 130.]);
    assert_eq!(other.axis_values(dir, &grid.image), [15.]);
    grid.undo();
    assert_eq!(grid.image.data()[..3], [100, 10, 20]);
    assert!(apply_axis_value(&map, edit, &mut grid).unwrap_err().contains("Image changed"));
}

/// Commit worked-out values, or hold them if any cell would be clipped.
fn commit_values(map: &MapDef, win: &mut MapWindow, grid: &mut HexGrid, cells: &[(usize, f64)], label: &str) {
    win.confirm = None;
    win.pending = None;
    win.paste_review = None;
    if !win.writable {
        win.note = Some("This map is read-only.".into());
        return;
    }
    match map.propose_values(&grid.image, cells, label) {
        Ok(p) if p.clamped > 0 => {
            win.note = Some(format!("{label}: {} cells would be clipped to the type's range.", p.clamped));
            win.pending = Some(HeldEdit::new(map, win, grid, None, p));
        }
        Ok(p) if p.is_empty() => win.note = Some(format!("{label}: no cell changes")),
        Ok(p) => win.commit_cells(grid, p),
        Err(e) => win.note = Some(e),
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Interpolation {
    Horizontal,
    Vertical,
    Both,
    Repair(Along, maps::selection_fill::Repair),
}

impl Interpolation {
    /// Keep the I key's choice: across when possible, otherwise down.
    pub(super) fn shortcut(win: &MapWindow) -> Self {
        let maps::Edges { left: c0, right: c1, .. } = win.corners().edges();
        if c1 - c0 >= 2 { Self::Horizontal } else { Self::Vertical }
    }
}

pub(super) fn interpolate(map: &MapDef, win: &mut MapWindow, grid: &mut HexGrid, direction: Interpolation) {
    let corners = win.corners();
    let (result, label) = match direction {
        Interpolation::Horizontal => (maps::interpolate(map, &grid.image, corners, Along::Rows), "interpolate horizontally"),
        Interpolation::Vertical => (maps::interpolate(map, &grid.image, corners, Along::Columns), "interpolate vertically"),
        Interpolation::Both => (maps::interpolate_both(map, &grid.image, corners), "interpolate in both directions"),
        Interpolation::Repair(along, method) => {
            use maps::selection_fill::Repair;
            let action = match method {
                Repair::Linear => "repair from neighbours",
                Repair::Cubic => "cubic repair",
                Repair::Extrapolate => "extrapolate edge",
            };
            (maps::selection_fill::repair(map, &grid.image, corners, along, method), action)
        }
    };
    match result {
        Ok(cells) => commit_values(map, win, grid, &cells, label),
        Err(e) => win.note = Some(e),
    }
}

/// Keep the TSV interoperable with spreadsheets. Unit metadata belongs to
/// the last in-editor copy and applies only while the pasted text matches.
#[derive(Clone)]
struct CopiedMap {
    text: std::sync::Arc<str>,
    units: [String; 3],
    axes: bool,
}

impl CopiedMap {
    fn new(map: &MapDef, text: &str, axes: bool) -> Self {
        Self { text: text.into(), units: [map.unit.clone(), map.x_axis.unit.clone(), map.y_axis.unit.clone()], axes }
    }

    fn unit_warning(&self, map: &MapDef, text: &str) -> Option<String> {
        if self.text.lines().ne(text.lines()) {
            return None;
        }
        let units = [("values", &map.unit), ("X axis", &map.x_axis.unit), ("Y axis", &map.y_axis.unit)];
        for (i, (label, unit)) in units.into_iter().enumerate().take(if self.axes { 3 } else { 1 }) {
            let old = self.units[i].trim();
            if old != unit.trim() {
                let from = if old.is_empty() { "unlabelled" } else { old };
                let to = if unit.trim().is_empty() { "unlabelled" } else { unit.trim() };
                return Some(format!("Paste stopped. Copied {label} use {from}, this map uses {to}. Match units before copying."));
            }
        }
        None
    }
}

#[test]
fn copied_units_are_checked_only_for_matching_text_and_included_fields() {
    let mut map = MapDef::new("Speed", "e", 0, 1, 1, le_core::DataMode::U8);
    map.unit = "km/h".into();
    let copy = CopiedMap::new(
        &map, "12.3
", false,
    );
    let headed = CopiedMap::new(
        &map,
        "	0
0	12.3
",
        true,
    );
    map.x_axis.unit = "s".into();
    assert!(
        copy.unit_warning(
            &map, "12.3
"
        )
        .is_none()
    );
    assert!(headed.unit_warning(&map, &headed.text).unwrap().contains("X axis"));
    map.unit = "mph".into();
    assert!(
        copy.unit_warning(
            &map, "12.3
"
        )
        .unwrap()
        .contains("km/h")
    );
    assert!(copy.unit_warning(&map, "12.4").is_none());
}

pub(super) fn copy(ui: &Ui, map: &MapDef, win: &mut MapWindow, grid: &HexGrid, with_axes: bool) {
    let corners = copied::bounds(win);
    let maps::Edges { top: r0, left: c0, bottom: r1, right: c1 } = corners.edges();
    let marked = copied::marked(win).map(|marks| marks.len());
    let text = if marked.is_none() {
        maps::to_text(map, &grid.image, corners, with_axes)
    } else {
        match copied::sparse(map, win, &grid.image, with_axes) {
            Ok(text) => text,
            Err(e) => {
                win.note = Some(e);
                return;
            }
        }
    };
    ui.data_mut(|data| data.insert_temp(egui::Id::unique("map-clipboard"), CopiedMap::new(map, &text, with_axes)));
    ui.ctx().copy_text(text);
    let unit = if map.unit.is_empty() { String::new() } else { format!(" ({})", map.unit) };
    let axes = if with_axes { " with their axes" } else { "" };
    let scale = if win.units.alternative() || !map.scales.is_empty() { format!(" · {} scale", win.units.scale()) } else { String::new() };
    let count = match marked {
        None => format!("{} × {}", c1 - c0 + 1, r1 - r0 + 1),
        Some(cells) if win.copy_marks.is_empty() => format!("{cells} selected"),
        Some(cells) => format!("{cells} marked"),
    };
    win.note = Some(format!("copied {count} values{unit}{axes}{scale}"));
}

/// Drop anything waiting on the last paste or entry. False when the map
/// cannot be edited.
fn clear_for_paste(win: &mut MapWindow) -> bool {
    win.paste_review = None;
    win.confirm = None;
    win.pending = None;
    if !win.writable {
        win.note = Some("This map is read-only.".into());
    }
    win.writable
}

pub(super) fn paste(map: &MapDef, win: &mut MapWindow, grid: &mut HexGrid, text: &str) {
    if !clear_for_paste(win) {
        return;
    }
    match maps::paste::prepare(map, &grid.image, win.corners(), text) {
        Ok(Some(preview)) => {
            paste::open_review(map, win, grid, text, preview, None);
            return;
        }
        Err(e) => {
            win.note = Some(format!("not pasted: {e}"));
            return;
        }
        Ok(None) => {}
    }
    let cells = maps::parse_table(text).and_then(|t| match one_value(map, win, &t) {
        Some(cells) => Ok(cells),
        None => maps::paste_cells(map, win.corners(), &t),
    });
    match cells {
        Ok(cells) => commit_values(map, win, grid, &cells, "paste"),
        Err(e) => win.note = Some(format!("not pasted: {e}")),
    }
}

/// A single copied number goes into every selected cell when several are
/// selected. `None` for anything else, which is pasted as a block.
fn one_value(map: &MapDef, win: &MapWindow, table: &[Vec<f64>]) -> Option<Vec<(usize, f64)>> {
    let [row] = table else { return None };
    let [value] = row.as_slice() else { return None };
    let cells: Vec<_> = win.selected().map(|(r, c)| (map.cell_offset(r, c), *value)).collect();
    (cells.len() > 1).then_some(cells)
}

#[test]
fn one_pasted_number_fills_every_selected_cell_as_one_undo_step_within_the_limits() {
    let mut grid = HexGrid::new(le_core::Image::new(vec![1, 2, 3, 4, 5, 6]));
    let mut map = MapDef::new("A", "e", 0, 3, 2, le_core::DataMode::U8);
    let mut win = MapWindow::new("p", &map.map_id);
    (win.anchor, win.cursor) = (Some((0, 1)), (1, 2));
    paste(&map, &mut win, &mut grid, "9\r\n");
    assert_eq!(grid.image.data(), [1, 9, 9, 4, 9, 9]);
    assert_eq!(grid.changes.len(), 1, "one undo step");
    grid.undo();
    assert_eq!(grid.image.data(), [1, 2, 3, 4, 5, 6]);

    // A value the storage cannot hold waits for "Apply anyway", as any paste does.
    paste(&map, &mut win, &mut grid, "300");
    assert!(win.pending.is_some() && win.note.as_deref().unwrap().contains("4 cells would be clipped"));
    // Past the map's own limits nothing is written.
    map.bounds = maps::Bounds { min: None, max: Some(8.0) };
    paste(&map, &mut win, &mut grid, "9");
    assert!(win.pending.is_none() && win.note.as_deref().unwrap().contains("bounds"));
    // A read-only map refuses.
    win.writable = false;
    paste(&map, &mut win, &mut grid, "5");
    assert_eq!(win.note.as_deref(), Some("This map is read-only."));
    assert_eq!(grid.image.data(), [1, 2, 3, 4, 5, 6]);
    assert!(grid.changes.is_empty());
}

/// A step or other op straight from a key.
pub(super) fn run(map: &MapDef, win: &mut MapWindow, grid: &mut HexGrid, op: Op) {
    if !win.writable {
        win.note = Some("This map is read-only.".into());
        return;
    }
    match map.propose(&grid.image, win.selected(), &op) {
        Ok(p) => win.commit_cells(grid, p),
        Err(e) => win.note = Some(e),
    }
}

/// The number a cell shows (for colouring), or `None` for NaN or an undefined percent.
pub(super) fn shown_number(map: &MapDef, show: Show, image: &le_core::Image, r: usize, c: usize) -> Option<f64> {
    let raw = map.raw_at(image, r, c)?;
    let original = map.original_raw_at(image, r, c).unwrap_or(raw);
    map.shown(show, raw, original)
}

/// Put the whole map back to the original (MAP-5), as one step.
pub(super) fn restore_map(map: &MapDef, win: &mut MapWindow, grid: &mut HexGrid, op: Op) {
    if !win.writable {
        win.note = Some("This map is read-only.".into());
        return;
    }
    let source = if op == Op::Reference { "reference" } else { "Original" };
    let all = (0..map.rows as usize).flat_map(|r| (0..map.columns as usize).map(move |c| (r, c)));
    match map.propose(&grid.image, all, &op) {
        Ok(p) if p.is_empty() => win.note = Some(format!("The map already matches the {source}.")),
        Ok(mut p) => {
            p.label = format!("restore {} from {source}", map.name);
            win.commit_cells(grid, p);
        }
        Err(e) => win.note = Some(e),
    }
}

/// Open the resampling panel with the current breakpoints to change.
pub(super) fn open_resample(map: &MapDef, win: &mut MapWindow, grid: &HexGrid) {
    win.paste_review = None;
    let text = |dir: maps::AxisDir| {
        let d = map.axis(dir).digits();
        map.axis_values(dir, &grid.image).iter().map(|v| format!("{v:.d$}")).collect::<Vec<_>>().join(" ")
    };
    win.resample = Some(ResampleForm { x: text(maps::AxisDir::X), y: text(maps::AxisDir::Y), note: None, move_point: None, replace: None });
}

/// Breakpoints typed for one axis: `None` when they are what the axis has now.
fn typed_axis(text: &str, now: &[f64], digits: usize) -> Result<Option<Vec<f64>>, String> {
    let values: Result<Vec<f64>, String> = text
        .split([' ', ';', '\t'])
        .filter(|t| !t.is_empty())
        .map(|t| t.replace(',', ".").parse::<f64>().map_err(|_| format!("\"{t}\" is not a number")))
        .collect();
    let mut values = values?;
    // The text field opens at display precision. Changing a neighbour
    // must not re-encode any untouched, more precise breakpoints.
    for (value, &old) in values.iter_mut().zip(now) {
        if format!("{old:.digits$}").parse::<f64>().ok() == Some(*value) {
            *value = old;
        }
    }
    Ok((values != now).then_some(values))
}

/// The resampling panel (MAP-9): new breakpoints for X and Y, a preview of the
/// values they give, and Apply. True when it took the keyboard or a click.
pub(super) fn resample_box(ui: &mut Ui, map: &MapDef, win: &mut MapWindow, grid: &mut HexGrid, project: &Project) -> bool {
    let Some(form) = &mut win.resample else { return false };
    let mut took = false;
    let mut close = false;
    let mut apply = None;
    egui::Frame::new().fill(crate::theme::pal().checked).corner_radius(4.0).inner_margin(egui::Margin::same(6)).show(ui, |ui| {
        ui.label(egui::RichText::new("Resample onto new breakpoints").strong());
        egui::Grid::new(("resample", &win.map_id)).num_columns(2).spacing([8.0, 4.0]).show(ui, |ui| {
            for (dir, text, along) in [(maps::AxisDir::X, &mut form.x, map.columns), (maps::AxisDir::Y, &mut form.y, map.rows)] {
                if along < 2 {
                    continue;
                }
                let l = ui.label(format!("{} axis", dir.label()));
                let field = egui::TextEdit::singleline(text).desired_width(320.0);
                // A replacement works from the axes as they are, not from these.
                let r = ui.add_enabled(form.replace.is_none(), field).labelled_by(l.id);
                if r.has_focus() {
                    took = true;
                }
                ui.end_row();
            }
        });
        took |= breakpoints::ranking(ui, map, grid, form);
        took |= breakpoints::replacement(ui, form);
        let parsed = (|| -> Result<maps::Resampled, String> {
            if let Some(replace) = &mut form.replace {
                let r = replace.preview(map, &grid.image).as_ref().map_err(String::clone)?;
                breakpoints::replacement_error(ui, map, r);
                return Ok(r.resampled.clone());
            }
            let x_now = map.axis_values(maps::AxisDir::X, &grid.image);
            let y_now = map.axis_values(maps::AxisDir::Y, &grid.image);
            let x = typed_axis(&form.x, &x_now, map.x_axis.digits())?;
            let y = typed_axis(&form.y, &y_now, map.y_axis.digits())?;
            if x.is_none() && y.is_none() {
                return Err("change the breakpoints of an axis to resample".into());
            }
            maps::resample(map, &grid.image, x.as_deref(), y.as_deref())
        })();
        match &parsed {
            Ok(r) => {
                ui.weak(format!(
                    "{} interpolation{}. Old and new values",
                    r.method,
                    if r.held > 0 { format!("; {} breakpoint(s) past the old ends hold the edge value", r.held) } else { String::new() }
                ));
                breakpoints::surfaces(ui, map, grid, r);
                controls::shared_axes(ui, project, map, &win.pack_id, &r.changed_axis_offsets(), "Resampling shared axes also changes");
            }
            Err(e) => {
                ui.colored_label(ui.visuals().warn_fg_color, e);
            }
        }
        if let Some(note) = &form.note {
            ui.colored_label(ui.visuals().warn_fg_color, note);
        }
        ui.horizontal(|ui| {
            if ui
                .add_enabled(parsed.is_ok() && win.writable && project.is_writable() && map.locked().is_none(), egui::Button::new("Apply"))
                .clicked()
            {
                apply = parsed.ok();
                took = true;
            }
            if ui.button("Close").clicked() {
                close = true;
                took = true;
            }
        });
    });
    if let Some(r) = apply {
        match r.proposal(map, &grid.image).and_then(|p| {
            if let Some(guard) = &win.axis_guard {
                guard.check(&p)?;
            }
            Ok(p)
        }) {
            Ok(p) if p.clamped > 0 => form.note = Some(format!("{} cells would be clipped to the type's range; not applied", p.clamped)),
            Ok(mut p) => {
                if let Some(replace) = &form.replace {
                    p.label = replace.step_label(map);
                }
                grid.changes.seal();
                grid.commit(p);
                close = true;
            }
            Err(e) => form.note = Some(e),
        }
    }
    if close {
        win.resample = None;
    }
    took
}
