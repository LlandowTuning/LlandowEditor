use super::*;

impl HexGrid {
    /// Go to `target` as a jump: the place left is kept for `Alt+←`, and the
    /// target row is shown a third of the way down unless it is already in view.
    pub fn jump(&mut self, target: usize) {
        let target = self.align(target).min(self.last_cell());
        if target != self.cursor {
            self.history.leaving(self.cursor);
        }
        self.go(target);
    }

    /// Move without recording (back, forward), placing the row as `jump` does.
    fn go(&mut self, target: usize) {
        let target = self.align(target).min(self.last_cell());
        if !self.row_shown(target) {
            self.set_row_filter(None);
        }
        let in_view = self.cell_row_visible(target);
        self.move_cursor(target as i64, false);
        if !in_view {
            let row = self.row_of(self.cursor) as f64;
            let top = row * self.row_h as f64 - (self.visible_rows() / 3) as f64 * self.row_h as f64;
            self.scroll_px = top.clamp(0.0, self.max_scroll());
        }
    }

    pub(super) fn cell_row_visible(&self, offset: usize) -> bool {
        if !self.row_shown(offset) {
            return false;
        }
        let row = self.row_of(offset) as f64 * self.row_h as f64;
        row >= self.scroll_px && row + self.row_h as f64 <= self.scroll_px + self.view_h as f64
    }

    pub fn back(&mut self) {
        match self.history.back(self.cursor) {
            Some(to) => self.go(to),
            None => self.note = Some("no earlier position".into()),
        }
    }

    pub fn forward(&mut self) {
        match self.history.forward(self.cursor) {
            Some(to) => self.go(to),
            None => self.note = Some("no later position".into()),
        }
    }

    pub fn set_bookmark(&mut self, slot: u8) {
        let set = self.bookmarks.toggle(slot, self.cursor);
        self.note = Some(if set { format!("bookmark {slot} set at {:08X}", self.cursor) } else { format!("bookmark {slot} cleared") });
    }

    pub fn go_to_bookmark(&mut self, slot: u8) {
        match self.bookmarks.get(slot) {
            Some(offset) if offset < self.image.len() => {
                self.jump(offset);
                self.note = Some(format!("bookmark {slot}"));
            }
            _ => self.note = Some(format!("bookmark {slot} is not set (Ctrl+Shift+{slot} sets it)")),
        }
    }

    /// Jump to the first, previous, next or last difference: from the reference
    /// in use, or from the Original only where that is chosen.
    pub fn step_difference(&mut self, step: DiffStep) {
        let w = self.view.mode.width();
        let cursor = self.cursor;
        let against = self.steps_against();
        let diffs = self.step_diffs();
        let n = diffs.len();
        let found = match step {
            DiffStep::First => (n > 0).then_some(0),
            DiffStep::Last => n.checked_sub(1),
            // From the cursor cell's last byte, so a run starting inside the cell is not found again.
            DiffStep::Next => diffs.next(cursor + w - 1),
            DiffStep::Prev => diffs.prev(cursor),
        };
        match found {
            Some(i) => {
                let run = diffs.runs()[i].clone();
                self.jump(run.start);
                self.note = Some(format!(
                    "difference {} of {n}, {} byte{} at {:08X}, against {against}",
                    i + 1,
                    run.len(),
                    if run.len() == 1 { "" } else { "s" },
                    run.start
                ));
            }
            None if n == 0 => self.note = Some(format!("no differences from {against}")),
            None => self.note = Some(format!("no {} difference from {against}", if step == DiffStep::Next { "later" } else { "earlier" })),
        }
    }

    /// Reveal a search result even when a previous search filtered out its row.
    pub(crate) fn jump_hit(&mut self, offset: usize) {
        self.jump(offset);
        self.hit_offset = Some(offset);
    }

    /// After rescanning, the replaced byte may no longer be a hit. It still
    /// anchors Next, including when the next match is in the same cell.
    pub(crate) fn next_after_replacement(&mut self, offset: usize) {
        self.hit_offset = Some(offset);
        self.step_hit(true);
    }

    /// F3 / Shift+F3: the next or previous hit after the exact selected byte.
    pub fn step_hit(&mut self, forward: bool) {
        if self.hits_stale() {
            self.note = Some("The file has changed. Open Find to search again.".into());
            return;
        }
        let n = self.hits.len();
        if n == 0 {
            self.note = Some("nothing found to step through (Ctrl+F finds)".into());
            return;
        }
        let at = self.selected_hit_offset().unwrap_or(self.cursor);
        let i = if forward {
            let i = self.hits.partition_point(|&s| s <= at);
            (i < n).then_some(i)
        } else {
            self.hits.partition_point(|&s| s < at).checked_sub(1)
        };
        match i {
            Some(i) => {
                self.jump_hit(self.hits[i]);
                self.note = Some(format!("hit {} of {n} at {:08X}", i + 1, self.hits[i]));
            }
            None => self.note = Some(format!("no {} hit", if forward { "later" } else { "earlier" })),
        }
    }

    /// Jump to the next or previous map (by where its values start).
    pub fn step_map(&mut self, forward: bool) {
        let labels = &self.map_labels;
        let n = labels.len();
        if n == 0 {
            self.note = Some("no maps in the enabled packs".into());
            return;
        }
        let i = if forward {
            let i = labels.partition_point(|l| l.range.start <= self.cursor);
            (i < n).then_some(i)
        } else {
            labels.partition_point(|l| l.range.start < self.cursor).checked_sub(1)
        };
        match i {
            Some(i) => {
                let (start, text) = (labels[i].range.start, labels[i].text.clone());
                self.jump(start);
                self.note = Some(format!("map {} of {n}: {text}", i + 1));
            }
            None => self.note = Some(format!("no {} map", if forward { "later" } else { "earlier" })),
        }
    }

    /// Jump to the next or previous potential map (found by a detector, not
    /// yet checked), and select it in the map list.
    pub fn step_potential(&mut self, forward: bool) {
        let labels: Vec<&MapLabel> = self.map_labels.iter().filter(|l| l.potential).collect();
        let n = labels.len();
        if n == 0 {
            self.note = Some("no potential maps to check".into());
            return;
        }
        let i = if forward {
            let i = labels.partition_point(|l| l.range.start <= self.cursor);
            (i < n).then_some(i)
        } else {
            labels.partition_point(|l| l.range.start < self.cursor).checked_sub(1)
        };
        match i {
            Some(i) => {
                let l = labels[i];
                let (start, text, pick) = (l.range.start, l.text.clone(), (l.pack_id.clone(), l.map_id.clone()));
                self.jump(start);
                self.picked_potential = Some(pick);
                self.note = Some(format!("potential map {} of {n}: {text}", i + 1));
            }
            None => self.note = Some(format!("no {} potential map", if forward { "later" } else { "earlier" })),
        }
    }

    /// `F12`: take the cursor cell as an address (16 or 32-bit, in the view's
    /// byte order) and go there. `Alt+←` comes back.
    pub fn follow_pointer(&mut self) {
        match le_core::address::follow(&self.marks.addresses, self.image.data(), self.cursor, self.view.mode) {
            Ok((target, off)) => {
                let from = self.cursor;
                self.jump(off);
                self.note = Some(if target as usize == off {
                    format!("followed the pointer at {from:08X} to {off:08X}; Alt+← goes back")
                } else {
                    format!("followed the pointer at {from:08X} to {target:08X} (file {off:08X}); Alt+← goes back")
                });
            }
            Err(e) => self.note = Some(e),
        }
    }
}
