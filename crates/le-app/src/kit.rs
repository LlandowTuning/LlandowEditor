//! The app's own small widgets, drawn the same wherever they are used: icon
//! buttons, a tab strip, state chips and the rows of a version list. Icons share the
//! ribbon’s drawings and colours come from the theme.

use eframe::egui;

use crate::chrome::{icon, semibold};
use crate::theme::pal;
pub use le_ui::ribbon::paint_icon as glyph;

thread_local! {
    static SCALE: std::cell::Cell<f32> = const { std::cell::Cell::new(1.0) };
}

/// Draw the small buttons of a dense bar (`mini`, `mini_text`, `pict`,
/// `arrow_button`, `small_command`) at `scale` of their size inside `body`.
pub fn scaled<R>(scale: f32, body: impl FnOnce() -> R) -> R {
    let before = SCALE.replace(scale);
    let out = body();
    SCALE.set(before);
    out
}

/// The scale in force (see [`scaled`]).
fn k() -> f32 {
    SCALE.get()
}

/// Keep keyboard focus visible on controls painted outside egui's button widget.
pub fn focus_ring(ui: &egui::Ui, response: &egui::Response) {
    if response.has_focus() {
        ui.painter().rect_stroke(response.rect.shrink(1.0), 3.0, egui::Stroke::new(1.5, pal().ink), egui::StrokeKind::Inside);
    }
}

mod sync_offset;
pub(crate) use sync_offset::sync_offset_field;

/// A date and time from the index as it is read: no `T`, no `Z`.
pub fn plain_time(stamp: &str) -> String {
    stamp.replace('T', " ").trim_end_matches('Z').to_string()
}

/// A button with an icon and a label. `primary` is the one filled in the accent colour.
pub fn command(ui: &mut egui::Ui, icon: char, label: &str, primary: bool, enabled: bool) -> egui::Response {
    let p = pal();
    let font = egui::TextStyle::Button.resolve(ui.style());
    let text_w = ui.painter().layout_no_wrap(label.to_string(), font.clone(), p.ink).size().x;
    let sense = if enabled { egui::Sense::click() } else { egui::Sense::hover() };
    let height = (ui.text_style_height(&egui::TextStyle::Button) + 8.).max(28.);
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(text_w + 40.0, height), sense);
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, enabled && ui.is_enabled(), label));
    let down = resp.is_pointer_button_down_on();
    let over = resp.hovered();
    let (fill, line, ink, icon_ink) = if !enabled {
        let faded = p.muted.gamma_multiply(0.6);
        (p.face, p.line, faded, faded)
    } else if primary {
        let fill = if down {
            p.accent.lerp_to_gamma(p.ink, 0.22)
        } else if over {
            p.accent.lerp_to_gamma(p.ink, 0.11)
        } else {
            p.accent
        };
        (fill, egui::Color32::TRANSPARENT, p.on_accent, p.on_accent)
    } else {
        let fill = if down {
            p.pressed
        } else if over {
            p.hover
        } else {
            p.button
        };
        (fill, p.border, p.ink, p.accent)
    };
    ui.painter().rect_filled(rect, 4.0, fill);
    ui.painter().rect_stroke(rect, 4.0, egui::Stroke::new(1.0, line), egui::StrokeKind::Inside);
    glyph(ui, rect.left_center() + egui::vec2(17.0, 0.0), icon, 13.0, icon_ink);
    ui.painter().text(rect.left_center() + egui::vec2(30.0, -0.5), egui::Align2::LEFT_CENTER, label, font, ink);
    focus_ring(ui, &resp);
    resp
}

/// A thin upright line between groups of a toolbar.
pub fn divider(ui: &mut egui::Ui) {
    let (r, _) = ui.allocate_exact_size(egui::vec2(9.0, 28.0), egui::Sense::hover());
    ui.painter().vline(r.center().x, (r.top() + 5.0)..=(r.bottom() - 5.0), egui::Stroke::new(1.0, pal().line));
}

/// A button that is only an icon; `name` is what a screen reader and the tooltip call it.
pub fn icon_button(ui: &mut egui::Ui, icon: char, name: &str, enabled: bool, danger: bool) -> egui::Response {
    let p = pal();
    let sense = if enabled { egui::Sense::click() } else { egui::Sense::hover() };
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(30.0, 28.0), sense);
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, enabled, name));
    let over = enabled && resp.hovered();
    let mut ink = if !enabled {
        p.muted.gamma_multiply(0.5)
    } else if danger {
        p.muted
    } else {
        p.accent
    };
    if over {
        let fill = if danger {
            p.close_red
        } else if resp.is_pointer_button_down_on() {
            p.pressed_flat
        } else {
            p.hover_flat
        };
        ui.painter().rect_filled(rect, 4.0, fill);
        if danger {
            ink = egui::Color32::WHITE;
        }
    }
    glyph(ui, rect.center(), icon, 14.0, ink);
    focus_ring(ui, &resp);
    resp
}

/// A small rounded label, for a state: open in this window, needs attention.
pub fn chip(ui: &mut egui::Ui, icon: char, text: &str, ink: egui::Color32) {
    let font = egui::TextStyle::Small.resolve(ui.style());
    let text_w = ui.painter().layout_no_wrap(text.to_string(), font.clone(), ink).size().x;
    let height = (ui.text_style_height(&egui::TextStyle::Small) + 5.).max(20.);
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(text_w + 32.0, height), egui::Sense::hover());
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, true, text));
    ui.painter().rect_filled(rect, 10.0, ink.gamma_multiply(0.12));
    glyph(ui, rect.left_center() + egui::vec2(13.0, 0.0), icon, 10.0, ink);
    ui.painter().text(rect.left_center() + egui::vec2(23.0, -0.5), egui::Align2::LEFT_CENTER, text, font, ink);
}

/// One tab of a [`tabs`] strip.
pub struct TabItem<'a, T> {
    pub value: T,
    pub icon: Option<char>,
    pub label: &'a str,
    /// A number shown small after the label.
    pub count: Option<usize>,
    /// The number is something to look at: it is drawn amber when above zero.
    pub warn: bool,
    pub tip: Option<&'a str>,
}

impl<'a, T> TabItem<'a, T> {
    pub fn new(value: T, label: &'a str) -> Self {
        Self { value, icon: None, label, count: None, warn: false, tip: None }
    }

    pub fn icon(mut self, icon: char) -> Self {
        self.icon = Some(icon);
        self
    }

    pub fn count(mut self, count: usize) -> Self {
        self.count = Some(count);
        self
    }
}

/// Tabs as one strip, the chosen one raised. Returns the tab clicked, if it is another.
pub fn tabs<T: Copy + PartialEq>(ui: &mut egui::Ui, current: T, items: &[TabItem<'_, T>]) -> Option<T> {
    let p = pal();
    let mut picked = None;
    egui::Frame::new().fill(p.face).stroke(egui::Stroke::new(1.0, p.line)).corner_radius(6.0).inner_margin(egui::Margin::same(2)).show(
        ui,
        |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = egui::Vec2::splat(2.0);
                let size = egui::TextStyle::Button.resolve(ui.style()).size;
                let normal = egui::FontId::proportional(size);
                let bold = le_ui::dialog::emphasis(ui.ctx(), size);
                let small = egui::TextStyle::Small.resolve(ui.style());
                let height = (ui.text_style_height(&egui::TextStyle::Button) + 6.).max(24.);
                for item in items {
                    let on = item.value == current;
                    let font = if on { bold.clone() } else { normal.clone() };
                    let number = item.count.map(|c| c.to_string());
                    // Reserve the selected width so choosing a tab never shifts the next row.
                    let width = |font: &egui::FontId| ui.painter().layout_no_wrap(item.label.to_string(), font.clone(), p.ink).size().x;
                    let text_w = width(&bold).max(width(&normal));
                    let number_w =
                        number.as_ref().map_or(0.0, |n| ui.painter().layout_no_wrap(n.clone(), small.clone(), p.ink).size().x + 6.0);
                    let icon_w = if item.icon.is_some() { 20.0 } else { 0.0 };
                    let (rect, resp) = ui.allocate_exact_size(egui::vec2(icon_w + text_w + number_w + 20.0, height), egui::Sense::click());
                    resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, ui.is_enabled(), on, item.label));
                    if on {
                        ui.painter().rect_filled(rect, 4.0, p.surface);
                        ui.painter().rect_stroke(rect, 4.0, egui::Stroke::new(1.0, p.border), egui::StrokeKind::Inside);
                    } else if resp.hovered() {
                        ui.painter().rect_filled(rect, 4.0, p.hover_flat);
                    }
                    let ink = if on { p.accent } else { p.ink };
                    if let Some(c) = item.icon {
                        glyph(ui, rect.left_center() + egui::vec2(18.0, 0.0), c, 12.0, if on { p.accent } else { p.muted });
                    }
                    ui.painter().text(
                        rect.left_center() + egui::vec2(10.0 + icon_w, -0.5),
                        egui::Align2::LEFT_CENTER,
                        item.label,
                        font,
                        ink,
                    );
                    if let Some(n) = number {
                        let number_ink = if item.warn && item.count.unwrap_or(0) > 0 { p.warning() } else { p.muted };
                        ui.painter().text(
                            rect.right_center() - egui::vec2(9.0, 0.5),
                            egui::Align2::RIGHT_CENTER,
                            n,
                            small.clone(),
                            number_ink,
                        );
                    }
                    focus_ring(ui, &resp);
                    if resp.clicked() && !on {
                        picked = Some(item.value);
                    }
                    if let Some(tip) = item.tip {
                        resp.on_hover_text(tip);
                    }
                }
            });
        },
    );
    picked
}

/// One version in a list to choose from: a dot (filled for the Original), the
/// name, faint tags after it, the date at the right, and a tick when chosen.
/// It is named `name` for screen readers and tests.
pub fn version_row(ui: &mut egui::Ui, name: &str, tags: &[&str], created_at: &str, original: bool, picked: bool) -> egui::Response {
    let p = pal();
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 26.0), egui::Sense::click());
    resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, picked, name));
    if picked {
        ui.painter().rect_filled(rect, 4.0, p.checked);
    } else if resp.hovered() {
        ui.painter().rect_filled(rect, 4.0, p.hover_flat);
    }
    let mid = rect.center().y;
    let dot = if picked { p.accent } else { p.muted };
    let at = egui::pos2(rect.left() + 13.0, mid);
    if original {
        ui.painter().circle_filled(at, 4.0, dot);
    } else {
        ui.painter().circle_stroke(at, 3.5, egui::Stroke::new(1.5, dot));
    }
    let small = egui::FontId::proportional(11.0);
    let mut right = rect.right() - 8.0;
    if picked {
        glyph(ui, egui::pos2(right - 6.0, mid), icon::CHECK, 11.0, p.accent);
        right -= 20.0;
    }
    let date = ui.painter().text(egui::pos2(right, mid - 0.5), egui::Align2::RIGHT_CENTER, plain_time(created_at), small.clone(), p.muted);
    let painter = ui.painter().with_clip_rect(egui::Rect::from_min_max(rect.min, egui::pos2(date.left() - 8.0, rect.bottom())));
    let text = painter.text(egui::pos2(rect.left() + 24.0, mid - 0.5), egui::Align2::LEFT_CENTER, name, semibold(13.0), p.ink);
    if !tags.is_empty() {
        painter.text(egui::pos2(text.right() + 10.0, mid - 0.5), egui::Align2::LEFT_CENTER, tags.join("  ·  "), small, p.muted);
    }
    focus_ring(ui, &resp);
    resp
}

/// A or B in a small square, as the compare workspace names its sides.
pub fn side_badge(ui: &mut egui::Ui, letter: &str, lit: bool) {
    let p = pal();
    let (rect, _) = ui.allocate_exact_size(egui::vec2(20.0, 20.0), egui::Sense::hover());
    if lit {
        ui.painter().rect_filled(rect, 4.0, p.accent);
    } else {
        ui.painter().rect_stroke(rect, 4.0, egui::Stroke::new(1.0, p.border), egui::StrokeKind::Inside);
    }
    ui.painter().text(
        rect.center() - egui::vec2(0.0, 0.5),
        egui::Align2::CENTER_CENTER,
        letter,
        semibold(12.0),
        if lit { p.on_accent } else { p.muted },
    );
}

/// A detail group shared by the project inspector, plugin settings and consent dialogs.
pub fn section(ui: &mut egui::Ui, title: &str, body: impl FnOnce(&mut egui::Ui)) {
    detail_section(ui, None, title, body);
}

pub fn detail_section(ui: &mut egui::Ui, mark: Option<char>, title: &str, body: impl FnOnce(&mut egui::Ui)) {
    let p = pal();
    egui::Frame::new()
        .fill(p.surface)
        .stroke(egui::Stroke::new(1., p.line))
        .corner_radius(6.)
        .inner_margin(egui::Margin::symmetric(12, 10))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing.y = 4.;
            if !title.is_empty() {
                ui.horizontal(|ui| {
                    if let Some(mark) = mark {
                        let (tile, _) = ui.allocate_exact_size(egui::vec2(18., 18.), egui::Sense::hover());
                        glyph(ui, tile.center(), mark, 14., p.accent);
                    }
                    let size = egui::TextStyle::Body.resolve(ui.style()).size.max(13.5);
                    ui.add(egui::Label::new(egui::RichText::new(title).font(semibold(size)).color(p.ink)).wrap());
                });
                ui.add_space(3.);
            }
            body(ui);
        });
}

/// A line of advice or a problem, with its icon, on a tint of its colour.
pub fn notice(ui: &mut egui::Ui, mark: char, ink: egui::Color32, text: &str) {
    egui::Frame::new().fill(ink.gamma_multiply(0.1)).corner_radius(6.0).inner_margin(egui::Margin::symmetric(10, 6)).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.horizontal_top(|ui| {
            let (r, _) = ui.allocate_exact_size(egui::vec2(16.0, 18.0), egui::Sense::hover());
            glyph(ui, r.center(), mark, 12.0, ink);
            ui.add(egui::Label::new(egui::RichText::new(text).color(ink)).wrap());
        });
    });
}

/// Width of a button or pictogram in a compact toolbar.
pub fn mini_width() -> f32 {
    22.0 * k()
}

/// A small square icon button for a dense toolbar, lit while `on`.
pub fn mini(ui: &mut egui::Ui, icon: char, name: &str, on: bool, enabled: bool) -> egui::Response {
    let p = pal();
    let sense = if enabled { egui::Sense::click() } else { egui::Sense::hover() };
    let (rect, resp) = ui.allocate_exact_size(egui::Vec2::splat(mini_width()), sense);
    resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, enabled, on, name));
    if enabled && resp.is_pointer_button_down_on() {
        ui.painter().rect_filled(rect, 4.0, p.pressed_flat);
    } else if on {
        ui.painter().rect_filled(rect, 4.0, p.checked);
        ui.painter().rect_stroke(rect, 4.0, egui::Stroke::new(1.0, p.accent.gamma_multiply(0.5)), egui::StrokeKind::Inside);
    } else if enabled && resp.hovered() {
        ui.painter().rect_filled(rect, 4.0, p.hover_flat);
    }
    glyph(ui, rect.center(), icon, 12.0 * k(), if enabled { p.accent } else { p.muted.gamma_multiply(0.5) });
    focus_ring(ui, &resp);
    resp
}

/// What a row of search or copy arrows is about, drawn between them.
#[derive(Clone, Copy)]
pub enum Pict {
    Glyph(char),
    /// A short word in small type, where no glyph says it.
    Badge(&'static str),
    /// A selection: a dashed box.
    Selection,
}

/// A pictogram that is not a button: it names the arrows beside it.
pub fn pict(ui: &mut egui::Ui, what: Pict, tip: &str) {
    let p = pal();
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(mini_width(), 22.0 * k()), egui::Sense::hover());
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, true, tip));
    match what {
        Pict::Glyph(c) => glyph(ui, rect.center(), c, 11.0 * k(), p.ink),
        Pict::Badge(t) => {
            ui.painter().text(rect.center() - egui::vec2(0.0, 0.5), egui::Align2::CENTER_CENTER, t, semibold(9.5 * k()), p.ink);
        }
        Pict::Selection => {
            let r = egui::Rect::from_center_size(rect.center(), egui::vec2(13.0, 9.0) * k());
            ui.painter().rect_filled(r, 1.0, p.select);
            let line = egui::Stroke::new(1.0, p.ink);
            for (a, b) in [
                (r.left_top(), r.right_top()),
                (r.left_bottom(), r.right_bottom()),
                (r.left_top(), r.left_bottom()),
                (r.right_top(), r.right_bottom()),
            ] {
                ui.painter().extend(egui::Shape::dashed_line(&[a, b], line, 2.5, 1.5));
            }
        }
    }
    resp.on_hover_text(tip);
}

/// As [`mini`], with a short word in place of an icon ("16", "0x").
pub fn mini_text(ui: &mut egui::Ui, text: &str, name: &str, on: bool, enabled: bool) -> egui::Response {
    let p = pal();
    let font = semibold(11.0 * k());
    let ink = if enabled { if on { p.accent } else { p.ink } } else { p.muted.gamma_multiply(0.5) };
    let galley = ui.painter().layout_no_wrap(text.to_string(), font, ink);
    let sense = if enabled { egui::Sense::click() } else { egui::Sense::hover() };
    let (rect, resp) = ui.allocate_exact_size(egui::vec2((galley.size().x + 8.0 * k()).max(22.0 * k()), 22.0 * k()), sense);
    resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, enabled, on, name));
    if enabled && resp.is_pointer_button_down_on() {
        ui.painter().rect_filled(rect, 4.0, p.pressed_flat);
    } else if on {
        ui.painter().rect_filled(rect, 4.0, p.checked);
        ui.painter().rect_stroke(rect, 4.0, egui::Stroke::new(1.0, p.accent.gamma_multiply(0.5)), egui::StrokeKind::Inside);
    } else if enabled && resp.hovered() {
        ui.painter().rect_filled(rect, 4.0, p.hover_flat);
    }
    ui.painter().galley(rect.center() - galley.size() / 2.0, galley, ink);
    focus_ring(ui, &resp);
    resp
}

/// Which way an arrow button points: at the file it searches or writes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Way {
    Up,
    Down,
    Left,
    Right,
}

/// What a search arrow says before it is clicked (WinOLS colours its Find arrows).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Light {
    #[default]
    Off,
    /// The search finds places, and the files are not lined up at one of them: red.
    Found,
    /// The files are lined up at one of the places: green.
    Aligned,
}

impl Light {
    fn colour(self) -> Option<egui::Color32> {
        match self {
            Light::Off => None,
            Light::Found => Some(pal().close_red),
            Light::Aligned => Some(pal().success()),
        }
    }
}

/// A button that is a solid block arrow, as on WinOLS's connect bar.
pub fn arrow_button(ui: &mut egui::Ui, way: Way, name: &str, enabled: bool) -> egui::Response {
    arrow_light(ui, way, name, enabled, Light::Off, "")
}

/// An arrow button whose background says what its search would find.
pub fn arrow_light(ui: &mut egui::Ui, way: Way, name: &str, enabled: bool, light: Light, state: &str) -> egui::Response {
    let p = pal();
    let sense = if enabled { egui::Sense::click() } else { egui::Sense::hover() };
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(mini_width(), 22.0 * k()), sense);
    resp.widget_info(|| {
        let mut info = egui::WidgetInfo::labeled(egui::Role::Button, enabled, name);
        if !state.is_empty() {
            info.current_text_value = Some(state.to_string());
        }
        info
    });
    let down = enabled && resp.is_pointer_button_down_on();
    let hot = enabled && resp.hovered();
    let face = rect.shrink(1.0);
    let lit = if enabled { light.colour() } else { None };
    let fill = if down {
        p.pressed_flat
    } else if let Some(c) = lit {
        c.gamma_multiply(if hot { 0.55 } else { 0.4 })
    } else if hot {
        p.hover_flat
    } else {
        p.button
    };
    ui.painter().rect_filled(face, 4.0, fill);
    let line = lit.unwrap_or(if hot { p.accent } else { p.border });
    ui.painter().rect_stroke(face, 4.0, egui::Stroke::new(1.0, line), egui::StrokeKind::Inside);
    // On a coloured fill the ink keeps its contrast in every theme.
    let ink = if !enabled {
        p.muted.gamma_multiply(0.45)
    } else if lit.is_some() {
        p.ink
    } else {
        p.accent
    };
    // An arrow pointing up, turned to the way asked for: a head and a shaft.
    let turn = |x: f32, y: f32| -> egui::Pos2 {
        let v = match way {
            Way::Up => egui::vec2(x, y),
            Way::Down => egui::vec2(-x, -y),
            Way::Left => egui::vec2(y, -x),
            Way::Right => egui::vec2(-y, x),
        };
        rect.center() + v * k()
    };
    ui.painter().add(egui::Shape::convex_polygon(vec![turn(0.0, -6.0), turn(6.0, -0.5), turn(-6.0, -0.5)], ink, egui::Stroke::NONE));
    ui.painter().add(egui::Shape::convex_polygon(
        vec![turn(-2.5, -1.0), turn(2.5, -1.0), turn(2.5, 5.5), turn(-2.5, 5.5)],
        ink,
        egui::Stroke::NONE,
    ));
    focus_ring(ui, &resp);
    resp
}

/// A small text button for a dense bar.
pub fn small_command(ui: &mut egui::Ui, icon: char, label: &str) -> egui::Response {
    let p = pal();
    let galley = ui.painter().layout_no_wrap(label.to_string(), egui::FontId::proportional(11.5 * k()), p.ink);
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(galley.size().x + 28.0 * k(), 22.0 * k()), egui::Sense::click());
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, label));
    let fill = if resp.is_pointer_button_down_on() {
        p.pressed_flat
    } else if resp.hovered() {
        p.hover_flat
    } else {
        p.button
    };
    ui.painter().rect_filled(rect, 4.0, fill);
    ui.painter().rect_stroke(rect, 4.0, egui::Stroke::new(1.0, p.border), egui::StrokeKind::Inside);
    glyph(ui, egui::pos2(rect.left() + 12.0 * k(), rect.center().y), icon, 11.0 * k(), p.accent);
    ui.painter().galley(egui::pos2(rect.left() + 22.0 * k(), rect.center().y - galley.size().y / 2.0), galley, p.ink);
    focus_ring(ui, &resp);
    resp
}
