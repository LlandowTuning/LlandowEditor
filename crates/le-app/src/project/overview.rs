//! The Overview window: a picture of the whole file, each pixel a fixed number
//! of bytes coloured by what they are (maps by cell width, recognised maps,
//! likely maps, fill, code, random-looking bytes), with a legend. A frame on
//! the picture shows what the hex view has on screen; a click or a drag in the
//! picture moves the hex view there.
//!
//! The picture is a texture, built again only when the file, the maps, the
//! colours, the window size or the scale change.

use eframe::egui::{self, Color32, ColorImage, Pos2, Rect, Sense, Shape, Stroke, TextureHandle, TextureOptions, Vec2};
use le_core::overview::{self, Area, Kind, MapSpan, Pixel};
use le_core::project::Project;
use le_ui::dialog;

use crate::grid::HexGrid;
use crate::project::read_check::ReadCheck;
use crate::theme::{self, Colours};

/// Picture width in pixels (one pixel a point).
const PICTURE_W: usize = 128;
/// Room either side of the picture for the arrows.
const MARGIN: f32 = 9.0;
/// The fixed scales the settings menu offers.
const SCALES: [usize; 9] = [16, 32, 64, 128, 256, 512, 1024, 2048, 4096];

/// What the picture was last built from.
#[derive(Clone, PartialEq)]
struct Key {
    len: usize,
    revision: u64,
    have_areas: bool,
    maps: Vec<MapSpan>,
    colours: Colours,
    bytes_per_px: usize,
}

struct Picture {
    key: Key,
    texture: TextureHandle,
    pixels: Vec<Pixel>,
    rows: usize,
}

#[derive(Default)]
pub struct OverviewWindow {
    pub open: bool,
    /// `None`: fit the file to the window.
    pub bytes_per_px: Option<usize>,
    /// Block areas and which classes they were worked out from.
    areas: Option<((usize, usize), Vec<Area>)>,
    picture: Option<Picture>,
    /// Signs of a faulty read, and which file they are for.
    check: Option<((usize, usize), ReadCheck)>,
    /// The last click in the app was in this window, so Escape is for it.
    active: bool,
    /// Where the picture was last drawn.
    picture_rect: Option<Rect>,
}

/// The colour a kind is drawn with: the darker shade, or the lighter one for
/// pixels holding changed bytes.
pub fn colour(c: &Colours, kind: Kind, changed: bool) -> Color32 {
    let base = match kind {
        Kind::Map8 => c.ov_map8,
        Kind::Map16 => c.ov_map16,
        Kind::Map32 => c.ov_map32,
        Kind::Possible => c.ov_possible,
        Kind::Recognised => c.ov_recognised,
        Kind::Empty => c.ov_empty,
        Kind::Code => c.ov_code,
        Kind::Unknown => c.ov_unknown,
    };
    if changed { theme::lighter(base) } else { base }
}

fn label(kind: Kind) -> &'static str {
    match kind {
        Kind::Map8 => "8-bit maps",
        Kind::Map16 => "16-bit maps",
        Kind::Map32 => "32-bit maps",
        Kind::Possible => "Possible maps",
        Kind::Recognised => "Recognised maps",
        Kind::Empty => "Empty (fill)",
        Kind::Code => "Program code",
        Kind::Unknown => "Unrecognised",
    }
}

fn tip(kind: Kind) -> &'static str {
    match kind {
        Kind::Map8 | Kind::Map16 | Kind::Map32 => "Values and memory axes of maps in your enabled packs, by cell width",
        Kind::Possible => "Looks like tables, but no map is defined there",
        Kind::Recognised => "Maps in enabled packs that were imported, scanned, or come from a library or family detection",
        Kind::Empty => "One byte value repeated, such as 00 or FF",
        Kind::Code => "Neither fill nor tables: mostly program code",
        Kind::Unknown => "Random-looking bytes (compressed, encrypted, checksums), or not looked at yet",
    }
}

const HELP: &str = "The whole file, first byte at the top left, read across then down. \
Each pixel is a fixed number of bytes (shown at the bottom), coloured by what most of them are; \
a pixel touching a map takes the map's colour. The lighter shade of a colour marks pixels holding \
bytes changed from the original.\n\nThe frame and arrows show what the hex view has on screen. \
Click or drag in the picture to move the hex view there.\n\nThe gear button sets the bytes per pixel, \
or fits the file to the window. Escape closes the window after a click in it.";

/// `0x80` → "128 bytes", `0x1000` → "4 KiB".
fn scale_text(bpp: usize) -> String {
    if bpp >= 1024 && bpp.is_multiple_of(1024) {
        format!("{} KiB", bpp / 1024)
    } else if bpp == 1 {
        "1 byte".into()
    } else {
        format!("{bpp} bytes")
    }
}

impl OverviewWindow {
    /// Open or closed, at a scale, as the settings had it.
    pub fn new(open: bool, bytes_per_px: Option<usize>) -> Self {
        Self { open, bytes_per_px, ..Default::default() }
    }

    /// Show the window if it is open. Returns true when what is kept in the
    /// settings (open, scale) changed.
    pub fn show(&mut self, ctx: &egui::Context, grid: &mut HexGrid, project: Option<&Project>, colours: &Colours) -> bool {
        let before = (self.open, self.bytes_per_px);
        if self.open {
            let mut open = true;
            let shown = dialog::window(ctx, "Overview")
                .open(&mut open)
                .collapsible(false)
                .resizable([false, true])
                .default_height(440.0)
                .min_height(220.0)
                .default_pos(ctx.content_rect().right_top() + Vec2::new(-360.0, 120.0))
                .show(ctx, |ui| self.ui(ui, grid, project, colours));
            if let Some(inner) = shown
                && ctx.input(|i| i.pointer.any_pressed())
            {
                let pos = ctx.input(|i| i.pointer.interact_pos());
                self.active = pos.is_some_and(|p| inner.response.rect.contains(p));
            }
            if self.active && ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape)) {
                open = false;
            }
            if !open {
                self.open = false;
                self.active = false;
                // The texture is dropped with the picture; built again on the next open.
                self.picture = None;
                self.check = None;
            }
        }
        before != (self.open, self.bytes_per_px)
    }

    fn ui(&mut self, ui: &mut egui::Ui, grid: &mut HexGrid, project: Option<&Project>, colours: &Colours) {
        // What was read, not what it has been edited into.
        let read = project.and_then(|p| p.original(p.active_index())).unwrap_or_else(|| grid.image.baseline());
        let file = (read.as_ptr() as usize, read.len());
        if self.check.as_ref().is_none_or(|(of, _)| *of != file) {
            self.check = Some((file, ReadCheck::default()));
        }
        if let Some((_, check)) = &mut self.check {
            ui.scope(|ui| {
                ui.set_max_width(PICTURE_W as f32 + 180.0);
                check.show(ui, read);
            });
        }

        let len = grid.image.len();
        // Block areas, once the hex view's classes are in.
        let class_key = grid.overview_classes().map(|c| (c.as_ptr() as usize, c.len()));
        if let Some(k) = class_key {
            if self.areas.as_ref().is_none_or(|(have, _)| *have != k) {
                let classes = grid.overview_classes().unwrap_or_default().to_vec();
                self.areas = Some((k, overview::areas(grid.image.data(), &classes)));
            }
        } else {
            self.areas = None;
            // The classes come from another thread; look again soon.
            ui.ctx().request_repaint_after(std::time::Duration::from_millis(100));
        }

        let bottom_h = 22.0;
        ui.horizontal_top(|ui| {
            // The picture, as tall as the window allows.
            let height = (ui.available_height() - bottom_h).max(80.0);
            let fit_rows = height.floor() as usize;
            let bpp = self.bytes_per_px.unwrap_or_else(|| overview::fit_bytes_per_px(len, PICTURE_W * fit_rows));
            let maps = project.map(|p| overview::map_spans(p.pack_list())).unwrap_or_default();
            let key =
                Key { len, revision: grid.image.revision(), have_areas: self.areas.is_some(), maps, colours: *colours, bytes_per_px: bpp };
            if self.picture.as_ref().is_none_or(|p| p.key != key) {
                self.picture = Some(self.build(ui.ctx(), grid, key));
            }
            let pic = self.picture.as_ref().unwrap();
            let size = Vec2::new(PICTURE_W as f32 + 2.0 * MARGIN, pic.rows.max(1) as f32);
            egui::ScrollArea::vertical()
                .id_salt("overview-picture")
                .max_height(height)
                .auto_shrink([true, true])
                .scroll_source(egui::scroll_area::ScrollSource::MOUSE_WHEEL | egui::scroll_area::ScrollSource::SCROLL_BAR)
                .show(ui, |ui| {
                    let (rect, resp) = ui.allocate_exact_size(size, Sense::click_and_drag());
                    let pic_rect = Rect::from_min_size(rect.min + Vec2::new(MARGIN, 0.0), Vec2::new(PICTURE_W as f32, pic.rows as f32));
                    self.picture_rect = Some(pic_rect);
                    let painter = ui.painter_at(rect.expand(1.0));
                    painter.image(pic.texture.id(), pic_rect, Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)), Color32::WHITE);
                    painter.rect_stroke(pic_rect, 0.0, Stroke::new(1.0, theme::pal().border), egui::StrokeKind::Outside);
                    // Where the hex view is.
                    let top = grid.top_offset();
                    let shown = grid.visible_bytes().max(1);
                    let (y0, y1) = (top / bpp / PICTURE_W, (top + shown - 1).min(len.saturating_sub(1)) / bpp / PICTURE_W);
                    let frame = Rect::from_min_max(
                        Pos2::new(pic_rect.left(), pic_rect.top() + y0 as f32),
                        Pos2::new(pic_rect.right(), pic_rect.top() + y1 as f32 + 1.0),
                    );
                    painter.rect_stroke(frame, 0.0, Stroke::new(1.0, Color32::WHITE), egui::StrokeKind::Inside);
                    painter.rect_stroke(frame, 0.0, Stroke::new(1.0, Color32::BLACK), egui::StrokeKind::Outside);
                    let mid = frame.center().y;
                    let arrow = theme::pal().accent;
                    painter.add(Shape::convex_polygon(
                        vec![
                            Pos2::new(rect.left() + 1.0, mid - 5.0),
                            Pos2::new(pic_rect.left() - 1.0, mid),
                            Pos2::new(rect.left() + 1.0, mid + 5.0),
                        ],
                        arrow,
                        Stroke::NONE,
                    ));
                    painter.add(Shape::convex_polygon(
                        vec![
                            Pos2::new(rect.right() - 1.0, mid - 5.0),
                            Pos2::new(rect.right() - 1.0, mid + 5.0),
                            Pos2::new(pic_rect.right() + 1.0, mid),
                        ],
                        arrow,
                        Stroke::NONE,
                    ));
                    // On the press: go there, as a jump (Alt+← comes back). Held and
                    // moved: scroll along, the place centred, the cursor left alone.
                    if resp.is_pointer_button_down_on() {
                        let (pressed, moved, pos) =
                            ui.input(|i| (i.pointer.primary_pressed(), i.pointer.delta() != Vec2::ZERO, i.pointer.interact_pos()));
                        if let Some(at) = pos.and_then(|p| offset_at(pic_rect, p, bpp, len)) {
                            if pressed {
                                grid.jump(at);
                            } else if moved {
                                grid.scroll_to_offset(at.saturating_sub(grid.visible_bytes() / 2));
                            }
                        }
                    }
                    if let Some(p) = resp.hover_pos()
                        && let Some(at) = offset_at(pic_rect, p, bpp, len)
                    {
                        let px = pic.pixels[at / bpp];
                        let changed = if px.changed { ", changed" } else { "" };
                        resp.on_hover_text_at_pointer(format!("{at:08X}  {}{changed}", label(px.kind)));
                    }
                });

            // The legend, with the settings and help buttons at its top right.
            ui.vertical(|ui| {
                ui.horizontal(|ui| {
                    ui.label(egui::RichText::new("Maps").strong());
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.add(egui::Button::new("?").frame(false)).on_hover_text(HELP);
                        let gear =
                            egui::RichText::new(crate::chrome::icon::SETTINGS.to_string()).family(egui::FontFamily::Name("icons".into()));
                        ui.menu_button(gear, |ui| {
                            if ui.radio(self.bytes_per_px.is_none(), "Fit the file to the window").clicked() {
                                self.bytes_per_px = None;
                                ui.close();
                            }
                            ui.separator();
                            for s in SCALES {
                                if ui.radio(self.bytes_per_px == Some(s), format!("1 pixel = {}", scale_text(s))).clicked() {
                                    self.bytes_per_px = Some(s);
                                    ui.close();
                                }
                            }
                        })
                        .response
                        .on_hover_text("Bytes per pixel");
                    });
                });
                for kind in &Kind::ALL[..5] {
                    legend_row(ui, colours, *kind);
                }
                ui.add_space(6.0);
                ui.label(egui::RichText::new("Other").strong());
                for kind in &Kind::ALL[5..] {
                    legend_row(ui, colours, *kind);
                }
                ui.add_space(6.0);
                ui.label(egui::RichText::new("Darker: unchanged\nLighter: holds changes").small().weak());
            });
        });
        let bpp = self.picture.as_ref().map_or(1, |p| p.key.bytes_per_px);
        ui.label(format!("1 pixel = {}", scale_text(bpp)));
    }

    fn build(&self, ctx: &egui::Context, grid: &mut HexGrid, key: Key) -> Picture {
        let len = key.len;
        let areas: &[Area] = self.areas.as_ref().map_or(&[], |(_, a)| a);
        let changed = grid.diffs().runs().to_vec();
        let pixels = overview::picture(len, key.bytes_per_px, areas, &key.maps, &changed);
        let rows = pixels.len().div_ceil(PICTURE_W).max(1);
        let mut rgba: Vec<Color32> = pixels.iter().map(|px| colour(&key.colours, px.kind, px.changed)).collect();
        rgba.resize(PICTURE_W * rows, theme::pal().face);
        let image = ColorImage::new([PICTURE_W, rows], rgba);
        let texture = ctx.load_texture("overview-picture", image, TextureOptions::NEAREST);
        Picture { key, texture, pixels, rows }
    }

    /// The bytes per pixel of the picture on screen (tests).
    #[cfg(test)]
    pub fn shown_bytes_per_px(&self) -> Option<usize> {
        self.picture.as_ref().map(|p| p.key.bytes_per_px)
    }
}

/// The file offset under `p`, if it is on the picture.
fn offset_at(pic: Rect, p: Pos2, bpp: usize, len: usize) -> Option<usize> {
    if len == 0 || !pic.contains(p) {
        return None;
    }
    let x = ((p.x - pic.left()).floor().max(0.0) as usize).min(PICTURE_W - 1);
    let y = (p.y - pic.top()).floor().max(0.0) as usize;
    let at = (y * PICTURE_W + x) * bpp;
    (at < len).then_some(at)
}

/// Two swatches, darker and lighter, and the name.
fn legend_row(ui: &mut egui::Ui, colours: &Colours, kind: Kind) {
    ui.horizontal(|ui| {
        let (r, _) = ui.allocate_exact_size(Vec2::new(26.0, 13.0), Sense::hover());
        let half = Rect::from_min_size(r.min, Vec2::new(13.0, 13.0));
        ui.painter().rect_filled(half, 0.0, colour(colours, kind, false));
        ui.painter().rect_filled(half.translate(Vec2::new(13.0, 0.0)), 0.0, colour(colours, kind, true));
        ui.painter().rect_stroke(r, 0.0, Stroke::new(1.0, theme::pal().border), egui::StrokeKind::Outside);
        ui.label(label(kind)).on_hover_text(tip(kind));
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui_kittest::Harness;
    use egui_kittest::kittest::Queryable;
    use le_core::Image;

    #[test]
    fn offsets_follow_the_picture_across_then_down() {
        let pic = Rect::from_min_size(Pos2::new(10.0, 20.0), Vec2::new(PICTURE_W as f32, 50.0));
        assert_eq!(offset_at(pic, Pos2::new(10.5, 20.5), 64, 1 << 20), Some(0));
        assert_eq!(offset_at(pic, Pos2::new(13.5, 22.5), 64, 1 << 20), Some((2 * PICTURE_W + 3) * 64));
        assert_eq!(offset_at(pic, Pos2::new(5.0, 22.0), 64, 1 << 20), None);
        assert_eq!(offset_at(pic, Pos2::new(13.5, 22.5), 64, 100), None, "past the end of the file");
        assert_eq!(scale_text(128), "128 bytes");
        assert_eq!(scale_text(4096), "4 KiB");
    }

    #[test]
    fn colours_come_from_the_scheme_and_changes_are_lighter() {
        let mut c = Colours::LIGHT;
        c.ov_code = Color32::from_rgb(0, 100, 200);
        assert_eq!(colour(&c, Kind::Code, false), Color32::from_rgb(0, 100, 200));
        let light = colour(&c, Kind::Code, true);
        assert!(light.r() > 0 && light.g() > 100 && light.b() > 200);
        assert_ne!(colour(&c, Kind::Map8, false), colour(&c, Kind::Map16, false));
    }

    /// A 1 MiB file and the window, as the app shows them.
    fn harness() -> Harness<'static, (HexGrid, OverviewWindow)> {
        let mut grid = HexGrid::new(Image::new((0..1024 * 1024).map(|i| (i / 7) as u8).collect()));
        let _ = grid.wait_for_classes();
        let win = OverviewWindow { open: true, ..Default::default() };
        let mut h = crate::test_harness().with_size([1000.0, 700.0]).with_context_setup(crate::theme::apply).build_ui_state(
            |ui, (grid, win): &mut (HexGrid, OverviewWindow)| {
                let colours = Colours::LIGHT;
                win.show(ui.ctx(), grid, None, &colours);
                egui::CentralPanel::default().show(ui, |ui| crate::plot::show_linked(ui, grid, None));
            },
            (grid, win),
        );
        h.run();
        h.run();
        h
    }

    fn click_at(h: &mut Harness<'static, (HexGrid, OverviewWindow)>, pos: Pos2) {
        let button =
            |pressed| egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE };
        h.event(egui::Event::PointerMoved(pos));
        h.event(button(true));
        h.run();
        h.event(button(false));
        h.run();
    }

    #[test]
    fn a_click_in_the_picture_moves_the_hex_view() {
        let mut h = harness();
        assert!(h.query_by_label("Program code").is_some());
        assert!(h.query_by_label_contains("1 pixel = ").is_some());
        let bpp = h.state().1.shown_bytes_per_px().unwrap();
        assert!(bpp.is_power_of_two() && 1024 * 1024 / bpp <= PICTURE_W * 700, "fits: {bpp}");
        assert_eq!(h.state().0.top_offset(), 0);
        // Click two thirds of the way down the picture.
        let rows = (1024 * 1024 / bpp).div_ceil(PICTURE_W);
        assert_eq!(h.state().1.picture.as_ref().unwrap().rows, rows);
        let pic = h.state().1.picture_rect.unwrap();
        click_at(&mut h, pic.min + Vec2::new(40.5, (rows * 2 / 3) as f32 + 0.5));
        let g = &h.state().0;
        let expected = ((rows * 2 / 3) * PICTURE_W + 40) * bpp;
        assert!(g.cursor.abs_diff(expected) <= bpp, "cursor {:X}, wanted about {expected:X}", g.cursor);
        assert!(g.top_offset() > 0 && g.top_offset() <= g.cursor && g.cursor < g.top_offset() + g.visible_bytes(), "the hex view shows it");

        // Drag up to near the top: the view follows, the cursor stays.
        let cursor = g.cursor;
        let from = pic.min + Vec2::new(40.5, (rows * 2 / 3) as f32 + 0.5);
        let to = pic.min + Vec2::new(40.5, 10.5);
        h.event(egui::Event::PointerButton {
            pos: from,
            button: egui::PointerButton::Primary,
            pressed: true,
            modifiers: egui::Modifiers::NONE,
        });
        h.run();
        for step in 1..=5 {
            h.event(egui::Event::PointerMoved(from + (to - from) * step as f32 / 5.0));
            h.run();
        }
        h.event(egui::Event::PointerButton {
            pos: to,
            button: egui::PointerButton::Primary,
            pressed: false,
            modifiers: egui::Modifiers::NONE,
        });
        h.run();
        let g = &h.state().0;
        let near = (10 * PICTURE_W + 40) * bpp;
        assert!(g.top_offset() <= near && near < g.top_offset() + g.visible_bytes(), "top {:X}, wanted {near:X} on screen", g.top_offset());
        assert_eq!(g.cursor, cursor);
    }

    #[test]
    fn the_ribbon_button_opens_the_window() {
        use crate::chrome::{Chrome, Cmd, State};
        let grid = HexGrid::new(Image::new(vec![0xFF; 64 * 1024]));
        let mut h = crate::test_harness().with_size([1200.0, 800.0]).with_context_setup(crate::theme::apply).build_ui_state(
            |ui, (chrome, grid, win): &mut (Chrome, HexGrid, OverviewWindow)| {
                let st = State {
                    title: "Test".into(),
                    editor: true,
                    managed: false,
                    sync_position: false,
                    sync_offset: 0,
                    can_sync: false,
                    availability: crate::chrome::Availability::default(),
                    undo: None,
                    redo: None,
                    view: grid.view.clone(),
                    right: grid.right,
                    bars_fit: false,
                    shading: Default::default(),
                    row_filter: false,
                    steps_original_only: false,
                    reference_paused: false,
                    show_plot: false,
                    plot_fit: false,
                    split: false,
                    map_list: false,
                    item_summary: false,
                    patches: false,
                    map_manager: false,
                    overview: win.open,
                    data_inspector: false,
                    history: false,
                    selection: grid.sel.mode,
                    columns: grid.columns,
                    origin: None,
                    notes: vec![],
                    zoom: 1.0,
                    plot_all: false,
                    versions: vec![],
                    gallery: Default::default(),
                    online_services: None,
                };
                for cmd in chrome.show(ui, &st) {
                    if cmd == Cmd::Overview {
                        win.open = !win.open;
                    }
                }
                win.show(ui.ctx(), grid, None, &Colours::LIGHT);
            },
            (Chrome::default(), grid, OverviewWindow::default()),
        );
        h.run();
        assert!(h.query_by_label("Program code").is_none());
        h.get_by_label("Hex view").click();
        h.run();
        h.get_by_label("Overview").click();
        h.run();
        h.run();
        assert!(h.state().2.open);
        assert!(h.query_by_label("Empty (fill)").is_some(), "the legend shows");
        // A file of fill only, fitted: 64 KiB into the window is a byte or two a pixel.
        assert!(h.state().2.shown_bytes_per_px().unwrap() <= 2);
        // Its own close button closes it.
        h.get_by_label("Close window").click();
        h.run();
        assert!(!h.state().2.open);
    }

    /// The window shows what is wrong with the file as read, not as edited:
    /// the Original of a project, or a loose file before its edits.
    #[test]
    fn a_file_that_looks_badly_read_is_said_in_the_window() {
        let line = "The whole file is the byte FF (64 KiB).";
        let dir = tempfile::tempdir().unwrap();
        let project = Project::create(&dir.path().join("p.ltproj"), "p", vec![0xFF; 64 * 1024]).unwrap();
        let sound: Vec<u8> = (0..64 * 1024).map(|i| (i / 7) as u8).collect();
        let mut loose = HexGrid::new(Image::new(vec![0xFF; 64 * 1024]));
        loose.image.set_byte(5, 1);
        for (grid, project) in [(loose, None), (HexGrid::new(Image::new(sound.clone())), Some(project))] {
            let win = OverviewWindow { open: true, ..Default::default() };
            let mut h = crate::test_harness().with_size([1000.0, 700.0]).with_context_setup(crate::theme::apply).build_ui_state(
                |ui, (grid, win, project): &mut (HexGrid, OverviewWindow, Option<Project>)| {
                    win.show(ui.ctx(), grid, project.as_ref(), &Colours::LIGHT);
                },
                (grid, win, project),
            );
            crate::project::read_check::tests::run_until(&mut h, |s| s.1.check.as_ref().is_some_and(|(_, c)| c.done()));
            assert!(h.query_by_label_contains(line).is_some());
            // Another file: looked at again, and a sound one shows nothing.
            h.state_mut().0 = HexGrid::new(Image::new(sound.clone()));
            h.state_mut().2 = None;
            h.run_steps(1);
            crate::project::read_check::tests::run_until(&mut h, |s| s.1.check.as_ref().is_some_and(|(_, c)| c.done()));
            assert!(h.query_by_label_contains(line).is_none());
        }
    }

    #[test]
    fn escape_after_a_click_in_it_closes_the_window() {
        let mut h = harness();
        // Escape with the last click elsewhere leaves it open.
        h.key_press(egui::Key::Escape);
        h.run();
        assert!(h.state().1.open);
        let pic = h.state().1.picture_rect.unwrap();
        click_at(&mut h, pic.center());
        h.key_press(egui::Key::Escape);
        h.run();
        assert!(!h.state().1.open);
        assert!(h.query_by_label("Program code").is_none());
    }
}
