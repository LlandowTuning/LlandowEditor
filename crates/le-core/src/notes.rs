//! Notes and markers: text anchored to bytes of an element (SPEC3 HEX-10, HEX-11, HEX-12, ADR-3).
//!
//! A note is written by hand; a marker usually comes from a search result.
//! Both are kept in the project's `comments.json`, one entry each. Like every
//! persistent reference an entry names its element and address space. Entries
//! this version does not understand (another shape, another space, or bytes
//! outside the element) are kept as they are and written back unchanged.
//!
//! A bookmark is a place to come back to, with a short label. It is kept as a
//! one-byte note that carries the key `"bookmark": true`, so the file's shape
//! is the same: an editor that does not know bookmarks shows it as a note with
//! the label as its text, and keeps the key when it saves.

use std::ops::Range;

use serde::{Deserialize, Serialize};

use crate::project::{Error, Project, fsio::now_utc};

/// The address space of a byte offset into the element (as bookmarks use).
pub const FILE_SPACE: &str = "file";

/// The key of an entry that is a bookmark and not a note to read.
pub const BOOKMARK_KEY: &str = "bookmark";

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, Default)]
#[serde(rename_all = "camelCase")]
pub enum NoteKind {
    /// Written by hand.
    #[default]
    Note,
    /// Set from a search result or another tool; cleared together.
    Marker,
}

/// One entry of `comments.json`.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Note {
    pub note_id: String,
    pub element_id: String,
    #[serde(default = "file_space")]
    pub space: String,
    /// First byte, and how many bytes it covers (at least one).
    pub offset: u64,
    #[serde(default = "one")]
    pub length: u64,
    #[serde(default)]
    pub text: String,
    #[serde(default)]
    pub kind: NoteKind,
    #[serde(default)]
    pub created_at: String,
    #[serde(default)]
    pub modified_at: String,
    #[serde(flatten)]
    pub extra: crate::project::ExtraFields,
}

fn file_space() -> String {
    FILE_SPACE.into()
}

fn one() -> u64 {
    1
}

impl Note {
    /// The bytes it covers.
    pub fn range(&self) -> Range<usize> {
        self.offset as usize..(self.offset + self.length.max(1)) as usize
    }

    /// A bookmark: its text is the label, which may be empty.
    pub fn is_bookmark(&self) -> bool {
        self.extra.get(BOOKMARK_KEY).and_then(serde_json::Value::as_bool) == Some(true)
    }

    /// The first line of the text, for lists and labels.
    pub fn title(&self) -> &str {
        let t = self.text.lines().next().unwrap_or("").trim();
        if t.is_empty() {
            match self.kind {
                NoteKind::Note => "(empty note)",
                NoteKind::Marker => "(marker)",
            }
        } else {
            t
        }
    }
}

/// Every note of a project, sorted by element and offset.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Notes {
    notes: Vec<Note>,
    /// Entries kept as they were read, because this version cannot use them.
    others: Vec<serde_json::Value>,
    /// Bumped on every change, so views know to redraw.
    revision: u64,
}

impl Notes {
    /// Read the entries of `comments.json`. `lengths` gives each element's
    /// length by ID; entries for other elements, or past the end, are kept aside.
    pub fn from_comments(values: Vec<serde_json::Value>, lengths: &dyn Fn(&str) -> Option<u64>) -> Notes {
        let mut notes = Notes::default();
        for v in values {
            match serde_json::from_value::<Note>(v.clone()) {
                Ok(n)
                    if n.space == FILE_SPACE
                        && n.length >= 1
                        && lengths(&n.element_id).is_some_and(|len| n.offset.checked_add(n.length).is_some_and(|end| end <= len)) =>
                {
                    notes.notes.push(n)
                }
                _ => notes.others.push(v),
            }
        }
        notes.sort();
        notes
    }

    /// The entries to write back: the notes, then what was kept aside.
    pub fn to_comments(&self) -> Vec<serde_json::Value> {
        self.notes.iter().map(|n| serde_json::to_value(n).expect("a note serialises")).chain(self.others.iter().cloned()).collect()
    }

    /// The project's notes.
    pub fn load(project: &mut Project) -> Result<Notes, Error> {
        let lengths: Vec<(String, u64)> = project.manifest().elements.iter().map(|e| (e.element_id.clone(), e.length)).collect();
        let values = project.note_entries()?;
        Ok(Notes::from_comments(values, &|id| lengths.iter().find(|(e, _)| e == id).map(|(_, l)| *l)))
    }

    pub fn save(&self, project: &mut Project) -> Result<(), Error> {
        project.set_note_entries(self.to_comments())
    }

    pub fn revision(&self) -> u64 {
        self.revision
    }

    /// Entries kept aside unread.
    pub fn others(&self) -> usize {
        self.others.len()
    }

    pub fn all(&self) -> &[Note] {
        &self.notes
    }

    pub fn len(&self) -> usize {
        self.notes.len()
    }

    pub fn is_empty(&self) -> bool {
        self.notes.is_empty()
    }

    /// The notes and markers of one element, by offset. Bookmarks are not among them.
    pub fn of_element<'a>(&'a self, element_id: &'a str) -> impl Iterator<Item = &'a Note> + 'a {
        self.notes.iter().filter(move |n| n.element_id == element_id && !n.is_bookmark())
    }

    /// The bookmarks of one element, by offset.
    pub fn bookmarks<'a>(&'a self, element_id: &'a str) -> impl Iterator<Item = &'a Note> + 'a {
        self.notes.iter().filter(move |n| n.element_id == element_id && n.is_bookmark())
    }

    /// Add a bookmark on the byte at `offset` and return its ID. The label is
    /// kept as one line.
    pub fn add_bookmark(&mut self, element_id: &str, offset: usize, label: &str) -> String {
        let id = self.add(element_id, offset..offset + 1, &one_line(label), NoteKind::Note);
        let n = self.notes.iter_mut().find(|n| n.note_id == id).expect("just added");
        n.extra.insert(BOOKMARK_KEY.into(), true.into());
        id
    }

    /// Change a bookmark's label. False if there is no such bookmark.
    pub fn rename_bookmark(&mut self, id: &str, label: &str) -> bool {
        self.get(id).is_some_and(Note::is_bookmark) && self.update(id, &one_line(label), NoteKind::Note)
    }

    pub fn get(&self, id: &str) -> Option<&Note> {
        self.notes.iter().find(|n| n.note_id == id)
    }

    fn sort(&mut self) {
        self.notes.sort_by(|a, b| (&a.element_id, a.offset, a.length, &a.note_id).cmp(&(&b.element_id, b.offset, b.length, &b.note_id)));
        self.revision += 1;
    }

    /// Add a note or marker over `range` and return its ID.
    pub fn add(&mut self, element_id: &str, range: Range<usize>, text: &str, kind: NoteKind) -> String {
        let id = uuid::Uuid::new_v4().simple().to_string();
        let now = now_utc();
        self.notes.push(Note {
            note_id: id.clone(),
            element_id: element_id.into(),
            space: FILE_SPACE.into(),
            offset: range.start as u64,
            length: range.len().max(1) as u64,
            text: text.into(),
            kind,
            created_at: now.clone(),
            modified_at: now,
            extra: Default::default(),
        });
        self.sort();
        id
    }

    /// A marker on each range, skipping ranges that already carry a marker.
    /// Returns how many were added.
    pub fn add_markers(&mut self, element_id: &str, ranges: impl IntoIterator<Item = Range<usize>>, text: &str) -> usize {
        let now = now_utc();
        let mut have: std::collections::HashSet<(u64, u64)> =
            self.of_element(element_id).filter(|n| n.kind == NoteKind::Marker).map(|n| (n.offset, n.length)).collect();
        let mut added = 0;
        for r in ranges {
            let key = (r.start as u64, r.len().max(1) as u64);
            if !have.insert(key) {
                continue;
            }
            self.notes.push(Note {
                note_id: uuid::Uuid::new_v4().simple().to_string(),
                element_id: element_id.into(),
                space: FILE_SPACE.into(),
                offset: key.0,
                length: key.1,
                text: text.into(),
                kind: NoteKind::Marker,
                created_at: now.clone(),
                modified_at: now.clone(),
                extra: Default::default(),
            });
            added += 1;
        }
        if added > 0 {
            self.sort();
        }
        added
    }

    /// Change a note's text and kind. False if there is no such note.
    pub fn update(&mut self, id: &str, text: &str, kind: NoteKind) -> bool {
        let Some(n) = self.notes.iter_mut().find(|n| n.note_id == id) else { return false };
        if n.text != text || n.kind != kind {
            n.text = text.into();
            n.kind = kind;
            n.modified_at = now_utc();
            self.revision += 1;
        }
        true
    }

    pub fn remove(&mut self, id: &str) -> Option<Note> {
        let i = self.notes.iter().position(|n| n.note_id == id)?;
        self.revision += 1;
        Some(self.notes.remove(i))
    }

    /// Remove every marker of an element; returns how many.
    pub fn clear_markers(&mut self, element_id: &str) -> usize {
        let before = self.notes.len();
        self.notes.retain(|n| !(n.element_id == element_id && n.kind == NoteKind::Marker));
        let removed = before - self.notes.len();
        if removed > 0 {
            self.revision += 1;
        }
        removed
    }

    /// The note covering `offset` (the shortest, if several do).
    pub fn at(&self, element_id: &str, offset: usize) -> Option<&Note> {
        self.notes.iter().filter(|n| n.element_id == element_id && !n.is_bookmark() && n.range().contains(&offset)).min_by_key(|n| n.length)
    }

    /// The first note starting after `offset`.
    pub fn next(&self, element_id: &str, offset: usize) -> Option<&Note> {
        self.notes.iter().find(|n| n.element_id == element_id && !n.is_bookmark() && n.offset as usize > offset)
    }

    /// The last note starting before `offset`.
    pub fn prev(&self, element_id: &str, offset: usize) -> Option<&Note> {
        self.notes.iter().rfind(|n| n.element_id == element_id && !n.is_bookmark() && (n.offset as usize) < offset)
    }

    /// Notes whose text holds every word of `text`, ignoring case.
    pub fn matching<'a>(&'a self, element_id: &'a str, text: &str) -> Vec<&'a Note> {
        let words: Vec<String> = text.split_whitespace().map(str::to_lowercase).collect();
        self.of_element(element_id)
            .filter(|n| {
                let t = n.text.to_lowercase();
                words.iter().all(|w| t.contains(w.as_str()))
            })
            .collect()
    }
}

/// A label is one line: line breaks become spaces.
fn one_line(label: &str) -> String {
    label.split_whitespace().collect::<Vec<_>>().join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn len_of(id: &str) -> Option<u64> {
        (id == "e1").then_some(0x1000)
    }

    #[test]
    fn notes_are_kept_sorted_and_found_by_place_and_text() {
        let mut n = Notes::default();
        let a = n.add("e1", 0x200..0x210, "Boost limit\nsecond line", NoteKind::Note);
        let b = n.add("e1", 0x100..0x101, "checksum area", NoteKind::Note);
        let r0 = n.revision();
        assert_eq!(n.all().iter().map(|x| x.offset).collect::<Vec<_>>(), vec![0x100, 0x200]);
        assert_eq!(n.at("e1", 0x20F).map(|x| x.note_id.as_str()), Some(a.as_str()));
        assert!(n.at("e1", 0x210).is_none());
        assert_eq!(n.next("e1", 0x100).map(|x| x.offset), Some(0x200));
        assert_eq!(n.next("e1", 0x200), None);
        assert_eq!(n.prev("e1", 0x200).map(|x| x.offset), Some(0x100));
        assert_eq!(n.prev("e1", 0x100), None);
        assert_eq!(n.matching("e1", "BOOST lim").len(), 1);
        assert_eq!(n.matching("e2", "boost").len(), 0);
        assert_eq!(n.get(&a).unwrap().title(), "Boost limit");
        assert!(n.update(&b, "sum", NoteKind::Note));
        assert!(n.revision() > r0);
        assert!(!n.update("nope", "x", NoteKind::Note));
        assert_eq!(n.remove(&b).map(|x| x.text), Some("sum".into()));
        assert_eq!(n.len(), 1);
    }

    #[test]
    fn markers_skip_duplicates_and_clear_together() {
        let mut n = Notes::default();
        n.add("e1", 0x10..0x11, "keep me", NoteKind::Note);
        assert_eq!(n.add_markers("e1", [0x20..0x22, 0x40..0x42, 0x20..0x22], "find 12 34"), 2);
        assert_eq!(n.add_markers("e1", [0x20..0x22, 0x60..0x62], "again"), 1);
        assert_eq!(n.len(), 4);
        assert_eq!(n.clear_markers("e1"), 3);
        assert_eq!(n.all().len(), 1);
        assert_eq!(n.all()[0].kind, NoteKind::Note);
    }

    #[test]
    fn unknown_or_stray_entries_are_written_back_unchanged() {
        let good = serde_json::json!({"noteId": "a", "elementId": "e1", "offset": 16, "text": "hi"});
        let other_shape = serde_json::json!({"something": "else"});
        let past_end = serde_json::json!({"noteId": "b", "elementId": "e1", "offset": 4095, "length": 4, "text": "x"});
        let logical = serde_json::json!({"noteId": "c", "elementId": "e1", "space": "logical", "offset": 1, "text": "x"});
        let other_element = serde_json::json!({"noteId": "d", "elementId": "e9", "offset": 1, "text": "x"});
        let n = Notes::from_comments(vec![good, other_shape.clone(), past_end.clone(), logical.clone(), other_element.clone()], &len_of);
        assert_eq!(n.len(), 1);
        assert_eq!(n.others(), 4);
        let note = &n.all()[0];
        assert_eq!((note.length, note.kind, note.space.as_str()), (1, NoteKind::Note, FILE_SPACE), "defaults fill what is missing");
        let back = n.to_comments();
        assert_eq!(back.len(), 5);
        assert!(back.contains(&other_shape) && back.contains(&past_end) && back.contains(&logical) && back.contains(&other_element));
        let again = Notes::from_comments(back, &len_of);
        assert_eq!(again.all(), n.all());
    }

    #[test]
    fn a_bookmark_is_a_labelled_place_and_not_a_note() {
        let mut n = Notes::default();
        let note = n.add("e1", 0x40..0x41, "a note here", NoteKind::Note);
        let mark = n.add_bookmark("e1", 0x40, "  boost\nlimit ");
        n.add_bookmark("e1", 0x10, "");
        assert_eq!(n.bookmarks("e1").map(|b| (b.offset, b.text.as_str())).collect::<Vec<_>>(), [(0x10, ""), (0x40, "boost limit")]);
        // Everything that lists, finds or steps through notes leaves bookmarks out.
        assert_eq!(n.of_element("e1").map(|x| x.note_id.as_str()).collect::<Vec<_>>(), [note.as_str()]);
        assert_eq!(n.at("e1", 0x40).map(|x| x.note_id.as_str()), Some(note.as_str()));
        assert!(n.at("e1", 0x10).is_none() && n.prev("e1", 0x40).is_none() && n.next("e1", 0).is_some_and(|x| x.note_id == note));
        assert!(n.matching("e1", "boost").is_empty());
        assert!(n.rename_bookmark(&mark, "rail pressure") && !n.rename_bookmark(&note, "x"));
        assert_eq!(n.get(&note).unwrap().text, "a note here");
        // In the file it is a note with one more key, so an editor without bookmarks keeps it.
        let entries = n.to_comments();
        let stored = entries.iter().find(|v| v["noteId"] == mark.as_str()).unwrap();
        assert_eq!(
            (&stored["kind"], &stored["length"], &stored["text"], &stored[BOOKMARK_KEY]),
            (&"note".into(), &1.into(), &"rail pressure".into(), &true.into())
        );
        assert!(entries.iter().find(|v| v["noteId"] == note.as_str()).unwrap().get(BOOKMARK_KEY).is_none());
        let again = Notes::from_comments(entries, &len_of);
        assert_eq!(again.all(), n.all());
        assert_eq!(again.bookmarks("e1").count(), 2);
    }
}
