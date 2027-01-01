use super::*;

use crate::keymap::{Action, Keymap};

/// One scan per frame. Text consumed by shortcuts never reaches byte entry.
struct KeyInput {
    moves: Option<i64>,
    extend: bool,
    actions: Vec<Action>,
    typed: String,
    toggle_edit: bool,
    escape: bool,
    nav: Nav,
}

impl HexGrid {
    /// Keyboard handling. Runs before painting so a key press is drawn in the same frame.
    pub fn handle_keys(&mut self, ui: &Ui) {
        self.peek = None;
        if ui.ctx().text_edit_focused() || self.keys_elsewhere {
            return;
        }
        self.handle_mark_keys(ui);
        let keys = crate::keymap::get(ui.ctx());
        let input = ui.input(|i| self.decode_input(i, &keys));
        self.apply_navigation(input.moves, input.extend, &input.nav);
        self.apply_edit_keys(input.toggle_edit, input.escape);
        for action in input.actions {
            self.apply_action(action, &keys);
        }
        for ch in input.typed.chars() {
            if self.editing {
                // While editing, letters are data, never commands (SPEC3 UX-3).
                if let Some(d) = ch.to_digit(16)
                    && !self.type_nibble(d as u8)
                {
                    break;
                }
            } else if let Some(action) = keys.typed_action(ch) {
                self.apply_action(action, &keys);
            }
        }
        // While bytes are being typed, letters are data and the view stays as it is.
        if !self.editing {
            self.peek = crate::peek::held(ui.ctx());
        }
    }

    fn decode_input(&self, i: &eframe::egui::InputState, keys: &Keymap) -> KeyInput {
        let typing_hex = self.editing && self.view.is_plain_hex8();
        // While editing, letters are data: Shift+F types F and runs no command.
        let scan = if typing_hex { keys.scan_typing_hex(i) } else { keys.scan_input(i) };
        let ctrl = i.modifiers.command || i.modifiers.ctrl;
        let mut nav = Nav::default();
        let moves = self.key_movement(i, ctrl, &mut nav);
        for e in &i.events {
            if let Event::Key { key, physical_key, pressed: true, modifiers, .. } = e
                && let Some((_, slot)) = crate::keymap::bookmark_key(*key, *physical_key, *modifiers)
            {
                nav.bookmark = Some((slot, modifiers.shift));
            }
        }
        KeyInput {
            moves,
            extend: i.modifiers.shift,
            actions: scan.keys,
            typed: if ctrl { String::new() } else { scan.text },
            toggle_edit: i.key_pressed(Key::Enter) && !i.modifiers.alt,
            escape: i.key_pressed(Key::Escape),
            nav,
        }
    }

    fn key_movement(&self, i: &eframe::egui::InputState, ctrl: bool, nav: &mut Nav) -> Option<i64> {
        let bpr = self.bytes_per_row() as i64;
        let w = self.view.mode.width() as i64;
        let page = self.visible_rows() as i64 * bpr;
        let cur = self.cursor as i64;
        let row_start = self.row_start(self.row_of(self.cursor));
        // A filtered view moves up and down by shown rows, not by bytes.
        let filtered = self.row_filter.is_some();
        let mut shown_rows_moved = 0i64;

        let block = BLOCK as i64;
        let alt = i.modifiers.alt;
        let n = |k: Key| i.num_presses(k) as i64;
        let mut delta = 0i64;
        if alt {
            // Alt+arrows are back and forward; nothing else moves.
            nav.history = n(Key::ArrowRight) - n(Key::ArrowLeft);
        } else if ctrl {
            // Ctrl+Up/Down scroll the view one row and leave the cursor where it is.
            nav.scroll_rows = n(Key::ArrowDown) - n(Key::ArrowUp);
            // Ctrl+Left/Right move the origin; Ctrl+J puts it at the cursor.
            nav.origin = n(Key::ArrowRight) - n(Key::ArrowLeft);
            delta += (n(Key::PageDown) - n(Key::PageUp)) * block;
        } else {
            delta += (n(Key::ArrowRight) - n(Key::ArrowLeft)) * w;
            if filtered {
                shown_rows_moved = (n(Key::ArrowDown) - n(Key::ArrowUp)) + (n(Key::PageDown) - n(Key::PageUp)) * (page / bpr.max(1));
            } else {
                delta += (n(Key::ArrowDown) - n(Key::ArrowUp)) * bpr;
                delta += (n(Key::PageDown) - n(Key::PageUp)) * page;
            }
        }
        let mut target = (delta != 0).then(|| if filtered && !ctrl { self.horizontal_target(delta / w) } else { cur + delta });
        if i.key_pressed(Key::Home) {
            target = Some(if ctrl { 0 } else { row_start });
        }
        if i.key_pressed(Key::End) {
            target = Some(if ctrl { i64::MAX / 2 } else { row_start + bpr - w });
        }
        if filtered
            && ctrl
            && let Some(at) = target
        {
            let at = self.align(at.max(0) as usize).min(self.last_cell());
            let row = self.row_of(at);
            let span = self.row_cells(row);
            let back = at < self.cursor && at < span.start;
            let span = if back || span.is_empty() { self.row_cells(row.saturating_sub(1)) } else { span };
            target = (!span.is_empty()).then(|| at.clamp(span.start, span.end - w as usize) as i64);
        }
        if shown_rows_moved != 0 {
            let from = target.unwrap_or(cur).max(0) as usize;
            let row = self.row_of(from);
            let col = from as i64 - self.row_start(row);
            let to = (row as i64 + shown_rows_moved).clamp(0, self.total_rows() as i64 - 1) as usize;
            (!self.row_cells(to).is_empty()).then(|| self.row_start(to) + col)
        } else {
            target
        }
    }

    fn apply_navigation(&mut self, moves: Option<i64>, extend: bool, nav: &Nav) {
        if moves.is_some() || *nav != Nav::default() {
            self.note = None;
        }
        if let Some(target) = moves {
            self.move_cursor(target, extend);
        }
        if nav.scroll_rows != 0 {
            self.scroll_by(nav.scroll_rows as f64 * self.row_h as f64);
        }
        if nav.origin != 0 {
            self.shift_origin(nav.origin);
        }
        for _ in 0..nav.history.unsigned_abs() {
            if nav.history < 0 { self.back() } else { self.forward() }
        }
        match nav.bookmark {
            Some((slot, true)) => self.set_bookmark(slot),
            Some((slot, false)) => self.go_to_bookmark(slot),
            None => {}
        }
    }

    fn apply_edit_keys(&mut self, toggle_edit: bool, escape: bool) {
        if toggle_edit {
            if self.view.is_plain_hex8() {
                self.editing = !self.editing;
                self.nibble = 0;
            } else {
                // Other views take a typed value instead of nibbles.
                self.request = Some(Request::Change(ChangeTab::Set));
            }
        }
        if escape && (self.edge_drag.take().is_some() || self.cancel_map_drag()) {
            self.note = Some("the map was left as it was".into());
        } else if escape {
            self.editing = false;
            self.clear_selection();
            self.nibble = 0;
        }
    }

    /// A binding can move between a typed character and a modified key.
    /// Both routes must perform exactly the same command.
    fn apply_action(&mut self, action: Action, keys: &Keymap) {
        use Action as A;
        let previous_note = self.note.take();
        match action {
            // Window commands are handled by the shell and editor frame, the flag keys by the map list and windows.
            A::Palette
            | A::Help
            | A::Shortcuts
            | A::Preferences
            | A::SaveVersion
            | A::GoTo
            | A::Plot
            | A::OtherPane
            | A::ViewProperties
            | A::FlagToCheck
            | A::FlagDone => self.note = previous_note,
            // Held, not pressed: `handle_keys` asks whether the key is down.
            A::PeekOriginal | A::PeekDifference => self.note = previous_note,
            A::ShowOriginal | A::ShowDifference | A::ShowPercent | A::IgnoreFactor if self.editing => self.note = previous_note,
            A::PauseReference if self.editing => self.note = previous_note,
            A::OriginHere => self.origin_at_cursor(),
            A::SelectionMode => self.cycle_selection_mode(),
            A::AddCell => {
                self.commit_block();
                let w = self.view.mode.width();
                self.sel.add_cells(vec![self.cursor..self.cursor + w]);
            }
            A::SelectScreen => {
                self.clear_selection();
                let first = (self.scroll_px / self.row_h as f64).ceil() as usize;
                let end = (first + self.visible_rows()).min(self.total_rows());
                self.sel.add_cells((first..end).map(|row| self.row_cells(row)).collect());
            }
            A::ClearSelection => self.clear_selection(),
            A::RestoreSelection => match self.last_sel.take() {
                Some(last) => {
                    let now = self.has_selection().then(|| self.full_selection());
                    self.anchor = None;
                    self.sel = last;
                    self.last_sel = now;
                    self.note = Some("last selection restored".into());
                }
                None => self.note = Some("no earlier selection".into()),
            },
            A::SelectChanges => self.select_changes(false),
            A::AddChanges => self.select_changes(true),
            A::DropIncreased => self.drop_cells(Some(Change::Up)),
            A::DropDecreased => self.drop_cells(Some(Change::Down)),
            A::DropUnchanged => self.drop_cells(None),
            A::SaveSelection => self.request = Some(Request::SaveSelection),
            A::LoadSelection => self.request = Some(Request::LoadSelection),
            A::Undo => self.undo(),
            A::Redo => self.redo(),
            A::Repeat => self.repeat(),
            A::RestoreOriginal => self.run_op(Op::Original, Source::Current),
            A::RestoreReference => self.run_op(Op::Reference, Source::Current),
            A::StepUp => self.run_op(Op::Step(keys.step), Source::Current),
            A::StepDown => self.run_op(Op::Step(-keys.step), Source::Current),
            A::StepUpLarge => self.run_op(Op::Step(keys.big_step), Source::Current),
            A::StepDownLarge => self.run_op(Op::Step(-keys.big_step), Source::Current),
            A::ChangeSet => self.request = Some(Request::Change(ChangeTab::Set)),
            A::ChangePercent => self.request = Some(Request::Change(ChangeTab::Percent)),
            A::ChangeRound => self.request = Some(Request::Change(ChangeTab::Round)),
            A::Interpolate => self.run_op(Op::Interpolate, Source::Current),
            A::DiffFirst => self.step_difference(DiffStep::First),
            A::DiffPrevious => self.step_difference(DiffStep::Prev),
            A::DiffNext => self.step_difference(DiffStep::Next),
            A::DiffLast => self.step_difference(DiffStep::Last),
            A::Differences => self.request = Some(Request::Differences),
            A::Find => self.request = Some(Request::Find),
            A::FindSelection => self.request = Some(Request::FindSelection),
            A::FindNext => self.step_hit(true),
            A::FindPrevious => self.step_hit(false),
            A::DefineMap => self.request = Some(Request::DefineMap),
            A::PotentialNext => self.step_potential(true),
            A::PotentialPrevious => self.step_potential(false),
            A::ShowOriginal => self.toggle_show(Show::Original),
            A::ShowDifference => self.toggle_show(Show::Difference),
            A::ShowPercent => self.toggle_show(Show::Percent),
            A::IgnoreFactor => self.view.ignore_factor = !self.view.ignore_factor,
            A::PauseReference => self.ask_reference_pause(!self.image.reference_paused()),
            A::MoreColumns => self.set_columns(self.columns + 1),
            A::FewerColumns => self.set_columns(self.columns.saturating_sub(1)),
            A::SwapByteOrder => self.set_mode(self.view.mode.swap_order()),
            A::NextWidth => {
                // From 8-bit, the next width comes back in the remembered byte order.
                let next = self.view.mode.next_width();
                let next = if next.width() > 1 { DataMode::of(next.width(), next.is_float(), self.view.hilo()) } else { next };
                self.set_mode(next);
            }
            A::DefaultLayout => self.default_layout(),
        }
    }

    /// Keys for notes, maps, pointers and the clipboard. Called from `handle_keys`.
    fn handle_mark_keys(&mut self, ui: &Ui) {
        let mut copy: Option<ClipFormat> = None;
        let mut paste: Option<String> = None;
        let (mut map, mut note, mut follow, mut add_note, mut list, mut logical) = (None, None, false, false, false, false);
        let (mut bookmark, mut bookmark_step, mut bookmarks_list) = (false, None, false);
        ui.input(|i| {
            for e in &i.events {
                match e {
                    Event::Copy => copy = Some(ClipFormat::Tsv),
                    Event::Paste(text) => paste = Some(text.clone()),
                    Event::Key { key, pressed: true, modifiers: m, .. } => {
                        use crate::keymap::{Fixed, fixed_action};
                        match fixed_action(*key, *m) {
                            Some(Fixed::Copy) => copy = Some(ClipFormat::Tsv),
                            Some(Fixed::CopyHex) => copy = Some(ClipFormat::Hex),
                            Some(Fixed::CopyArray) => copy = Some(ClipFormat::CArray),
                            Some(Fixed::Map(forward)) => map = Some(forward),
                            Some(Fixed::Note(forward)) => note = Some(forward),
                            Some(Fixed::FollowPointer) => follow = true,
                            Some(Fixed::AddNote) => add_note = true,
                            Some(Fixed::NotesList) => list = true,
                            Some(Fixed::Bookmark) => bookmark = true,
                            Some(Fixed::BookmarkStep(forward)) => bookmark_step = Some(forward),
                            Some(Fixed::BookmarksList) => bookmarks_list = true,
                            Some(Fixed::LogicalAddresses) => logical = true,
                            // Paste content arrives on its own Event::Paste.
                            Some(Fixed::Paste) | None => {}
                        }
                    }
                    _ => {}
                }
            }
        });
        if let Some(f) = copy {
            self.copy_to_clipboard(ui.ctx(), f);
        }
        if let Some(text) = paste {
            self.paste_from_clipboard(ui.ctx(), text, self.cursor);
        }
        if let Some(forward) = map {
            self.step_map(forward);
        }
        if let Some(forward) = note {
            self.step_note(forward);
        }
        if follow {
            self.follow_pointer();
        }
        if add_note {
            self.marks.ask = Some(MarkAsk::Note(self.note_range()));
        }
        if list {
            self.marks.ask = Some(MarkAsk::NotesList);
        }
        if let Some(forward) = bookmark_step {
            self.step_bookmark(forward);
        }
        if bookmark {
            self.marks.ask = Some(MarkAsk::Bookmark(self.bookmark_cell()));
        }
        if bookmarks_list {
            self.marks.ask = Some(MarkAsk::BookmarksList);
        }
        if logical {
            self.set_logical(!self.marks.logical);
        }
    }
}
