//! The Workspace introduction. Dropping it on dismissal releases both textures.
use crate::about_ui::RELEASE_URL;
use crate::app::settings::Settings;
use crate::chrome::semibold;
use crate::theme::{ThemeKind, pal};
use eframe::egui::{self, Align, Color32, Layout, Rect, RichText, TextStyle, TextureHandle, Ui, UiBuilder, Vec2, pos2, vec2};
use le_ui::dialog;

/// How the welcome screen was left.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Leave {
    Continue,
    Sample,
}

pub(super) struct Welcome {
    road: TextureHandle,
    dragon: TextureHandle,
}

impl Welcome {
    pub(super) fn new(ctx: &egui::Context) -> Self {
        let image = |png| {
            let icon = eframe::icon_data::from_png_bytes(png).expect("embedded welcome artwork");
            egui::ColorImage::from_rgba_unmultiplied([icon.width as usize, icon.height as usize], &icon.rgba)
        };
        let road = image(include_bytes!("../../assets/welcome.png"));
        // The website's cut-out dragon, in white against the shaded foreground.
        let mut dragon = image(include_bytes!("../../assets/llandow-dragon.png"));
        for pixel in dragon.pixels_mut() {
            *pixel = Color32::from_white_alpha(pixel.a());
        }
        Self {
            road: ctx.load_texture("welcome-road", road, egui::TextureOptions::LINEAR),
            dragon: ctx.load_texture("llandow-dragon", dragon, egui::TextureOptions::LINEAR),
        }
    }

    pub(super) fn show(&self, ui: &mut Ui, settings: &mut Settings) -> Option<Leave> {
        let p = pal();
        let background = match p.kind {
            ThemeKind::Light => Color32::from_rgb(233, 241, 247),
            ThemeKind::Dark => Color32::from_rgb(21, 30, 39),
            ThemeKind::HighContrast => p.face,
        };
        egui::CentralPanel::default()
            .frame(egui::Frame::new().fill(background))
            .show(ui, |ui| {
                let area = ui.available_rect_before_wrap();
                let body = TextStyle::Body.resolve(ui.style()).size;
                let scale = (body / 16.).max(1.);
                let room = area.shrink(if area.height() < 540. || area.width() < 850. { 10. } else { 28. });
                let width = room.width().min(900. * scale).min(room.height() * 2.1);
                let stacked = width < 480. || (width < 560. && room.height() > width * 0.9);
                let height = room.height().min(if stacked { 680. * scale } else { (480. * scale).min(width * 0.63) });
                let card = Rect::from_center_size(room.center(), vec2(width, height));
                let shadow = egui::Shadow { offset: [0, 9], blur: 32, spread: 0, color: Color32::from_black_alpha(35) };
                ui.painter().add(egui::Frame::new().fill(p.surface).stroke(egui::Stroke::new(1., p.line)).shadow(shadow).paint(card));
                let (art, content) = if stacked {
                    card.split_top_bottom_at_fraction(0.38)
                } else {
                    card.split_left_right_at_x(card.left() + (width * 0.425).min(height * 0.8).min(width - 365.))
                };
                self.poster(ui, art);
                let space = ((content.height() - 300.) / 180.).min((content.width() - 360.) / 150.).clamp(0., 1.);
                let inner = content.shrink2(vec2(16., 10.) + space * vec2(24., 24.));
                let button = body.max(15.);
                let wrap = inner.width() < button * 17.;
                let footer_height = (button * 1.5 + 16.) * if wrap { 2. } else { 1. };
                let (copy, actions) = inner.split_top_bottom_at_y(inner.bottom() - footer_height);
                let sample = ui.scope_builder(UiBuilder::new().max_rect(copy), |ui| introduction(ui, body, space)).inner;
                let proceed = ui.scope_builder(UiBuilder::new().max_rect(actions), |ui| footer(ui, settings, button, wrap)).inner;
                sample.then_some(Leave::Sample).or_else(|| proceed.then_some(Leave::Continue))
            })
            .inner
    }

    fn poster(&self, ui: &mut Ui, area: Rect) {
        // Cover the panel without stretching the car as the window changes shape.
        let aspect = area.aspect_ratio() / self.road.aspect_ratio();
        let crop = vec2(aspect.min(1.), aspect.recip().min(1.));
        let uv = Rect::from_center_size(pos2(0.5, 0.5 + (1. - crop.y) * 0.17), crop);
        egui::Image::new(&self.road).uv(uv).paint_at(ui, area);

        let size = (area.width() * 0.087).min(area.height() * 0.15);
        let shade = Color32::from_rgba_unmultiplied(4, 22, 41, 235);
        let mut mesh = egui::Mesh::default();
        for (y, color) in [(area.bottom() - size * 4.7, Color32::TRANSPARENT), (area.bottom() - size * 1.5, shade), (area.bottom(), shade)]
        {
            mesh.colored_vertex(pos2(area.left(), y), color);
            mesh.colored_vertex(pos2(area.right(), y), color);
        }
        mesh.indices.extend_from_slice(&[0, 1, 2, 1, 2, 3, 2, 3, 4, 3, 4, 5]);
        ui.painter().add(mesh);

        let name = "Llandow Editor";
        let title = ui.painter().layout_no_wrap(name.to_owned(), semibold(size), Color32::WHITE);
        let centre = pos2(area.center().x, area.bottom() - size * 1.55);
        let mark = Rect::from_center_size(centre - vec2((title.size().x + size * 0.4) / 2., 0.), Vec2::splat(size * 1.48));
        egui::Image::new(&self.dragon).paint_at(ui, mark);
        ui.painter().galley(mark.right_center() + vec2(size * 0.4, -title.size().y / 2.), title, Color32::WHITE);
        ui.allocate_rect(area, egui::Sense::hover()).widget_info(|| egui::WidgetInfo::labeled(egui::Role::Image, true, name));
    }
}

/// True when the sample project is asked for.
fn introduction(ui: &mut Ui, body: f32, space: f32) -> bool {
    let p = pal();
    let ink = if p.kind == ThemeKind::Light { Color32::from_rgb(16, 35, 52) } else { p.ink };
    let text = body.max(14. + 3. * space);
    let gap = 5. + 11. * space;
    let paragraph = |s| RichText::new(s).size(text).line_height(Some(text * (1.3 + 0.15 * space))).color(ink);
    ui.spacing_mut().item_spacing.y = 0.;
    // At large system text sizes only the introduction scrolls. Keep the link
    // and both actions reachable even at the minimum window height.
    ui.spacing_mut().scroll = egui::style::ScrollStyle { foreground_color: true, ..egui::style::ScrollStyle::solid() };
    // Room for the two links under the text, which share a line when they fit.
    let links = if ui.available_width() < text * 26. { 3. } else { 1.5 };
    let height = (ui.available_height() - text * links - gap * 2.5).max(0.);
    egui::ScrollArea::vertical().id_salt("welcome-copy").min_scrolled_height(0.).max_height(height).show(ui, |ui| {
        ui.heading(RichText::new("Welcome").font(semibold(26. + 12. * space)).color(ink));
        ui.add_space(gap);
        ui.label(paragraph(
            "Llandow Editor is built for speed. Edit ECU maps offline and use free map detection to find calibration tables in supported files.",
        ));
        ui.add_space(gap * 1.5);
        ui.label(RichText::new("Our mission").font(semibold(text + 2.)).color(ink));
        ui.add_space(gap * 0.4);
        ui.label(paragraph(
            "We want every tuner to have tools they can adapt. Llandow Editor is free and open source. Add features with plugins and extensions, or build your own.",
        ));
    });
    ui.add_space(gap * 1.35);
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing.x = text;
        ui.hyperlink_to(RichText::new(RELEASE_URL.trim_start_matches("https://")).font(semibold(text)), RELEASE_URL);
        ui.link(RichText::new("Open a sample project").font(semibold(text))).on_hover_text(crate::project::sample::HINT).clicked()
    })
    .inner
}

fn footer(ui: &mut Ui, settings: &mut Settings, size: f32, stacked: bool) -> bool {
    ui.style_mut().text_styles.insert(TextStyle::Button, egui::FontId::proportional(size));
    ui.spacing_mut().button_padding = vec2(22., 8.);
    ui.spacing_mut().icon_width = size + 2.;
    ui.spacing_mut().icon_spacing = 8.;
    let mut checkbox = |ui: &mut Ui| {
        if ui.checkbox(&mut settings.hide_welcome, RichText::new("Don’t show again").size(size)).changed() {
            settings.save();
        }
    };
    let proceed = |ui: &mut Ui| dialog::primary(ui, "Continue", true).clicked();
    let clicked = if stacked {
        checkbox(ui);
        proceed(ui)
    } else {
        ui.horizontal_centered(|ui| {
            checkbox(ui);
            ui.with_layout(Layout::right_to_left(Align::Center), proceed).inner
        })
        .inner
    };
    clicked
        || (ui.memory(|m| m.allows_interaction(ui.layer_id()) && m.focused().is_none())
            && ui.input_mut(|i| {
                i.consume_key(egui::Modifiers::NONE, egui::Key::Escape) || i.consume_key(egui::Modifiers::NONE, egui::Key::Enter)
            }))
}

#[cfg(all(test, feature = "render-tests"))]
#[test]
fn render_welcome_poster() {
    let Some(dir) = std::env::var_os("LT_RENDER_DIR").map(std::path::PathBuf::from) else { return };
    let mut h = egui_kittest::Harness::builder().with_size([1122., 1402.]).with_context_setup(crate::theme::apply).build_ui_state(
        |ui, art: &mut Option<Welcome>| {
            let rect = ui.ctx().content_rect();
            ui.set_clip_rect(rect);
            art.get_or_insert_with(|| Welcome::new(ui.ctx())).poster(ui, rect);
        },
        None,
    );
    h.run();
    h.render().unwrap().save(dir.join("welcome-poster.png")).unwrap();
}
