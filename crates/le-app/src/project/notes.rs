//! Notes and markers (SPEC3 HEX-10/11/12): the note
//! editor (`Ctrl+Shift+N`, or the right-click menu) and the notes list
//! (`Ctrl+Shift+L`). Notes are saved in the project's `comments.json` at once;
//! the hex view draws them and ticks them on the overview bar, `Alt+Shift+↓/↑`
//! steps through them, and the go-to window finds them by text. Search hits
//! become markers from the find window. Bookmarks are kept with the notes:
//! see `bookmarks`.

use std::ops::Range;
use std::path::PathBuf;

use eframe::egui::{self, Key, RichText};
use le_core::notes::{Note, NoteKind, Notes};
use le_core::project::Project;
use le_ui::dialog;

use crate::chrome::icon;
use crate::grid::{BookmarkMark, HexGrid, MarkAsk, NoteMark};
use crate::kit;
use crate::theme::pal;

/// Bookmarks: setting, clearing and the list (`Ctrl+Shift+B`).
mod bookmarks;

/// At most this many markers are made from one search.
pub const MARKER_LIMIT: usize = 10_000;

/// The note being written or changed.
struct Editor {
    /// `None`: a new note.
    id: Option<String>,
    range: Range<usize>,
    text: String,
    kind: NoteKind,
    focus: bool,
    failure: Option<SaveFailure>,
}

enum Target {
    Existing(String),
    New(Range<usize>),
}

struct SaveFailure {
    message: String,
    deleting: bool,
}

#[derive(Default)]
pub struct NotesUi {
    notes: Notes,
    /// The element the hex view shows (the project's first).
    element: String,
    /// The project the notes were read from (`Some(None)`: no project); `None` before the first read.
    loaded_for: Option<Option<PathBuf>>,
    loaded_digest: Option<String>,
    load_failed: bool,
    /// The notes revision last handed to the hex view.
    synced: Option<u64>,
    editor: Option<Editor>,
    switch_to: Option<Target>,
    pub list_open: bool,
    pub bookmarks_open: bool,
    /// The label typed in the bookmarks list for a new bookmark.
    bookmark_label: String,
    renaming: Option<bookmarks::Rename>,
    filter: String,
    show_markers: bool,
    /// Why the last save or load failed.
    pub problem: Option<String>,
}

impl NotesUi {
    /// Forget the notes: another project (or none) is open.
    pub fn reset(&mut self) {
        *self = NotesUi { list_open: self.list_open, bookmarks_open: self.bookmarks_open, show_markers: true, ..NotesUi::default() };
    }

    /// Read the project's notes if they are not read yet.
    fn load(&mut self, project: Option<&mut Project>) {
        let root = project.as_ref().map(|p| p.root().to_path_buf());
        let same = self.loaded_for.as_ref() == Some(&root);
        if same && self.loaded_digest.as_deref() == project.as_deref().and_then(Project::note_entries_fingerprint) {
            return;
        }
        if !same {
            self.reset();
            self.loaded_for = Some(root);
        }
        if let Some(p) = project {
            self.element = p.active_element().element_id.clone();
            match Notes::load(p) {
                Ok(n) => {
                    // Preserve an in-progress edit. If its source changed, only
                    // allow creation of a separate note, never a stale overwrite.
                    if let Some(ed) = &mut self.editor
                        && let Some(id) = &ed.id
                        && self.notes.get(id) != n.get(id)
                    {
                        ed.id = None;
                        ed.failure = Some(SaveFailure {
                            message: "Another editor changed this note. Retry to save your text as a new note, or cancel.".into(),
                            deleting: false,
                        });
                    }
                    self.load_failed = false;
                    self.synced = None;
                    self.notes = n;
                }
                Err(e) => {
                    self.load_failed = true;
                    self.problem = Some(format!("Notes could not be read. {e}"));
                }
            }
            self.loaded_digest = p.note_entries_fingerprint().map(str::to_owned);
        }
    }

    /// Publish the edited notes to the grid only after the file was replaced.
    /// A refused save leaves the previous notes ready for a retry.
    fn commit(&mut self, next: Notes, project: Option<&mut Project>) -> bool {
        if self.load_failed {
            return false;
        }
        if let Some(p) = project {
            if self.loaded_digest.as_deref() != p.note_entries_fingerprint() {
                self.problem = Some("The notes changed in another editor. Review them and try again.".into());
                return false;
            }
            if let Err(e) = next.save(p) {
                self.problem = Some(format!("Notes not saved. {e}"));
                return false;
            }
            self.loaded_digest = p.note_entries_fingerprint().map(str::to_owned);
            self.problem = None;
        } else {
            self.problem = Some("Notes are kept only while this file is open.".into());
        }
        self.notes = next;
        true
    }

    pub(crate) fn has_pending_changes(&self) -> bool {
        self.editor.as_ref().is_some_and(|ed| match &ed.id {
            Some(id) => self.notes.get(id).is_none_or(|n| n.text != ed.text || n.kind != ed.kind),
            None => !ed.text.trim().is_empty() || ed.kind != NoteKind::Note,
        })
    }

    pub(crate) fn has_failed_draft(&self) -> bool {
        self.editor.as_ref().is_some_and(|ed| ed.failure.is_some())
    }

    /// Hand the notes to the hex view when they changed.
    fn sync(&mut self, grid: &mut HexGrid) {
        if self.synced == Some(self.notes.revision()) {
            return;
        }
        let marks = self
            .notes
            .of_element(&self.element)
            .map(|n| NoteMark { range: n.range(), id: n.note_id.clone(), title: n.title().to_string(), marker: n.kind == NoteKind::Marker })
            .collect();
        grid.marks.set_notes(marks);
        let bookmarks = self.notes.bookmarks(&self.element);
        grid.marks.set_bookmarks(
            bookmarks.map(|b| BookmarkMark { at: b.offset as usize, id: b.note_id.clone(), label: b.text.clone() }).collect(),
        );
        self.synced = Some(self.notes.revision());
    }

    /// The shown element's notes that touch any of `ranges` (none: all of them).
    pub fn touching(&self, ranges: &[Range<usize>]) -> Vec<Note> {
        self.notes
            .of_element(&self.element)
            .filter(|n| ranges.is_empty() || ranges.iter().any(|r| n.range().start < r.end && r.start < n.range().end))
            .cloned()
            .collect()
    }

    /// Add copies of another file's notes, skipping any already here with the
    /// same place and text. Returns how many were added.
    pub fn add_copies(&mut self, items: Vec<(Range<usize>, String, NoteKind)>, project: Option<&mut Project>) -> usize {
        let mut next = self.notes.clone();
        let mut added = 0;
        for (range, text, kind) in items {
            if next.of_element(&self.element).any(|n| n.range() == range && n.text == text) {
                continue;
            }
            next.add(&self.element, range, &text, kind);
            added += 1;
        }
        if added > 0 && !self.commit(next, project) {
            return 0;
        }
        added
    }

    /// Open the editor on the note at `range`'s start, or on a new one.
    pub fn edit_at(&mut self, range: Range<usize>) {
        let target = self.notes.at(&self.element, range.start).map_or_else(|| Target::New(range), |n| Target::Existing(n.note_id.clone()));
        self.request_edit(target);
    }

    fn request_edit(&mut self, target: Target) {
        let dirty = self.has_failed_draft() || self.has_pending_changes();
        if let Some(ed) = &mut self.editor {
            let same = match &target {
                Target::Existing(id) => ed.id.as_ref() == Some(id),
                Target::New(range) => ed.id.is_none() && ed.range == *range,
            };
            if same || dirty {
                ed.focus = true;
                self.switch_to = (!same).then_some(target);
                return;
            }
        }
        self.open_target(target);
    }

    fn open_target(&mut self, target: Target) {
        // Resolve the ID again after a delayed switch. An external edit may
        // have moved or removed the selected note while the draft was open.
        self.switch_to = None;
        self.editor = Some(match target {
            Target::Existing(id) => {
                let Some(n) = self.notes.get(&id) else {
                    self.problem = Some("The selected note is no longer available.".into());
                    return;
                };
                Editor { id: Some(id), range: n.range(), text: n.text.clone(), kind: n.kind, focus: true, failure: None }
            }
            Target::New(range) => Editor { id: None, range, text: String::new(), kind: NoteKind::Note, focus: true, failure: None },
        });
    }

    /// Turn search hits into markers.
    pub fn add_markers(&mut self, ranges: Vec<Range<usize>>, text: &str, grid: &mut HexGrid, project: Option<&mut Project>) {
        let total = ranges.len();
        // Avoid replicating a long search term thousands of times before the
        // final, exact byte check in the project writer.
        if text.len().saturating_mul(total.min(MARKER_LIMIT)) as u64 > le_core::limits::MAX_PROJECT_JSON_BYTES {
            self.problem = Some("Markers not saved. Shorten the search text or limit the search range.".into());
            grid.note.clone_from(&self.problem);
            return;
        }
        let mut next = self.notes.clone();
        let added = next.add_markers(&self.element, ranges.into_iter().take(MARKER_LIMIT), text);
        if added > 0 && !self.commit(next, project) {
            grid.note.clone_from(&self.problem);
            return;
        }
        let mut note = format!("{added} marker{} set", if added == 1 { "" } else { "s" });
        if total > MARKER_LIMIT {
            note.push_str(&format!(" (the first {MARKER_LIMIT} of {total} hits)"));
        } else if added < total {
            note.push_str(&format!("; {} were already marked", total - added));
        }
        grid.note = Some(note);
    }

    /// The editor and list windows. `markers` are search hits to mark (from the find window).
    pub fn show(
        &mut self,
        ctx: &egui::Context,
        grid: &mut HexGrid,
        mut project: Option<&mut Project>,
        markers: Option<(Vec<Range<usize>>, String)>,
    ) {
        self.load(project.as_deref_mut());
        let read_only = self.load_failed || project.as_ref().is_some_and(|p| !p.is_writable());
        match grid.marks.ask.take() {
            Some(MarkAsk::Note(range)) => self.edit_at(range),
            Some(MarkAsk::NotesList) => self.list_open = !self.list_open,
            Some(MarkAsk::Bookmark(cell)) => self.toggle_bookmark(cell, read_only, grid, project.as_deref_mut()),
            Some(MarkAsk::BookmarksList) => self.bookmarks_open = !self.bookmarks_open,
            None => {}
        }
        if let Some((ranges, text)) = markers {
            self.add_markers(ranges, &text, grid, project.as_deref_mut());
        }
        self.editor_window(ctx, grid, read_only, project.as_deref_mut());
        self.bookmarks_window(ctx, grid, read_only, project.as_deref_mut());
        self.list_window(ctx, grid, read_only, project);
        self.sync(grid);
    }

    fn editor_window(&mut self, ctx: &egui::Context, grid: &mut HexGrid, read_only: bool, project: Option<&mut Project>) {
        let Some(ed) = &mut self.editor else { return };
        let raise = ed.focus;
        let mut open = true;
        let (mut save, mut delete, mut cancel, mut discard) = (false, false, false, false);
        let switching = self.switch_to.is_some();
        let title = if ed.id.is_some() { "Edit note" } else { "New note" };
        let window = dialog::window(ctx, title)
            .id(egui::Id::unique("Note"))
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .default_width(440.0)
            .show(ctx, |ui| {
                let r = &ed.range;
                ui.horizontal_wrapped(|ui| {
                    ui.monospace(format!("{:08X}–{:08X}", r.start, r.end - 1));
                    ui.weak(format!("{} byte{}", r.len(), if r.len() == 1 { "" } else { "s" }));
                });
                let l = ui.label("Text");
                let field = egui::ScrollArea::vertical()
                    .id_salt("note-text")
                    .max_height((ctx.content_rect().height() - 280.0).clamp(70.0, 240.0))
                    .auto_shrink([false, true])
                    .show(ui, |ui| {
                        ui.add(
                            egui::TextEdit::multiline(&mut ed.text)
                                .desired_rows(4)
                                .desired_width(f32::INFINITY)
                                .hint_text("Describe this range"),
                        )
                        .labelled_by(l.id)
                    })
                    .inner;
                if ed.focus {
                    field.request_focus();
                    ed.focus = false;
                }
                ui.horizontal(|ui| {
                    ui.radio_value(&mut ed.kind, NoteKind::Note, "Note");
                    ui.radio_value(&mut ed.kind, NoteKind::Marker, "Marker")
                        .on_hover_text("Markers are cleared together from the notes list");
                });
                if self.load_failed {
                    kit::notice(ui, icon::WARNING, ui.visuals().error_fg_color, "Reopen this project to retry loading its notes.");
                } else if read_only {
                    kit::notice(ui, icon::INFO, pal().warning(), "This project is read-only. You can’t save notes.");
                }
                if let Some(failure) = &ed.failure {
                    kit::notice(ui, icon::WARNING, ui.visuals().error_fg_color, &failure.message);
                }
                if switching {
                    ui.label("Save changes before opening the other note?");
                }
                dialog::actions(ui, |ui| {
                    cancel = dialog::secondary(ui, "Cancel", true).clicked();
                    let ctrl_enter = field.has_focus() && ui.input(|i| i.modifiers.command && i.key_pressed(Key::Enter));
                    let caption = if ed.failure.as_ref().is_some_and(|f| !f.deleting) { "Retry" } else { "Save" };
                    save = dialog::primary(ui, caption, !read_only).on_hover_text("Ctrl+Enter").clicked() || (ctrl_enter && !read_only);
                    if switching {
                        discard = dialog::danger(ui, "Discard", true).clicked();
                    } else if ed.id.is_some() {
                        let caption = if ed.failure.as_ref().is_some_and(|f| f.deleting) { "Retry delete" } else { "Delete" };
                        delete = dialog::danger(ui, caption, !read_only).clicked();
                    }
                });
            });
        if raise && let Some(window) = window {
            ctx.move_to_top(window.response.layer_id);
        }
        let escape = ctx.input(|i| i.key_pressed(Key::Escape));
        if !save && !delete {
            if discard && let Some(target) = self.switch_to.take() {
                self.open_target(target);
            } else if !open || cancel || escape {
                if self.switch_to.take().is_some() {
                    ed.focus = true;
                } else {
                    self.editor = None;
                }
            }
            return;
        }
        let mut ed = self.editor.take().expect("checked");
        let mut next = self.notes.clone();
        let changed = match &ed.id {
            Some(id) if delete => next.remove(id).is_some(),
            Some(id) => next.update(id, &ed.text, ed.kind),
            None => {
                next.add(&self.element, ed.range.clone(), &ed.text, ed.kind);
                true
            }
        };
        if !changed {
            self.problem = Some("This note was removed. Cancel to discard the draft.".into());
        }
        if !changed || !self.commit(next, project) {
            grid.note.clone_from(&self.problem);
            ed.failure = Some(SaveFailure { message: self.problem.clone().unwrap_or_default(), deleting: delete });
            self.editor = Some(ed);
        } else if delete {
            grid.note = Some(format!("note at {:08X} deleted", ed.range.start));
        } else {
            grid.note = self.problem.clone().or_else(|| Some(format!("note saved at {:08X}", ed.range.start)));
            if let Some(target) = self.switch_to.take() {
                self.open_target(target);
            }
        }
    }

    /// The list of notes: filter, jump, edit, delete, clear markers.
    fn list_window(&mut self, ctx: &egui::Context, grid: &mut HexGrid, read_only: bool, project: Option<&mut Project>) {
        if !self.list_open {
            return;
        }
        let mut open = true;
        let mut jump = None;
        let mut edit = None;
        let mut add = false;
        let mut delete = None;
        let mut clear_markers = false;
        let element = self.element.clone();
        dialog::window(ctx, "Notes").open(&mut open).default_width(460.0).show(ctx, |ui| {
            ui.horizontal_wrapped(|ui| {
                let l = ui.label("Find");
                let width = (ui.available_size_before_wrap().x - 100.0).max(110.0);
                ui.add(egui::TextEdit::singleline(&mut self.filter).hint_text("Search notes").desired_width(width)).labelled_by(l.id);
                ui.checkbox(&mut self.show_markers, "markers");
            });
            let words = self.filter.clone();
            let shown: Vec<_> = self
                .notes
                .matching(&element, &words)
                .into_iter()
                .filter(|n| self.show_markers || n.kind == NoteKind::Note)
                .cloned()
                .collect();
            let here = grid.note_at(grid.cursor).map(|n| n.id.clone());
            ui.label(
                RichText::new(format!("{} of {} · Alt+Shift+↓/↑ steps through them", shown.len(), self.notes.of_element(&element).count()))
                    .weak(),
            );
            ui.separator();
            if shown.is_empty() {
                ui.weak(if words.is_empty() {
                    "No notes to show. Add one at the cursor or include markers."
                } else {
                    "No matching notes. Try a shorter search or include markers."
                });
            }
            let row_h = (ui.text_style_height(&egui::TextStyle::Monospace) + 8.0).max(28.0);
            let height = (ui.available_height() - 65.0).max(row_h);
            egui::ScrollArea::vertical().max_height(height).auto_shrink([false, true]).show_rows(ui, row_h, shown.len(), |ui, rows| {
                for n in &shown[rows] {
                    let size = egui::vec2(ui.available_width(), row_h);
                    ui.allocate_ui_with_layout(size, egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if kit::icon_button(ui, icon::DELETE, "Delete note", !read_only, true).on_hover_text("Delete").clicked() {
                            delete = Some(n.note_id.clone());
                        }
                        if kit::icon_button(ui, icon::EDIT, "Edit note", true, false).on_hover_text("Edit").clicked() {
                            edit = Some(n.note_id.clone());
                        }
                        let tag = if n.kind == NoteKind::Marker { "M" } else { "N" };
                        let text = format!("{tag} {:08X}  {}", n.offset, n.title());
                        ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                            let selected = here.as_deref() == Some(n.note_id.as_str());
                            let link = egui::Button::selectable(selected, RichText::new(text).monospace()).truncate();
                            if ui.add(link).on_hover_text(&n.text).clicked() {
                                jump = Some(n.offset as usize);
                            }
                        });
                    });
                }
            });
            dialog::actions(ui, |ui| {
                let markers = self.notes.of_element(&element).filter(|n| n.kind == NoteKind::Marker).count();
                clear_markers = dialog::danger(ui, &format!("Clear {markers} markers"), markers > 0 && !read_only).clicked();
                if dialog::primary(ui, "Add at the cursor", true).on_hover_text("Ctrl+Shift+N").clicked() {
                    add = true;
                }
            });
            if let Some(p) = &self.problem {
                ui.colored_label(ui.visuals().warn_fg_color, p);
            }
        });
        self.list_open = open;
        if let Some(at) = jump {
            grid.jump(at);
        }
        if let Some(id) = edit {
            self.request_edit(Target::Existing(id));
        } else if add {
            self.edit_at(grid.note_range());
        }
        if delete.is_none() && !clear_markers {
            return;
        }
        let mut next = self.notes.clone();
        if let Some(id) = delete {
            next.remove(&id);
        }
        let n = if clear_markers { next.clear_markers(&element) } else { 0 };
        if !self.commit(next, project) {
            grid.note.clone_from(&self.problem);
        } else if clear_markers {
            grid.note = Some(format!("{n} markers cleared"));
        }
    }
}

#[cfg(test)]
mod tests;
