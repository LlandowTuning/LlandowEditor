//! The map window: a header band, one toolbar of icons, the table with a 2D
//! or 3D graph beside it, and a status bar.
//!
//! - **Header:** the map's name over its address, storage, conversion and
//!   size, with arrows to the previous and next map of its pack.
//! - **Toolbar:** what is shown (table, 2D, 3D; now, original, difference,
//!   percent), the edits on the selection, the clipboard, the entry line, and
//!   a menu for what is used less often.
//! - **Body:** the table and the graph together, with a bar between them to
//!   drag; a short table (a curve) sits above its graph, a taller one beside it.
//! - **Status bar:** where the cursor is on the axes, its value against the
//!   original, and the smallest, largest, mean and sum of the selection.
//!
//! A single value or a flag has none of that: it opens as a small card with
//! the value, steps, a slider and the entry line.
//!
//! Over the window, Shift+wheel steps the selected values, a notch a step, and
//! Alt+wheel makes the table's text larger or smaller.

use eframe::egui::{Align, CornerRadius, CursorIcon, FontFamily, Layout, Margin, RichText, UiBuilder};

use super::table_edit::{Interpolation, TableAction, smoothing};
use super::*;
use crate::maps_ui::icons::{self as icons, Icon};
use crate::selection_look::{OUTLINE, Sides, hue_on, ink_on, mark_on};
use crate::theme::pal;

mod print;
/// Cells coloured by their percent change from the original.
mod shading;
pub(super) use print::PrintAsk;

const HEADER_H: f32 = 40.0;
const STATUS_H: f32 = 22.0;
const NOTE_H: f32 = 20.0;
const CAPTION_H: f32 = 18.0;
/// The bar between the table and the graph.
const DIVIDER: f32 = 7.0;
/// The least width of a single value's card.
const SINGLE_W: f32 = 380.0;

/// A cell whose value went up, or down, when the cells are coloured by
/// change: the raised or the lowered colour of the colour set in use.
pub(super) fn change_colour(raised: bool) -> Color32 {
    let set = crate::theme::colours();
    if raised { set.raised } else { set.lowered }
}

/// How a map window colours its cells.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum CellColours {
    /// Low to high, in the colour set's value colours (blue to red unless changed).
    #[default]
    Value,
    /// Only the cells that differ from the original, in the colour set's
    /// raised and lowered colours (red and blue unless changed).
    Change,
    /// The same, the stronger the larger the change is as a share of the original value.
    Percent,
    Off,
}

impl CellColours {
    fn label(self) -> &'static str {
        match self {
            CellColours::Value => "By value, low to high",
            CellColours::Change => "By change from the original",
            CellColours::Percent => "By percent change from the original",
            CellColours::Off => "No colours",
        }
    }
}

/// The value range of what a table shows, for its cell colours.
pub(super) struct Scale {
    /// (image revision, what is shown) it was worked out for.
    key: (u64, Show),
    lo: f64,
    hi: f64,
    /// The largest change from the original, in shown units.
    change: f64,
    /// The largest change from the original, in percent of the original value.
    percent: f64,
}

/// The names of the maps before and after a window's map in its pack, for the
/// header's arrows.
#[derive(Default)]
pub(super) struct Neighbours {
    pub previous: Option<String>,
    pub next: Option<String>,
    /// The symbols that feed the map (its `inputs`): what each is for, and the
    /// symbol as "name (ID), RAM 0x..." for the hover text.
    pub inputs: Vec<(&'static str, String)>,
    /// The map's flag in the project: to check, done or none.
    pub flag: Option<le_core::project::map_flags::Flag>,
}

/// The graph a window shows: none (`Table`), 2D or 3D. A curve has no surface,
/// so it shows as 2D.
pub(super) fn graph_of(map: &MapDef, win: &MapWindow) -> MapView {
    match win.view {
        MapView::Surface if map.rows < 2 || map.columns < 2 => MapView::Curve,
        v => v,
    }
}

/// A short table (a curve, or a few rows) sits above its graph; a taller one beside it.
fn stacks(map: &MapDef) -> bool {
    map.rows <= 4
}

/// The table's measures: its font, the size of a cell and the axis values.
pub(super) struct Metrics {
    font: FontId,
    char_w: f32,
    row_h: f32,
    cell_w: f32,
    head_w: f32,
    /// The whole table, with its axis row and column.
    total: Vec2,
    /// The space over the text in a row.
    pad: f32,
    /// The rows have their breakpoints beside them (a single row that only
    /// counts has none to show).
    row_heads: bool,
    x_vals: Vec<f64>,
    y_vals: Vec<f64>,
    xd: usize,
    yd: usize,
}

fn axis_text(map: &MapDef, dir: maps::AxisDir, index: usize, v: f64, d: usize) -> String {
    map.axis_text(dir, index, v, d)
}

pub(super) fn metrics(ctx: &egui::Context, map: &MapDef, show: Show, image: &le_core::Image, zoom: f32) -> Metrics {
    let font = FontId::monospace(12.0 * zoom);
    let char_w = ctx.fonts_mut(|f| f.glyph_width(&font, '0'));
    let row_h = (18.0 * zoom).round();
    let x_vals = map.axis_values(maps::AxisDir::X, image);
    let y_vals = map.axis_values(maps::AxisDir::Y, image);
    let (xd, yd) = (map.x_axis.digits(), map.y_axis.digits());
    let width = |dir, values: &[f64], digits| {
        values.iter().enumerate().map(|(i, &v)| axis_text(map, dir, i, v, digits).chars().count()).max().unwrap_or(1)
    };
    let axis_chars = width(maps::AxisDir::X, &x_vals, xd);
    let cell_w = (map.cell_chars(show).max(axis_chars).max(3) as f32 + 1.5) * char_w;
    let row_heads = map.rows > 1 || !matches!(map.y_axis.source, maps::AxisSource::Index) || map.axis_label(maps::AxisDir::Y, 0).is_some();
    let head_w = if row_heads { (width(maps::AxisDir::Y, &y_vals, yd).max(3) as f32 + 1.5) * char_w } else { char_w * 0.5 };
    let total = Vec2::new(head_w + map.columns as f32 * cell_w, row_h * (map.rows as f32 + 1.0));
    Metrics { font, char_w, row_h, cell_w, head_w, total, pad: (2.0 * zoom).round(), row_heads, x_vals, y_vals, xd, yd }
}

/// The table's text size, 1.0 = normal: its limits and the step per wheel notch.
const ZOOM_MIN: f32 = 0.6;
const ZOOM_MAX: f32 = 2.5;
const ZOOM_STEP: f32 = 1.1;

/// Shift+wheel over the window steps the selected values, a notch a step;
/// Alt+wheel makes the table's text larger or smaller. The wheel is taken
/// either way, so the table does not scroll as well. True when it was used.
fn wheel(ui: &mut Ui, map: &MapDef, win: &mut MapWindow, grid: &mut HexGrid) -> bool {
    if !win.rect.is_some_and(|r| ui.rect_contains_pointer(r)) {
        return false;
    }
    let (step, zoom, now) = ui.input(|i| {
        let (mut step, mut zoom) = (0.0f32, 0.0f32);
        for e in &i.events {
            if let egui::Event::MouseWheel { unit, delta, modifiers, .. } = e {
                // egui may report Shift+wheel as sideways, so take either.
                let notches = match unit {
                    egui::MouseWheelUnit::Point => (delta.x + delta.y) / 50.0,
                    _ => delta.x + delta.y,
                };
                if modifiers.alt || i.modifiers.alt {
                    zoom += notches;
                } else if win.writable && (modifiers.shift || i.modifiers.shift) {
                    step += notches;
                }
            }
        }
        (step, zoom, i.time)
    });
    let used = step != 0.0 || zoom != 0.0;
    if used {
        // egui spreads a notch over a few frames: all of it is ours.
        win.wheel_until = now + 0.3;
    }
    if now < win.wheel_until {
        ui.input_mut(|i| i.smooth_scroll_delta = Vec2::ZERO);
    }
    if zoom != 0.0 && map.cells() > 1 {
        win.zoom = (win.zoom * ZOOM_STEP.powf(zoom)).clamp(ZOOM_MIN, ZOOM_MAX);
        if (win.zoom - 1.0).abs() < 0.03 {
            win.zoom = 1.0;
        }
    }
    if step != 0.0 {
        // Touchpads send less than a notch at a time.
        win.wheel_part += step;
        let whole = win.wheel_part.trunc();
        if whole != 0.0 {
            win.wheel_part -= whole;
            win.confirm = None;
            win.note = None;
            run(map, win, grid, Op::Step(whole as i64));
        }
    }
    used
}

/// The names and units of the axes, as a line over the table: `→` for the
/// columns' axis, `↓` for the rows'.
fn axes_caption(map: &MapDef) -> Option<String> {
    let part = |dir: maps::AxisDir, arrow: &str, along: u32| {
        let a = map.axis(dir);
        let (n, u) = (a.name.trim(), a.unit.trim());
        (along > 1 && !(n.is_empty() && u.is_empty())).then(|| {
            if u.is_empty() {
                format!("{arrow} {n}")
            } else if n.is_empty() {
                format!("{arrow} {u}")
            } else {
                format!("{arrow} {n} ({u})")
            }
        })
    };
    let parts: Vec<String> =
        [part(maps::AxisDir::X, "→", map.columns), part(maps::AxisDir::Y, "↓", map.rows)].into_iter().flatten().collect();
    (!parts.is_empty()).then(|| parts.join("      "))
}

/// The size a map's window opens at: its table in full where the screen
/// allows, with room for the graph beside or under it.
pub(super) fn default_size(ctx: &egui::Context, map: &MapDef, win: &MapWindow, image: &le_core::Image) -> Vec2 {
    let m = metrics(ctx, map, win.show(map), image, win.zoom);
    let caption = if axes_caption(map).is_some() { CAPTION_H } else { 0.0 };
    let table = m.total + Vec2::new(22.0, 22.0 + caption);
    let body = if graph_of(map, win) == MapView::Table {
        table
    } else if !win.table {
        Vec2::new(520.0, 320.0)
    } else if stacks(map) {
        Vec2::new(table.x.max(520.0), table.y + 240.0)
    } else {
        Vec2::new(table.x + 340.0, table.y.max(280.0))
    };
    let size = body + Vec2::new(12.0, HEADER_H + 36.0 + STATUS_H + description::room(map, win, body.x));
    let screen = ctx.content_rect().size();
    Vec2::new(size.x.clamp(620.0, (screen.x - 80.0).clamp(620.0, 1180.0)), size.y.clamp(280.0, (screen.y - 120.0).clamp(280.0, 720.0)))
}

/// The width of a single value's card: enough for its name, within limits.
pub(super) fn single_width(ctx: &egui::Context, map: &MapDef) -> f32 {
    let name = ctx.fonts_mut(|f| f.layout_no_wrap(map.name.clone(), name_font(), Color32::BLACK).size().x);
    (name + 4.0 * icons::BUTTON + 136.0).clamp(SINGLE_W, 600.0)
}

fn name_font() -> FontId {
    FontId::new(13.5, FontFamily::Name("semibold".into()))
}

/// The map window's contents. Returns whether it was interacted with (so it
/// takes the keyboard).
pub(super) fn map_window(
    ui: &mut Ui,
    map: &MapDef,
    win: &mut MapWindow,
    grid: &mut HexGrid,
    focused: bool,
    project: &Project,
    near: &Neighbours,
    checkpoints: &mut checkpoint::Checkpoints,
) -> bool {
    let (rows, cols) = (map.rows as usize, map.columns as usize);
    win.cursor = (win.cursor.0.min(rows - 1), win.cursor.1.min(cols - 1));
    win.anchor = win.anchor.map(|(r, c)| (r.min(rows - 1), c.min(cols - 1)));
    win.settle_picked(rows, cols);
    let previous_cursor = win.cursor;
    // A held peek key shows the Original or the difference in the window that has the keyboard.
    win.peek = if focused { crate::peek::held(ui.ctx()) } else { None };
    // The header, the bars and the body lie against each other.
    ui.spacing_mut().item_spacing.y = 0.0;
    if map.cells() == 1 && win.native.is_none() {
        ui.set_width(single_width(ui.ctx(), map));
    }
    // Checkpoints in the header can restore values before the table is shown.
    win.refresh_axis_guard(map, project);
    // Keep identity, properties and checkpoints tied to the native definition.
    let mut took = header(ui, map, win, focused, near, grid, project, checkpoints);
    let display = units::view(win, map, project.pack_generation());
    let map = display.as_deref().unwrap_or(map);
    table_edit::refresh_target(map, win, grid, project);
    took |= table_edit::run_asked(ui.ctx(), map, win, grid);
    // Before anything that scrolls, so that a wheel turn taken here moves nothing.
    took |= wheel(ui, map, win, grid);
    took |= description::strip(ui, map, win, project);
    if project.pack(&win.pack_id).is_some_and(Pack::is_source) {
        took |= source_strip(ui, map, win, project.is_writable());
    } else {
        if win.writable {
            took |= potential_strip(ui, map, win, grid);
        }
        read_only_strip(ui, map, win.units.alternative());
        table_edit::in_step_strip(ui, win);
    }
    if map.cells() == 1 {
        egui::Frame::new().inner_margin(Margin::symmetric(10, 8)).show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 5.0;
            took |= single_item(ui, map, win, grid);
            took |= review_entry(ui, map, win, grid);
            took |= table_edit::paste_box(ui, map, win, grid, project);
            if let Some(note) = &win.note {
                ui.colored_label(NOTE, note);
            }
            took |= held_change(ui, map, win, grid);
        });
    } else {
        egui::Frame::new().inner_margin(Margin::symmetric(6, 4)).show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 3.0;
            took |= toolbar(ui, map, win, grid);
            took |= review_entry(ui, map, win, grid);
            took |= win.analysis.controls(ui, win.cursor, map.columns as usize);
            took |= flow::panel(ui, map, win, project, &grid.image);
            took |= axis_edit_box(ui, map, win, grid, project);
            took |= resample_box(ui, map, win, grid, project);
            took |= table_edit::fill_box(ui, map, win, grid);
            took |= table_edit::paste_box(ui, map, win, grid, project);
            took |= table_edit::select_box(ui, map, win, grid);
            took |= table_edit::axis_box(ui, map, win, grid, project);
            took |= held_change(ui, map, win, grid);
        });
        if win.view != MapView::Surface {
            win.surface.cancel();
        }
        took |= body(ui, map, win, grid, focused, project);
    }
    // Formula operators also have table shortcuts. A fill stays a preview
    // even while its controls transfer keyboard focus between fields.
    if focused && win.flow.is_none() && win.fill.is_none() && !ui.ctx().text_edit_focused() {
        table_keys(ui, map, win, grid);
    } else {
        // Input went elsewhere in between.
        win.sign = None;
    }
    if win.analysis.follow && previous_cursor != win.cursor {
        win.analysis.visit = true;
    }
    took
}

/// The colour of a note (a refusal, or what was just done).
const NOTE: Color32 = Color32::from_rgb(200, 120, 20);

/// The line under the name: where the map is and how it is stored.
fn meta(map: &MapDef) -> String {
    let mut parts = vec![format!("{:X}", map.address), map.storage.label().to_string()];
    if let Some(b) = map.bits {
        parts.push(b.label().to_string());
    }
    if map.formula.is_some() || map.factor != 1.0 || map.offset != 0.0 || map.pre_offset != 0.0 || map.reciprocal {
        parts.push(map.formula_text());
    }
    if map.cells() > 1 {
        parts.push(map.size_text().to_string());
    }
    if !map.unit.trim().is_empty() {
        parts.push(map.unit.trim().to_string());
    }
    if !map.bounds.is_none() {
        parts.push(format!("bounds {}", map.bounds.label()));
    }
    parts.join("  ·  ")
}

/// [`meta`], then the symbols that feed the map by name: "X: Engine speed  ·  Out: Temp".
fn meta_with_inputs(map: &MapDef, inputs: &[(&'static str, String)]) -> String {
    let mut text = meta(map);
    if !inputs.is_empty() {
        let short: Vec<String> = inputs
            .iter()
            .map(|(role, full)| format!("{}: {}", role.trim_end_matches(" input"), full.split(" (").next().unwrap_or(full)))
            .collect();
        text.push_str("  ·  ");
        text.push_str(&short.join("  ·  "));
    }
    text
}

/// The band along the top: the arrows to the pack's previous and next map,
/// the name over its details, and the close button. The window is moved by it.
fn header(
    ui: &mut Ui,
    map: &MapDef,
    win: &mut MapWindow,
    focused: bool,
    near: &Neighbours,
    grid: &mut HexGrid,
    project: &Project,
    checkpoints: &mut checkpoint::Checkpoints,
) -> bool {
    let p = pal();
    let mut took = false;
    let (rect, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), HEADER_H), Sense::hover());
    let round = ui.visuals().window_corner_radius.nw.saturating_sub(1);
    ui.painter().rect_filled(rect, CornerRadius { nw: round, ne: round, sw: 0, se: 0 }, win.window_colour.band());
    win.window_colour.stripe(ui, rect);
    let edge = if focused { win.window_colour.accent() } else { p.line };
    ui.painter().hline(rect.x_range(), rect.bottom() - 0.5, Stroke::new(1.0, edge));
    let inner = rect.shrink2(Vec2::new(6.0, 0.0));

    let mut left = ui.new_child(UiBuilder::new().max_rect(inner).id_salt("map-head-left").layout(Layout::left_to_right(Align::Center)));
    left.spacing_mut().item_spacing.x = 1.0;
    let tip = |name: &Option<String>, which: &str, key: &str| match name {
        Some(n) => format!("{which} map: {n}  ({key})"),
        None => format!("This is the {} map of its pack", if which == "Previous" { "first" } else { "last" }),
    };
    if icons::button_if(&mut left, near.previous.is_some(), Icon::Previous, "Previous map", &tip(&near.previous, "Previous", "PgUp"))
        .clicked()
    {
        win.step = -1;
        took = true;
    }
    if icons::button_if(&mut left, near.next.is_some(), Icon::Next, "Next map", &tip(&near.next, "Next", "PgDn")).clicked() {
        win.step = 1;
        took = true;
    }
    let text_left = left.cursor().left() + 6.0;

    let mut right = ui.new_child(UiBuilder::new().max_rect(inner).id_salt("map-head-right").layout(Layout::right_to_left(Align::Center)));
    if win.native.is_none() && icons::button(&mut right, Icon::Close, "Close map", "Close this window").clicked() {
        win.open = false;
    }
    took |= checkpoint::menu(&mut right, map, win, grid, project, checkpoints);
    took |= units::menu(&mut right, map, win, project.pack_generation());
    took |= flags::header_button(&mut right, near.flag, win, focused, project.is_writable());
    if map.cells() > 1 && right.button("Analyse").on_hover_text("Link open maps to Llandow Analyser and focus this map").clicked() {
        win.analysis.open = true;
        took = true;
    }
    took |= description::switch(&mut right, map, win);

    // The name and details are painted, not labels: a drag on them moves the window.
    let text = Rect::from_min_max(Pos2::new(text_left, rect.top()), Pos2::new(right.cursor().right(), rect.bottom()));
    let painter = ui.painter().with_clip_rect(text.intersect(ui.clip_rect()));
    painter.text(Pos2::new(text_left, rect.top() + 4.0), Align2::LEFT_TOP, &map.name, name_font(), p.ink);
    let display = units::view(win, map, project.pack_generation());
    let mut details = meta_with_inputs(display.as_deref().unwrap_or(map), &near.inputs);
    if win.units.alternative() || !map.scales.is_empty() {
        details = format!("{}  ·  {details}", win.units.scale());
    }
    painter.text(Pos2::new(text_left, rect.top() + 22.5), Align2::LEFT_TOP, details, FontId::proportional(11.0), p.muted);
    let inputs = near.inputs.iter().map(|(role, text)| format!("{role}: {text}")).collect::<Vec<_>>().join("\n");
    let about = [map.name.trim(), map.description.trim(), map.comment.trim(), inputs.as_str()]
        .into_iter()
        .filter(|t| !t.is_empty())
        .collect::<Vec<_>>()
        .join("\n");
    let sense = if win.native.is_some() { Sense::click_and_drag() } else { Sense::hover() };
    let name = ui.interact(text, ui.scope_id().with("map-head-text"), sense).on_hover_text(about);
    if name.drag_started_by(egui::PointerButton::Primary) {
        ui.ctx().send_viewport_cmd(egui::ViewportCommand::StartDrag);
    }
    took
}

/// A pending entry cannot follow a changed map or selection implicitly.
/// Rebinding only restores focus. Enter still has to propose the edit.
fn review_entry(ui: &mut Ui, map: &MapDef, win: &mut MapWindow, grid: &HexGrid) -> bool {
    let Some(target) = win.stale_entry(map, grid) else { return false };
    let current = table_edit::EntryTarget::describe(map, win.selection(), win.units.scale());
    ui.colored_label(NOTE, "Map or selection changed. Review the entry before pressing Enter.");
    ui.label(format!("Entered for {}\nNow {current}", target.original()));
    let mut took = false;
    ui.horizontal_wrapped(|ui| {
        if ui.add_enabled(win.writable && map.check_writable().is_ok(), egui::Button::new("Use current selection")).clicked() {
            win.bind_entry(map, grid);
            win.confirm = None;
            win.note = None;
            win.focus_entry = true;
            ui.ctx().request_repaint();
            took = true;
        }
        if ui.button("Discard entry").clicked() {
            win.entry.clear();
            win.entry_target = None;
            win.confirm = None;
            win.note = None;
            took = true;
        }
    });
    took
}

/// The entry line: a value for the selected cells, applied with Enter. True
/// when it has the keyboard or was applied.
fn entry_field(ui: &mut Ui, map: &MapDef, win: &mut MapWindow, grid: &mut HexGrid, width: f32) -> bool {
    let mut took = false;
    let entry_id = egui::Id::unique(("map-entry", win.serial, win.units.scale(), &map.unit));
    let opening = std::mem::take(&mut win.focus_entry);
    if opening {
        // Accept the next frame's text immediately, at the end of the new
        // value rather than at the caret left by an earlier entry.
        egui::TextEdit::store_state(ui.ctx(), entry_id, Default::default());
        ui.memory_mut(|m| m.request_focus(entry_id));
    }
    let r = ui
        .add(egui::TextEdit::singleline(&mut win.entry).id(entry_id).desired_width(width).hint_text(win.op.hint()))
        .on_hover_text(win.op.tip());
    r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::TextInput, true, "Map entry"));
    if r.changed() {
        // Appending a digit to a stale entry is not consent to retarget it.
        if win.entry_target.is_none() || win.entry.trim().is_empty() {
            win.bind_entry(map, grid);
        }
        win.confirm = None;
        win.note = None;
    }
    if r.has_focus() || r.gained_focus() {
        took = true;
    }
    if (r.lost_focus() || opening && !r.has_focus()) && ui.input(|i| i.key_pressed(Key::Enter)) {
        // Enter returns focus to the table. The text field already consumed
        // any digits or signs that arrived with it.
        ui.input_mut(|i| i.events.retain(|e| !matches!(e, egui::Event::Text(_))));
        apply_entry(map, win, grid);
        took = true;
    }
    took
}

/// What the entry would store, for the cursor cell (MAP-6); `None` while the
/// entry is empty.
fn entry_preview(map: &MapDef, win: &MapWindow, image: &le_core::Image) -> Option<String> {
    if win.entry.trim().is_empty() {
        return None;
    }
    let held = map.raw_at(image, win.cursor.0, win.cursor.1);
    // What a write of `raw` to the cursor cell would show and store.
    let gives = |raw: u32, clamped: bool| {
        let shown = map.format_value(raw);
        let stored = match map.bits {
            Some(b) => format!("{:X}h in {}", raw & b.low_mask(), b.label()),
            None => {
                let mut bytes = vec![0u8; map.width()];
                map.storage.encode(raw, &mut bytes);
                bytes.iter().map(|b| format!("{b:02X}")).collect()
            }
        };
        let past = if !map.bounds.contains(map.value_of(raw)) { "  (past the map's bounds)" } else { "" };
        format!("gives {shown} {}, stored as {stored}{}{past}", map.unit, if clamped { "  (clipped)" } else { "" }).trim_end().to_string()
    };
    Some(match table_edit::typed_op(map, win, image) {
        // The cursor cell's own shown text: it keeps what it holds.
        Ok(Op::SetRaw(raw)) if held == Some(raw) => gives(raw, false),
        Ok(Op::SetRaw(raw)) => format!("stored as {}", map.format_number(raw)),
        Ok(Op::Set(v)) => match map.try_raw_for(v) {
            Ok((raw, clamped)) => gives(raw, clamped),
            Err(e) => e,
        },
        Ok(_) => format!("on {} cells", win.selected().count()),
        Err(e) => e,
    })
}

/// Source values stay read-only. Properties edits a definition for a personal set.
fn source_strip(ui: &mut Ui, map: &MapDef, win: &mut MapWindow, writable: bool) -> bool {
    let mut took = false;
    egui::Frame::new().fill(ui.visuals().faint_bg_color).inner_margin(Margin::symmetric(10, 4)).show(ui, |ui| {
        ui.horizontal_wrapped(|ui| {
            ui.weak(if map.potential { "Potential map · Read-only" } else { "Source map · Read-only" });
            if writable && ui.button("Map properties…").on_hover_text("Edit the definition and save it to your own map set").clicked() {
                win.requests.request(WindowRequest::Properties);
                took = true;
            }
            if writable && ui.button("Hide map").on_hover_text(HIDE_MAP_TIP).clicked() {
                win.requests.request(WindowRequest::Check { confirm: false });
                took = true;
            }
            if writable && map.potential {
                took |= check_next::button(ui, win, false, true);
            }
        });
    });
    took
}

/// A potential map (found by a detector, not yet checked) says so under the
/// header, with Confirm and Dismiss.
fn potential_strip(ui: &mut Ui, map: &MapDef, win: &mut MapWindow, grid: &HexGrid) -> bool {
    if !map.potential {
        return false;
    }
    let colour = grid.colours.potential;
    let mut took = false;
    egui::Frame::new().fill(colour.gamma_multiply(0.18)).inner_margin(Margin::symmetric(10, 5)).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.horizontal_wrapped(|ui| {
            ui.colored_label(colour, egui::RichText::new("●").strong());
            ui.label("Potential map: found by structure, not yet checked.");
            if ui.button("Confirm").on_hover_text("This is a map: mark it checked").clicked() {
                win.requests.request(WindowRequest::Check { confirm: true });
                took = true;
            }
            took |= check_next::button(ui, win, true, false);
            if ui.button("Dismiss").on_hover_text("Not a map: take it out, and detection will not propose it again").clicked() {
                win.requests.request(WindowRequest::Check { confirm: false });
                took = true;
            }
            took |= check_next::button(ui, win, false, false);
        });
    });
    took
}

/// A read-only map says so under the header.
fn read_only_strip(ui: &mut Ui, map: &MapDef, alternative: bool) {
    // Locked in Properties, or a formula with no way back (the reason is the tooltip).
    let Some(why) = map.locked() else { return };
    egui::Frame::new().fill(ui.visuals().faint_bg_color).inner_margin(Margin::symmetric(10, 4)).show(ui, |ui| {
        ui.set_width(ui.available_width());
        let strip = if alternative {
            "Read-only scale. Check the definition limits, permissions and inverse formula."
        } else if map.read_only {
            "Read-only: edits are refused here. Untick it in Properties to change the map."
        } else {
            "Read-only: this map's formula has no way back to a stored number. Add a \"to stored\" formula in Properties to edit it."
        };
        ui.weak(strip).on_hover_text(why);
    });
}

/// The toolbar and table menu offer the same directions and show which one I uses.
fn interpolation_menu(ui: &mut Ui, map: &MapDef, win: &MapWindow) -> Option<Interpolation> {
    let maps::Edges { top: r0, left: c0, bottom: r1, right: c1 } = win.corners().edges();
    let (wide, tall) = (c1 - c0 >= 2, r1 - r0 >= 2);
    let mut choice = None;
    for (direction, enabled, label, tip) in [
        (Interpolation::Horizontal, wide, "Horizontal", "Select at least three columns. Keep the first and last cells of each row."),
        (Interpolation::Vertical, tall, "Vertical", "Select at least three rows. Keep the first and last cells of each column."),
        (
            Interpolation::Both,
            wide && tall,
            "Both directions",
            "Select at least 3 × 3 cells. Keep the four corners and fill the edges and interior using both axes.",
        ),
    ] {
        let mut button = egui::Button::new(label);
        if enabled && direction == Interpolation::shortcut(win) {
            button = button.shortcut_text("I");
        }
        if ui.add_enabled(enabled, button).on_hover_text(tip).on_disabled_hover_text(tip).clicked() {
            choice = Some(direction);
        }
    }
    ui.separator();
    ui.weak("Use unselected neighbours");
    use maps::selection_fill::{Repair, can_repair};
    for (method, label, tip) in [
        (Repair::Linear, "Linear", "One neighbour on each side. Only the selected values change."),
        (Repair::Cubic, "Cubic", "Two neighbours on each side. Fits a cubic using physical axis coordinates."),
        (Repair::Extrapolate, "Extrapolate edge", "Extend the line through the nearest two unselected cells to the map edge."),
    ] {
        for (along, axis) in [(maps::Along::Rows, "X"), (maps::Along::Columns, "Y")] {
            let enabled = can_repair(map, win.corners(), along, method);
            let button = egui::Button::new(format!("{label} along {axis}"));
            if ui.add_enabled(enabled, button).on_hover_text(tip).on_disabled_hover_text(tip).clicked() {
                choice = Some(Interpolation::Repair(along, method));
            }
        }
    }
    choice
}

fn toolbar(ui: &mut Ui, map: &MapDef, win: &mut MapWindow, grid: &mut HexGrid) -> bool {
    let mut took = false;
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = Vec2::new(1.0, 2.0);
        // --- what is shown ---------------------------------------------------------
        let graph = graph_of(map, win);
        if icons::toggle(ui, Icon::Table, "Table", "The values as a table, with the graph or alone", win.table || graph == MapView::Table)
            .clicked()
        {
            if graph != MapView::Table {
                win.table = !win.table;
            }
            took = true;
        }
        let curve_tip = if win.writable {
            "Each row as a line over the X axis. Drag a point to change its value."
        } else {
            "Each row as a line over the X axis"
        };
        let mut kinds = vec![(MapView::Curve, Icon::Curve, "2D", curve_tip)];
        if map.rows >= 2 && map.columns >= 2 {
            kinds.push((MapView::Surface, Icon::Surface, "3D", "The map as a surface; drag to turn it"));
        }
        for (v, icon, name, tip) in kinds {
            if icons::toggle(ui, icon, name, tip, graph == v).clicked() {
                win.view = if graph == v { MapView::Table } else { v };
                took = true;
            }
        }
        icons::separator(ui);
        took |= display_controls(ui, map, win, grid);
        icons::separator(ui);
        if win.writable {
            // --- the selection ----------------------------------------------------------
            let r = icons::button(
                ui,
                Icon::Interpolate,
                "Interpolate",
                "Interpolate horizontally, vertically or in both directions by axis values",
            );
            egui::Popup::menu(&r).show(|ui| {
                if let Some(direction) = interpolation_menu(ui, map, win) {
                    TableAction::Interpolate(direction).apply(ui, map, win, grid);
                    took = true;
                }
            });
            let options = smoothing::options(ui.ctx());
            let tip = if options == maps::SmoothOptions::default() {
                "Smooth: each selected cell towards its neighbours  (S)".to_owned()
            } else {
                format!("Smooth: each selected cell towards its neighbours ({})", smoothing::describe(&options))
            };
            if icons::button(ui, Icon::Smooth, "Smooth", &tip).clicked() {
                smoothing::smooth(map, win, grid, &options);
                took = true;
            }
            let r = icons::button(ui, Icon::Next, "Smoothing options", "Strength, direction and edges for the Smooth button");
            egui::Popup::menu(&r).close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside).show(|ui| {
                took |= smoothing::options_menu(ui);
            });
            if icons::button(ui, Icon::Restore, "Restore", "Put the selected cells back to the original  (F11)").clicked() {
                TableAction::Restore.apply(ui, map, win, grid);
                took = true;
            }
            icons::separator(ui);
        }
        if icons::button(ui, Icon::Copy, "Copy", "Copy the selected values, for a spreadsheet  (Ctrl+C)").clicked() {
            TableAction::Copy.apply(ui, map, win, grid);
            took = true;
        }
        if win.writable {
            if icons::button(ui, Icon::Paste, "Paste", "Paste values at the cursor cell  (Ctrl+V)").clicked() {
                win.request_paste(ui.ctx(), false);
                took = true;
            }
            icons::separator(ui);
            // --- the entry line ---------------------------------------------------------
            for (op, text, name) in [
                (EntryOp::Set, "=", "Set"),
                (EntryOp::Add, "+", "Add"),
                (EntryOp::Multiply, "×", "Multiply"),
                (EntryOp::Percent, "±%", "Percent change"),
            ] {
                if icons::text_toggle(ui, text, name, op.tip(), win.op == op).clicked() {
                    win.op = op;
                    win.confirm = None;
                    took = true;
                }
            }
            if matches!(win.op, EntryOp::Round | EntryOp::Limit | EntryOp::Shift) {
                // Chosen from the menu or by its key: shown while it is the operation.
                if icons::text_toggle(ui, win.op.label(), win.op.label(), "Click to go back to setting a value", true).clicked() {
                    win.op = EntryOp::Set;
                    win.confirm = None;
                    took = true;
                }
            }
            ui.add_space(3.0);
            took |= entry_field(ui, map, win, grid, 92.0);
            icons::separator(ui);
        }
        // --- the rest ---------------------------------------------------------------
        let r = icons::button(ui, Icon::Colours, "Cell colours", &format!("Cell colours: {}", win.colours.label().to_lowercase()));
        egui::Popup::menu(&r).show(|ui| {
            took |= shading::menu(ui, map, win);
        });
        took |= transpose::button(ui, map, win);
        took |= side_by_side::group_button(ui, win);
        if icons::button(ui, Icon::Properties, "Properties…", "Name, ID, storage, conversion and axes  (Alt+Enter)").clicked() {
            win.requests.request(WindowRequest::Properties);
        }
        let more = if win.writable { "Restore the map, resample, round, limit and more" } else { "View and copy options" };
        let r = icons::button(ui, Icon::More, "More", more);
        egui::Popup::menu(&r).show(|ui| {
            ui.set_min_width(200.0);
            if win.writable {
                if ui.button("Restore map").on_hover_text("Put the whole map back to the original").clicked() {
                    restore_map(map, win, grid, Op::Original);
                    took = true;
                }
                if ui.add_enabled(grid.image.reference().is_some(), egui::Button::new("Restore map from reference")).clicked() {
                    restore_map(map, win, grid, Op::Reference);
                    took = true;
                }
            }
            if ui
                .add_enabled(!map.potential, egui::Button::new("Evaluate map chain…"))
                .on_hover_text("Trace linked lookups and calculations without editing")
                .clicked()
            {
                win.flow = Some(flow::Flow::new(&win.pack_id, map));
                took = true;
            }
            if win.writable {
                took |= table_edit::paste_item(ui, win);
                let tip = "Preview a paste that adds, changes by percent or only raises or lowers values";
                if ui.add(egui::Button::new("Paste special…").shortcut_text("Ctrl+Shift+V")).on_hover_text(tip).clicked() {
                    win.request_paste(ui.ctx(), true);
                    took = true;
                }
                if ui.button("Fill selection…").on_hover_text("Preview a formula or four weighted corner adjustments").clicked() {
                    win.confirm = None;
                    win.pending = None;
                    win.paste_review = None;
                    win.fill = Some(Default::default());
                    took = true;
                }
                if ui.button("Resample…").on_hover_text("Work the values out again on new breakpoints").clicked() {
                    open_resample(map, win, grid);
                    took = true;
                }
                took |= transpose::menu_item(ui, map, win);
                ui.separator();
                for op in [EntryOp::Round, EntryOp::Limit, EntryOp::Shift] {
                    if ui.button(format!("{}…", op.label())).on_hover_text(op.tip()).clicked() {
                        win.op = op;
                        win.entry.clear();
                        win.entry_target = None;
                        win.confirm = None;
                        win.focus_entry = true;
                        took = true;
                    }
                }
                ui.separator();
            }
            took |= table_edit::copy_menu(ui, map, win, grid);
            if ui.button("Copy with axes").on_hover_text("With the axis values as the first row and column").clicked() {
                TableAction::CopyWithAxes.apply(ui, map, win, grid);
                took = true;
            }
            if ui.button("Export as CSV…").on_hover_text("The axis values and the cells as shown, for a spreadsheet").clicked() {
                if let Err(e) = values_csv::from_window(map, win, &grid.image) {
                    win.note = Some(e);
                }
                took = true;
            }
            if ui.button("Select all").on_hover_text("Ctrl+A").clicked() {
                TableAction::SelectAll.apply(ui, map, win, grid);
                took = true;
            }
            took |= table_edit::select_menu(ui, map, win, grid);
            took |= table_edit::axis_menu(ui, map, win, grid);
            ui.separator();
            if ui.button("Print…").on_hover_text("The table as shown, to the printer or a PDF file").clicked() {
                win.requests.request(WindowRequest::Print);
            }
            if ui.button("Show in the hex view").on_hover_text("Go to the map's first byte").clicked() {
                grid.jump(map.address as usize);
            }
            let about = "Alt+wheel over the table makes its text larger or smaller";
            if ui
                .add_enabled(win.zoom != 1.0, egui::Button::new("Normal text size"))
                .on_hover_text(about)
                .on_disabled_hover_text(about)
                .clicked()
            {
                win.zoom = 1.0;
                took = true;
            }
        });
    });
    took
}

/// A change that would clip some cells, waiting for "Apply anyway".
fn held_change(ui: &mut Ui, map: &MapDef, win: &mut MapWindow, grid: &mut HexGrid) -> bool {
    if win.pending.is_none() {
        return false;
    }
    // An edit of a whole bank group lists its maps instead.
    if let Some(took) = table_edit::group_review(ui, map, win, grid) {
        return took;
    }
    let mut took = false;
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 6.0;
        if ui.button("Apply anyway").clicked() {
            table_edit::accept_pending(map, win, grid);
            took = true;
        }
        if ui.button("Leave it").clicked() {
            win.pending = None;
            win.note = None;
            took = true;
        }
    });
    took
}

/// A part of the window with its own layout.
fn pane<R>(ui: &mut Ui, salt: &str, rect: Rect, add: impl FnOnce(&mut Ui) -> R) -> R {
    let mut child = ui.new_child(UiBuilder::new().max_rect(rect).id_salt(salt).layout(Layout::top_down(Align::Min)));
    child.set_clip_rect(rect.intersect(ui.clip_rect()));
    add(&mut child)
}

/// Under the toolbar: the table and the graph, a note when there is one, and
/// the status bar. It takes all the room the window has left.
fn body(ui: &mut Ui, map: &MapDef, win: &mut MapWindow, grid: &mut HexGrid, focused: bool, project: &Project) -> bool {
    let mut took = false;
    let avail = ui.available_rect_before_wrap();
    let full = Rect::from_min_size(avail.min, Vec2::new(avail.width().max(240.0), avail.height().max(150.0)));
    ui.allocate_rect(full, Sense::hover());
    let status = Rect::from_min_max(Pos2::new(full.left(), full.bottom() - STATUS_H), full.max);
    let note_h = if win.note.is_some() { NOTE_H } else { 0.0 };
    let note = Rect::from_min_max(Pos2::new(full.left(), status.top() - note_h), Pos2::new(full.right(), status.top()));
    let area = Rect::from_min_max(full.min, Pos2::new(full.right(), note.top() - 2.0)).shrink2(Vec2::new(6.0, 0.0));
    let m = metrics(ui.ctx(), map, win.show(map), &grid.image, win.zoom);
    let graph = graph_of(map, win);
    if graph == MapView::Table {
        took |= pane(ui, "map-table", area, |ui| table(ui, map, win, grid, focused, project, &m));
    } else if !win.table {
        took |= pane(ui, "map-graph", area, |ui| graph_pane(ui, map, win, grid, graph, project));
    } else {
        let stacked = stacks(map) || area.width() < area.height();
        let span = if stacked { area.height() } else { area.width() };
        // Unless the bar was dragged, the table takes what it needs.
        let caption = if axes_caption(map).is_some() { CAPTION_H } else { 0.0 };
        // Room for a scroll bar only where the other way does not fit.
        let bar = |fits: bool| if fits { 4.0 } else { 16.0 };
        let need = if stacked {
            m.total.y + caption + bar(m.total.x <= area.width())
        } else {
            m.total.x + bar(m.total.y + caption <= area.height())
        };
        let auto = (need / span).clamp(0.1, if stacked { 0.5 } else { 0.75 });
        let cut = (span * win.split.unwrap_or(auto).clamp(0.12, 0.88)).round();
        let (first, bar, second) = if stacked {
            let y = area.top() + cut;
            (
                Rect::from_min_max(area.min, Pos2::new(area.right(), y)),
                Rect::from_min_max(Pos2::new(area.left(), y), Pos2::new(area.right(), y + DIVIDER)),
                Rect::from_min_max(Pos2::new(area.left(), y + DIVIDER), area.max),
            )
        } else {
            let x = area.left() + cut;
            (
                Rect::from_min_max(area.min, Pos2::new(x, area.bottom())),
                Rect::from_min_max(Pos2::new(x, area.top()), Pos2::new(x + DIVIDER, area.bottom())),
                Rect::from_min_max(Pos2::new(x + DIVIDER, area.top()), area.max),
            )
        };
        let r = ui.interact(bar, ui.scope_id().with("map-split"), Sense::click_and_drag());
        r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Splitter, true, "Table and graph divider"));
        if r.hovered() || r.dragged() {
            ui.ctx().set_cursor_icon(if stacked { CursorIcon::ResizeVertical } else { CursorIcon::ResizeHorizontal });
        }
        if r.dragged() {
            if let Some(p) = r.interact_pointer_pos() {
                let at = if stacked { p.y - area.top() } else { p.x - area.left() };
                win.split = Some((at / span).clamp(0.12, 0.88));
            }
            took = true;
        }
        if r.double_clicked() {
            win.split = None;
        }
        let colour = if r.hovered() || r.dragged() { pal().accent } else { pal().line };
        if stacked {
            ui.painter().hline(bar.x_range(), bar.center().y, Stroke::new(1.0, colour));
        } else {
            ui.painter().vline(bar.center().x, bar.y_range(), Stroke::new(1.0, colour));
        }
        r.on_hover_text("Drag to give the table or the graph more room; double-click to fit the table");
        took |= pane(ui, "map-table", first, |ui| table(ui, map, win, grid, focused, project, &m));
        took |= pane(ui, "map-graph", second, |ui| graph_pane(ui, map, win, grid, graph, project));
    }
    if let Some(text) = &win.note {
        pane(ui, "map-note", note.shrink2(Vec2::new(8.0, 0.0)), |ui| {
            ui.add(egui::Label::new(RichText::new(text).color(NOTE)).truncate());
        });
    }
    status_bar(ui, status, map, win, &grid.image, &m);
    took
}

/// Reuse the whole-map range across frames, independently of the scroll position.
fn update_table_scale(map: &MapDef, win: &mut MapWindow, grid: &HexGrid) {
    if win.colours == CellColours::Off {
        return;
    }
    let (rows, cols) = (map.rows as usize, map.columns as usize);
    // Colour scale over the whole map, rebuilt when the bytes or what is shown change.
    let show = win.show(map);
    let key = (grid.image.revision(), show);
    if win.scale.as_ref().is_none_or(|s| s.key != key) {
        let (mut lo, mut hi, mut change) = (f64::MAX, f64::MIN, 0.0f64);
        for r in 0..rows {
            for c in 0..cols {
                if let Some(v) = shown_number(map, show, &grid.image, r, c) {
                    lo = lo.min(v);
                    hi = hi.max(v);
                }
                if let (Some(now), Some(was)) = (map.value_at(&grid.image, r, c), map.original_at(&grid.image, r, c)) {
                    change = change.max((now - was).abs());
                }
            }
        }
        win.scale = Some(Scale { key, lo, hi, change, percent: shading::largest_percent(map, &grid.image) });
    }
}

struct TableView<'a> {
    map: &'a MapDef,
    win: &'a MapWindow,
    grid: &'a HexGrid,
    metrics: &'a Metrics,
    focused: bool,
}

impl TableView<'_> {
    fn paint_visible(&self, ui: &Ui, rect: Rect, viewport: Rect) {
        let Self { map, win, grid, metrics: m, focused } = *self;
        let show = win.show(map);
        let (rows, cols) = (map.rows as usize, map.columns as usize);
        let Metrics { font, char_w, row_h, cell_w, head_w, total, pad, row_heads, x_vals, y_vals, xd, yd } = m;
        let (row_heads, pad) = (*row_heads, *pad);
        let (char_w, row_h, cell_w, head_w, total, xd, yd) = (*char_w, *row_h, *cell_w, *head_w, *total, *xd, *yd);

        let (lo, hi, most) = win.scale.as_ref().map_or((0.0, 0.0, 0.0), |s| (s.lo, s.hi, s.change));
        let most_percent = win.scale.as_ref().map_or(0.0, |s| s.percent);
        let colours = win.colours.on(map);

        let visuals = ui.visuals().clone();
        let mut text = String::new();
        let painter = ui.painter_at(rect.intersect(ui.clip_rect()));
        let origin = rect.min;
        let first_row = ((viewport.min.y / row_h).floor() as usize).saturating_sub(1);
        let last_row = ((viewport.max.y / row_h).ceil() as usize).min(rows);
        let first_col = (((viewport.min.x - head_w) / cell_w).floor().max(0.0) as usize).min(cols);
        let last_col = (((viewport.max.x - head_w) / cell_w).ceil().max(0.0) as usize + 1).min(cols);
        let head_bg = visuals.faint_bg_color;
        // A solid fill, so no value colour shows through a selection and makes it look like its neighbours.
        let sel_fill = visuals.panel_fill.blend(grid.colours.selection);
        let sel_line = if focused { pal().accent } else { pal().muted };
        let area = win.corners().edges();
        let several = (area.top, area.left) != (area.bottom, area.right);
        let several = win.picked().map_or(several, |picked| picked.len() > 1);
        // Thinner when zoomed out, where two points would take the room of the cell's own colour.
        let line = (OUTLINE * win.zoom).round().clamp(1.0, OUTLINE);
        // Column breakpoints along the top, row breakpoints down the left; the
        // changed breakpoints use the same colour as edited cells.
        // Decode each baseline once. Raw words on a cumulative axis can
        // compensate for an earlier change without moving this coordinate.
        let x_base = map.axis_values_in(maps::AxisDir::X, grid.image.baseline());
        let y_base = map.axis_values_in(maps::AxisDir::Y, grid.image.baseline());
        let axis_colour = |dir, i: usize, current| {
            let (now, was) = if dir == maps::AxisDir::X { (x_vals[i], x_base[i]) } else { (y_vals[i], y_base[i]) };
            if now != was && !(now.is_nan() && was.is_nan()) {
                grid.colours.changed
            } else if map.breakpoint_storage_changed(dir, i, &grid.image) {
                pal().accent
            } else if i == current {
                visuals.text_color()
            } else {
                visuals.weak_text_color()
            }
        };
        painter.rect_filled(Rect::from_min_size(origin, Vec2::new(total.x, row_h)), 0.0, head_bg);
        painter.rect_filled(Rect::from_min_size(origin, Vec2::new(head_w, total.y)), 0.0, head_bg);
        for c in first_col..last_col {
            let x = origin.x + head_w + (c as f32 + 1.0) * cell_w - char_w * 0.75;
            let colour = axis_colour(maps::AxisDir::X, c, win.cursor.1);
            let caption = axis_text(map, maps::AxisDir::X, c, x_vals[c], xd);
            painter.text(Pos2::new(x, origin.y + pad), Align2::RIGHT_TOP, caption, font.clone(), colour);
        }
        for r in first_row..last_row {
            let y = origin.y + (r as f32 + 1.0) * row_h;
            if row_heads {
                let colour = axis_colour(maps::AxisDir::Y, r, win.cursor.0);
                painter.text(
                    Pos2::new(origin.x + head_w - char_w * 0.75, y + pad),
                    Align2::RIGHT_TOP,
                    axis_text(map, maps::AxisDir::Y, r, y_vals[r], yd),
                    font.clone(),
                    colour,
                );
            }
            for c in first_col..last_col {
                let cell = Rect::from_min_size(Pos2::new(origin.x + head_w + c as f32 * cell_w, y), Vec2::new(cell_w, row_h));
                let Some(raw) = map.raw_at(&grid.image, r, c) else { continue };
                let original = map.original_raw_at(&grid.image, r, c).unwrap_or(raw);
                let tint = match colours {
                    CellColours::Off => None,
                    CellColours::Percent => shading::percent_tint(map, raw, original, most_percent),
                    CellColours::Value => map
                        .shown(show, raw, original)
                        .map(|v| heat(if hi > lo { ((v - lo) / (hi - lo)) as f32 } else { 0.5 }, visuals.dark_mode)),
                    CellColours::Change => {
                        let d = map.value_of(raw) - map.value_of(original);
                        (d != 0.0 && most > 0.0).then(|| change_colour(d > 0.0).gamma_multiply(0.14 + 0.3 * (d.abs() / most) as f32))
                    }
                };
                // A colour the value table gives stands in for the scale's.
                let named = named_raw(show, raw, original)
                    .filter(|_| win.colours == CellColours::Value)
                    .and_then(|raw| map.colour_of(raw))
                    .map(|[r, g, b]| Color32::from_rgb(r, g, b));
                let selected = win.is_selected(r, c);
                let colour = named.or(tint);
                // What the lines round the cell leave free. Every other mark goes in there.
                let mut inner = cell;
                if selected {
                    // The cell's own colour stays as a strip after the value, where no text comes.
                    let strip = if colour.is_some() { char_w * 0.75 } else { 0.0 };
                    let (fill, own) = cell.split_left_right_at_x(cell.right() - strip);
                    if let Some(colour) = colour {
                        painter.rect_filled(own, 0.0, colour);
                    }
                    painter.rect_filled(fill, 0.0, sel_fill);
                    let sides = Sides { top: r == area.top, right: c == area.right, bottom: r == area.bottom, left: c == area.left };
                    let sides = win.picked().map_or(sides, |picked| table_edit::picked_sides(picked, r, c));
                    sides.paint(&painter, cell, line, sel_line);
                    inner = sides.inside(cell, line);
                    // The outline alone marks a lone cell; among others the cursor has its own box.
                    // It is one point wide, so that the strip shows beside both lines.
                    if several && (r, c) == win.cursor {
                        Sides::ALL.paint(&painter, inner, 1.0, ink_on(pal().ink, sel_fill));
                        inner = inner.shrink(1.0);
                    }
                } else if let Some(colour) = colour {
                    painter.rect_filled(cell.shrink(0.5), 0.0, colour);
                }
                if let Some(overlay) = win.analysis.visible() {
                    overlay.cell(&painter, inner, inner.intersect(cell.shrink(2.0)), r * cols + c, (r, c), selected.then_some(sel_fill));
                }
                if win.copy_marks.contains(&(r, c)) {
                    let mark = if selected { mark_on(pal().accent, sel_fill) } else { pal().accent };
                    let place = inner.intersect(cell.shrink(2.));
                    painter.rect_stroke(place, 2., Stroke::new(2., mark), StrokeKind::Inside);
                    painter.circle_filled(place.left_top() + Vec2::splat(3.), 2.5, mark);
                }
                display_value(map, show, raw, original, &mut text);
                // Coloured by change, the tint says it; otherwise the text does, as in a
                // selected cell, which has only a strip of the tint.
                let changed = raw != original && (selected || !matches!(colours, CellColours::Change | CellColours::Percent));
                let changed_colour = if selected { hue_on(grid.colours.changed, sel_fill) } else { grid.colours.changed };
                let colour = match named {
                    Some(fill) if !selected => legible_on(fill),
                    _ if changed => changed_colour,
                    _ if selected => ink_on(visuals.text_color(), sel_fill),
                    _ => visuals.text_color(),
                };
                painter.text(Pos2::new(cell.right() - char_w * 0.75, cell.top() + pad), Align2::RIGHT_TOP, &text, font.clone(), colour);
                if changed {
                    let (left, right) = (inner.left().max(cell.left() + 2.0), inner.right().min(cell.right() - 2.0));
                    let bottom = inner.bottom() - 0.5;
                    let mark = Rect::from_min_max(Pos2::new(left, bottom - 1.5), Pos2::new(right, bottom));
                    painter.rect_filled(mark, 0.0, changed_colour);
                }
            }
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum TableHit {
    Axis(maps::AxisDir, usize),
    Cell(usize, usize),
}

impl Metrics {
    /// Local coordinates already include the scroll offset. Clamp drags to
    /// the final row or column, leaving the top-left corner unassigned.
    fn hit_test(&self, pos: Vec2) -> Option<TableHit> {
        let col = || (((pos.x - self.head_w) / self.cell_w) as usize).min(self.x_vals.len() - 1);
        let row = || (((pos.y - self.row_h) / self.row_h) as usize).min(self.y_vals.len() - 1);
        match (pos.x >= self.head_w, pos.y >= self.row_h) {
            (true, true) => Some(TableHit::Cell(row(), col())),
            (true, false) => Some(TableHit::Axis(maps::AxisDir::X, col())),
            (false, true) if self.row_heads => Some(TableHit::Axis(maps::AxisDir::Y, row())),
            _ => None,
        }
    }
}

/// The values, under their column breakpoints and beside their row breakpoints.
fn table(ui: &mut Ui, map: &MapDef, win: &mut MapWindow, grid: &mut HexGrid, focused: bool, project: &Project, m: &Metrics) -> bool {
    let mut took = false;
    if let Some(text) = axes_caption(map) {
        ui.add(egui::Label::new(RichText::new(text).size(11.0).color(pal().muted)).truncate().selectable(false));
    }
    update_table_scale(map, win, grid);
    let mut clicked_cell = None;
    let mut edit_cell = None;
    let mut axis_hit: Option<(maps::AxisDir, usize)> = None;
    let mut menu = None;
    let scroll = egui::ScrollArea::both().auto_shrink(false).show_viewport(ui, |ui, viewport| {
        let (rect, response) = ui.allocate_exact_size(m.total, Sense::click_and_drag());
        if std::mem::take(&mut win.reveal_search_cursor) {
            let (r, c) = win.cursor;
            let origin = rect.min + egui::vec2(m.head_w + m.cell_w * c as f32, m.row_h * (r + 1) as f32);
            ui.scroll_to_rect(Rect::from_min_size(origin, egui::vec2(m.cell_w, m.row_h)), Some(egui::Align::Center));
        }
        TableView { map, win, grid, metrics: m, focused }.paint_visible(ui, rect, viewport);
        let hit = |p: Pos2| m.hit_test(p - rect.min);
        if let Some(TableHit::Axis(dir, i)) = response.hover_pos().and_then(hit) {
            if win.writable {
                ui.ctx().set_cursor_icon(CursorIcon::Text);
            }
            let now = if dir == maps::AxisDir::X { m.x_vals[i] } else { m.y_vals[i] };
            let was = map.axis_values_in(dir, grid.image.baseline())[i];
            let raw = map.breakpoint_storage_changed(dir, i, &grid.image);
            let note = if now != was {
                format!("Breakpoint moved {was} → {now}{}", if raw { "" } else { " · own word unchanged" })
            } else if raw {
                format!("Encoding changed · coordinate unchanged at {now}")
            } else {
                format!("Breakpoint {now}")
            };
            response.clone().on_hover_text(if win.writable { format!("{note}\nClick to change this breakpoint") } else { note });
        }
        if let Some(TableHit::Cell(r, c)) = response.hover_pos().and_then(hit)
            && let Some(raw) = map.raw_at(&grid.image, r, c)
            && let Some(raw) = named_raw(win.show(map), raw, map.original_raw_at(&grid.image, r, c).unwrap_or(raw))
            && let Some(tip) = map.tooltip_of(raw)
        {
            response.clone().on_hover_text(tip);
        }
        match response.interact_pointer_pos().and_then(hit) {
            Some(TableHit::Axis(dir, index)) if win.writable && (response.clicked() || response.double_clicked()) => {
                axis_hit = Some((dir, index));
            }
            Some(TableHit::Cell(r, c)) if ui.input(|i| i.modifiers.ctrl || i.modifiers.command) => {
                if response.clicked() {
                    if !win.copy_marks.insert((r, c)) {
                        win.copy_marks.remove(&(r, c));
                    }
                    win.note = Some(format!(
                        "{} marked for copy · Ctrl-click to toggle · Esc clears · editing selection unchanged",
                        win.copy_marks.len()
                    ));
                }
            }
            Some(TableHit::Cell(r, c)) => {
                if win.writable && response.double_clicked() {
                    edit_cell = Some((r, c));
                }
                // Preserve the existing selection when the context menu opens.
                if response.clicked() || (response.is_pointer_button_down_on() && ui.input(|i| i.pointer.primary_down())) {
                    clicked_cell = Some(((r, c), response.drag_started() || response.clicked(), ui.input(|i| i.modifiers.shift)));
                }
            }
            _ => {}
        }
        response.context_menu(|ui| {
            took |= table_edit::copy_menu(ui, map, win, grid);
            if win.analysis.linked() && ui.button("Find visits in analyser").clicked() {
                win.analysis.visit = true;
            }
            if win.writable {
                ui.menu_button("Interpolate", |ui| {
                    if let Some(direction) = interpolation_menu(ui, map, win) {
                        menu = Some(TableAction::Interpolate(direction));
                    }
                });
                took |= table_edit::paste_item(ui, win);
                if ui.add(egui::Button::new("Paste special…").shortcut_text("Ctrl+Shift+V")).clicked() {
                    win.request_paste(ui.ctx(), true);
                    took = true;
                }
            }
            for (item, label, key) in [
                (TableAction::Copy, "Copy", "Ctrl+C"),
                (TableAction::CopyWithAxes, "Copy with axes", ""),
                (TableAction::Smooth, "Smooth", "S"),
                (TableAction::Restore, "Restore Original", "F11"),
                (TableAction::RestoreReference, "Restore reference", "Shift+F11"),
                (TableAction::SelectAll, "Select all", "Ctrl+A"),
            ] {
                if !win.writable && !matches!(item, TableAction::Copy | TableAction::CopyWithAxes | TableAction::SelectAll) {
                    continue;
                }
                let enabled = !matches!(item, TableAction::RestoreReference) || grid.image.reference().is_some();
                if ui.add_enabled(enabled, egui::Button::new(label).shortcut_text(key)).clicked() {
                    menu = Some(item);
                }
            }
            took |= table_edit::select_menu(ui, map, win, grid);
            took |= table_edit::axis_menu(ui, map, win, grid);
        });
        response.clicked() || response.drag_started()
    });
    if scroll.inner {
        took = true;
    }
    if let Some((dir, index)) = axis_hit {
        // Only an axis edit needs the set of maps sharing those bytes.
        let others: Vec<_> = project.pack_list().flat_map(|(p, _)| p.maps.iter().map(move |m| (p.name.as_str(), m))).collect();
        start_axis_edit(map, win, grid, &others, dir, index);
        took = true;
    }
    if let Some((cell, started, shift)) = clicked_cell {
        win.copy_marks.clear();
        win.drop_picked();
        if started && !shift && win.analysis.follow {
            win.analysis.visit = true;
        }
        if started && !shift {
            win.anchor = Some(cell);
        } else if started && shift && win.anchor.is_none() {
            win.anchor = Some(win.cursor);
        }
        win.cursor = cell;
        win.confirm = None;
        took = true;
    }
    if let Some((r, c)) = edit_cell {
        // A double-click starts the entry with the cell's value, to type over.
        if let Some(raw) = map.raw_at(&grid.image, r, c) {
            win.cursor = (r, c);
            win.anchor = None;
            win.op = EntryOp::Set;
            win.entry = map.format_value(raw);
            win.bind_entry(map, grid);
            win.focus_entry = true;
        }
    }
    if let Some(item) = menu {
        item.apply(ui, map, win, grid);
        took = true;
    }
    took
}

/// The 2D or 3D view, with the 2D view's own choices over it.
fn graph_pane(ui: &mut Ui, map: &MapDef, win: &mut MapWindow, grid: &mut HexGrid, graph: MapView, project: &Project) -> bool {
    let mut took = false;
    if graph == MapView::Surface {
        return views::edit_surface(ui, map, win, grid, Some(project));
    }
    if map.rows > 1 && map.columns > 1 {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            let (label, tip) = match win.along {
                Along::Rows => ("rows", "Lines are rows, over the X axis. Click for columns over the Y axis."),
                Along::Columns => ("columns", "Lines are columns, over the Y axis. Click for rows over the X axis."),
            };
            if ui.small_button(label).on_hover_text(tip).clicked() {
                win.along = if win.along == Along::Rows { Along::Columns } else { Along::Rows };
                win.reference = None;
                took = true;
            }
            if ui
                .selectable_label(win.overlay, "Overlay")
                .on_hover_text("Only the selected rows (or columns), each in its own colour, on their own scale")
                .clicked()
            {
                win.overlay = !win.overlay;
                took = true;
            }
            if win.overlay {
                let line = if win.along == Along::Rows { win.cursor.0 } else { win.cursor.1 };
                let pinned = win.reference == Some(line);
                let text = if pinned {
                    "Unpin".to_string()
                } else {
                    format!("Pin {} {}", if win.along == Along::Rows { "row" } else { "column" }, line + 1)
                };
                if ui
                    .small_button(text)
                    .on_hover_text("Draw the cursor's row (or column) dashed over the others, to compare with")
                    .clicked()
                {
                    win.reference = if pinned { None } else { Some(line) };
                    took = true;
                }
            }
        });
    }
    // A single row or column is drawn along itself.
    let along = if map.rows == 1 {
        Along::Rows
    } else if map.columns == 1 {
        Along::Columns
    } else {
        win.along
    };
    let corners = win.corners().edges();
    let selected = move |r: usize, c: usize| (corners.top..=corners.bottom).contains(&r) && (corners.left..=corners.right).contains(&c);
    let overlay = win.overlay && map.rows > 1 && map.columns > 1;
    let action = if overlay {
        let maps::Edges { top: r0, left: c0, bottom: r1, right: c1 } = corners;
        let chosen: Vec<usize> = if along == Along::Rows { (r0..=r1).collect() } else { (c0..=c1).collect() };
        crate::maps_ui::views::slices(ui, map, &grid.image, along, &chosen, win.reference, win.analysis.visible())
    } else {
        crate::maps_ui::views::plot_curve(
            ui,
            map,
            &grid.image,
            along,
            win.cursor,
            &selected,
            &mut win.dragging,
            None,
            win.analysis.visible(),
        )
    };
    match action {
        crate::maps_ui::views::Action::None => {}
        crate::maps_ui::views::Action::Pick { cell, .. } if overlay => {
            // Picking in the overlay keeps the selection, which says what is overlaid.
            win.cursor = cell;
            took = true;
        }
        crate::maps_ui::views::Action::Pick { cell, extend } => {
            if extend && win.anchor.is_none() {
                win.anchor = Some(win.cursor);
            } else if !extend {
                win.anchor = None;
            }
            win.cursor = cell;
            took = true;
        }
        crate::maps_ui::views::Action::Drag { .. } if !win.writable => win.dragging = None,
        crate::maps_ui::views::Action::Drag { cell, value, start } => {
            if start {
                // A new drag is a new undo step.
                grid.changes.seal();
                win.anchor = None;
                win.cursor = cell;
            } else {
                let off = map.cell_offset(cell.0, cell.1);
                // A drag stops at the map's bounds rather than being refused.
                if let Ok(mut p) = map.propose_values(&grid.image, &[(off, map.bounds.clamp(value))], "drag in the 2D view") {
                    p.merge_key = Some("drag");
                    win.commit_cells(grid, p);
                }
            }
            took = true;
        }
    }
    took
}

/// Where the cursor is on the axes, its value, and how it differs from the original.
fn cursor_readout(map: &MapDef, win: &MapWindow, image: &le_core::Image, m: &Metrics) -> String {
    let (r, c) = win.cursor;
    let place = |dir: maps::AxisDir, i: usize, values: &[f64], d: usize, fallback: &str| -> String {
        let a = map.axis(dir);
        let name = if a.name.trim().is_empty() { fallback } else { a.name.trim() };
        let value = values.get(i).map_or_else(|| "–".to_string(), |&v| axis_text(map, dir, i, v, d));
        format!("{name} {value} {}", a.unit.trim()).trim_end().to_string()
    };
    let mut at = Vec::new();
    if map.columns > 1 {
        at.push(place(maps::AxisDir::X, c, &m.x_vals, m.xd, "X"));
    }
    if map.rows > 1 {
        at.push(place(maps::AxisDir::Y, r, &m.y_vals, m.yd, "Y"));
    }
    let mut parts = Vec::new();
    if !at.is_empty() {
        parts.push(at.join("  ×  "));
    }
    if let Some(raw) = map.raw_at(image, r, c) {
        parts.push(format!("{} {}", map.format_value(raw), map.unit).trim_end().to_string());
        if let Some(o) = map.original_raw_at(image, r, c).filter(|o| *o != raw) {
            let (now, was) = (map.value_of(raw), map.value_of(o));
            let d = map.digits();
            let pct = if was != 0.0 { format!(" ({:+.1} %)", (now - was) / was.abs() * 100.0) } else { String::new() };
            parts.push(format!("{} {}", image.baseline_label().to_ascii_lowercase(), map.format_value(o)));
            parts.push(format!("{:+.d$}{pct}", now - was));
        }
    }
    parts.join("   ·   ")
}

/// The number of selected cells with their smallest, largest, mean and summed
/// value, worded as the hex view's status bar words them, and the same in full
/// for the tooltip (empty when no cell could be read); `None` for a single cell.
fn selection_summary(map: &MapDef, win: &MapWindow, image: &le_core::Image) -> Option<(String, String)> {
    let maps::Edges { top: r0, left: c0, bottom: r1, right: c1 } = win.corners().edges();
    let cells = (r1 - r0 + 1) * (c1 - c0 + 1);
    let cells = win.picked().map_or(cells, |picked| picked.len());
    if cells < 2 {
        return None;
    }
    let (mut lo, mut hi, mut sum, mut n) = (f64::MAX, f64::MIN, 0.0, 0usize);
    for v in win.selected().filter_map(|(r, c)| map.value_at(image, r, c)) {
        lo = lo.min(v);
        hi = hi.max(v);
        sum += v;
        n += 1;
    }
    if n == 0 {
        return Some((format!("{cells} cells"), String::new()));
    }
    let d = map.digits();
    let (lo, hi, sum, mean) =
        (format!("{lo:.d$}"), format!("{hi:.d$}"), format!("{sum:.d$}"), format!("{:.e$}", sum / n as f64, e = d + 1));
    let unit = if map.unit.trim().is_empty() { String::new() } else { format!(" {}", map.unit.trim()) };
    let mut hover = format!("Minimum {lo}{unit}\nMaximum {hi}{unit}\nMean {mean}{unit}\nSum {sum}{unit}\n");
    hover.push_str("Current values of the selected cells");
    Some((format!("{cells} cells   min {lo}, max {hi}, mean {mean}, sum {sum}"), hover))
}

/// The bar along the bottom: the cursor cell on the left (or what the entry
/// would store, while one is typed), the selection on the right.
fn status_bar(ui: &mut Ui, rect: Rect, map: &MapDef, win: &MapWindow, image: &le_core::Image, m: &Metrics) {
    let p = pal();
    let round = ui.visuals().window_corner_radius.sw.saturating_sub(1);
    ui.painter().rect_filled(rect, CornerRadius { nw: 0, ne: 0, sw: round, se: round }, p.hover_flat);
    ui.painter().hline(rect.x_range(), rect.top(), Stroke::new(1.0, p.line));
    let mut left = entry_preview(map, win, image).unwrap_or_else(|| cursor_readout(map, win, image, m));
    if win.units.alternative() {
        left = format!("{}   ·   {left}", win.units.scale());
    }
    let right = selection_summary(map, win, image);
    let text = |t: String| RichText::new(t).size(11.5).color(p.muted);
    // Clear of the corner the window is resized by.
    let inner = Rect::from_min_max(Pos2::new(rect.left() + 8.0, rect.top()), Pos2::new(rect.right() - 18.0, rect.bottom()));
    let mut bar = ui.new_child(UiBuilder::new().max_rect(inner).id_salt("map-status").layout(Layout::right_to_left(Align::Center)));
    bar.set_clip_rect(inner.intersect(ui.clip_rect()));
    if let Some((right, hover)) = right {
        let figures = bar.add(egui::Label::new(text(right)).selectable(false));
        if !hover.is_empty() {
            figures.on_hover_text(hover);
        }
        bar.add_space(10.0);
    }
    bar.with_layout(Layout::left_to_right(Align::Center), |ui| {
        ui.add(egui::Label::new(text(left)).truncate().selectable(false));
    });
}

fn display_controls(ui: &mut Ui, map: &MapDef, win: &mut MapWindow, grid: &HexGrid) -> bool {
    let reason = map.check_percentage_display().err();
    if reason.is_some() && win.show(map) == Show::Percent {
        win.show_override = Some(Show::Difference);
        win.scale = None;
    }
    let mut took = false;
    for (show, icon, name, tip) in [
        (Show::Current, Icon::Now, "Current", "The values now"),
        (Show::Original, Icon::Original, grid.image.baseline_label(), "The values in the display baseline"),
        (Show::Difference, Icon::Difference, "Difference", "Now minus display baseline"),
        (Show::Percent, Icon::Percent, "Percent", "Change from display baseline, in percent"),
    ] {
        let disabled = reason.as_deref().filter(|_| show == Show::Percent);
        let tip = with_peek_key(ui, show, tip);
        if ui
            .add_enabled_ui(disabled.is_none(), |ui| icons::toggle(ui, icon, name, &tip, win.show(map) == show))
            .inner
            .on_disabled_hover_text(disabled.unwrap_or_default())
            .clicked()
        {
            win.show_override = Some(show);
            win.scale = None;
            took = true;
        }
    }
    took
}

/// A view switch's tooltip, with the key that shows that view only while it is held.
fn with_peek_key(ui: &Ui, show: Show, tip: &str) -> String {
    let action = match show {
        Show::Original => crate::keymap::Action::PeekOriginal,
        Show::Difference => crate::keymap::Action::PeekDifference,
        Show::Current | Show::Percent => return tip.to_owned(),
    };
    let key = crate::keymap::get(ui.ctx()).shortcut(action);
    if key.is_empty() { tip.to_owned() } else { format!("{tip}\nHold {key} to look without switching") }
}

/// The number a cell names while values are shown; none for a difference.
fn named_raw(show: Show, raw: u32, original: u32) -> Option<u32> {
    match show {
        Show::Current => Some(raw),
        Show::Original => Some(original),
        Show::Difference | Show::Percent => None,
    }
}

/// Black or white, whichever reads better on `fill`.
fn legible_on(fill: Color32) -> Color32 {
    let light = 299 * u32::from(fill.r()) + 587 * u32::from(fill.g()) + 114 * u32::from(fill.b());
    if light > 140_000 { Color32::BLACK } else { Color32::WHITE }
}

fn display_value(map: &MapDef, show: Show, raw: u32, original: u32, text: &mut String) {
    map.shown_cell(show, raw, original, text);
}

/// A flag or a constant, as a card: a "Set" tick box for a one-bit flag; for a
/// constant, its value large, a step down and up, a slider across what the
/// cell (or its bounds) can hold, and the entry line. Each change is one undo
/// step. True when it took a click or has the keyboard.
fn single_item(ui: &mut Ui, map: &MapDef, win: &mut MapWindow, grid: &mut HexGrid) -> bool {
    let mut took = false;
    let Some(raw) = map.raw_at(&grid.image, 0, 0) else {
        ui.weak("This item lies outside the file.");
        return false;
    };
    let original = grid.image.read_original(map.cell_offset(0, 0), map.storage).map(|word| map.field(word));
    let flag = crate::maps_ui::list::ItemKind::of(map) == crate::maps_ui::list::ItemKind::Flag;
    if !flag && map.initial_show != Show::Current {
        took |= ui.horizontal(|ui| display_controls(ui, map, win, grid)).inner;
    }
    win.cursor = (0, 0);
    win.anchor = None;
    ui.horizontal(|ui| {
        if flag && !win.writable {
            ui.strong(if raw != 0 { "Set" } else { "Not set" });
        } else if flag {
            let mut on = raw != 0;
            let r = ui.checkbox(&mut on, "Set").on_hover_text("Switch the flag's bit on or off");
            r.widget_info(|| egui::WidgetInfo::selected(egui::Role::CheckBox, true, on, "Flag set"));
            if r.changed() {
                run(map, win, grid, Op::SetRaw(u32::from(on)));
                took = true;
            }
            let was = match original {
                Some(o) if o != raw => format!("changed; original {}", if o != 0 { "set" } else { "not set" }),
                Some(_) => "as the original".to_string(),
                None => String::new(),
            };
            ui.weak(was);
        } else {
            let show = win.show(map);
            let mut value = String::new();
            let baseline = map.original_raw_at(&grid.image, 0, 0).unwrap_or(raw);
            display_value(map, show, raw, baseline, &mut value);
            if show != Show::Percent && !map.unit.trim().is_empty() {
                value.push(' ');
                value.push_str(map.unit.trim_end());
            }
            let mut value = RichText::new(value).size(20.0).strong();
            let named = named_raw(show, raw, baseline);
            if let Some([r, g, b]) = named.and_then(|raw| map.colour_of(raw)) {
                let fill = Color32::from_rgb(r, g, b);
                value = value.background_color(fill).color(legible_on(fill));
            }
            let label = ui.label(value);
            if let Some(tip) = named.and_then(|raw| map.tooltip_of(raw)) {
                label.on_hover_text(tip);
            }
        }
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            ui.spacing_mut().item_spacing.x = 1.0;
            if icons::button(ui, Icon::Properties, "Properties…", "Name, ID, storage and conversion  (Alt+Enter)").clicked() {
                win.requests.request(WindowRequest::Properties);
            }
            if !win.writable {
                if let Some(value) = original.filter(|o| *o != raw) {
                    ui.weak(format!("Original {}", map.format_value(value)));
                }
                return;
            }
            if icons::button_if(ui, original.is_some_and(|o| o != raw), Icon::Restore, "Restore", "Put it back to the original  (F11)")
                .clicked()
            {
                TableAction::Restore.apply(ui, map, win, grid);
                took = true;
            }
            if grid.image.reference().is_some()
                && ui
                    .small_button("Restore reference")
                    .on_hover_text("Restore this field from the comparison reference (Shift+F11)")
                    .clicked()
            {
                TableAction::RestoreReference.apply(ui, map, win, grid);
                took = true;
            }
            if !flag {
                if icons::button(ui, Icon::Plus, "Step up", "One step up  (+)").clicked() {
                    run(map, win, grid, Op::Step(1));
                    took = true;
                }
                if icons::button(ui, Icon::Minus, "Step down", "One step down  (-)").clicked() {
                    run(map, win, grid, Op::Step(-1));
                    took = true;
                }
            }
        });
    });
    if flag || !win.writable {
        return took;
    }
    if let Some((lo, hi)) = single_range(map) {
        let id = egui::Id::unique(("single-item-slider", &win.map_id, win.units.scale(), &map.unit, win.edit_generation));
        let mut v: f64 = ui.data(|d| d.get_temp(id)).unwrap_or(map.value_of(raw));
        ui.spacing_mut().slider_width = ui.available_width();
        // Showing another unit must never clamp a pre-existing outlier.
        let r = ui.add(egui::Slider::new(&mut v, lo..=hi).clamping(egui::SliderClamping::Edits).show_value(false));
        r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Slider, true, "Constant value"));
        if r.dragged() {
            ui.data_mut(|d| d.insert_temp(id, v));
            took = true;
        }
        if r.drag_stopped() || (r.changed() && !r.dragged()) {
            ui.data_mut(|d| d.remove::<f64>(id));
            run(map, win, grid, Op::Set(v));
            took = true;
        } else if !r.dragged() {
            ui.data_mut(|d| d.remove::<f64>(id));
        }
    }
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 6.0;
        ui.label(match win.op {
            EntryOp::Set => "Set to",
            EntryOp::Add => "Add",
            EntryOp::Multiply => "Multiply by",
            EntryOp::Percent => "Change by %",
            EntryOp::Round => "Round to",
            EntryOp::Limit => "Limit to",
            EntryOp::Shift => "Shift by",
        });
        took |= entry_field(ui, map, win, grid, 96.0);
        let about = entry_preview(map, win, &grid.image).unwrap_or_else(|| match original {
            Some(o) if o != raw => format!("original {}", map.format_value(o)),
            _ => "as the original".to_string(),
        });
        ui.add(egui::Label::new(RichText::new(about).weak()).truncate());
    });
    took
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn index_axis_labels_use_the_right_header_and_leave_empty_positions_blank() {
        use maps::AxisDir::{X, Y};
        let ctx = egui::Context::default();
        let mut output = ctx.run_ui(Default::default(), |ui| {
            let mut map = MapDef::new("Modes", "e", 0, 2, 2, le_core::DataMode::U8);
            let image = le_core::Image::new(vec![0; 4]);
            let plain = metrics(ui.ctx(), &map, Show::Current, &image, 1.);
            assert_eq!(axis_text(&map, X, 0, 1.25, 2), "1.25");
            map.x_axis.source_metadata =
                Some(Box::new(maps::SourceMetadata { labels: vec!["Automatic".into(), String::new()], ..Default::default() }));
            map.y_axis.source_metadata =
                Some(Box::new(maps::SourceMetadata { labels: vec!["MT".into(), "MT_4WD".into()], ..Default::default() }));
            let labelled = metrics(ui.ctx(), &map, Show::Current, &image, 1.);
            assert!(labelled.cell_w > plain.cell_w && labelled.head_w > plain.head_w);
            assert_eq!(labelled.x_vals, [0., 1.]);
            assert_eq!(axis_text(&map, X, 0, 0., 0), "Automatic");
            assert_eq!(axis_text(&map, X, 1, 1., 0), "");
            assert_eq!(axis_text(&map, Y, 1, 1., 0), "MT_4WD");
            map.mirror_y = true;
            assert_eq!(axis_text(&map, Y, 1, 1., 0), "MT");
        });
        output.textures_delta.clear();
    }

    #[test]
    fn hit_testing_uses_scrolled_local_coordinates_and_zoomed_cell_sizes() {
        let ctx = egui::Context::default();
        let mut output = ctx.run_ui(Default::default(), |ui| {
            let map = MapDef::new("Table", "e", 0, 3, 2, le_core::DataMode::U8);
            let image = le_core::Image::new(vec![0; 6]);
            for zoom in [0.6, 1., 2.5] {
                let m = metrics(ui.ctx(), &map, Show::Current, &image, zoom);
                let origin = Pos2::new(-43., -29.);
                let x = m.head_w + m.cell_w * 1.5;
                let y = m.row_h * 2.5;
                let hit = |x, y| m.hit_test((origin + Vec2::new(x, y)) - origin);
                assert_eq!(hit(2., 2.), None);
                assert_eq!(hit(x, 2.), Some(TableHit::Axis(maps::AxisDir::X, 1)));
                assert_eq!(hit(2., y), Some(TableHit::Axis(maps::AxisDir::Y, 1)));
                assert_eq!(hit(x, y), Some(TableHit::Cell(1, 1)));
                assert_eq!(hit(x + 1000., y + 1000.), Some(TableHit::Cell(1, 2)));
            }
        });
        output.textures_delta.clear();
    }
}
