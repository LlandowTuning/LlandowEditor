//! Shared window frame, title bar and ribbon for Llandow desktop applications.
//! Each application owns its command dispatch, quick actions and tab content.
use crate::theme::pal;
use egui::{
    Align2, Color32, CornerRadius, CursorIcon, FontFamily, FontId, Pos2, Rect, ResizeDirection, Role, Sense, Stroke, Vec2, ViewportCommand,
    WidgetInfo,
};
use std::{fmt::Debug, hash::Hash};

mod symbols;

/// Icon keys for the ribbon and shared controls. Use `paint_icon` to draw them.
pub mod icon {
    // App-specific designs have their own keys outside the Segoe MDL2 range.
    pub const PROJECT: char = '\u{F0001}';
    pub const NEW_PROJECT: char = '\u{F0002}';
    pub const IMPORT_PROJECT: char = '\u{F0003}';
    pub const DUAL_CHIP: char = '\u{F0004}';
    pub const WINDOWS: char = '\u{F0005}';
    pub const VERSIONS: char = '\u{F0006}';
    pub const PLUGINS: char = '\u{F0007}';
    pub const COLUMNS: char = '\u{F0008}';
    pub const MAP: char = '\u{F0009}';
    pub const FIND_MAPS: char = '\u{F000A}';
    pub const SWITCH: char = '\u{F000B}';
    // Existing commands keep their Segoe MDL2 keys.
    pub const APP: char = '\u{E9D9}';
    pub const OPEN: char = '\u{E8E5}';
    pub const UNDO: char = '\u{E7A7}';
    pub const REDO: char = '\u{E7A6}';
    pub const FIND: char = '\u{E721}';
    pub const GOTO: char = '\u{E8AD}';
    pub const SETTINGS: char = '\u{E713}';
    pub const ADD: char = '\u{E710}';
    pub const DOWN: char = '\u{E70D}';
    pub const UP: char = '\u{E70E}';
    pub const CHART: char = '\u{E9D2}';
    pub const TABLE: char = '\u{E80A}';
    pub const GRID: char = '\u{F0E2}';
    pub const LIST: char = '\u{EA37}';
    pub const DIFF: char = '\u{E8F1}';
    pub const CALC: char = '\u{E8EF}';
    pub const EDIT: char = '\u{E70F}';
    pub const BACK: char = '\u{E72B}';
    pub const NEXT: char = '\u{E72A}';
    pub const FOLDER: char = '\u{E8B7}';
    pub const DOCUMENT: char = '\u{E8A5}';
    pub const INFO: char = '\u{E946}';
    pub const EXIT: char = '\u{E7E8}';
    pub const KEYBOARD: char = '\u{E765}';
    pub const FILTER: char = '\u{E71C}';
    pub const SYNC: char = '\u{E895}';
    pub const SAVE: char = '\u{E74E}';
    pub const MIN: char = '\u{E921}';
    pub const MAX: char = '\u{E922}';
    pub const RESTORE: char = '\u{E923}';
    pub const CLOSE: char = '\u{E8BB}';
    pub const ZOOM_IN: char = '\u{E8A3}';
    pub const ZOOM_OUT: char = '\u{E71F}';
    pub const HISTORY: char = '\u{E81C}';
    pub const FOLDER_OPEN: char = '\u{E838}';
    // The project list and its details panel.
    pub const CAR: char = '\u{E804}';
    pub const ENGINE: char = '\u{E945}';
    pub const CHIP: char = '\u{E950}';
    pub const PERSON: char = '\u{E77B}';
    pub const IMPORT: char = '\u{E896}';
    pub const ATTACH: char = '\u{E723}';
    pub const NOTE: char = '\u{E70B}';
    pub const WARNING: char = '\u{E7BA}';
    pub const DELETE: char = '\u{E74D}';
    pub const NEW_WINDOW: char = '\u{E78B}';
    pub const REFRESH: char = '\u{E72C}';
    pub const CALENDAR: char = '\u{E787}';
    pub const CHECK: char = '\u{E73E}';
    pub const REMOVE: char = '\u{E738}';
}

fn focus_ring(ui: &egui::Ui, response: &egui::Response) {
    if response.has_focus() {
        ui.painter().rect_stroke(response.rect.shrink(1.0), 3.0, Stroke::new(1.5, pal().ink), egui::StrokeKind::Inside);
    }
}

/// The title bar's height at the normal text size; see [`title_height`].
const TITLE_HEIGHT: f32 = 36.0;
const RESIZE_EDGE: f32 = 5.0;

/// The scale the chrome is drawn at: 1.0 at the normal text size. Everything
/// here multiplies its sizes by it, so the title bar, the tabs and the ribbon's
/// small labels follow the Text size setting.
pub fn scale() -> f32 {
    crate::theme::chrome_scale()
}

/// The title bar's height at the current text size.
pub fn title_height() -> f32 {
    TITLE_HEIGHT * scale()
}

pub fn icon_font(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("icons".into()))
}

/// Centre a scalable icon on the given point, falling back to the system
/// icon font for commands without a custom drawing.
pub fn paint_icon(ui: &egui::Ui, at: Pos2, glyph: char, size: f32, colour: Color32) {
    if !symbols::paint(ui.painter(), at, glyph, size, colour) {
        ui.painter().text(at, Align2::CENTER_CENTER, glyph, icon_font(size), colour);
    }
}

pub fn semibold(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("semibold".into()))
}

/// A flat button: no frame until the pointer is over it. Named for screen
/// readers and tests by `name`.
pub fn flat(ui: &mut egui::Ui, size: Vec2, checked: bool, enabled: bool, name: &str) -> (egui::Response, Rect) {
    let sense = if enabled { Sense::click() } else { Sense::hover() };
    let (rect, resp) = ui.allocate_exact_size(size, sense);
    resp.widget_info(|| WidgetInfo::labeled(Role::Button, enabled, name));
    let fill = if !enabled {
        Color32::TRANSPARENT
    } else if resp.is_pointer_button_down_on() {
        pal().pressed_flat
    } else if resp.hovered() {
        pal().hover_flat
    } else if checked {
        pal().checked
    } else {
        Color32::TRANSPARENT
    };
    ui.painter().rect_filled(rect, CornerRadius::same(4), fill);
    if checked && enabled {
        ui.painter().rect_stroke(rect, CornerRadius::same(4), Stroke::new(1.0, pal().accent.gamma_multiply(0.5)), egui::StrokeKind::Inside);
    }
    focus_ring(ui, &resp);
    (resp, rect)
}

/// Rounded top corners of a ribbon tab.
const TAB_RADIUS: f32 = 6.0;
/// The curve that turns out where the open tab meets the ribbon, as Windows 11's tabs do.
const TAB_FLARE: f32 = 5.0;
/// Space above a tab's face, so the open tab stands up from the band.
const TAB_TOP: f32 = 4.0;

/// A ribbon tab: text on the band, with a soft shade under the pointer. Hands
/// back the tab's face, where the label goes; the open tab is drawn over it by
/// [`open_tab`] once the ribbon is down.
fn tab_button(ui: &mut egui::Ui, width: f32, name: &str, open: bool) -> (egui::Response, Rect) {
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(width, 30.0 * scale()), Sense::click());
    resp.widget_info(|| {
        let mut info = WidgetInfo::labeled(Role::Tab, true, name);
        info.selected = Some(open);
        info
    });
    let face = Rect::from_min_max(Pos2::new(rect.left(), rect.top() + TAB_TOP), rect.max);
    if !open {
        let fill = if resp.is_pointer_button_down_on() {
            pal().pressed_flat
        } else if resp.hovered() {
            pal().hover_flat
        } else {
            Color32::TRANSPARENT
        };
        let shade = Rect::from_min_max(face.min, Pos2::new(face.right(), face.bottom() - 3.0));
        ui.painter().rect_filled(shade, CornerRadius::same(4), fill);
    }
    focus_ring(ui, &resp);
    (resp, face)
}

/// Points along a circle of radius `r` about `c`, from angle `a0` to `a1`
/// (degrees; 0 is right, 90 is down, as the screen runs).
fn arc(points: &mut Vec<Pos2>, c: Pos2, r: f32, a0: f32, a1: f32) {
    const STEPS: usize = 8;
    for i in 0..=STEPS {
        let a = (a0 + (a1 - a0) * i as f32 / STEPS as f32).to_radians();
        points.push(c + r * Vec2::new(a.cos(), a.sin()));
    }
}

/// The open tab, as a Windows tab: a card in the ribbon's colour with rounded
/// top corners, joined to the ribbon below it with no line between, its foot
/// curving out into the ribbon's top edge. Drawn after the ribbon so it covers
/// that edge.
fn open_tab(painter: &egui::Painter, face: Rect, label: &str) {
    let (r, f) = (TAB_RADIUS, TAB_FLARE);
    // Lines sit on half points so they fall on whole pixels, as the ribbon's edge does.
    let (l, rt, t, b) = (face.left() + 0.5, face.right() - 0.5, face.top() + 0.5, face.bottom() + 0.5);
    let surface = pal().surface;

    let body = Rect::from_min_max(face.min, Pos2::new(face.right(), face.bottom() + 1.0));
    painter.rect_filled(body, CornerRadius { nw: r as u8, ne: r as u8, sw: 0, se: 0 }, surface);
    // The two feet: filled from the tab's bottom corner out to the curve.
    let mut left_foot = vec![Pos2::new(l, b)];
    arc(&mut left_foot, Pos2::new(l - f, b - f), f, 90.0, 0.0);
    painter.add(egui::Shape::convex_polygon(left_foot, surface, Stroke::NONE));
    let mut right_foot = vec![Pos2::new(rt, b)];
    arc(&mut right_foot, Pos2::new(rt + f, b - f), f, 180.0, 90.0);
    painter.add(egui::Shape::convex_polygon(right_foot, surface, Stroke::NONE));
    // Take away the ribbon's top edge under the tab.
    painter.rect_filled(Rect::from_min_max(Pos2::new(l - f, face.bottom()), Pos2::new(rt + f, face.bottom() + 1.0)), 0.0, surface);

    let mut outline = Vec::new();
    arc(&mut outline, Pos2::new(l - f, b - f), f, 90.0, 0.0);
    arc(&mut outline, Pos2::new(l + r, t + r), r, 180.0, 270.0);
    arc(&mut outline, Pos2::new(rt - r, t + r), r, 270.0, 360.0);
    arc(&mut outline, Pos2::new(rt + f, b - f), f, 180.0, 90.0);
    painter.add(egui::Shape::line(outline, Stroke::new(1.0, pal().line)));

    painter.text(face.center(), Align2::CENTER_CENTER, label, semibold(13.0 * scale()), pal().ink);
}

pub fn ink(enabled: bool) -> Color32 {
    if enabled { pal().ink } else { pal().muted.gamma_multiply(0.6) }
}

/// An icon-only button, for the title bar and the ribbon's corner.
pub fn quick(ui: &mut egui::Ui, glyph: char, name: &str, tip: &str, enabled: bool) -> bool {
    let k = scale();
    let (resp, rect) = flat(ui, Vec2::new(32.0, 28.0) * k, false, enabled, name);
    paint_icon(ui, rect.center(), glyph, 14.0 * k, ink(enabled));
    resp.on_hover_text(tip).clicked()
}

const RIBBON_H: f32 = 40.0;
const SMALL_H: f32 = 12.5;

/// The height of a group's commands at the current text size: a large
/// button, or a stack of three small ones.
pub fn ribbon_h() -> f32 {
    RIBBON_H * scale()
}

/// A small command's height: three fit in [`ribbon_h`].
pub fn small_h() -> f32 {
    SMALL_H * scale()
}

pub fn icon_colour(enabled: bool) -> Color32 {
    if enabled { pal().accent } else { pal().muted.gamma_multiply(0.6) }
}

/// A large ribbon command: icon over a one- or two-line label.
pub fn large(ui: &mut egui::Ui, glyph: char, label: &str, tip: &str, checked: bool, enabled: bool) -> bool {
    // As narrow as the label allows, so more fits across. Wide enough for the longest
    // label on one line: a second line runs into the group's caption.
    let k = scale();
    let font = FontId::proportional(10.5 * k);
    let label_w = ui.painter().layout_no_wrap(label.to_string(), font.clone(), pal().ink).size().x;
    let (resp, rect) = flat(ui, Vec2::new((label_w + 10.0 * k).clamp(34.0 * k, 120.0 * k), ribbon_h()), checked, enabled, label);
    paint_icon(ui, rect.center_top() + Vec2::new(0.0, 12.0 * k), glyph, 14.0 * k, icon_colour(enabled));
    let mut text = egui::text::LayoutJob::simple_singleline(label.to_string(), font, ink(enabled));
    text.wrap.max_width = rect.width() - 6.;
    text.wrap.max_rows = 1;
    text.wrap.break_anywhere = true;
    let galley = ui.painter().layout_job(text);
    let pos = Pos2::new(rect.center().x - galley.size().x / 2.0, rect.top() + 22.0 * k);
    ui.painter().galley(pos, galley, ink(enabled));
    let resp = if tip.is_empty() { resp } else { resp.on_hover_text(tip) };
    resp.clicked()
}

/// What a small command shows left of its label: a glyph of the icon font, or
/// a short badge of text (0x, 10, 01 ...) where no glyph says it as well.
#[derive(Clone, Copy)]
pub enum Ico {
    Glyph(char),
    Badge(&'static str),
}

impl From<char> for Ico {
    fn from(c: char) -> Self {
        Ico::Glyph(c)
    }
}

/// A small ribbon command: icon beside its label, three to a column.
pub fn small(ui: &mut egui::Ui, glyph: impl Into<Ico>, label: &str, tip: &str, checked: bool, enabled: bool) -> bool {
    let k = scale();
    let font = FontId::proportional(10.5 * k);
    let text_w = ui.painter().layout_no_wrap(label.to_string(), font.clone(), pal().ink).size().x;
    let (resp, rect) = flat(ui, Vec2::new(text_w + 24.0 * k, small_h()), checked, enabled, label);
    let at = rect.left_center() + Vec2::new(9.0 * k, 0.0);
    match glyph.into() {
        Ico::Glyph(c) => {
            paint_icon(ui, at, c, 10.0 * k, icon_colour(enabled));
        }
        Ico::Badge(t) => {
            ui.painter().text(at, Align2::CENTER_CENTER, t, semibold(8.5 * k), icon_colour(enabled));
        }
    }
    ui.painter().text(rect.left_center() + Vec2::new(19.0 * k, 0.0), Align2::LEFT_CENTER, label, font, ink(enabled));
    let resp = if tip.is_empty() { resp } else { resp.on_hover_text(tip) };
    resp.clicked()
}

/// A labelled group of commands, with a line after it.
pub fn group(ui: &mut egui::Ui, title: &str, body: impl FnOnce(&mut egui::Ui)) {
    let inner = ui.vertical(|ui| {
        ui.horizontal_top(|ui| {
            ui.spacing_mut().item_spacing = Vec2::new(2.0, 1.0);
            ui.set_min_height(ribbon_h());
            body(ui);
        });
        let w = ui.min_rect().width();
        let (r, _) = ui.allocate_exact_size(Vec2::new(w, 13.0 * scale()), Sense::hover());
        ui.painter().text(r.center(), Align2::CENTER_CENTER, title, FontId::proportional(10.0 * scale()), pal().muted);
    });
    let r = inner.response.rect;
    ui.add_space(6.0);
    let x = ui.cursor().left();
    ui.painter().vline(x, (r.top() + 6.0)..=(r.bottom() - 4.0), Stroke::new(1.0, pal().line));
    ui.add_space(6.0);
}

/// Up to three small commands in a column.
pub fn stack(ui: &mut egui::Ui, body: impl FnOnce(&mut egui::Ui)) {
    ui.vertical(|ui| {
        ui.spacing_mut().item_spacing = Vec2::new(0.0, 1.0);
        body(ui);
    });
}

/// Show an explicit way to reach the rest of a clipped ribbon, even
/// without a horizontal mouse wheel. Each tab keeps its own scroll position.
fn ribbon_arrows(ui: &mut egui::Ui, key: egui::Id, area: Rect, content_width: f32, offset: f32) {
    let max = (content_width - area.width()).max(0.0);
    for (dir, name) in [(-1.0, "Scroll ribbon left"), (1.0, "Scroll ribbon right")] {
        if (dir < 0.0 && offset <= 0.5) || (dir > 0.0 && max - offset <= 0.5) {
            continue;
        }
        let center = area.center() + Vec2::new(dir * (area.width() / 2.0 - 8.0), 0.0);
        let rect = Rect::from_center_size(center, Vec2::new(19.0, area.height()));
        let response = ui.interact(rect, key.with(name), Sense::click());
        response.widget_info(|| WidgetInfo::labeled(Role::Button, true, name));
        ui.painter().rect_filled(rect, 0.0, if response.hovered() { pal().hover_flat } else { pal().surface });
        ui.painter().vline(center.x - dir * 9.0, rect.y_range(), Stroke::new(1.0, pal().line));
        let point = |x, y| center + Vec2::new(x * dir, y);
        ui.painter().add(egui::Shape::line(vec![point(-2.0, -4.0), point(2.0, 0.0), point(-2.0, 4.0)], Stroke::new(1.5, pal().accent)));
        focus_ring(ui, &response);
        if response.on_hover_text(name).clicked() {
            let next = (offset + dir * area.width() * 0.8).clamp(0.0, max);
            ui.data_mut(|data| data.insert_temp(key, next));
            ui.ctx().request_repaint();
        }
    }
}

/// Draw the top panel and resize border for an undecorated native window.
/// Returns the bottom edge for positioning application windows below the ribbon.
pub fn chrome(ui: &mut egui::Ui, body: impl FnOnce(&mut egui::Ui)) -> f32 {
    chrome_with_band(ui, pal().band, body)
}

/// A per-window title and tab background, without changing the shared theme.
pub fn chrome_with_band(ui: &mut egui::Ui, band: Color32, body: impl FnOnce(&mut egui::Ui)) -> f32 {
    let ctx = ui.ctx().clone();
    let panel = egui::Panel::top("chrome").resizable(false).frame(egui::Frame::new().fill(band)).show(ui, |ui| {
        ui.spacing_mut().item_spacing = Vec2::ZERO;
        body(ui);
    });
    if !ctx.input(|i| i.viewport().maximized.unwrap_or(false)) {
        let r = ctx.content_rect();
        ctx.layer_painter(egui::LayerId::new(egui::Order::Foreground, egui::Id::unique("window-edge"))).rect_stroke(
            r,
            0.0,
            Stroke::new(1.0, pal().edge),
            egui::StrokeKind::Inside,
        );
        resize_edges(&ctx);
    }
    panel.response.rect.bottom()
}

/// Draw the app mark, quick actions, draggable title, notes and window controls.
/// The callback receives the full width and measured title width to budget quick actions.
/// A true flag on a note selects the warning colour.
pub fn title_bar(ui: &mut egui::Ui, title: &str, notes: &[(String, bool)], actions: impl FnOnce(&mut egui::Ui, f32, f32)) {
    let maximized = ui.input(|i| i.viewport().maximized.unwrap_or(false));
    let ctx = ui.ctx().clone();
    let full = ui.available_rect_before_wrap();
    let k = scale();
    let bar = Rect::from_min_size(full.min, Vec2::new(full.width(), title_height()));
    // A background drag sense also gets drags that begin on click-only buttons.
    // Arm the native move only when the title itself won the press.
    let id = ui.scope_id().with(("title-drag", ctx.viewport_id()));
    let caption = ui.interact(bar, id, Sense::click());
    if ui.input(|i| i.pointer.primary_released() || i.key_pressed(egui::Key::Escape)) {
        ui.data_mut(|data| data.remove::<bool>(id));
    } else if ui.input(|i| i.pointer.primary_pressed()) {
        let area = if maximized { bar } else { bar.intersect(ctx.content_rect().shrink(RESIZE_EDGE)) };
        let armed = caption.is_pointer_button_down_on() && ui.input(|i| i.pointer.press_origin().is_some_and(|p| area.contains(p)));
        ui.data_mut(|data| data.insert_temp(id, armed));
    } else if ui.input(|i| i.pointer.primary_down() && i.pointer.is_decidedly_dragging())
        && ui.data_mut(|data| data.remove_temp::<bool>(id)) == Some(true)
    {
        ctx.send_viewport_cmd(ViewportCommand::StartDrag);
    }
    if caption.double_clicked() {
        ctx.send_viewport_cmd(ViewportCommand::Maximized(!maximized));
    }
    let title_galley = ui.painter().layout_no_wrap(title.to_owned(), FontId::proportional(12.5 * k), pal().ink);
    let title_w = title_galley.size().x;

    ui.scope_builder(egui::UiBuilder::new().max_rect(bar).layout(egui::Layout::left_to_right(egui::Align::Center)), |ui| {
        // The app mark and status text are part of the caption, including their tooltips.
        ui.style_mut().interaction.selectable_labels = false;
        ui.spacing_mut().item_spacing = Vec2::ZERO;
        ui.add_space(12.0);
        ui.label(egui::RichText::new(icon::APP.to_string()).font(icon_font(16.0 * k)).color(pal().accent));
        ui.add_space(10.0);
        actions(ui, bar.width(), title_w);
        let left_end = ui.cursor().left();
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.spacing_mut().item_spacing = Vec2::ZERO;
            for (glyph, which, name) in
                [(icon::CLOSE, 0, "Close"), (if maximized { icon::RESTORE } else { icon::MAX }, 1, "Maximise"), (icon::MIN, 2, "Minimise")]
            {
                let (rect, resp) = ui.allocate_exact_size(Vec2::new(46.0, bar.height()), Sense::click());
                resp.widget_info(|| WidgetInfo::labeled(Role::Button, true, name));
                let (fill, colour) = match (which, resp.hovered(), resp.is_pointer_button_down_on()) {
                    (0, true, _) => (pal().close_red, Color32::WHITE),
                    (_, _, true) => (pal().pressed_flat, pal().ink),
                    (_, true, _) => (pal().hover_flat, pal().ink),
                    _ => (Color32::TRANSPARENT, pal().ink),
                };
                ui.painter().rect_filled(rect, 0.0, fill);
                ui.painter().text(rect.center(), Align2::CENTER_CENTER, glyph, icon_font(10.0 * k), colour);
                if resp.clicked() {
                    match which {
                        0 => ctx.send_viewport_cmd(ViewportCommand::Close),
                        1 => ctx.send_viewport_cmd(ViewportCommand::Maximized(!maximized)),
                        _ => ctx.send_viewport_cmd(ViewportCommand::Minimized(true)),
                    }
                }
            }
            ui.add_space(10.0);
            for (note, warn) in notes.iter().rev() {
                let available = ui.available_width() - title_w.clamp(148.0, 430.0) - 48.0;
                if available < 48.0 {
                    break;
                }
                let colour = if *warn { ui.visuals().warn_fg_color } else { pal().muted };
                let mut job = egui::text::LayoutJob::simple_singleline(note.clone(), FontId::proportional(11.5 * k), colour);
                job.wrap = egui::text::TextWrapping::truncate_at_width(available);
                let galley = ui.painter().layout_job(job);
                ui.label(galley).on_hover_text(note);
                ui.add_space(12.0);
            }
            let right_end = ui.cursor().right();
            let available = right_end - left_end - 32.0;
            if available > 30.0 {
                let heading = if title_w <= available {
                    title_galley
                } else {
                    let mut job = egui::text::LayoutJob::simple_singleline(title.to_owned(), FontId::proportional(12.5 * k), pal().ink);
                    job.wrap = egui::text::TextWrapping::truncate_at_width(available);
                    ui.painter().layout_job(job)
                };
                let centred = bar.center().x - heading.size().x / 2.0;
                let x = centred.min(right_end - 16.0 - heading.size().x).max(left_end + 16.0);
                let at = Pos2::new(x, bar.center().y - heading.size().y / 2.0);
                if title_w > available {
                    ui.interact(Rect::from_min_size(at, heading.size()), ui.scope_id().with("full-title"), Sense::hover())
                        .on_hover_text(title);
                }
                ui.painter().galley(at, heading, pal().ink);
            }
        });
    });
    ui.advance_cursor_after_rect(bar);
}

/// Draw the tab strip and active command groups inside [`chrome`].
/// Pass only visible tabs, keeping their keys stable to retain each scroll position.
/// Returns true when the optional File tab requests the application's backstage.
pub fn show<T: Copy + Debug + Eq + Hash>(
    ui: &mut egui::Ui,
    selected: &mut T,
    collapsed: &mut bool,
    tabs: &[(T, &str)],
    show_file: bool,
    body: impl FnOnce(&mut egui::Ui, T),
) -> bool {
    let (file_clicked, open) = tab_row(ui, selected, tabs, show_file, Some(collapsed));
    if *collapsed {
        ui.add_space(4.0);
    } else {
        card(ui, *selected, body);
        if let Some((rect, label)) = open {
            open_tab(ui.painter(), rect, label);
        }
    }
    file_clicked
}

/// The same raised tabs as a ribbon, opening directly onto the page below.
/// Commands can live in the page's own toolbar instead of a collapsible card.
pub fn page_tabs<T: Copy + Eq>(ui: &mut egui::Ui, selected: &mut T, tabs: &[(T, &str)]) {
    let (_, open) = tab_row(ui, selected, tabs, false, None);
    let (edge, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 1.), Sense::hover());
    ui.painter().rect_filled(edge, 0., pal().line);
    if let Some((rect, label)) = open {
        open_tab(ui.painter(), rect, label);
    }
}

fn tab_row<'a, T: Copy + Eq>(
    ui: &mut egui::Ui,
    selected: &mut T,
    tabs: &[(T, &'a str)],
    show_file: bool,
    mut collapse: Option<&mut bool>,
) -> (bool, Option<(Rect, &'a str)>) {
    let mut file_clicked = false;
    let collapsed = collapse.as_deref().copied().unwrap_or(false);
    let mut open = None;
    let tab_size = 13.0 * scale();
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing = Vec2::new(4.0, 0.0);
        ui.add_space(8.0);
        if show_file {
            let (resp, rect) = tab_button(ui, 50.0 * scale(), "File", false);
            ui.painter().text(rect.center(), Align2::CENTER_CENTER, "File", semibold(tab_size), pal().accent);
            file_clicked = resp.clicked();
        }
        let widths: Vec<_> =
            tabs.iter().map(|&(_, label)| ui.painter().layout_no_wrap(label.into(), semibold(tab_size), pal().ink).size().x).collect();
        let k = scale();
        let padding = ((ui.available_width() - widths.iter().sum::<f32>() - 80.0) / tabs.len().max(1) as f32).clamp(8.0 * k, 26.0 * k);
        for (&(tab, label), width) in tabs.iter().zip(widths) {
            let w = width + padding;
            let on = *selected == tab;
            let (resp, rect) = tab_button(ui, w, label, on);
            if on && !collapsed {
                open = Some((rect, label));
            } else {
                let font = if on { semibold(tab_size) } else { FontId::proportional(tab_size) };
                ui.painter().text(rect.center(), Align2::CENTER_CENTER, label, font, if on { pal().ink } else { pal().muted });
            }
            if resp.clicked() {
                if on && let Some(c) = collapse.as_deref_mut() {
                    *c = false;
                }
                *selected = tab;
            }
            if resp.double_clicked()
                && let Some(c) = collapse.as_deref_mut()
            {
                *c = !*c;
            }
        }
        let Some(collapsed) = collapse else { return };
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.add_space(8.0);
            let (glyph, name, tip) = if *collapsed {
                (icon::DOWN, "Show the ribbon", "Show the ribbon")
            } else {
                (icon::UP, "Hide the ribbon", "Hide the ribbon and keep the tabs visible. Double-clicking a tab does the same.")
            };
            if quick(ui, glyph, name, tip, true) {
                *collapsed = !*collapsed;
            }
        });
    });
    (file_clicked, open)
}

fn card<T: Copy + Debug + Hash>(ui: &mut egui::Ui, tab: T, body: impl FnOnce(&mut egui::Ui, T)) {
    egui::Frame::new()
        .fill(pal().surface)
        .stroke(Stroke::new(1.0, pal().line))
        .corner_radius(CornerRadius::same(8))
        .inner_margin(egui::Margin::symmetric(8, 4))
        .outer_margin(egui::Margin { left: 6, right: 6, top: 0, bottom: 6 })
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            let key = ui.scope_id().with(("ribbon-offset", tab));
            let mut scroll = egui::ScrollArea::horizontal().id_salt(("ribbon", tab));
            if let Some(x) = ui.data_mut(|data| data.remove_temp::<f32>(key)) {
                scroll = scroll.horizontal_scroll_offset(x);
            }
            let strip = scroll.show(ui, |ui| {
                ui.horizontal(|ui| body(ui, tab));
            });
            ribbon_arrows(ui, key, strip.inner_rect, strip.content_size.x, strip.state.clamped_offset().x);
        });
}

/// Without the Windows frame, the app gives the edges their resize handles.
fn resize_edges(ctx: &egui::Context) {
    let screen = ctx.content_rect();
    let Some(pos) = ctx.input(|i| i.pointer.hover_pos()) else { return };
    let m = RESIZE_EDGE;
    let (l, r, t, b) = (pos.x < screen.left() + m, pos.x > screen.right() - m, pos.y < screen.top() + m, pos.y > screen.bottom() - m);
    let dir = match (l, r, t, b) {
        (true, _, true, _) => Some((ResizeDirection::NorthWest, CursorIcon::ResizeNwSe)),
        (_, true, true, _) => Some((ResizeDirection::NorthEast, CursorIcon::ResizeNeSw)),
        (true, _, _, true) => Some((ResizeDirection::SouthWest, CursorIcon::ResizeNeSw)),
        (_, true, _, true) => Some((ResizeDirection::SouthEast, CursorIcon::ResizeNwSe)),
        (true, ..) => Some((ResizeDirection::West, CursorIcon::ResizeHorizontal)),
        (_, true, ..) => Some((ResizeDirection::East, CursorIcon::ResizeHorizontal)),
        (_, _, true, _) => Some((ResizeDirection::North, CursorIcon::ResizeVertical)),
        (.., true) => Some((ResizeDirection::South, CursorIcon::ResizeVertical)),
        _ => None,
    };
    if let Some((dir, cursor)) = dir {
        ctx.set_cursor_icon(cursor);
        if ctx.input(|i| i.pointer.primary_pressed()) {
            ctx.send_viewport_cmd(ViewportCommand::BeginResize(dir));
        }
    }
}

/// Shared File view with a command rail and an application-specific content area.
/// An empty label is a spacer. A command of `None` goes back without running an action.
/// Choosing a command in either area or pressing Escape closes the view.
pub fn backstage<'a, T>(
    ui: &mut egui::Ui,
    open: &mut bool,
    items: impl IntoIterator<Item = (char, &'a str, Option<T>)>,
    enabled: impl Fn(&T) -> bool,
    body: impl FnOnce(&mut egui::Ui) -> Option<T>,
) -> Option<T> {
    let mut chosen = None;
    let k = scale();
    egui::Panel::left("backstage-nav")
        .exact_size(220.0 * k)
        .resizable(false)
        .frame(egui::Frame::new().fill(pal().accent).inner_margin(egui::Margin::symmetric(0, 12)))
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing = Vec2::new(0.0, 2.0);
            for (glyph, label, cmd) in items {
                let enabled = cmd.as_ref().is_none_or(&enabled);
                if label.is_empty() {
                    ui.add_space(12.0);
                    continue;
                }
                let sense = if enabled { Sense::click() } else { Sense::hover() };
                let (rect, resp) = ui.allocate_exact_size(Vec2::new(220.0, 40.0) * k, sense);
                resp.widget_info(|| WidgetInfo::labeled(Role::Button, enabled, label));
                if resp.hovered() && enabled {
                    ui.painter().rect_filled(rect, 0.0, Color32::from_white_alpha(32));
                }
                let colour = if enabled { pal().on_accent } else { pal().on_accent.gamma_multiply(0.45) };
                paint_icon(ui, rect.left_center() + Vec2::new(26.0 * k, 0.0), glyph, 16.0 * k, colour);
                ui.painter().text(
                    rect.left_center() + Vec2::new(50.0 * k, 0.0),
                    Align2::LEFT_CENTER,
                    label,
                    FontId::proportional(14.0 * k),
                    colour,
                );
                if resp.has_focus() {
                    ui.painter().rect_stroke(rect.shrink(1.0), 3.0, Stroke::new(1.5, pal().on_accent), egui::StrokeKind::Inside);
                }
                if enabled && resp.clicked() {
                    *open = false;
                    chosen = cmd;
                }
            }
        });
    let content =
        egui::CentralPanel::default().frame(egui::Frame::new().fill(pal().surface).inner_margin(egui::Margin::same(32))).show(ui, body);
    let action = chosen.or(content.inner);
    if action.is_some() || ui.input(|i| i.key_pressed(egui::Key::Escape)) {
        *open = false;
    }
    action
}

/// Standard heading and document details in the File view.
pub fn backstage_info(ui: &mut egui::Ui, title: &str, notes: &[(String, bool)]) {
    ui.label(egui::RichText::new("Info").font(semibold(26.0 * scale())).color(pal().ink));
    ui.add_space(14.0);
    ui.label(egui::RichText::new(title).size(15.0 * scale()).color(pal().ink));
    for (note, _) in notes {
        ui.label(egui::RichText::new(note).color(pal().muted));
    }
    ui.add_space(20.0);
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui_kittest::{Harness, kittest::Queryable};

    #[derive(Default)]
    struct Window {
        tab: u8,
        collapsed: bool,
        file: bool,
        action: Option<&'static str>,
    }

    fn draw(ui: &mut egui::Ui, state: &mut Window) {
        chrome(ui, |ui| {
            title_bar(ui, "Workspace", &[], |ui, _, _| {
                if quick(ui, icon::SAVE, "Quick save", "Save", true) {
                    state.action = Some("save");
                }
            });
            if !state.file {
                state.file = show(ui, &mut state.tab, &mut state.collapsed, &[(2, "View"), (9, "Tools")], true, |ui, tab| {
                    group(ui, "Commands", |ui| {
                        if tab == 9 {
                            stack(ui, |ui| {
                                if small(ui, icon::FIND, "Find", "Find", false, true) {
                                    state.action = Some("find");
                                }
                            });
                        } else {
                            large(ui, icon::CHART, "Chart", "", false, true);
                        }
                    });
                });
            }
        });
        if state.file {
            let items = [(icon::BACK, "Back", None), (icon::DELETE, "Delete", Some("delete")), (icon::OPEN, "Open", Some("open"))];
            if let Some(command) = backstage(
                ui,
                &mut state.file,
                items,
                |&action| action != "delete",
                |ui| {
                    backstage_info(ui, "Workspace", &[]);
                    ui.button("Recent item").clicked().then_some("recent")
                },
            ) {
                state.action = Some(command);
            }
        }
    }

    fn window() -> Harness<'static, Window> {
        crate::test_harness()
            .with_size([680., 360.])
            .with_context_setup(crate::theme::apply)
            .build_ui_state(draw, Window { tab: 2, ..Window::default() })
    }

    #[test]
    fn title_text_drags_and_maximises_but_buttons_never_drag_the_window() {
        let mut h =
            crate::test_harness().with_size([680., 360.]).with_step_dt(0.02).with_context_setup(crate::theme::apply).build_ui(|ui| {
                chrome(ui, |ui| {
                    title_bar(ui, "Stage 1", &[("Bosch EDC17C64".into(), false)], |ui, _, _| {
                        quick(ui, icon::SAVE, "Quick save", "Save", true);
                    });
                });
            });
        h.run();
        let ecu = h.get_by_label("Bosch EDC17C64").rect().center();
        let save = h.get_by_label("Quick save").rect().center();
        let close = h.get_by_label("Close").rect().center();
        for (from, draggable) in [(ecu, true), (Pos2::new(340., ecu.y), true), (save, false), (close, false)] {
            let to = from + Vec2::new(0., 16.);
            h.drag_at(from);
            h.step();
            h.event(egui::Event::PointerMoved(to));
            h.step();
            assert_eq!(h.output().viewport_output[&egui::ViewportId::ROOT].commands.contains(&ViewportCommand::StartDrag), draggable);
            h.drop_at(to);
            h.step();
        }
        h.get_by_label("Bosch EDC17C64").click();
        h.get_by_label("Bosch EDC17C64").click();
        h.step();
        assert!(h.output().viewport_output[&egui::ViewportId::ROOT].commands.contains(&ViewportCommand::Maximized(true)));
    }

    /// At a body text size: the heights of the title bar's Close button, a tab
    /// and a large command, then that command's width.
    fn sizes(body: f32) -> [f32; 4] {
        let mut h = window();
        crate::theme::apply_look(&h.ctx, crate::theme::ThemeKind::Light, body);
        h.run();
        let chart = h.get_by_label("Chart").rect();
        let tab = h.get_by_role_and_label(Role::Tab, "Tools").rect();
        [h.get_by_label("Close").rect().height(), tab.height(), chart.height(), chart.width()]
    }

    #[test]
    fn the_title_tabs_and_commands_follow_the_text_size() {
        let normal = sizes(crate::theme::BODY_SIZE);
        assert_eq!(normal[..3], [TITLE_HEIGHT, 30., RIBBON_H]);
        let grown = sizes(18.);
        for (before, now) in normal.into_iter().zip(grown) {
            assert!((now / before - 18. / crate::theme::BODY_SIZE).abs() < 0.03, "{before} became {now}");
        }
        // Smaller text shrinks them too, but never past four fifths: the icons stop reading.
        let small = sizes(9.);
        for (before, now) in normal.into_iter().zip(small) {
            assert!((now / before - 0.8).abs() < 0.03, "{before} became {now}");
        }
    }

    #[test]
    fn page_tabs_switch_pages_without_a_file_menu_or_collapse_command() {
        let mut h = crate::test_harness().with_size([420., 360.]).with_context_setup(crate::theme::apply).build_ui_state(
            |ui, selected: &mut u8| {
                chrome(ui, |ui| {
                    title_bar(ui, "Workspace", &[], |_, _, _| {});
                    page_tabs(ui, selected, &[(2, "Projects"), (9, "Open projects"), (11, "Plugins"), (13, "Settings"), (17, "Help")]);
                });
            },
            2,
        );
        h.run();
        assert!(h.query_by_label("Hide the ribbon").is_none());
        assert!(h.query_by_label("File").is_none());
        h.get_by_role_and_label(egui::Role::Tab, "Help").click();
        h.run();
        assert_eq!(*h.state(), 17);
        h.get_by_role_and_label(egui::Role::Tab, "Open projects").click();
        h.run();
        assert_eq!(*h.state(), 9);
    }

    #[test]
    fn application_tab_keys_and_quick_commands_survive_collapse() {
        let mut h = window();
        h.run();
        h.get_by_label("Chart");
        h.get_by_label("Tools").click();
        h.run();
        assert_eq!(h.state().tab, 9);
        h.get_by_label("Find").click();
        h.run();
        assert_eq!(h.state_mut().action.take(), Some("find"));
        h.get_by_label("Hide the ribbon").click();
        h.run();
        assert!(h.query_by_label("Find").is_none());
        h.get_by_label("Quick save").click();
        h.run();
        assert_eq!(h.state_mut().action.take(), Some("save"));
        h.get_by_label("Show the ribbon").click();
        h.run();
        h.get_by_label("Find");
    }

    #[test]
    fn file_view_respects_availability_and_returns_actions_from_both_areas() {
        let mut h = window();
        h.run();
        for (label, expected) in [("Back", None), ("Open", Some("open")), ("Recent item", Some("recent"))] {
            h.get_by_label("File").click();
            h.run();
            h.get_by_label("Delete").click();
            h.run();
            assert!(h.state().file);
            assert_eq!(h.state().action, None);
            h.get_by_label(label).click();
            h.run();
            assert!(!h.state().file);
            assert_eq!(h.state_mut().action.take(), expected);
        }
        h.get_by_label("File").click();
        h.run();
        h.key_press(egui::Key::Escape);
        h.run();
        assert!(!h.state().file);
        assert_eq!(h.state().action, None);
    }

    #[test]
    fn every_icon_is_drawn_without_the_windows_fonts() {
        // The keys are read from this file, so a new one cannot be left out.
        // Each is a drawing of ours or a glyph of the bundled LT Icons font:
        // the harness panics on a character that no built-in font has.
        let keys: Vec<char> = include_str!("ribbon.rs")
            .lines()
            .filter(|line| line.trim_start().starts_with("pub const "))
            .filter_map(|line| line.split_once(": char = '\\u{")?.1.split_once('}'))
            .map(|(hex, _)| char::from_u32(u32::from_str_radix(hex, 16).unwrap()).unwrap())
            .collect();
        assert!(keys.len() >= 60 && keys.contains(&icon::SWITCH) && keys.contains(&icon::REMOVE), "{keys:?}");
        let mut h = crate::test_harness().with_size([400., 200.]).with_context_setup(crate::theme::apply).build_ui(move |ui| {
            let ink = ui.visuals().text_color();
            for (i, key) in keys.iter().enumerate() {
                for (row, size) in [16., 32.].into_iter().enumerate() {
                    paint_icon(ui, Pos2::new(20. + 40. * (i % 9) as f32, 20. + 40. * row as f32), *key, size, ink);
                }
            }
        });
        h.run();
    }
}
