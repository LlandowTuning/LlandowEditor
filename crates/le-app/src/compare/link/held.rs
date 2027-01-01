//! A copy that waits for the checksum coverage review.
//!
//! With the coverage warning on, the receiving window holds an edit outside
//! checksum coverage and asks about it before writing (`grid/editing.rs`). A
//! copy held like that has not been refused: it lands when the edit is
//! approved. [`commit`] tells the two apart, and [`Held`] remembers the copy
//! until the question is answered, so that the bar can say what became of it.

use le_core::edit::{Patch, Proposal};

use super::{Link, Pane};
use crate::app::document::ImageSession;
use crate::grid::HexGrid;

/// What became of a copy handed to the receiving hex view.
pub(crate) enum Outcome {
    /// Written, as one undo step.
    Done,
    /// Waiting for an answer in the receiving window.
    Held(Held),
    /// Not written, with the reason.
    Refused(String),
}

/// A copy waiting for the coverage review.
#[derive(Clone)]
pub(crate) struct Held {
    into: usize,
    session: ImageSession,
    patches: Vec<Patch>,
    /// What to say once it is written.
    done: String,
    title: String,
    /// What the bar says while it waits.
    pub(crate) note: String,
}

/// Give `proposal` to side `into`'s hex view as an undo step of its own.
pub(crate) fn commit(into: usize, grid: &mut HexGrid, title: &str, proposal: Proposal) -> Outcome {
    grid.changes.seal();
    let outcome = submit(into, grid, title, proposal);
    grid.changes.seal();
    outcome
}

/// As [`commit`], letting the edit join the one before it.
pub(crate) fn submit(into: usize, grid: &mut HexGrid, title: &str, proposal: Proposal) -> Outcome {
    let (revision, asking) = (grid.image.revision(), grid.coverage_review.is_some());
    let (label, patches) = (proposal.label.clone(), proposal.patches.clone());
    grid.commit(proposal);
    if grid.image.revision() != revision {
        return Outcome::Done;
    }
    // A review that was open before belongs to another edit.
    if asking || grid.coverage_review.is_none() {
        return Outcome::Refused(grid.note.clone().unwrap_or_else(|| "No changes applied.".into()));
    }
    Outcome::Held(Held {
        into,
        session: grid.session,
        patches,
        done: format!("{title}: {label}"),
        title: title.to_owned(),
        note: format!(
            "Waiting for the checksum coverage review in the window of {title}. Nothing is written until you answer there. {label}"
        ),
    })
}

impl Held {
    /// The bytes of the receiving file once the copy is written.
    pub(crate) fn after(&self, now: &[u8]) -> Vec<u8> {
        let mut bytes = now.to_vec();
        for patch in &self.patches {
            if let Some(to) = bytes.get_mut(patch.offset..patch.offset + patch.after.len()) {
                to.copy_from_slice(&patch.after);
            }
        }
        bytes
    }

    /// Once the review is over: what to say, and whether the copy was written.
    pub(crate) fn answered(&self, panes: &[Pane; 2]) -> Option<Result<String, String>> {
        let grid = &panes[self.into].grid;
        if grid.session == self.session && grid.coverage_review.is_some() {
            return None;
        }
        let data = grid.image.data();
        let written =
            grid.session == self.session && self.patches.iter().all(|p| data.get(p.offset..p.offset + p.after.len()) == Some(&p.after[..]));
        Some(if written {
            Ok(self.done.clone())
        } else {
            let why = grid.note.as_deref().unwrap_or("The edit was cancelled.");
            Err(format!("{}: nothing was copied. {why}", self.title))
        })
    }
}

impl Link {
    /// Say that a copy waits, and remember it.
    pub(crate) fn hold(&mut self, held: Held) {
        self.note = Some(held.note.clone());
        self.held = Some(held);
        self.held_moved = true;
    }

    /// Is the bar saying that a copy waits for the review?
    pub fn waits_for_review(&self) -> bool {
        self.held.as_ref().zip(self.note.as_ref()).is_some_and(|(held, note)| note.contains(&held.note))
    }

    /// Did a copy start or stop waiting since the last call? The window that
    /// asks was drawn before it did, so another frame is needed.
    pub fn take_held_moved(&mut self) -> bool {
        std::mem::take(&mut self.held_moved)
    }

    /// Replace what was said about a waiting copy once the question is answered.
    pub(super) fn settle_held(&mut self, panes: &[Pane; 2]) {
        let Some(answer) = self.held.as_ref().and_then(|held| held.answered(panes)) else { return };
        let says_so = self.waits_for_review();
        let Some(held) = self.held.take() else { return };
        self.held_moved = true;
        if says_so && let Some(note) = &mut self.note {
            *note = note.replace(&held.note, &answer.unwrap_or_else(|why| why));
        }
    }
}
