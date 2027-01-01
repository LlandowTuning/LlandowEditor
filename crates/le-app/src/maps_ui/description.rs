//! The map window's description strip: the map's description and comment
//! under the header, in a few wrapped lines, while its values are edited.
//!
//! It is one of the window's view switches, as the table and the graphs are:
//! the "i" in the header shows or hides it, and the next window opens as the
//! one last used was. A map that has neither text has no strip, whatever the
//! switch says.
//!
//! The texts are fields that cannot be typed in rather than labels. A part of
//! one can then be selected and copied with Ctrl+C while the table's own keys
//! are quiet, as they are in the entry line. They are changed where they
//! always were, in the map's properties, which "Edit…" opens.

use eframe::egui::{Align, Frame, Layout, Margin, RichText, ScrollArea, TextEdit, TextStyle};

use super::props::Tab;
use super::*;
use crate::theme::{chrome_scale, pal};

/// The lines of text the strip shows before it scrolls.
const LINES: f32 = 4.0;
/// The room a caption takes before its text, at the normal text size.
const CAPTION_W: f32 = 72.0;
/// About the height of a line of text and the width of a letter at the normal
/// text size, for [`room`].
const LINE_H: f32 = 18.0;
const LETTER_W: f32 = 6.5;

/// The room a caption takes at the user's text size.
fn caption_width() -> f32 {
    CAPTION_W * chrome_scale()
}

/// A window's description strip.
#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
pub(super) struct Strip {
    /// Switched off in this window.
    pub hidden: bool,
    /// "Edit…" was pressed where only a comment shows: the properties open on its tab.
    comment: bool,
}

/// The map's description and comment, as the strip shows them.
fn texts(map: &MapDef) -> (&str, &str) {
    (map.description.trim(), map.comment.trim())
}

/// The switch in the header: lit while the strip shows, greyed for a map that
/// has nothing to show. True when it was pressed.
pub(super) fn switch(ui: &mut Ui, map: &MapDef, win: &mut MapWindow) -> bool {
    let (description, comment) = texts(map);
    let any = !description.is_empty() || !comment.is_empty();
    let on = any && !win.description.hidden;
    let tip = if on { "Hide the description" } else { "Show the map's description and comment under the header" };
    let pressed = ui
        .add_enabled_ui(any, |ui| icons::text_toggle(ui, "i", "Description", tip, on))
        .inner
        .on_disabled_hover_text("This map has no description or comment. Properties is where one is written.")
        .clicked();
    if pressed {
        win.description.hidden = !win.description.hidden;
    }
    pressed
}

/// The strip under the header. True when it was pressed or has the keyboard.
pub(super) fn strip(ui: &mut Ui, map: &MapDef, win: &mut MapWindow, project: &Project) -> bool {
    let (description, comment) = texts(map);
    if win.description.hidden || (description.is_empty() && comment.is_empty()) {
        return false;
    }
    // A source map is changed through its own strip, into the user's map set.
    let editable = project.is_writable() && project.pack(&win.pack_id).is_some_and(|p| !p.is_source());
    let mut took = false;
    Frame::new().fill(ui.visuals().faint_bg_color).inner_margin(Margin::symmetric(10, 4)).show(ui, |ui| {
        ui.set_width(ui.available_width());
        let spacing = ui.spacing_mut();
        spacing.item_spacing = Vec2::new(6.0, 2.0);
        // A long text shows its scroll bar without the pointer over it, thin,
        // faint and beside the text: that there is more to read is then plain.
        spacing.scroll.dormant_handle_opacity = 0.5 * spacing.scroll.active_handle_opacity;
        spacing.scroll.floating_allocated_width = 6.0;
        ui.with_layout(Layout::right_to_left(Align::Min), |ui| {
            let tip = "Change the description or the comment in the map's properties";
            if editable && ui.small_button("Edit…").on_hover_text(tip).clicked() {
                win.requests.request(WindowRequest::Properties);
                win.description.comment = description.is_empty();
                took = true;
            }
            ui.with_layout(Layout::top_down(Align::Min), |ui| {
                // Whole lines, counting the gap between the two texts.
                let height = LINES * ui.text_style_height(&TextStyle::Body) + ui.spacing().item_spacing.y;
                let scroll = ScrollArea::vertical().id_salt(("map-description", win.serial)).max_height(height).auto_shrink([false, true]);
                scroll.show(ui, |ui| {
                    // A field is a button high at least, and a text of one
                    // line would then stand off the next. Lines of text here.
                    ui.spacing_mut().interact_size.y = 0.0;
                    for (caption, text) in [("Description", description), ("Comment", comment)] {
                        if !text.is_empty() {
                            took |= row(ui, egui::Id::unique(("map-description", win.serial, caption)), caption, text);
                        }
                    }
                });
            });
        });
    });
    took
}

/// One text behind its caption. True while it has the keyboard.
fn row(ui: &mut Ui, id: egui::Id, caption: &str, mut text: &str) -> bool {
    ui.horizontal_top(|ui| {
        let width = caption_width();
        let label = ui
            .allocate_ui_with_layout(Vec2::new(width, 0.0), Layout::top_down(Align::Min), |ui| {
                ui.set_min_width(width);
                // The small caption on the line of the larger text beside it.
                ui.add_space(2.0);
                ui.add(egui::Label::new(RichText::new(caption).small().color(pal().muted)).selectable(false))
            })
            .inner;
        // Given a `&str`, the field shows, selects and copies, and takes no typing.
        let field = TextEdit::multiline(&mut text)
            .id(id)
            .frame(Frame::NONE)
            .font(TextStyle::Body)
            .text_color(ui.visuals().text_color())
            .desired_rows(1)
            .desired_width(f32::INFINITY);
        let r = ui.add(field).labelled_by(label.id);
        r.has_focus() || r.gained_focus()
    })
    .inner
}

/// About the height the strip takes in a window `width` wide, by which a
/// window that opens with it is made taller. A guess from the lengths of the
/// texts, so that it costs nothing to ask every frame.
pub(super) fn room(map: &MapDef, win: &MapWindow, width: f32) -> f32 {
    let (description, comment) = texts(map);
    if win.description.hidden || (description.is_empty() && comment.is_empty()) {
        return 0.0;
    }
    let scale = chrome_scale();
    let letters = ((width - caption_width() - 80.0) / (LETTER_W * scale)).max(16.0);
    let lines = |text: &str| text.lines().map(|line| (line.chars().count() as f32 / letters).ceil().max(1.0)).sum::<f32>();
    (lines(description) + lines(comment)).min(LINES) * LINE_H * scale + 10.0
}

/// Carry out "Edit…" where only a comment shows: the properties just opened
/// for that window's map show their Comment tab.
pub(super) fn open_on_comment(windows: &mut [MapWindow], mut form: Option<&mut MapForm>) {
    for win in windows {
        if std::mem::take(&mut win.description.comment)
            && let Some(form) = form.as_deref_mut()
            && form.editing.as_deref() == Some(win.map_id.as_str())
            && form.pack.as_deref() == Some(win.pack_id.as_str())
        {
            form.tab = Tab::Comment;
        }
    }
}
