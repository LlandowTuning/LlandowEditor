//! Preserve unrecognised comments while relocating file notes and bookmarks.

use serde::Deserialize;
use serde_json::Value;

use super::Target;
use crate::notes::{FILE_SPACE, Note};
use crate::project::{Bookmark, CommentsFile};

pub(super) struct Changes<T> {
    /// The complete replacement, only when an entry changed.
    pub(super) replacement: Option<T>,
    pub(super) moved: usize,
    pub(super) removed: usize,
}

impl Target<'_> {
    pub(super) fn comments(&self, mut file: CommentsFile) -> Changes<CommentsFile> {
        let mut moved = 0;
        let before = file.comments.len();
        file.comments.retain_mut(|entry| {
            let Some(note) = self.file_note(entry) else { return true };
            let Some(range) = self.geo.clipped(note.offset, note.offset + note.length) else { return false };
            let length = range.end - range.start;
            if range.start != note.offset || length != note.length {
                // Keep unknown keys and absent default fields in their original form.
                entry["offset"] = Value::from(range.start);
                entry["length"] = Value::from(length);
                moved += 1;
            }
            true
        });
        let removed = before - file.comments.len();
        Changes { replacement: (moved + removed > 0).then_some(file), moved, removed }
    }

    fn file_note(&self, entry: &Value) -> Option<Note> {
        // A serde struct can also be read from an array. Only objects are notes.
        if !entry.is_object() {
            return None;
        }
        let note = Note::deserialize(entry).ok()?;
        (note.element_id == self.id
            && note.space == FILE_SPACE
            && note.length >= 1
            && note.offset.checked_add(note.length)? <= self.geo.old_len)
            .then_some(note)
    }

    pub(super) fn bookmarks(&self, bookmarks: &[Bookmark]) -> Changes<Vec<Bookmark>> {
        let mut moved = 0;
        let mut kept = bookmarks.to_vec();
        kept.retain_mut(|bookmark| {
            if bookmark.element_id != self.id {
                return true;
            }
            let Some(range) = self.geo.moved(bookmark.offset, bookmark.offset + 1) else { return false };
            if range.start != bookmark.offset {
                bookmark.offset = range.start;
                moved += 1;
            }
            true
        });
        let removed = bookmarks.len() - kept.len();
        Changes { replacement: (moved + removed > 0).then_some(kept), moved, removed }
    }
}
