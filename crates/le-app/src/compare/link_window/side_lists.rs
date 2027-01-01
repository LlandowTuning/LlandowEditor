//! The map lists beside each file of the compare window, for two separate
//! projects: A's maps in a panel at the far left, B's at the far right, so a
//! tuner can see which maps each project has and carry the missing or
//! different ones across.
//!
//! (Two versions of one project share their maps and keep the single panel of
//! `sidebar.rs`.)
//!
//! # How it fits
//!
//! * The rows are the trees `sidebar.rs` already prepares (packs, folders,
//!   search, filters, grouping); this file draws them differently: a mark per
//!   row, a selection, and a transfer button.
//! * The marks come from [`map_state`](crate::compare::link::map_state), worked
//!   out in [`SideLists::prepare`] from the two projects' enabled maps, the
//!   two files' bytes and the link's offset. They are cached: nothing is read
//!   again until the offset, a file's bytes (revision), a project's maps or the
//!   shown element change.
//! * A click on a map jumps that side's hex view to it. Ctrl+click and
//!   Shift+click select several (`select.rs`), Ctrl+A in a list selects what
//!   it shows, and the ribbon's "Select missing maps" and "Select differing
//!   maps" select by mark through [`SideLists::select_state`].
//! * The button at the top of a list ("Transfer to B →" in A's, "← Transfer to
//!   A" in B's) opens the Transfer values box for the selected maps
//!   ([`Link::open_transfer_maps`](crate::compare::link::Link::open_transfer_maps)),
//!   or with Shift skips the box and repeats the last choices. OK is carried
//!   out by the windows (`windows/transfer.rs`): the missing maps' definitions
//!   are made when "Transfer map structure" is ticked, then the values of every
//!   map with a partner are written as one undo step in the receiving window.
//!   Nothing is written from here.
//!
//! # The marks
//!
//! A mark says what the *other* project has at the same place (see
//! `map_state.rs` for the exact rules):
//!
//! * hollow amber ring: **missing**, the other project has no map there;
//! * blue dot: **differs**, it has a map there with other values;
//! * green dot: **same**, it has a map there with equal values.
//!
//! The chips at the top of a list ("All", "Missing in B", "Differs") narrow the
//! list to one kind; the folders with nothing left in them are hidden too.

use std::collections::HashMap;
use std::path::PathBuf;

use eframe::egui::{self, Align, Key, Layout, Modifiers, Pos2, Rect, RichText, Sense, Stroke, Ui, UiBuilder, Vec2};
use le_core::maps::MapDef;
use le_core::project::Project;

use super::sidebar::{MapList, Tree};
use crate::app::document::ImageSession;
use crate::compare::link::map_state::{self, MapState, Side};
use crate::compare::maps::enabled_maps_for;
use crate::grid::HexGrid;
use crate::maps_ui::{self, BrowseRow};
use crate::{kit, theme};

pub(super) mod select;
use select::{Click, Selection};

/// Width of a list beside a file, before the Text size.
const LIST_W: f32 = 230.0;
/// Room left of each map row for its mark.
const GUTTER: f32 = 14.0;

/// What a list shows of its maps: all of them, or one kind of mark.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum StateFilter {
    #[default]
    All,
    /// Only maps the other project lacks.
    Missing,
    /// Only maps that differ from the other project's.
    Differs,
}

impl StateFilter {
    /// Does a map with this mark stay in the list? Maps with no mark yet
    /// (before the first calculation) are only kept by "All".
    fn keeps(self, state: Option<MapState>) -> bool {
        match self {
            StateFilter::All => true,
            StateFilter::Missing => state == Some(MapState::Missing),
            StateFilter::Differs => state == Some(MapState::Differs),
        }
    }
}

/// What the marks were worked out from: when any of it changes they are
/// worked out again.
#[derive(PartialEq)]
struct StateKey {
    offset: i64,
    sides: [SideKey; 2],
}

#[derive(PartialEq)]
struct SideKey {
    root: PathBuf,
    session: ImageSession,
    revision: u64,
    len: usize,
    generation: u64,
    element: usize,
}

impl SideKey {
    fn of(project: &Project, grid: &HexGrid) -> Self {
        SideKey {
            root: project.root().to_path_buf(),
            session: grid.session,
            revision: grid.image.revision(),
            len: grid.image.len(),
            generation: project.pack_generation(),
            element: grid.element_index,
        }
    }
}

/// The state of the two lists: marks, selections and chips.
#[derive(Default)]
pub(super) struct SideLists {
    key: Option<StateKey>,
    /// Each project's enabled maps of the shown element, in list order.
    defs: [Vec<MapDef>; 2],
    /// The mark of each map, by map ID, as the other project sees it.
    states: [HashMap<String, MapState>; 2],
    /// How many maps are missing, differ and are the same, per side.
    counts: [[usize; 3]; 2],
    select: [Selection; 2],
    filter: [StateFilter; 2],
    /// The list last clicked: it takes Ctrl+A.
    focus: Option<usize>,
    /// Where each list was drawn last frame (to tell which one a click is in).
    panels: [Option<Rect>; 2],
    /// A ribbon command waiting for the marks of its side.
    pending: Option<(usize, MapState)>,
}

/// What the lists ask of the compare window after a frame.
#[derive(Default)]
pub(super) struct SideOutput {
    /// The "Close map list" button was pressed.
    pub close: bool,
    /// Show this address of side `0` or `1` in its hex view.
    pub jump: Option<(usize, usize)>,
    /// A transfer button was pressed: the side copied from, and whether
    /// Shift was held (skip the box and repeat the last choices).
    pub transfer: Option<(usize, bool)>,
}

impl SideLists {
    /// Forget everything (the sides are not two separate projects).
    pub(super) fn clear(&mut self) {
        *self = SideLists::default();
    }

    /// Work out the marks, unless nothing they depend on has changed. Cheap
    /// when nothing changed (a few comparisons); otherwise a pass over the
    /// maps' own cells only, never the whole file.
    pub(super) fn prepare(&mut self, sources: [Option<(&Project, &HexGrid, Option<&str>)>; 2], offset: i64) {
        let [Some((pa, ga, _)), Some((pb, gb, _))] = sources else {
            self.clear();
            return;
        };
        let key = StateKey { offset, sides: [SideKey::of(pa, ga), SideKey::of(pb, gb)] };
        if self.key.as_ref() != Some(&key) {
            let defs = [enabled_maps_for(pa, ga.element_index), enabled_maps_for(pb, gb.element_index)];
            let a = Side { maps: &defs[0], bytes: ga.image.data() };
            let b = Side { maps: &defs[1], bytes: gb.image.data() };
            // From A the other file is `offset` further on; from B it is `-offset`.
            self.states = [map_state::states(a, b, offset), map_state::states(b, a, -offset)];
            self.defs = defs;
            for side in 0..2 {
                let mut counts = [0; 3];
                for state in self.states[side].values() {
                    counts[match state {
                        MapState::Missing => 0,
                        MapState::Differs => 1,
                        MapState::Same => 2,
                    }] += 1;
                }
                self.counts[side] = counts;
                let known = &self.states[side];
                self.select[side].retain(|id| known.contains_key(id));
            }
            self.key = Some(key);
        }
        if let Some((side, state)) = self.pending.take() {
            self.select_state(side, state);
        }
    }

    /// Select every map of `side` with this mark (the ribbon's "Select
    /// missing maps" and "Select differing maps"): all of that project's maps
    /// in enabled map sets, whatever the search and the folds hide.
    pub(super) fn select_state(&mut self, side: usize, state: MapState) {
        let ids: Vec<String> =
            self.defs[side].iter().filter(|m| self.states[side].get(&m.map_id) == Some(&state)).map(|m| m.map_id.clone()).collect();
        self.select[side].replace(ids);
        self.focus = Some(side);
    }

    /// Ask for [`SideLists::select_state`] as soon as the marks are there
    /// (the list may have to be switched on first).
    pub(super) fn select_state_soon(&mut self, side: usize, state: MapState) {
        self.pending = Some((side, state));
    }

    /// The selected maps of `side` as `(map ID, name)`, in list order.
    pub(super) fn picks(&self, side: usize) -> Vec<(String, String)> {
        self.defs[side].iter().filter(|m| self.select[side].contains(&m.map_id)).map(|m| (m.map_id.clone(), m.name.clone())).collect()
    }

    /// The names of the maps selected in `side`'s list, in list order (tests).
    #[cfg(test)]
    pub(super) fn selected(&self, side: usize) -> Vec<String> {
        self.defs[side].iter().filter(|m| self.select[side].contains(&m.map_id)).map(|m| m.name.clone()).collect()
    }

    /// The mark of the map called `name` (tests).
    #[cfg(test)]
    pub(super) fn state_named(&self, side: usize, name: &str) -> Option<MapState> {
        let m = self.defs[side].iter().find(|m| m.name == name)?;
        self.states[side].get(&m.map_id).copied()
    }

    /// The IDs of the maps a list shows, top to bottom: the rows of its tree
    /// that are maps and pass the chip.
    fn visible_ids(&self, side: usize, tree: &Tree) -> Vec<String> {
        tree.rows
            .iter()
            .filter_map(BrowseRow::map_id)
            .filter(|id| self.filter[side].keeps(self.states[side].get(*id).copied()))
            .map(str::to_string)
            .collect()
    }
}

impl MapList {
    /// Ctrl+A with a list focused selects what it shows. True when it did, so
    /// that the hex view does not also select all.
    pub(super) fn select_all_in_focused_list(&mut self, ctx: &egui::Context) -> bool {
        let Some(side) = self.sides.focus.filter(|_| !self.shared) else { return false };
        if ctx.egui_wants_keyboard_input() || !ctx.input_mut(|i| i.consume_key(Modifiers::COMMAND, Key::A)) {
            return false;
        }
        let order = self.sides.visible_ids(side, &self.trees[side]);
        self.sides.select[side].select_all(&order);
        true
    }

    /// Draw the lists: a strip across the top with the search, the filters
    /// and the legend, then A's list at the left and B's at the right. They
    /// are panels, so what is left in the middle is for the two files.
    pub(super) fn show_sides(
        &mut self,
        ui: &mut Ui,
        titles: [&str; 2],
        grids: &[HexGrid; 2],
        active: usize,
        across: bool,
        writable: [bool; 2],
    ) -> SideOutput {
        let mut out = SideOutput::default();
        let k = le_ui::ribbon::scale();
        // A press tells which list has the focus (it takes Ctrl+A).
        if let Some(at) = ui.input(|i| i.pointer.any_pressed().then(|| i.pointer.interact_pos()).flatten()) {
            self.sides.focus = (0..2).find(|s| self.sides.panels[*s].is_some_and(|r| r.contains(at)));
        }
        let fill = ui.visuals().panel_fill;
        let frame = || egui::Frame::new().fill(fill).inner_margin(6);
        egui::Panel::top("compare-map-list-controls").frame(frame()).show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(RichText::new("Maps").font(crate::chrome::semibold(15.0)));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    out.close = kit::mini(ui, crate::chrome::icon::CLOSE, "Close map list", false, true).clicked();
                });
            });
            let hidden = self.trees.iter().map(|t| t.cache.hidden.len()).sum();
            self.controls.show(ui, hidden, "Each side uses its own ECU family.");
            legend(ui);
        });

        // Leave room for both files: the lists give way before the files do.
        let need = if across { 380.0 } else { 240.0 };
        let max_each = ((ui.available_width() - need) / 2.0).max(160.0);
        let width = (LIST_W * k).min(max_each);
        for side in 0..2 {
            let id = ["compare-map-list-a", "compare-map-list-b"][side];
            let panel = if side == 0 { egui::Panel::left(id) } else { egui::Panel::right(id) };
            let shown = panel.resizable(true).default_size(width).min_size(160.0_f32.min(max_each)).max_size(max_each).frame(frame());
            let response = shown.show(ui, |ui| {
                let tree = &mut self.trees[side];
                let context = PanelContext {
                    side,
                    title: titles[side],
                    other_title: titles[1 - side],
                    active: active == side,
                    target_writable: writable[1 - side],
                };
                list_panel(ui, &context, tree, &mut self.sides, &grids[side])
            });
            self.sides.panels[side] = Some(response.response.rect);
            if let Some(at) = response.inner.jump {
                out.jump = Some((side, at));
            }
            if let Some(shift) = response.inner.transfer {
                out.transfer = Some((side, shift));
            }
        }
        out
    }
}

/// What one list needs to know besides its rows.
struct PanelContext<'a> {
    side: usize,
    title: &'a str,
    other_title: &'a str,
    active: bool,
    /// The project the maps would go to takes edits.
    target_writable: bool,
}

#[derive(Default)]
struct PanelOut {
    jump: Option<usize>,
    /// The transfer button was pressed; true with Shift.
    transfer: Option<bool>,
}

/// The letter of a side.
fn letter(side: usize) -> &'static str {
    ["A", "B"][side]
}

/// One list: its heading, transfer button, chips and rows.
fn list_panel(ui: &mut Ui, cx: &PanelContext<'_>, tree: &mut Tree, lists: &mut SideLists, grid: &HexGrid) -> PanelOut {
    let p = theme::pal();
    let k = le_ui::ribbon::scale();
    let side = cx.side;
    let (me, other) = (letter(side), letter(1 - side));
    let mut out = PanelOut::default();

    // The heading: the side's badge, the project, and how many maps.
    ui.horizontal(|ui| {
        kit::side_badge(ui, me, cx.active);
        let count = format!("{} map{}", tree.count, if tree.count == 1 { "" } else { "s" });
        let room = (ui.available_width() - 70.0).max(1.0);
        ui.scope(|ui| {
            ui.set_max_width(room);
            ui.add(egui::Label::new(RichText::new(cx.title).font(crate::chrome::semibold(12.5 * k)).color(p.ink)).truncate())
                .on_hover_text(cx.title);
        });
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            ui.small(count);
        });
    });

    // The transfer button: what is selected here goes to the other project.
    let selected = lists.select[side].len();
    let text = if side == 0 { format!("Transfer to {other} →") } else { format!("← Transfer to {other}") };
    let why_not = if !cx.target_writable {
        Some(format!("{} is read-only, so nothing can be copied into it.", cx.other_title))
    } else if selected == 0 {
        Some(format!("Select maps of {me} first: click, Ctrl+click or Shift+click a map, or use Select missing maps in the ribbon."))
    } else {
        None
    };
    let button =
        egui::Button::new(RichText::new(&text).font(crate::chrome::semibold(12.5 * k))).min_size(Vec2::new(ui.available_width(), 24.0 * k));
    let response = ui.add_enabled(why_not.is_none(), button);
    let response = match &why_not {
        Some(why) => response.on_disabled_hover_text(why),
        None => response.on_hover_text(format!(
            "Open the Transfer values box for the {selected} selected map{} of {me}, to go into {other}. Shift+click skips the box and repeats the last choices.",
            if selected == 1 { "" } else { "s" }
        )),
    };
    if response.clicked() {
        out.transfer = Some(ui.input(|i| i.modifiers.shift));
    }

    // The chips narrow the list; the line under them says what is selected.
    let [missing, differs, _] = lists.counts[side];
    let chips = [
        (StateFilter::All, "All".to_string(), format!("Show all maps of {me}"), format!("Show every map of {me}")),
        (
            StateFilter::Missing,
            format!("Missing in {other}"),
            format!("Show maps of {me} missing in {other}"),
            format!("Show the maps of {me} that {other} has no map for ({missing})"),
        ),
        (
            StateFilter::Differs,
            "Differs".to_string(),
            format!("Show maps of {me} that differ from {other}"),
            format!("Show the maps of {me} that {other} has with other values ({differs})"),
        ),
    ];
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = Vec2::new(2.0, 2.0);
        for (value, text, name, tip) in chips {
            if kit::mini_text(ui, &text, &name, lists.filter[side] == value, true).on_hover_text(tip).clicked() {
                lists.filter[side] = value;
            }
        }
    });
    ui.horizontal(|ui| {
        ui.label(RichText::new(format!("{selected} selected")).small().color(p.muted));
        if selected > 0 && kit::mini_text(ui, "Clear", &format!("Clear the selection in {me}"), false, true).clicked() {
            lists.select[side].clear();
        }
    });
    ui.separator();

    if tree.rows.is_empty() {
        ui.weak(if tree.controls.filtering() { "No matching maps." } else { "No maps in enabled packs." });
        return out;
    }
    let shown = Shown::of(&tree.rows, lists.filter[side], &lists.states[side]);
    if shown.len() == 0 {
        ui.weak("No maps of this kind.");
        return out;
    }

    let width = maps_ui::address_width(ui, grid);
    let active_id = grid.active_map().map(|m| m.map_id.as_str());
    ui.spacing_mut().item_spacing.y = 0.0;
    let Tree { rows, folded, search_folded, folds_changed, controls, last_active, .. } = tree;
    let folded = if controls.filtering() { search_folded } else { folded };
    let mut scroll = egui::ScrollArea::vertical().id_salt(("side-list", side)).auto_shrink(false);
    if last_active.as_deref() != active_id {
        *last_active = active_id.map(String::from);
        if let Some(id) = active_id
            && let Some(i) = (0..shown.len()).position(|i| rows[shown.get(i)].map_id() == Some(id))
        {
            // Reveal a map reached from the file strip or keyboard.
            scroll = scroll.vertical_scroll_offset((i as f32 * maps_ui::LIST_ROW_H - ui.available_height() * 0.5).max(0.0));
        }
    }
    let mut clicked: Option<(String, Click)> = None;
    let states = &lists.states[side];
    let selection = &lists.select[side];
    scroll.show_rows(ui, maps_ui::LIST_ROW_H, shown.len(), |ui, visible| {
        for i in visible {
            let row = &rows[shown.get(i)];
            let BrowseRow::Map { id, text, .. } = row else {
                if row.clicked(ui, width, &grid.colours, active_id, folded)
                    && let BrowseRow::Heading { key, .. } = row
                {
                    if !folded.remove(key) {
                        folded.insert(key.clone());
                    }
                    *folds_changed = true;
                    ui.ctx().request_repaint();
                }
                continue;
            };
            // The mark sits in a gutter left of the row.
            let (full, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), maps_ui::LIST_ROW_H), Sense::hover());
            let gutter = Rect::from_min_size(full.min, Vec2::new(GUTTER, full.height()));
            let body = Rect::from_min_max(Pos2::new(full.left() + GUTTER, full.top()), full.max);
            let state = states.get(id).copied();
            if let Some(state) = state {
                paint_mark(ui, gutter.center(), state);
                let tip = ui.interact(gutter, ui.scope_id().with(("side-mark", side, id)), Sense::hover());
                let sentence = state.sentence(other);
                tip.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, true, format!("{text}: {sentence}")));
                tip.on_hover_text(sentence);
            }
            let response = ui
                .scope_builder(UiBuilder::new().max_rect(body).id_salt(("side-row", id)), |ui| {
                    row.show_map(ui, width, &grid.colours, selection.contains(id))
                })
                .inner;
            let Some(response) = response else { continue };
            if active_id == Some(id.as_str()) {
                ui.painter().rect_stroke(body, 4.0, Stroke::new(1.0, p.accent), egui::StrokeKind::Inside);
            }
            if response.clicked() {
                let (command, shift) = ui.input(|i| (i.modifiers.command, i.modifiers.shift));
                clicked = Some((id.clone(), Click::of(command, shift)));
            }
        }
    });
    if let Some((id, how)) = clicked {
        let order = lists.visible_ids(side, tree);
        let jump = lists.select[side].click(&id, how, &order);
        lists.focus = Some(side);
        if jump && let Some(map) = lists.defs[side].iter().find(|m| m.map_id == id) {
            out.jump = Some(map.extent().start);
        }
    }
    out
}

/// The rows a list shows once a chip is on.
enum Shown {
    /// Every row of the tree.
    All(usize),
    /// These rows of the tree, in order.
    Some(Vec<usize>),
}

impl Shown {
    fn of(rows: &[BrowseRow], filter: StateFilter, states: &HashMap<String, MapState>) -> Shown {
        if filter == StateFilter::All {
            return Shown::All(rows.len());
        }
        Shown::Some(visible_rows(rows, |id| filter.keeps(states.get(id).copied())))
    }

    fn len(&self) -> usize {
        match self {
            Shown::All(n) => *n,
            Shown::Some(v) => v.len(),
        }
    }

    /// The tree row at position `i` of what is shown.
    fn get(&self, i: usize) -> usize {
        match self {
            Shown::All(_) => i,
            Shown::Some(v) => v[i],
        }
    }
}

/// The indexes of the rows to keep when only some maps stay: the maps `keep`
/// accepts, and the headings (packs, folders) that still have one of them
/// below. Rows come in tree order, a heading before what is in it, and a
/// heading's contents end at the next heading as shallow as itself or
/// shallower.
pub(super) fn visible_rows(rows: &[BrowseRow], keep: impl Fn(&str) -> bool) -> Vec<usize> {
    const DEPTHS: usize = 32;
    // `reach[d]`: a kept row follows, before any heading of depth `d` or shallower.
    let mut reach = [false; DEPTHS];
    let mut kept = Vec::new();
    for (i, row) in rows.iter().enumerate().rev() {
        let stays = match row.map_id() {
            Some(id) => {
                let stays = keep(id);
                if stays {
                    reach = [true; DEPTHS];
                }
                stays
            }
            None => {
                let d = row.depth().min(DEPTHS - 1);
                let stays = reach[d];
                // This heading ends the contents of every heading as deep or deeper.
                for r in &mut reach[d..] {
                    *r = false;
                }
                if stays {
                    for r in &mut reach[..d] {
                        *r = true;
                    }
                }
                stays
            }
        };
        if stays {
            kept.push(i);
        }
    }
    kept.reverse();
    kept
}

/// The mark of one map: a hollow amber ring when missing in the other
/// project, a blue dot when it differs, a green dot when it is the same.
fn paint_mark(ui: &Ui, centre: Pos2, state: MapState) {
    let p = theme::pal();
    let painter = ui.painter();
    match state {
        MapState::Missing => {
            painter.circle_stroke(centre, 4.0, Stroke::new(1.6, p.warning()));
        }
        MapState::Differs => {
            painter.circle_filled(centre, 4.0, p.accent);
        }
        MapState::Same => {
            painter.circle_filled(centre, 3.0, p.success());
        }
    }
}

/// One line explaining the marks.
fn legend(ui: &mut Ui) {
    let p = theme::pal();
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing.x = 10.0;
        ui.label(RichText::new("Marks, against the other file:").small().color(p.muted));
        for (state, text, tip) in [
            (MapState::Same, "same", "The other project has a map at this address with equal values"),
            (MapState::Differs, "differs", "The other project has a map at this address with other values"),
            (MapState::Missing, "missing", "The other project has no map at this address"),
        ] {
            let galley = ui.painter().layout_no_wrap(text.to_string(), egui::FontId::proportional(11.0), p.muted);
            let (rect, response) = ui.allocate_exact_size(Vec2::new(14.0 + galley.size().x, 16.0), Sense::hover());
            paint_mark(ui, rect.left_center() + Vec2::new(5.0, 0.0), state);
            ui.painter().galley(Pos2::new(rect.left() + 14.0, rect.center().y - galley.size().y / 2.0), galley, p.muted);
            response.on_hover_text(tip);
        }
    });
}
