use super::*;

impl HexGrid {
    /// The note or marker covering `offset` (the shortest, if several do).
    pub fn note_at(&self, offset: usize) -> Option<&NoteMark> {
        let notes = &self.marks.notes;
        let i = notes.partition_point(|n| n.range.start <= offset);
        notes[..i].iter().rev().take(64).filter(|n| n.range.contains(&offset)).min_by_key(|n| n.range.len())
    }

    /// The bytes a new note covers: the selection's span, or the cursor cell.
    pub fn note_range(&self) -> std::ops::Range<usize> {
        let (lo, hi) = self.selection();
        lo..(hi + 1).min(self.image.len()).max(lo + 1)
    }

    /// Jump to the next or previous note or marker.
    pub fn step_note(&mut self, forward: bool) {
        let notes = &self.marks.notes;
        let n = notes.len();
        if n == 0 {
            self.note = Some("no notes (Ctrl+Shift+N adds one)".into());
            return;
        }
        let i = if forward {
            let i = notes.partition_point(|m| m.range.start <= self.cursor);
            (i < n).then_some(i)
        } else {
            notes.partition_point(|m| m.range.start < self.cursor).checked_sub(1)
        };
        match i {
            Some(i) => {
                let (start, title) = (notes[i].range.start, notes[i].title.clone());
                self.jump(start);
                self.note = Some(format!("note {} of {n}: {title}", i + 1));
            }
            None => self.note = Some(format!("no {} note", if forward { "later" } else { "earlier" })),
        }
    }

    /// What the right-click menu offers for notes, pointers and the clipboard.
    pub(super) fn mark_menu_state(&self, at: usize) -> (Option<String>, bool, bool, bool) {
        let bookmarked = !self.bookmarks_in(at..at + self.view.mode.width()).is_empty();
        (self.note_at(at).map(|n| n.title.clone()), self.marks.logical, !self.marks.addresses.is_identity(), bookmarked)
    }

    pub(super) fn run_mark_menu(&mut self, cmd: MarkMenu, ctx: &eframe::egui::Context) {
        match cmd {
            MarkMenu::Note => self.marks.ask = Some(MarkAsk::Note(self.note_range())),
            MarkMenu::Bookmark => self.marks.ask = Some(MarkAsk::Bookmark(self.bookmark_cell())),
            MarkMenu::Follow => self.follow_pointer(),
            MarkMenu::Logical => self.set_logical(!self.marks.logical),
            MarkMenu::Copy(f) => self.copy_to_clipboard(ctx, f),
        }
    }
}

/// Note colours: hand-written notes amber, markers (from search results) teal.
pub(super) const NOTE_COLOUR: Color32 = Color32::from_rgb(235, 160, 20);

pub(super) const MARKER_COLOUR: Color32 = Color32::from_rgb(30, 160, 200);

/// A note or marker as the hex view draws it.
#[derive(Clone, Debug, PartialEq)]
pub struct NoteMark {
    pub range: std::ops::Range<usize>,
    pub id: String,
    /// The first line of its text.
    pub title: String,
    pub marker: bool,
}

/// What the grid asks of the notes window.
#[derive(Clone, Debug, PartialEq)]
pub enum MarkAsk {
    /// Add a note over these bytes, or edit the note there.
    Note(std::ops::Range<usize>),
    /// Show or hide the notes list.
    NotesList,
    /// Set a bookmark on the first of these bytes, or clear the ones on them.
    Bookmark(std::ops::Range<usize>),
    /// Show or hide the bookmarks list.
    BookmarksList,
}

/// The grid's notes, address map and clipboard state.
#[derive(Default)]
pub struct Marks {
    /// The shown element's notes and markers, sorted by start.
    pub(super) notes: Vec<NoteMark>,
    pub(super) notes_rev: u64,
    /// The shown element's bookmarks with a label, sorted by address.
    pub(super) bookmarks: Vec<super::bookmarks::BookmarkMark>,
    /// The element's regions, for logical addresses and pointers.
    pub addresses: AddressMap,
    /// The address column (and go to) use logical addresses.
    pub logical: bool,
    pub paste: Option<PastePlan>,
    /// For the notes window to act on.
    pub ask: Option<MarkAsk>,
    /// Overview ticks for maps and notes per pixel row, and what they were made for.
    pub(super) ticks: Option<((usize, usize, u64), Vec<bool>, Vec<bool>)>,
    /// The last text copied, for tests (the clipboard is the platform's).
    #[cfg(test)]
    pub(super) copied: Option<String>,
}

/// What the right-click menu asks for.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum MarkMenu {
    Note,
    Bookmark,
    Follow,
    Logical,
    Copy(ClipFormat),
}

impl Marks {
    #[cfg_attr(not(test), allow(dead_code))]
    pub fn notes(&self) -> &[NoteMark] {
        &self.notes
    }

    /// Replace the notes shown (sorted here).
    pub fn set_notes(&mut self, mut notes: Vec<NoteMark>) {
        notes.sort_by_key(|n| (n.range.start, n.range.end));
        self.notes = notes;
        self.notes_rev += 1;
    }
}

/// The right-click menu's part for notes, pointers, addresses and copying.
pub(super) fn mark_menu(ui: &mut Ui, (note, logical, has_logical, bookmarked): &(Option<String>, bool, bool, bool)) -> Option<MarkMenu> {
    let mut out = None;
    let text = match note {
        Some(t) => format!("Edit note \"{}\"…  (Ctrl+Shift+N)", t.chars().take(30).collect::<String>()),
        None => "Add note…  (Ctrl+Shift+N)".into(),
    };
    if ui.button(text).clicked() {
        out = Some(MarkMenu::Note);
    }
    if ui.button(if *bookmarked { "Clear bookmark  (Ctrl+F2)" } else { "Set bookmark  (Ctrl+F2)" }).clicked() {
        out = Some(MarkMenu::Bookmark);
    }
    if ui
        .button("Follow pointer  (F12)")
        .on_hover_text("Take this cell as an address (16 or 32-bit) and go there; Alt+← comes back")
        .clicked()
    {
        out = Some(MarkMenu::Follow);
    }
    ui.menu_button("Copy as", |ui| {
        for (f, keys) in [(ClipFormat::Tsv, "Ctrl+C"), (ClipFormat::CArray, "Ctrl+Alt+C"), (ClipFormat::Hex, "Ctrl+Shift+C")] {
            if ui.button(format!("{}  ({keys})", f.label())).clicked() {
                out = Some(MarkMenu::Copy(f));
            }
        }
    });
    let shown = if *logical { "Show file offsets  (Ctrl+Shift+A)" } else { "Show logical addresses  (Ctrl+Shift+A)" };
    if ui
        .add_enabled(*has_logical || *logical, eframe::egui::Button::new(shown))
        .on_disabled_hover_text("This element's logical addresses are its file offsets")
        .clicked()
    {
        out = Some(MarkMenu::Logical);
    }
    out
}
