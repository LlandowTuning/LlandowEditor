use super::*;

const NIBBLE: &str = "nibble";

impl HexGrid {
    /// What `op` would do, without doing it.
    pub fn preview(&self, op: &Op, source: Source) -> Result<Proposal, String> {
        let ranges = self.target_ranges();
        if self.row_filter_active() && ranges.is_empty() {
            return Err("Select a cell in a displayed row before editing.".into());
        }
        edit::propose(&self.image, &ranges, &self.view, op, source)
    }

    /// Apply `op` to the selection or cursor cell as one undoable step.
    pub fn run_op(&mut self, op: Op, source: Source) {
        match self.preview(&op, source) {
            Ok(p) => {
                self.note = Some(p.summary());
                self.commit_with_repeat(p, Some((op, source)));
            }
            Err(e) => self.note = Some(e),
        }
    }

    /// Recheck protected ranges even when an edit has its own approval path.
    pub(crate) fn check_restrictions(&self, p: &Proposal) -> Result<(), String> {
        self.advanced.check(&p.patches)
    }

    /// Apply a proposal from a preview, dialog or plugin.
    pub fn commit(&mut self, p: Proposal) {
        self.commit_with_repeat(p, None);
    }

    /// True when accepted, including a proposal that already matches the image.
    fn commit_with_repeat(&mut self, p: Proposal, repeat: Option<(Op, Source)>) -> bool {
        if let Err(e) = self.check_restrictions(&p) {
            self.note = Some(e);
            return false;
        }
        if self.coverage_review.is_some() {
            self.note = Some("Finish the pending checksum coverage review before making another edit.".into());
            return false;
        }
        if let Some(mut review) = self.checksum_guard.as_ref().and_then(|guard| guard.review(&p, self.image.revision())) {
            review.repeat = repeat;
            self.coverage_review = Some(review);
            self.note = Some("Edit awaiting checksum coverage review.".into());
            return false;
        }
        self.stage_edit(p, repeat)
    }

    /// Only the coverage prompt has been satisfied. Recheck all edit restrictions.
    pub(crate) fn commit_reviewed(&mut self, p: Proposal, repeat: Option<(Op, Source)>) {
        if let Err(e) = self.check_restrictions(&p) {
            self.note = Some(e);
            return;
        }
        // A typed digit waited for approval. Only move the caret if it is still there.
        let typed_here = p.merge_key == Some(NIBBLE)
            && p.patches.first().is_some_and(|patch| patch.offset == self.cursor)
            && self.view.is_plain_hex8()
            && self.shown_cell(self.cursor);
        if self.stage_edit(p, repeat) && typed_here {
            self.advance_nibble();
        }
    }

    fn stage_edit(&mut self, p: Proposal, repeat: Option<(Op, Source)>) -> bool {
        match self.changes.stage_apply(&mut self.image, p) {
            Ok(Some(mut edit)) => {
                edit.repeat = repeat;
                self.edits.push(edit);
            }
            Ok(None) => {}
            Err(e) => {
                self.note = Some(e);
                return false;
            }
        }
        true
    }

    pub(crate) fn cancel_nibble(&mut self) {
        self.nibble = 0;
    }

    pub fn undo(&mut self) {
        self.note = Some(match self.changes.stage_undo(&mut self.image) {
            Ok(Some((label, edit))) => {
                if let Err(e) = self.advanced.check(&edit.patches) {
                    edit.reject(&mut self.changes, &mut self.image);
                    self.note = Some(e);
                    return;
                }
                self.edits.push(edit);
                format!("undone: {label}")
            }
            Ok(None) => "nothing to undo".into(),
            Err(e) => e,
        });
        self.nibble = 0;
    }

    pub fn redo(&mut self) {
        self.note = Some(match self.changes.stage_redo(&mut self.image) {
            Ok(Some((label, edit))) => {
                if let Err(e) = self.advanced.check(&edit.patches) {
                    edit.reject(&mut self.changes, &mut self.image);
                    self.note = Some(e);
                    return;
                }
                self.edits.push(edit);
                format!("redone: {label}")
            }
            Ok(None) => "nothing to redo".into(),
            Err(e) => e,
        });
        self.nibble = 0;
    }

    /// Each proposal, undo or redo is one admission. A refusal also cancels
    /// later edits in the frame, which were made against the rejected state.
    pub(crate) fn submit_edits(
        &mut self,
        project: Option<&mut le_core::project::Project>,
        maps: &mut crate::maps_ui::MapsUi,
    ) -> Result<(), String> {
        let mut edits = std::mem::take(&mut self.edits).into_iter();
        // A standalone image owns its changes without a project journal.
        let Some(project) = project else {
            self.accept_repeat(edits.rev().find_map(|edit| edit.repeat));
            return Ok(());
        };
        while let Some(mut edit) = edits.next() {
            let result = if !edit.patches.is_empty() {
                project.write_batch(self.element_index, &edit.patches).map(|_| ()).map_err(|e| e.to_string())
            } else if maps.put_back(project, std::mem::take(&mut edit.packs), edit.order.take()) {
                Ok(())
            } else {
                Err(maps.problem.clone().unwrap_or_else(|| "map definitions not saved".into()))
            };
            if let Err(e) = result {
                for rejected in edits.rev().chain(std::iter::once(edit)) {
                    rejected.reject(&mut self.changes, &mut self.image);
                }
                // A stale proposal may have exposed a pre-existing discrepancy.
                if let Some(working) = project.working(self.element_index)
                    && self.image.data() != working
                {
                    self.image.write(0, working);
                }
                self.nibble = 0;
                self.note = Some(format!("not saved: {e}"));
                return Err(e);
            }
            self.accept_repeat(edit.repeat);
        }
        Ok(())
    }

    pub(crate) fn accept_repeat(&mut self, repeat: Option<(Op, Source)>) {
        if repeat.is_some() {
            self.last_op = repeat;
        }
    }

    /// `F9`: the last change again, on what is selected now.
    pub fn repeat(&mut self) {
        // Staged edits can be repeated within the same frame. The journal
        // rolls back dependent edits together if it refuses the first one.
        let staged = self.edits.iter().rev().find_map(|edit| edit.repeat.as_ref());
        match staged.or(self.last_op.as_ref()).cloned() {
            Some((op, source)) => {
                self.changes.seal();
                self.run_op(op, source);
            }
            None => self.note = Some("no change to repeat yet".into()),
        }
    }

    /// Stop the current input batch on refusal or while waiting for approval.
    pub fn type_nibble(&mut self, digit: u8) -> bool {
        if !self.view.is_plain_hex8() || !self.shown_cell(self.cursor) {
            return false;
        }
        let old = self.image.data()[self.cursor];
        let new = if self.nibble == 0 { (digit << 4) | (old & 0x0F) } else { (old & 0xF0) | digit };
        let mut p = match Proposal::bytes(&self.image, self.cursor, &[new], format!("type {new:02X}")) {
            Ok(p) => p,
            Err(e) => {
                self.note = Some(e);
                return false;
            }
        };
        // Both nibbles of one byte are one undo step.
        p.merge_key = Some(NIBBLE);
        if !self.commit_with_repeat(p, None) {
            return false;
        }
        self.advance_nibble();
        true
    }

    fn advance_nibble(&mut self) {
        if self.nibble == 0 {
            self.nibble = 1;
        } else {
            let next = self.horizontal_target(1);
            self.move_cursor(next, false);
        }
    }
}
