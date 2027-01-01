//! The compare window of two linked windows: both projects in one window,
//! one above the other or side by side, with the connect bar between them
//! (a row or a column, as WinOLS lays its connected windows out) and a
//! ribbon of the hex view's usual commands above.
//!
//! It holds views of its own (hex view and 2D view per side), so it scrolls
//! apart from the two project windows. The bytes are always the project
//! windows' bytes: when one changes there, the view here is read again. An
//! edit made here (typing, a copy between the sides, a change from the
//! right-click menu) goes to that project's window as one undo step there,
//! and is saved by it as any other edit is; undo and redo here undo and redo
//! in that window. A read-only project refuses edits.

use eframe::egui::{self, Key, Modifiers, Pos2, Rect, RichText, UiBuilder, Vec2};
use le_core::Image;
use le_core::edit::{Patch, Proposal};

use crate::app::document::ImageSession;
use crate::app::settings::{CompareLayout, PaneView};
use crate::compare::common::{Seen, Side, follow, pane};
use crate::compare::link::held::{self, Held, Outcome};
use crate::compare::link::{Cmd, CopyView, Link, Pane};
use crate::grid::HexGrid;
use crate::plot::Plot2D;
use crate::theme::Colours;

mod locations;
mod ribbon;
mod side_lists;
mod sidebar;
#[cfg(test)]
mod tests;

const TITLE_H: f32 = 20.0;
/// Width of the connect bar when it is a column between the panes.
const BAR_W: f32 = 96.0;
/// The compare window's id for where the Transfer values box is shown.
pub const COMPARE: u64 = u64::MAX;

/// Why edits made here are not in the project window.
enum Kept {
    Out(String),
    /// They wait for the checksum coverage review there.
    Waiting(Held),
}

/// What the compare window asks of the windows after a frame.
#[derive(Debug, PartialEq)]
pub enum Ask {
    /// A command of the link bar, from side `0` or `1`.
    Link(usize, crate::compare::link::Cmd),
    /// Show this address of side `0` or `1` in its project's window.
    Goto(usize, usize),
    /// Measure side `0` or `1` against this reference from now on.
    Reference(usize, crate::compare::side::Reference),
}

/// What a side is measured against, and what it could be: the menu in its title.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ReferenceChoice {
    pub current: crate::compare::side::Reference,
    /// Each choice with its name, in the order shown.
    pub options: Vec<(crate::compare::side::Reference, String)>,
}

impl ReferenceChoice {
    fn label(&self) -> &str {
        self.options.iter().find(|(r, _)| *r == self.current).map_or("Original", |(_, name)| name)
    }
}

/// The ribbon's tabs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Tab {
    View,
    Compare,
}

pub struct CompareWindow {
    pub open: bool,
    grids: [HexGrid; 2],
    plots: [Plot2D; 2],
    /// Equal revisions and lengths can refer to entirely different working copies.
    synced: [Option<(ImageSession, u64, usize)>; 2],
    seen: [Seen; 2],
    followed: Option<usize>,
    /// The pane last clicked: it takes the keys and the bar's commands.
    active: usize,
    hovered: Option<usize>,
    started: bool,
    /// Stacked or side by side, and what each pane shows. Kept in the settings.
    pub layout: CompareLayout,
    pub layout_changed: bool,
    map_list: sidebar::MapList,
    /// The ribbon's view commands go to both panes (else the active one).
    both: bool,
    tab: Tab,
    goto_text: String,
    /// What is typed in the offset box, and the offset it was typed at.
    offset_text: Option<(i64, String)>,
    bar_height: f32,
    /// Each side's reference menu; none where the side has no project to offer versions.
    references: [Option<ReferenceChoice>; 2],
}

impl Default for CompareWindow {
    fn default() -> Self {
        CompareWindow {
            open: true,
            grids: [HexGrid::new(Image::new(vec![0])), HexGrid::new(Image::new(vec![0]))],
            plots: [Plot2D::default(), Plot2D::default()],
            synced: [None, None],
            seen: [Seen::default(); 2],
            followed: None,
            active: 0,
            hovered: None,
            started: false,
            layout: CompareLayout { strip_height: [110.0; 2], ..Default::default() },
            layout_changed: false,
            map_list: sidebar::MapList::default(),
            both: true,
            tab: Tab::View,
            goto_text: String::new(),
            offset_text: None,
            bar_height: 34.0,
            references: [None, None],
        }
    }
}

impl CompareWindow {
    pub fn with_layout(layout: crate::app::settings::CompareLayout, controls: &crate::maps_ui::MapListControls) -> Self {
        CompareWindow { layout, map_list: sidebar::MapList::new(controls), ..Default::default() }
    }

    /// What each side is measured against and may be measured against, for this frame.
    pub fn set_references(&mut self, references: [Option<ReferenceChoice>; 2]) {
        self.references = references;
    }

    #[cfg(test)]
    pub fn reference(&self, side: usize) -> Option<&ReferenceChoice> {
        self.references[side].as_ref()
    }

    /// Read a project window's bytes, maps and look again when they changed.
    fn sync(&mut self, side: usize, from: &HexGrid, plot: &Plot2D) {
        let at = (from.session, from.image.revision(), from.image.len());
        let g = &mut self.grids[side];
        g.element_index = from.element_index;
        if self.synced[side] != Some(at) {
            g.reload(from.image.original().to_vec(), from.image.data().to_vec());
            if from.image.reference().is_some() || from.image.original() != from.image.baseline() {
                g.set_sources(from.image.original(), from.image.baseline().to_vec(), from.image.reference().is_some());
            }
            if self.synced[side].is_none_or(|(session, ..)| session != from.session) {
                // The first time: the project window's view, and its place.
                g.marks.paste = None;
                g.editing = false;
                g.set_view(from.view.clone());
                g.set_columns(from.columns);
                g.set_zoom(from.zoom);
                g.set_origin(from.origin);
                g.move_cursor(from.cursor as i64, false);
                // By address, not by pixels: this grid has not been drawn yet,
                // so its rows are not the height of the project window's.
                g.scroll_to_offset(from.top_offset());
                // Zero is clamped to just 16 cells. Start with the same
                // visible address range as the source window instead.
                self.plots[side].start = plot.start;
                self.plots[side].span_cells = plot.span_cells;
                self.plots[side].settle(g);
            }
            self.synced[side] = Some(at);
        }
        g.colours = from.colours;
        g.shading = from.shading;
        g.steps_original_only = from.steps_original_only;
        g.pause_reference(from.image.reference_paused());
        if g.map_bands != from.map_bands {
            g.map_bands = from.map_bands.clone();
        }
        // A rename or a change to the owning pack can keep the same extents.
        if g.map_labels != from.map_labels {
            g.map_labels.clone_from(&from.map_labels);
        }
        if g.potential_bands != from.potential_bands {
            g.potential_bands = from.potential_bands.clone();
        }
    }

    /// Edits made here go to the project window as one undo step there.
    /// Returns why when they are not written there.
    fn pass_edits(&mut self, side: usize, to: &mut Pane) -> Option<Kept> {
        let g = &mut self.grids[side];
        // A pause asked for in this window is the project window's: that is what this pane shows.
        to.grid.pause_reference(g.image.reference_paused());
        let writes = std::mem::take(&mut g.edits);
        if writes.is_empty() {
            return None;
        }
        if !to.writable || self.synced[side] != Some((to.grid.session, to.grid.image.revision(), to.grid.image.len())) {
            self.synced[side] = None;
            self.sync(side, to.grid, to.plot);
            let reason = if to.writable { "changed" } else { "is read-only" };
            return Some(Kept::Out(format!("{} {reason}: the edit was not kept.", to.title)));
        }
        let label = g.changes.undo_label().map_or_else(|| "edit in the compare window".to_string(), |l| format!("{l} (compare window)"));
        let repeat = writes.iter().rev().find_map(|edit| edit.repeat.clone());
        let data = to.grid.image.data();
        let mut patches = Vec::new();
        let mut cells = 0;
        // Two nibbles typed in one frame can touch the same byte twice.
        let ranges = writes.into_iter().flat_map(|e| e.patches).map(|p| p.offset..p.offset + p.after.len()).collect();
        for range in le_core::selection::merge(ranges) {
            let before = &data[range.clone()];
            let after = &g.image.data()[range.clone()];
            if before != after {
                cells += before.iter().zip(after).filter(|(x, y)| x != y).count();
                patches.push(Patch { offset: range.start, before: before.to_vec(), after: after.to_vec() });
            }
        }
        if !patches.is_empty() {
            let proposal = Proposal { label, patches, cells, clamped: 0, merge_key: Some("compare-window") };
            let kept = match held::submit(side, to.grid, &to.title, proposal) {
                Outcome::Done => {
                    g.accept_repeat(repeat);
                    return None;
                }
                Outcome::Held(held) => Kept::Waiting(held),
                Outcome::Refused(why) => Kept::Out(why),
            };
            // Show the project window's bytes again: that is what is there.
            self.synced[side] = None;
            self.sync(side, to.grid, to.plot);
            self.grids[side].note.clone_from(&to.grid.note);
            return Some(kept);
        }
        None
    }

    /// One frame of the window, drawn in viewport `ctx`. `panes` are the two
    /// project windows, in the link's order.
    pub fn show(&mut self, ui: &mut egui::Ui, link: &mut Link, mut panes: [Pane; 2], colours: &Colours) -> Vec<Ask> {
        let mut asks = Vec::new();
        for (i, p) in panes.iter().enumerate() {
            self.sync(i, p.grid, p.plot);
        }
        for i in 0..2 {
            link.lay_over(i, &mut self.grids[i], &mut self.plots[i], colours);
        }
        if !self.started {
            self.started = true;
            let [a, b] = &mut self.grids;
            let [pa, pb] = &mut self.plots;
            if link.connect {
                follow(a, pa, b, pb, link.offset);
            }
            self.seen = [Seen::of(&self.grids[0], &self.plots[0]), Seen::of(&self.grids[1], &self.plots[1])];
        }

        // Undo and redo here are the project window's. A text field with the
        // keyboard (the ribbon, drawn below, has some) keeps the keys as its own.
        let typing = ui.ctx().text_edit_focused();
        // Redo first: a shortcut without Shift also matches when Shift is held.
        let redo = !typing
            && ui.input_mut(|i| i.consume_key(Modifiers::COMMAND | Modifiers::SHIFT, Key::Z) || i.consume_key(Modifiers::COMMAND, Key::Y));
        let undo = !typing && ui.input_mut(|i| i.consume_key(Modifiers::COMMAND, Key::Z));
        if undo || redo {
            let g = &mut *panes[self.active].grid;
            g.changes.seal();
            if undo {
                g.undo()
            } else {
                g.redo()
            }
            self.grids[self.active].note = g.note.clone();
        }
        // Ctrl+A in a map list selects its maps, not every cell of the hex view.
        if !(self.layout.map_list && self.map_list.select_all_in_focused_list(ui.ctx())) {
            self.grids[self.active].handle_keys(ui);
        }

        let previous_side = self.active;
        self.ribbon(ui, &mut panes, &mut asks);
        for i in 0..2 {
            self.grids[i].map_locations = self.layout.map_locations[i];
            let shown = self.layout.map_names[i];
            self.grids[i].map_names = shown;
            self.plots[i].map_names = shown;
            // The viewport rule refers to the hex view below the plot.
            self.plots[i].hex_area = self.layout.hex_area && self.layout.views[i] == PaneView::Both;
            self.grids[i].goto_other = Some("Show {} in the project window".to_string());
            if let Some(at) = self.grids[i].goto_other_at.take() {
                asks.push(Ask::Goto(i, at));
            }
        }

        if self.layout.map_list {
            let titles = [&panes[0].title[..], &panes[1].title[..]];
            let (close, jump) = if self.map_list.shared {
                // Two versions of one project: one panel with their shared maps.
                self.map_list.show(ui, titles, &self.grids, self.active, self.layout.side_by_side)
            } else {
                // Two projects: a list beside each file, with marks and a transfer.
                let writable = [panes[0].writable, panes[1].writable];
                let lists = self.map_list.show_sides(ui, titles, &self.grids, self.active, self.layout.side_by_side, writable);
                if let Some((from, skip_box)) = lists.transfer {
                    let picks = self.map_list.sides.picks(from);
                    link.open_transfer_maps(1 - from, picks, &panes);
                    if let Some(open) = &link.dialog {
                        if skip_box {
                            // Shift: carry it out now with the last choices; the windows close the box,
                            // which is not shown in the meantime.
                            asks.push(Ask::Link(self.active, crate::compare::link::Cmd::TransferApply(1 - from, open.settings.clone())));
                            link.dialog_at = None;
                        } else {
                            link.dialog_at = Some(COMPARE);
                        }
                    }
                }
                (lists.close, lists.jump)
            };
            if close {
                self.layout.map_list = false;
                self.layout_changed = true;
                ui.ctx().request_repaint();
            }
            if let Some((side, at)) = jump {
                // A browse action must never trigger automatic selection copy.
                self.active = side;
                self.followed = None;
                self.grids[side].jump(at);
                ui.ctx().request_repaint();
            }
        }

        // --- layout: A, the bar, B: down the window, or across it ------------------------
        let across = self.layout.side_by_side;
        // Give status messages the width of both panes. A long search or
        // copy message would otherwise wrap to a word per line in the column.
        if across && let Some(note) = &link.note {
            egui::Panel::bottom("compare-status").resizable(false).show(ui, |ui| {
                ui.add(egui::Label::new(RichText::new(note).small()).truncate()).on_hover_text(note);
            });
        }
        let full = ui.available_rect_before_wrap();
        let (ra, bar, rb) = if across {
            let bar_w = BAR_W * le_ui::ribbon::scale();
            let half = ((full.width() - bar_w - 4.0) / 2.0).max(120.0);
            let ra = Rect::from_min_size(full.min, Vec2::new(half, full.height()));
            let bar = Rect::from_min_size(Pos2::new(ra.right() + 2.0, full.top()), Vec2::new(bar_w, full.height()));
            (ra, bar, Rect::from_min_max(Pos2::new(bar.right() + 2.0, full.top()), full.max))
        } else {
            let half = ((full.height() - self.bar_height - 4.0) / 2.0).max(60.0);
            let ra = Rect::from_min_size(full.min, Vec2::new(full.width(), half));
            let bar = Rect::from_min_size(Pos2::new(full.left(), ra.bottom() + 2.0), Vec2::new(full.width(), self.bar_height));
            (ra, bar, Rect::from_min_max(Pos2::new(full.left(), bar.bottom() + 2.0), full.max))
        };
        let rects = [ra, rb];
        let (hover, pressed) = ui.input(|i| (i.pointer.hover_pos(), i.pointer.any_pressed()));
        self.hovered = hover.and_then(|p| rects.iter().position(|r| r.contains(p)));
        if pressed && let Some(s) = self.hovered {
            self.active = s;
        }
        // The pane titles are small type of their own: they follow the Text size.
        let k = le_ui::ribbon::scale();
        for i in 0..2 {
            let r = rects[i];
            let title = Rect::from_min_size(r.min, Vec2::new(r.width(), TITLE_H * k.max(1.0)));
            let body = Rect::from_min_max(Pos2::new(r.left(), title.bottom()), r.max);
            let active = self.active == i;
            let (title, locations) = locations::split_title(title, &self.grids[i]);
            ui.scope_builder(UiBuilder::new().max_rect(title).id_salt(("lw-title", i)), |ui| {
                ui.horizontal_centered(|ui| {
                    let p = crate::theme::pal();
                    crate::kit::scaled(0.85, || crate::kit::side_badge(ui, ["A", "B"][i], active));
                    let name = RichText::new(&panes[i].title).color(p.ink);
                    let name = if active { name.font(crate::chrome::semibold(12.5 * k)) } else { name.size(12.5 * k) };
                    let reference = self.references[i].as_ref();
                    let reserved = if panes[i].writable { 0.0 } else { 64.0 } + if reference.is_some() { 150.0 * k } else { 0.0 };
                    let room = (ui.available_width() - reserved).max(1.0);
                    let name = ui
                        .scope(|ui| {
                            ui.set_max_width(room);
                            ui.add(egui::Label::new(name).truncate())
                        })
                        .inner;
                    if panes[i].writable {
                        name.on_hover_text("Edits made here go to this project's window, as one undo step there");
                    } else {
                        ui.label(RichText::new("read-only").small().color(crate::theme::pal().warning()))
                            .on_hover_text("Nothing can be changed on this side");
                    }
                    if let Some(choice) = reference {
                        let letter = ["A", "B"][i];
                        let against = crate::compare::measure::against(choice.label(), self.grids[i].image.reference_paused());
                        let text = RichText::new(against).size(11.5 * k).color(p.muted);
                        let button = ui.add(egui::Button::new(text).truncate());
                        button.widget_info(|| egui::WidgetInfo::labeled(egui::Role::ComboBox, true, format!("Side {letter} reference")));
                        let button = button.on_hover_text(format!(
                            "Reference: what side {letter} is measured against. Its changes, the Difference views and the copies as a difference or percent all use it. Click to choose another version."
                        ));
                        egui::Popup::menu(&button).show(|ui| {
                            for (option, name) in &choice.options {
                                if ui.selectable_label(*option == choice.current, name).clicked() {
                                    if *option != choice.current {
                                        asks.push(Ask::Reference(i, option.clone()));
                                    }
                                    ui.close();
                                }
                            }
                        });
                    }
                });
            });
            if let Some(rect) = locations {
                locations::strip(ui, rect, i, &mut self.grids[i]);
            }
            let side = if i == 0 { Side::A } else { Side::B };
            pane(ui, body, &mut self.grids[i], &mut self.plots[i], self.layout.views[i], &mut self.layout.strip_height[i], side);
        }

        // --- the link bar, as the active side sees it -----------------------------------
        let mut view = link.view_for(self.active, &panes, self.grids.each_ref(), CopyView::Compare);
        if let Some((_, t)) = self.offset_text.take().filter(|(o, _)| *o == view.offset) {
            view.offset_text = t;
        }
        if link.dialog_at != Some(COMPARE) {
            view.dialog = None;
        }
        view.place = if across { crate::compare::link::Place::SideBySide } else { crate::compare::link::Place::Stacked };
        // A band of its own: a line above and below (beside, as a column) says where it is.
        let p = crate::theme::pal();
        ui.painter().rect_filled(bar, 0.0, p.band);
        let edge = egui::Stroke::new(1.5, p.border);
        if across {
            ui.painter().vline(bar.left() + 0.75, bar.y_range(), edge);
            ui.painter().vline(bar.right() - 0.75, bar.y_range(), edge);
        } else {
            ui.painter().hline(bar.x_range(), bar.top() + 0.75, edge);
            ui.painter().hline(bar.x_range(), bar.bottom() - 0.75, edge);
        }
        let used = ui.scope_builder(UiBuilder::new().max_rect(bar.shrink2(Vec2::new(4.0, 3.0))).id_salt("lw-bar"), |ui| {
            if across {
                ui.set_clip_rect(ui.clip_rect().intersect(bar));
                ui.spacing_mut().button_padding.x = 3.0;
                ui.spacing_mut().icon_width = 11.0;
                ui.spacing_mut().scroll.bar_width = 4.0;
            }
            ui.spacing_mut().interact_size.y = 22.0 * k;
            ui.spacing_mut().button_padding.y = 1.0;
            crate::kit::scaled(k, || {
                egui::Frame::new().inner_margin(egui::Margin::symmetric(if across { 1 } else { 4 }, 0)).show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    if across {
                        ui.set_min_height(ui.available_height());
                        egui::ScrollArea::vertical().id_salt("lw-bar-scroll").show(ui, |ui| crate::compare::link::bar(ui, &mut view)).inner
                    } else {
                        crate::compare::link::bar(ui, &mut view)
                    }
                })
            })
        });
        let mut cmds = used.inner.inner;
        cmds.extend(crate::compare::link::transfer_box(ui.ctx(), &view));
        self.offset_text = Some((view.offset, view.offset_text));
        let need = (used.response.rect.height() + 6.0).max(30.0);
        if !across && (need - self.bar_height).abs() > 0.5 {
            self.bar_height = need;
            ui.ctx().request_repaint();
        }
        for cmd in cmds {
            match cmd {
                Cmd::Unlink | Cmd::Maps | Cmd::ShowOther | Cmd::CompareWindow => asks.push(Ask::Link(self.active, cmd)),
                Cmd::TransferValues(into) => {
                    link.open_transfer(into, &panes, Some(&self.grids[1 - into]), None);
                    if link.dialog.is_some() {
                        link.dialog_at = Some(COMPARE);
                    }
                }
                Cmd::TransferApply(..) => {
                    if link.dialog_at == Some(COMPARE) && link.dialog.is_some() {
                        asks.push(Ask::Link(self.active, cmd));
                    }
                }
                Cmd::AutoCopy => link.toggle_copy(CopyView::Compare, &panes, self.grids.each_ref()),
                cmd => {
                    let [ga, gb] = &mut self.grids;
                    let [pa, pb] = &mut self.plots;
                    let here = [
                        Pane {
                            grid: ga,
                            plot: pa,
                            writable: panes[0].writable,
                            title: panes[0].title.clone(),
                            hovered: self.hovered == Some(0),
                        },
                        Pane {
                            grid: gb,
                            plot: pb,
                            writable: panes[1].writable,
                            title: panes[1].title.clone(),
                            hovered: self.hovered == Some(1),
                        },
                    ];
                    link.command_in(CopyView::Compare, self.active, cmd, here, None);
                }
            }
            ui.ctx().request_repaint();
        }
        // With Find on: what each search would find, from this window's own cursors.
        {
            let [ga, gb] = &mut self.grids;
            let [pa, pb] = &mut self.plots;
            let mut here = [
                Pane { grid: ga, plot: pa, writable: panes[0].writable, title: panes[0].title.clone(), hovered: false },
                Pane { grid: gb, plot: pb, writable: panes[1].writable, title: panes[1].title.clone(), hovered: false },
            ];
            link.compare_shown = true;
            link.check_copy_documents(&panes);
            if link.copy_new_selection(CopyView::Compare, &mut here) | link.take_search(CopyView::Compare, &mut here) {
                ui.ctx().request_repaint();
            }
            link.availability(&here, None);
            if link.busy() {
                ui.ctx().request_repaint_after(std::time::Duration::from_millis(100));
            }
        }

        // --- edits to the project windows, then keep the panes together ------------------
        for (i, p) in panes.iter_mut().enumerate() {
            match self.pass_edits(i, p) {
                None => {}
                Some(Kept::Out(note)) => link.note = Some(note),
                Some(Kept::Waiting(held)) => link.hold(held),
            }
        }
        if self.layout.map_list && self.active != previous_side {
            ui.ctx().request_repaint();
        }
        self.connect(link.connect, link.offset);
        asks
    }

    /// Put side `side` at this address (the project window asked to see it here).
    pub fn show_at(&mut self, side: usize, at: usize) {
        let g = &mut self.grids[side.min(1)];
        g.jump(at.min(g.image.len().saturating_sub(1)));
        self.active = side.min(1);
        self.open = true;
    }

    /// With Connect on, the pane that moved leads and the other follows.
    fn connect(&mut self, on: bool, offset: i64) {
        let now = [Seen::of(&self.grids[0], &self.plots[0]), Seen::of(&self.grids[1], &self.plots[1])];
        if on {
            let leader = match [now[0] != self.seen[0], now[1] != self.seen[1]] {
                [true, true] => Some(self.hovered.unwrap_or(self.active)),
                [true, false] => Some(0),
                [false, true] => Some(1),
                [false, false] => None,
            }
            .filter(|&s| self.followed != Some(s) || self.hovered == Some(s));
            self.followed = None;
            if let Some(leader) = leader {
                let [a, b] = &mut self.grids;
                let [pa, pb] = &mut self.plots;
                match leader {
                    0 => follow(a, pa, b, pb, offset),
                    _ => follow(b, pb, a, pa, -offset),
                }
                self.followed = Some(1 - leader);
            }
        }
        self.seen = [Seen::of(&self.grids[0], &self.plots[0]), Seen::of(&self.grids[1], &self.plots[1])];
    }

    /// The bytes side `side` shows (tests).
    #[cfg(test)]
    pub fn grid(&mut self, side: usize) -> &mut HexGrid {
        &mut self.grids[side]
    }
}

#[test]
fn replacing_the_image_with_the_same_length_and_revision_rejects_pending_compare_edits() {
    let mut window = CompareWindow::default();
    let mut grid = HexGrid::new(Image::new(vec![0; 16]));
    let mut plot = Plot2D::default();
    window.sync(0, &grid, &plot);
    window.grid(0).type_nibble(10);
    grid = HexGrid::new(Image::new(vec![42; 16]));
    let mut pane = Pane { grid: &mut grid, plot: &mut plot, title: "Replacement".into(), writable: true, hovered: false };
    assert!(window.pass_edits(0, &mut pane).is_some());
    assert!(pane.grid.edits.is_empty());
    assert_eq!(window.grid(0).image.data(), &[42; 16]);
}

#[test]
fn compare_typing_two_digits_in_a_frame_submits_one_patch() {
    let mut window = CompareWindow::default();
    let mut grid = HexGrid::new(Image::new(vec![0, 0]));
    let mut plot = Plot2D::default();
    let mut pane = Pane { grid: &mut grid, plot: &mut plot, title: "A".into(), writable: true, hovered: false };
    window.sync(0, pane.grid, pane.plot);
    window.grid(0).type_nibble(10);
    window.grid(0).type_nibble(11);
    assert!(window.pass_edits(0, &mut pane).is_none());
    assert_eq!(pane.grid.edits.len(), 1);
    assert_eq!(pane.grid.edits[0].patches, vec![Patch { offset: 0, before: vec![0], after: vec![0xab] }]);
    pane.grid.undo();
    assert_eq!(pane.grid.image.data(), &[0, 0]);
}
