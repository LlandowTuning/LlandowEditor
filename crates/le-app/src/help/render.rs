//! Draws a help page with egui.

use eframe::egui::{self, RichText};
use le_ui::dialog;

use super::markup::{Block, Inline};
use crate::keymap::{self, Action, Keymap};
use crate::theme::pal;

/// How the words of a line are set.
#[derive(Clone, Copy, PartialEq)]
enum Look {
    Body,
    /// A heading or a table's heading row, at this many points over the body size.
    Strong(f32),
}

/// Draw a page's blocks. `mark` is the block a search hit led to, and
/// `bring` says to scroll to it now. Returns the target of a link to another
/// page, when one was clicked.
pub(crate) fn page<'a>(ui: &mut egui::Ui, blocks: &'a [Block], keys: &Keymap, mark: Option<usize>, bring: bool) -> Option<&'a str> {
    let mut clicked = None;
    ui.spacing_mut().item_spacing.y = 8.0;
    for (index, block) in blocks.iter().enumerate() {
        if matches!(block, Block::Heading { level: 2 | 3, .. }) {
            ui.add_space(6.0);
        }
        let drawn = ui.scope(|ui| draw(ui, index, block, keys, &mut clicked)).response.rect;
        if mark == Some(index) {
            // A bar beside what a search hit led to.
            let bar = egui::Rect::from_min_max(drawn.left_top() - egui::vec2(9.0, 0.0), drawn.left_bottom() - egui::vec2(6.0, 0.0));
            ui.painter().rect_filled(bar, 1.0, pal().accent);
            if bring {
                ui.scroll_to_rect(drawn, Some(egui::Align::TOP));
            }
        }
    }
    clicked
}

fn draw<'a>(ui: &mut egui::Ui, index: usize, block: &'a Block, keys: &Keymap, clicked: &mut Option<&'a str>) {
    match block {
        Block::Heading { level, text } => {
            let over = match level {
                1 => 7.0,
                2 => 3.0,
                _ => 1.0,
            };
            line(ui, text, keys, Look::Strong(over), clicked);
        }
        Block::Paragraph(text) => line(ui, text, keys, Look::Body, clicked),
        Block::Bullets(items) => {
            for item in items {
                listed(ui, "•", item, keys, clicked);
            }
        }
        Block::Numbered(items) => {
            for (n, item) in items.iter().enumerate() {
                listed(ui, &format!("{}.", n + 1), item, keys, clicked);
            }
        }
        Block::Table { head, rows } => {
            let columns = head.len().max(1);
            // A column takes what its words need, up to its share of the width.
            let widest = ui.available_width() * if columns == 2 { 0.62 } else { 1.2 / columns as f32 };
            egui::Grid::new(("help-table", index)).num_columns(columns).striped(true).spacing([16.0, 6.0]).max_col_width(widest).show(
                ui,
                |ui| {
                    for (row, look) in std::iter::once((head, Look::Strong(0.0))).chain(rows.iter().map(|r| (r, Look::Body))) {
                        for cell in row {
                            ui.vertical(|ui| line(ui, cell, keys, look, clicked));
                        }
                        ui.end_row();
                    }
                },
            );
        }
        Block::Code(text) => {
            egui::Frame::new().fill(pal().field).inner_margin(8).corner_radius(4).show(ui, |ui| {
                ui.label(RichText::new(text).monospace());
            });
        }
    }
}

/// One item of a list: its mark, then its words, which wrap clear of the mark.
fn listed<'a>(ui: &mut egui::Ui, mark: &str, item: &'a [Inline], keys: &Keymap, clicked: &mut Option<&'a str>) {
    ui.horizontal_top(|ui| {
        ui.spacing_mut().item_spacing.x = 0.0;
        let column = 26.0;
        let (rect, _) = ui.allocate_exact_size(egui::vec2(column, ui.text_style_height(&egui::TextStyle::Body)), egui::Sense::hover());
        let font = egui::TextStyle::Body.resolve(ui.style());
        ui.painter().text(rect.right_center() - egui::vec2(8.0, 0.0), egui::Align2::RIGHT_CENTER, mark, font, pal().muted);
        ui.vertical(|ui| line(ui, item, keys, Look::Body, clicked));
    });
}

/// The pieces of a line, one after another, wrapped at the width there is.
fn line<'a>(ui: &mut egui::Ui, pieces: &'a [Inline], keys: &Keymap, look: Look, clicked: &mut Option<&'a str>) {
    let p = pal();
    let body = egui::TextStyle::Body.resolve(ui.style()).size;
    let ctx = ui.ctx().clone();
    let strong = move |over: f32| dialog::emphasis(&ctx, body + over);
    let plain = |text: &str| match look {
        Look::Body => RichText::new(text),
        Look::Strong(over) => RichText::new(text).font(strong(over)).color(p.ink),
    };
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing.x = 0.0;
        for piece in pieces {
            match piece {
                Inline::Text(text) => {
                    ui.label(plain(text));
                }
                Inline::Bold(text) => {
                    let over = if let Look::Strong(over) = look { over } else { 0.0 };
                    ui.label(RichText::new(text).font(strong(over)).color(p.ink));
                }
                Inline::Code(text) => {
                    ui.label(RichText::new(text).code());
                }
                Inline::Key(id) => match Action::from_id(id).map(|action| keys.shortcut(action)) {
                    Some(key) if key.is_empty() => {
                        ui.label(RichText::new("no key set").italics().color(p.muted))
                            .on_hover_text("Give this command a key on the Keys page of the settings.");
                    }
                    Some(key) => {
                        ui.label(RichText::new(key).monospace().color(p.accent));
                    }
                    // Not a command: shown as it was written.
                    None => {
                        ui.label(plain(&format!("{{key:{id}}}")));
                    }
                },
                Inline::Fixed(label) => match keymap::fixed_shortcut(label) {
                    Some(key) => {
                        ui.label(RichText::new(key).monospace().color(p.accent));
                    }
                    None => {
                        ui.label(plain(&format!("{{fixed:{label}}}")));
                    }
                },
                Inline::Link { text, target } => {
                    if target.starts_with("https://") {
                        ui.hyperlink_to(plain(text), target);
                    } else if super::link_page(target).is_some() {
                        if ui.link(plain(text)).clicked() {
                            *clicked = Some(target.as_str());
                        }
                    } else {
                        // Leads nowhere: shown as it was written.
                        ui.label(plain(&format!("[{text}]({target})")));
                    }
                }
            }
        }
    });
}
