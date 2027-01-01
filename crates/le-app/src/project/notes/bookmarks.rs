//! Bookmarks: places in the hex view to come back to, each with a short
//! label. `Ctrl+F2` sets or clears one at the cursor, `Alt+PageDown` and
//! `Alt+PageUp` step through them and `Ctrl+Shift+B` lists them. They are kept
//! with the notes (`le_core::notes`), so a project saves them at once; for a
//! file opened without a project they last while it is open. The numbered
//! bookmarks (`Ctrl+Shift+0`–`9`) are in the list too: they have a digit and
//! no label.

use super::*;

/// A label is short: it has one line in the list and on the status bar.
const LABEL_CHARS: usize = 60;

/// The bookmark whose label is being typed in the list.
pub(super) struct Rename {
    id: String,
    text: String,
    focus: bool,
}

/// A line of the list.
enum Row {
    Labelled { id: String, at: usize, label: String },
    Numbered { slot: u8, at: usize },
}

impl Row {
    fn at(&self) -> usize {
        match self {
            Row::Labelled { at, .. } | Row::Numbered { at, .. } => *at,
        }
    }
}

impl NotesUi {
    /// Set a bookmark on the first byte of `cell`, or clear the ones on its bytes.
    pub(super) fn toggle_bookmark(&mut self, cell: Range<usize>, read_only: bool, grid: &mut HexGrid, project: Option<&mut Project>) {
        if read_only {
            grid.note = Some("This project is read-only. You can’t save bookmarks in it.".into());
            return;
        }
        let here: Vec<String> =
            self.notes.bookmarks(&self.element).filter(|b| cell.contains(&(b.offset as usize))).map(|b| b.note_id.clone()).collect();
        let mut next = self.notes.clone();
        if here.is_empty() {
            next.add_bookmark(&self.element, cell.start, "");
        }
        for id in &here {
            next.remove(id);
        }
        let in_memory = project.is_none();
        if !self.commit(next, project) {
            grid.note.clone_from(&self.problem);
            return;
        }
        grid.note = Some(if !here.is_empty() {
            format!("bookmark at {:08X} cleared", cell.start)
        } else if in_memory {
            format!("bookmark set at {:08X}, until this file is closed", cell.start)
        } else {
            format!("bookmark set at {:08X}  (Ctrl+Shift+B names it)", cell.start)
        });
    }

    /// The list of bookmarks: jump, rename, delete, and add one at the cursor with a label.
    pub(super) fn bookmarks_window(&mut self, ctx: &egui::Context, grid: &mut HexGrid, read_only: bool, project: Option<&mut Project>) {
        if !self.bookmarks_open {
            return;
        }
        let labelled = self.notes.bookmarks(&self.element);
        let mut rows: Vec<Row> =
            labelled.map(|b| Row::Labelled { id: b.note_id.clone(), at: b.offset as usize, label: b.text.clone() }).collect();
        rows.extend(grid.bookmarks.iter().map(|(slot, at)| Row::Numbered { slot, at }));
        rows.sort_by_key(Row::at);
        let cell = grid.bookmark_cell();
        let in_memory = project.is_none();
        let mut open = true;
        let (mut jump, mut delete, mut clear_slot, mut add) = (None, None, None, false);
        let (mut start_rename, mut renamed) = (None, None);
        dialog::window(ctx, "Bookmarks").open(&mut open).default_width(440.0).show(ctx, |ui| {
            let count = format!("{} bookmark{}", rows.len(), if rows.len() == 1 { "" } else { "s" });
            ui.label(RichText::new(format!("{count} · Ctrl+F2 sets or clears one at the cursor · Alt+PageDown/PageUp steps")).weak());
            ui.separator();
            if rows.is_empty() {
                ui.weak("No bookmarks yet. Add one at the cursor.");
            }
            let row_h = (ui.text_style_height(&egui::TextStyle::Monospace) + 8.0).max(28.0);
            let height = (ui.available_height() - 65.0).max(row_h);
            egui::ScrollArea::vertical().max_height(height).auto_shrink([false, true]).show_rows(ui, row_h, rows.len(), |ui, shown| {
                for row in &rows[shown] {
                    let size = egui::vec2(ui.available_width(), row_h);
                    ui.allocate_ui_with_layout(size, egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let (at, text) = match row {
                            Row::Labelled { id, at, label } => {
                                if kit::icon_button(ui, icon::DELETE, "Delete bookmark", !read_only, true).on_hover_text("Delete").clicked()
                                {
                                    delete = Some(id.clone());
                                }
                                if kit::icon_button(ui, icon::EDIT, "Rename bookmark", !read_only, false).on_hover_text("Rename").clicked()
                                {
                                    start_rename = Some(Rename { id: id.clone(), text: label.clone(), focus: true });
                                }
                                if let Some(r) = self.renaming.as_mut().filter(|r| r.id == *id) {
                                    ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                                        ui.monospace(format!("{at:08X}"));
                                        let field = ui.add(
                                            egui::TextEdit::singleline(&mut r.text)
                                                .char_limit(LABEL_CHARS)
                                                .desired_width(f32::INFINITY)
                                                .hint_text("Label"),
                                        );
                                        field.widget_info(|| egui::WidgetInfo::labeled(egui::Role::TextInput, true, "Bookmark label"));
                                        if std::mem::take(&mut r.focus) {
                                            field.request_focus();
                                        } else if field.lost_focus() {
                                            // Enter or a click elsewhere keeps the text; Esc drops it.
                                            renamed = Some(!ui.input(|i| i.key_pressed(Key::Escape)));
                                        }
                                    });
                                    return;
                                }
                                (*at, format!("{at:08X}  {}", if label.is_empty() { "(no label)" } else { label.as_str() }))
                            }
                            Row::Numbered { slot, at } => {
                                if kit::icon_button(ui, icon::DELETE, "Clear numbered bookmark", true, true)
                                    .on_hover_text("Clear")
                                    .clicked()
                                {
                                    clear_slot = Some((*slot, *at));
                                }
                                (*at, format!("{at:08X}  number {slot}  (Ctrl+{slot} goes to it)"))
                            }
                        };
                        ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                            let link = egui::Button::selectable(cell.contains(&at), RichText::new(text).monospace()).truncate();
                            if ui.add(link).clicked() {
                                jump = Some(at);
                            }
                        });
                    });
                }
            });
            dialog::actions(ui, |ui| {
                let tip = format!("A bookmark at {:08X} with this label", cell.start);
                add = dialog::primary(ui, "Add at the cursor", !read_only).on_hover_text(tip).clicked();
                let field = ui.add_enabled(
                    !read_only,
                    egui::TextEdit::singleline(&mut self.bookmark_label)
                        .char_limit(LABEL_CHARS)
                        .desired_width(ui.available_width())
                        .hint_text("Label (optional)"),
                );
                field.widget_info(|| egui::WidgetInfo::labeled(egui::Role::TextInput, !read_only, "Label for a new bookmark"));
                add |= field.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
            });
            if read_only {
                kit::notice(ui, icon::INFO, pal().warning(), "This project is read-only. You can’t save bookmarks in it.");
            } else if in_memory {
                ui.weak("This file has no project: bookmarks are kept until it is closed.");
            } else if let Some(p) = &self.problem {
                ui.colored_label(ui.visuals().warn_fg_color, p);
            }
        });
        self.bookmarks_open = open;
        if !open {
            self.renaming = None;
        }
        if let Some(at) = jump {
            grid.jump(at);
        }
        if let Some((slot, at)) = clear_slot {
            // The slot holds this address, so setting it again clears it.
            grid.bookmarks.toggle(slot, at);
            grid.note = Some(format!("bookmark {slot} cleared"));
        }
        let mut next = self.notes.clone();
        let mut done = None;
        if let Some(keep) = renamed
            && let Some(r) = self.renaming.take()
            && keep
            && next.rename_bookmark(&r.id, &r.text)
        {
            done = Some("bookmark renamed".to_string());
        }
        if start_rename.is_some() {
            self.renaming = start_rename;
        }
        if let Some(b) = delete.and_then(|id| next.remove(&id)) {
            done = Some(format!("bookmark at {:08X} deleted", b.offset));
        }
        if add && !read_only {
            let label = std::mem::take(&mut self.bookmark_label);
            let here = next.bookmarks(&self.element).find(|b| cell.contains(&(b.offset as usize))).map(|b| b.note_id.clone());
            done = Some(format!("bookmark set at {:08X}", cell.start));
            match here {
                // One is here already: a label typed is for it.
                Some(id) if !label.trim().is_empty() => _ = next.rename_bookmark(&id, &label),
                Some(_) => grid.note = Some(format!("there is a bookmark at {:08X} already", cell.start)),
                None => _ = next.add_bookmark(&self.element, cell.start, &label),
            }
        }
        if next.revision() == self.notes.revision() {
            return;
        }
        if self.commit(next, project) {
            grid.note = done;
        } else {
            grid.note.clone_from(&self.problem);
        }
    }
}

#[cfg(test)]
mod tests;
