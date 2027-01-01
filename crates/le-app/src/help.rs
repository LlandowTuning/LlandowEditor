//! Help inside the program: a window with a contents list, the pages, and a
//! search over all of them. It needs no connection: the pages are part of the
//! program. F1 opens the page of the window in front.
//!
//! The pages are the files in the crate's `help` folder ([`pages`]), written
//! in a small part of Markdown ([`markup`]). A page never names a key: it
//! names the command, and the viewer shows the key that command has now.

mod context;
mod markup;
mod pages;
mod render;
mod search;
#[cfg(test)]
mod tests;

use eframe::egui::{self, RichText};
use le_ui::dialog;

pub(crate) use self::context::Place;
use self::pages::PAGES;
pub(crate) use self::pages::PageId;
use crate::EditorWindow;
use crate::chrome::icon;
use crate::keymap::{Action, Keymap};
use crate::kit;
use crate::theme::pal;

/// The width of the contents list.
const CONTENTS: f32 = 220.0;

#[derive(Clone, Copy, PartialEq)]
enum View {
    Page(PageId),
    /// What the search found.
    Found,
}

pub(crate) struct HelpUi {
    pub(crate) open: bool,
    view: View,
    /// What was shown before, for Back.
    back: Vec<View>,
    query: String,
    /// The words `found` was made for. It is made again only when they change.
    searched: String,
    found: Vec<search::PageHits>,
    /// The block of the page a search hit led to.
    mark: Option<usize>,
    /// Frames left in which to scroll to the mark, or to the top without one.
    /// More than one: a page's tables take a frame to find their size.
    bring: u8,
    focus_search: bool,
    /// Come in front of the other windows when next drawn.
    raise: bool,
    /// Opened while a box that must be answered was showing: drawn over it.
    over_box: bool,
}

impl Default for HelpUi {
    fn default() -> Self {
        Self {
            open: false,
            view: View::Page(PageId::GettingStarted),
            back: Vec::new(),
            query: String::new(),
            searched: String::new(),
            found: Vec::new(),
            mark: None,
            bring: 0,
            focus_search: false,
            raise: false,
            over_box: false,
        }
    }
}

/// The page a link in a page leads to: `checksums.md`.
pub(crate) fn link_page(target: &str) -> Option<PageId> {
    PageId::from_file(target.split('#').next().unwrap_or(target))
}

/// Where a window of its own leaves its request for the window that owns it.
fn request_id(owner: egui::ViewportId) -> egui::Id {
    egui::Id::unique(("help-asked-for", owner))
}

/// F1 in a window of its own on the desktop, such as a map: the Help window
/// is drawn in the window that owns it, so ask there and bring it forward.
pub(crate) fn key_in_own_window(ctx: &egui::Context, page: PageId) {
    // Drawn inside its owner, as in tests, the owner sees the key itself.
    if ctx.embed_viewports() || !crate::keymap::get(ctx).pressed(ctx, Action::Help) {
        return;
    }
    let owner = ctx.parent_viewport_id();
    ctx.data_mut(|data| data.insert_temp(request_id(owner), page));
    if ctx.input_for(owner, |i| i.viewport().minimized == Some(true)) {
        ctx.send_viewport_cmd_to(owner, egui::ViewportCommand::Minimized(false));
    }
    ctx.send_viewport_cmd_to(owner, egui::ViewportCommand::Focus);
    ctx.request_repaint_of(owner);
}

impl EditorWindow {
    /// F1 and the Help window, for this window of the program.
    pub(crate) fn help_window(&mut self, ctx: &egui::Context, keys: &Keymap) {
        let request = request_id(ctx.viewport_id());
        let asked = ctx.data_mut(|data| {
            let page = data.get_temp::<PageId>(request);
            data.remove::<PageId>(request);
            page
        });
        if let Some(page) = asked {
            self.shell.help.open_at(ctx, page);
        } else if keys.pressed(ctx, Action::Help) {
            let place = if self.workspace.enabled { Place::Workspace(self.workspace.page) } else { Place::Editor(self.shell.chrome.tab) };
            self.shell.help.key(ctx, place);
        }
        if self.shell.help.show(ctx, keys) {
            self.shell.shortcuts_open = true;
        }
    }
}

impl HelpUi {
    /// Open where it was last read, as the Help menu does.
    pub(crate) fn open(&mut self, ctx: &egui::Context) {
        self.open = true;
        self.raise = true;
        self.focus_search = true;
        self.over_box = context::box_open(ctx);
    }

    fn open_at(&mut self, ctx: &egui::Context, page: PageId) {
        self.open(ctx);
        self.focus_search = false;
        if self.view != View::Page(page) {
            self.go(View::Page(page), None);
        }
    }

    /// F1: the page of the window in front. On the Help window itself it
    /// closes it, as F1 used to close the shortcut list.
    fn key(&mut self, ctx: &egui::Context, place: Place) {
        match context::front(ctx) {
            context::Front::Help if self.open => self.open = false,
            context::Front::Window(page) => self.open_at(ctx, page),
            context::Front::Help | context::Front::Screen => self.open_at(ctx, place.page()),
        }
    }

    fn go(&mut self, to: View, mark: Option<usize>) {
        if self.view != to {
            self.back.push(self.view);
        }
        self.view = to;
        self.mark = mark;
        self.bring = 2;
    }

    /// Draw the window when it is open. Returns true when the shortcut list was asked for.
    fn show(&mut self, ctx: &egui::Context, keys: &Keymap) -> bool {
        if !self.open {
            return false;
        }
        self.over_box &= context::box_open(ctx);
        let screen = ctx.content_rect().size();
        let width = (screen.x - 40.0).clamp(300.0, 920.0);
        let height = (screen.y - crate::app::placing::tool_top(ctx) - 150.0).clamp(140.0, 600.0);
        let order = if self.over_box { egui::Order::Foreground } else { egui::Order::Middle };
        let (mut open, mut shortcuts) = (true, false);
        dialog::window(ctx, context::TITLE).open(&mut open).order(order).collapsible(false).resizable(false).show(ctx, |ui| {
            ui.set_width(width);
            shortcuts = self.top_row(ui);
            ui.add_space(4.0);
            ui.separator();
            // With little room the contents list gives way to the page; the search still reaches every page.
            let contents = width >= 620.0;
            ui.allocate_ui_with_layout(egui::vec2(width, height), egui::Layout::left_to_right(egui::Align::Min), |ui| {
                if contents {
                    ui.allocate_ui_with_layout(egui::vec2(CONTENTS, height), egui::Layout::top_down_justified(egui::Align::Min), |ui| {
                        ui.set_min_height(height);
                        self.contents(ui);
                    });
                    ui.separator();
                }
                ui.allocate_ui_with_layout(egui::vec2(ui.available_width(), height), egui::Layout::top_down(egui::Align::Min), |ui| {
                    self.pane(ui, keys, height);
                });
            });
        });
        if std::mem::take(&mut self.raise) {
            ctx.move_to_top(egui::LayerId::new(order, context::window_id(context::TITLE)));
        }
        self.open = open;
        shortcuts
    }

    /// Back, the search box and the way to the shortcut list.
    fn top_row(&mut self, ui: &mut egui::Ui) -> bool {
        let mut shortcuts = false;
        ui.horizontal(|ui| {
            if kit::icon_button(ui, icon::BACK, "Back", !self.back.is_empty(), false).clicked()
                && let Some(view) = self.back.pop()
            {
                // Back to where it was read: the page keeps its own place.
                self.view = view;
                self.mark = None;
                self.bring = 0;
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                shortcuts = kit::command(ui, icon::KEYBOARD, "Keyboard shortcuts", false, true).clicked();
                let search = ui.add(
                    egui::TextEdit::singleline(&mut self.query)
                        .hint_text("Search all pages")
                        .desired_width(f32::INFINITY)
                        .margin(egui::Margin::symmetric(8, 5)),
                );
                search.widget_info(|| egui::WidgetInfo::labeled(egui::Role::TextInput, true, "Search help"));
                if std::mem::take(&mut self.focus_search) {
                    search.request_focus();
                }
            });
        });
        let words = self.query.trim();
        if words != self.searched {
            self.searched = words.to_owned();
            self.found = search::search(words);
            if !words.is_empty() && self.view != View::Found {
                self.go(View::Found, None);
            }
        }
        shortcuts
    }

    fn contents(&mut self, ui: &mut egui::Ui) {
        egui::ScrollArea::vertical().id_salt("help-contents").auto_shrink([false, false]).show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 2.0;
            dialog::heading(ui, "Contents");
            ui.add_space(2.0);
            for page in PAGES {
                if ui.selectable_label(self.view == View::Page(page.id), page.id.title()).clicked() {
                    self.go(View::Page(page.id), None);
                }
            }
        });
    }

    /// The page, or what the search found.
    fn pane(&mut self, ui: &mut egui::Ui, keys: &Keymap, height: f32) {
        let bring = self.bring > 0;
        if bring {
            self.bring -= 1;
            ui.ctx().request_repaint();
        }
        let salt = match self.view {
            View::Page(page) => page as usize,
            View::Found => PAGES.len(),
        };
        let mut area = egui::ScrollArea::vertical().id_salt(("help-pane", salt)).auto_shrink([false, false]).max_height(height);
        if bring && self.mark.is_none() {
            area = area.vertical_scroll_offset(0.0);
        }
        let mut go = None;
        area.show(ui, |ui| {
            // Room for the bar that marks a search hit, and for the scroll bar.
            egui::Frame::new().inner_margin(egui::Margin { left: 12, right: 14, top: 2, bottom: 12 }).show(ui, |ui| {
                ui.set_width(ui.available_width());
                match self.view {
                    View::Page(page) => {
                        if let Some(target) = render::page(ui, &page.parsed().blocks, keys, self.mark, bring) {
                            go = link_page(target).map(|page| (page, None));
                        }
                    }
                    View::Found => go = self.results(ui),
                }
            });
        });
        if let Some((page, mark)) = go {
            self.go(View::Page(page), mark);
        }
    }

    /// The pages the search found, each with the lines that hold the words.
    fn results(&self, ui: &mut egui::Ui) -> Option<(PageId, Option<usize>)> {
        let p = pal();
        let mut go = None;
        if self.searched.is_empty() {
            ui.weak("Type a word to search every page.");
            return None;
        }
        if self.found.is_empty() {
            ui.label(format!("No page has “{}”.", self.searched));
            ui.weak("Search looks for whole words. Try one word, or another word for the same thing.");
            return None;
        }
        ui.spacing_mut().item_spacing.y = 3.0;
        for hits in &self.found {
            let title =
                RichText::new(hits.page.title()).font(dialog::emphasis(ui.ctx(), egui::TextStyle::Body.resolve(ui.style()).size + 1.0));
            if ui.link(title).clicked() {
                go = Some((hits.page, None));
            }
            for hit in &hits.lines {
                let mut job = egui::text::LayoutJob::default();
                let font = egui::TextStyle::Body.resolve(ui.style());
                for (text, found) in &hit.snippet {
                    let colour = if *found { p.accent } else { p.muted };
                    job.append(text, 0.0, egui::TextFormat::simple(font.clone(), colour));
                }
                let line =
                    ui.indent(("help-hit", hits.page as usize, hit.block), |ui| ui.add(egui::Label::new(job).sense(egui::Sense::click())));
                if line.inner.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                    go = Some((hits.page, Some(hit.block)));
                }
            }
            ui.add_space(8.0);
        }
        go
    }
}
