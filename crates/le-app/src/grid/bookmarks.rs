use super::*;

/// Bookmarks are violet: apart from notes (amber), markers (teal), changes and search hits.
pub(super) const BOOKMARK_COLOUR: Color32 = Color32::from_rgb(190, 80, 230);

/// A bookmark with a label, as the hex view draws it.
#[derive(Clone, Debug, PartialEq)]
pub struct BookmarkMark {
    pub at: usize,
    pub id: String,
    /// May be empty.
    pub label: String,
}

impl Marks {
    /// The shown element's labelled bookmarks, by address.
    pub fn bookmarks(&self) -> &[BookmarkMark] {
        &self.bookmarks
    }

    /// Replace the labelled bookmarks shown (sorted here).
    pub fn set_bookmarks(&mut self, mut bookmarks: Vec<BookmarkMark>) {
        bookmarks.sort_by_key(|b| b.at);
        self.bookmarks = bookmarks;
        self.notes_rev += 1;
    }
}

impl HexGrid {
    /// The bytes of the cursor's cell: where `Ctrl+F2` sets or clears a bookmark.
    pub fn bookmark_cell(&self) -> std::ops::Range<usize> {
        self.cursor..(self.cursor + self.view.mode.width()).min(self.image.len()).max(self.cursor + 1)
    }

    /// The labelled bookmarks on any of these bytes.
    pub fn bookmarks_in(&self, bytes: std::ops::Range<usize>) -> &[BookmarkMark] {
        let marks = &self.marks.bookmarks;
        let first = marks.partition_point(|b| b.at < bytes.start);
        let end = marks.partition_point(|b| b.at < bytes.end);
        &marks[first..end.max(first)]
    }

    /// Where every bookmark is, by address: the labelled ones and the
    /// numbered ones (`Ctrl+Shift+0`–`9`), with what to call each.
    pub fn bookmark_places(&self) -> Vec<(usize, String)> {
        let labelled = self.marks.bookmarks.iter().map(|b| (b.at, b.label.clone()));
        let numbered = self.bookmarks.iter().filter(|&(_, at)| at < self.image.len()).map(|(slot, at)| (at, format!("number {slot}")));
        let mut all: Vec<_> = labelled.chain(numbered).collect();
        all.sort_by_key(|&(at, _)| at);
        all
    }

    /// Jump to the next or previous bookmark.
    pub fn step_bookmark(&mut self, forward: bool) {
        let places = self.bookmark_places();
        let n = places.len();
        if n == 0 {
            self.note = Some("no bookmarks (Ctrl+F2 sets one at the cursor)".into());
            return;
        }
        // From the cursor cell's last byte, so a bookmark inside the cell is not found again.
        let cell = self.bookmark_cell();
        let i = if forward {
            let i = places.partition_point(|&(at, _)| at < cell.end);
            (i < n).then_some(i)
        } else {
            places.partition_point(|&(at, _)| at < cell.start).checked_sub(1)
        };
        match i {
            Some(i) => {
                let (at, label) = &places[i];
                self.jump(*at);
                let name = if label.is_empty() { String::new() } else { format!(": {label}") };
                self.note = Some(format!("bookmark {} of {n}{name}", i + 1));
            }
            None => self.note = Some(format!("no {} bookmark", if forward { "later" } else { "earlier" })),
        }
    }

    /// A bookmark's flag in the top right corner of its cell (a note's is in the top left).
    pub(super) fn paint_bookmark_cell(&self, painter: &eframe::egui::Painter, cell: Rect, off: usize) {
        if self.marks.bookmarks.is_empty() && self.bookmarks.iter().next().is_none() {
            return;
        }
        let bytes = off..off + self.view.mode.width();
        if self.bookmarks_in(bytes.clone()).is_empty() && !self.bookmarks.iter().any(|(_, at)| bytes.contains(&at)) {
            return;
        }
        let s = (cell.height() * 0.45).max(5.0);
        let corner = cell.right_top();
        painter.add(eframe::egui::Shape::convex_polygon(
            vec![corner - Vec2::new(s, 0.0), corner, corner + Vec2::new(0.0, s)],
            BOOKMARK_COLOUR,
            Stroke::NONE,
        ));
    }

    /// Bookmarks on the overview bar: a short bar each, just left of the note
    /// ticks and over what is drawn there. There are few of them, so none is cached.
    pub(super) fn paint_bookmark_ticks(&self, painter: &eframe::egui::Painter, track: Rect) {
        let len = self.image.len();
        if len == 0 || track.height() < 3.0 {
            return;
        }
        let labelled = self.marks.bookmarks.iter().map(|b| b.at);
        let mut drawn = None;
        for at in labelled.chain(self.bookmarks.iter().map(|(_, at)| at)).filter(|&at| at < len) {
            let y = track.top() + (at as f64 / len as f64 * track.height() as f64) as f32;
            let top = y.min(track.bottom() - 3.0).floor();
            // Bookmarks that share a row of pixels are drawn once.
            if drawn == Some(top as i64) {
                continue;
            }
            drawn = Some(top as i64);
            painter.rect_filled(
                Rect::from_min_max(Pos2::new(track.right() - 13.0, top), Pos2::new(track.right() - 8.0, top + 3.0)),
                0.0,
                BOOKMARK_COLOUR,
            );
        }
    }

    /// The hovered cell's bookmark label, when the cell shows nothing else on hover.
    pub(super) fn bookmark_tooltip(&self, response: &eframe::egui::Response, hovered: Option<usize>) {
        let Some(off) = hovered.filter(|&o| !self.image.is_changed(o, self.view.mode.width()) && self.note_at(o).is_none()) else { return };
        let Some(b) = self.bookmarks_in(off..off + self.view.mode.width()).first() else { return };
        let (at, label) = (b.at, b.label.clone());
        response.clone().on_hover_ui_at_pointer(|ui| {
            ui.label(format!("bookmark {at:08X}"));
            if !label.is_empty() {
                ui.label(label);
            }
            ui.weak("Ctrl+F2 clears it");
        });
    }
}
