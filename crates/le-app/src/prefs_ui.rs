//! The Preferences window: one window, a page per subject.
//! General (theme, text size, hex zoom), New projects (data mode and byte
//! order), Editing (step sizes), Projects folder, Project fields (the user's
//! own, kept in a file of their own), Backup, Colours and Keys. Every change
//! takes effect at once and is saved with the settings. The General
//! page also exports the settings to a file and imports them (`transfer`).

use std::path::{Path, PathBuf};

use eframe::egui::{self, Event, Key, RichText};
use le_ui::dialog;

use crate::app::settings::Settings;
use crate::colours_ui::ColoursWindow;
use crate::keymap::{self, ACTIONS, Action, Binding};
use crate::theme::{self, Colours, ThemeKind, UserColours};
use crate::{chrome::icon, kit};

mod transfer;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Page {
    General,
    NewProjects,
    Editing,
    Projects,
    Fields,
    Backup,
    Colours,
    Keys,
}

const PAGES: [(Page, &str); 8] = [
    (Page::General, "General"),
    (Page::NewProjects, "New projects"),
    (Page::Editing, "Editing"),
    (Page::Projects, "Projects folder"),
    (Page::Fields, "Project fields"),
    (Page::Backup, "Backup"),
    (Page::Colours, "Colours"),
    (Page::Keys, "Keys"),
];

/// Asks for a folder. The app uses the system dialog; tests answer it.
pub type PickFolder = Box<dyn FnMut(Option<&Path>) -> Option<PathBuf>>;

/// What the window asks the app to do.
#[derive(Debug, Default, PartialEq)]
pub struct Outcome {
    /// Something changed: save the settings.
    pub save: bool,
    /// A new projects folder was chosen.
    pub root: Option<PathBuf>,
    /// A settings file was imported: the window's copies of the settings follow.
    pub imported: bool,
}

pub struct Prefs {
    pub open: bool,
    pub page: Page,
    colours: ColoursWindow,
    /// The Project fields page.
    pub(crate) fields: crate::project::own_fields::Page,
    /// The action waiting for its new key.
    capture: Option<Action>,
    /// What the last key change did (ok, text).
    key_note: Option<(bool, String)>,
    pick_root: PickFolder,
    /// Export and import of the settings as a file.
    transfer: transfer::Transfer,
    /// The Backup page, and the backup or restore that is running.
    pub(crate) backup: crate::backup_ui::BackupUi,
    /// The Network group of the General page.
    network: crate::proxy::ui::Network,
    /// Changed since the settings were last saved.
    dirty: bool,
}

impl Default for Prefs {
    fn default() -> Self {
        Self {
            open: false,
            page: Page::General,
            colours: ColoursWindow::default(),
            fields: Default::default(),
            capture: None,
            key_note: None,
            pick_root: Box::new(|last| {
                let mut d = rfd::FileDialog::new().set_title("Choose the folder that holds your projects");
                if let Some(dir) = last {
                    d = d.set_directory(dir);
                }
                d.pick_folder()
            }),
            transfer: Default::default(),
            backup: Default::default(),
            network: Default::default(),
            dirty: false,
        }
    }
}

/// Wear the theme and text size in `s`, and use its keys.
pub fn apply(ctx: &egui::Context, s: &Settings) {
    theme::apply_look(ctx, s.theme, s.font_size);
    keymap::install(ctx, s.keymap());
}

/// The key a frame's events give for a binding, if any. A key that types a
/// character egui has no key for (`%`, `#`) is taken as that character.
fn pressed_binding(events: &[Event]) -> Option<Binding> {
    let text = events.iter().find_map(|e| match e {
        Event::Text(t) if t.chars().count() == 1 => t.chars().next(),
        _ => None,
    });
    let key = events.iter().find_map(|e| match e {
        Event::Key { key, pressed: true, modifiers, physical_key, .. } => {
            let key = keymap::bookmark_key(*key, *physical_key, *modifiers).map_or(*key, |(digit, _)| digit);
            Some((key, *modifiers))
        }
        _ => None,
    });
    let plain_char = |c: char| Key::from_name(&c.to_string()).is_none();
    match (key, text) {
        (Some((_, m)), Some(c)) if !(m.ctrl || m.command || m.alt) && plain_char(c) => Some(Binding::Char(c)),
        (Some((key, m)), _) => Some(Binding::Key { key, ctrl: m.ctrl || m.command, shift: m.shift, alt: m.alt }),
        (None, Some(c)) => Some(Key::from_name(&c.to_string()).map(Binding::key).unwrap_or(Binding::Char(c))),
        (None, None) => None,
    }
}

impl Prefs {
    /// Open on a page.
    pub fn open_at(&mut self, page: Page) {
        self.open = true;
        self.page = page;
    }

    /// Replace the folder dialog (tests).
    #[cfg(test)]
    pub fn with_folder_picker(pick: PickFolder) -> Self {
        Self { pick_root: pick, ..Self::default() }
    }

    /// Waiting for a key.
    #[cfg(test)]
    pub fn capturing(&self) -> bool {
        self.open && self.capture.is_some()
    }

    pub fn show(&mut self, ctx: &egui::Context, s: &mut Settings) -> Outcome {
        let mut out = Outcome::default();
        if !self.open {
            self.capture = None;
            self.transfer.close();
            return out;
        }
        self.capture_key(ctx, s);
        let mut open = true;
        let width = (ctx.content_rect().width() - 36.).clamp(260., 718.);
        dialog::window(ctx, "Preferences").open(&mut open).collapsible(false).resizable(false).default_width(width).show(ctx, |ui| {
            self.contents(ui, s, &mut out, false);
        });
        self.open &= open;
        self.review_import(ctx, s, &mut out);
        self.finish(ctx, out)
    }

    /// The workspace and the standalone dialog edit the same settings.
    pub(crate) fn show_page(&mut self, ui: &mut egui::Ui, s: &mut Settings) -> Outcome {
        self.capture_key(ui.ctx(), s);
        let mut out = Outcome::default();
        self.contents(ui, s, &mut out, true);
        self.review_import(ui.ctx(), s, &mut out);
        self.finish(ui.ctx(), out)
    }

    /// The window that asks before a settings file is imported.
    fn review_import(&mut self, ctx: &egui::Context, s: &mut Settings, out: &mut Outcome) {
        if self.transfer.review_window(ctx, s) {
            out.imported = true;
            self.dirty = true;
        }
    }

    /// Cancel pending key capture and flush any change from a drag.
    pub(crate) fn leave_page(&mut self) -> bool {
        self.capture = None;
        self.transfer.close();
        std::mem::take(&mut self.dirty)
    }

    fn capture_key(&mut self, ctx: &egui::Context, s: &mut Settings) {
        // A key for the Keys page: taken here, so nothing else acts on it.
        if let Some(action) = self.capture {
            let got = ctx.input(|i| pressed_binding(&i.events));
            if let Some(b) = got {
                ctx.input_mut(|i| i.events.clear());
                self.capture = None;
                if b == Binding::key(Key::Escape) {
                    self.key_note = None;
                } else {
                    let mut map = s.keymap();
                    self.key_note = Some(match map.set(action, b) {
                        Ok(()) => {
                            s.keys = map.overrides();
                            keymap::install(ctx, s.keymap());
                            self.dirty = true;
                            (true, format!("“{}” is now {}", action.label(), b.label()))
                        }
                        Err(e) => (false, e),
                    });
                }
            }
        }
    }

    fn contents(&mut self, ui: &mut egui::Ui, s: &mut Settings, out: &mut Outcome, embedded: bool) {
        let nav_width = (s.font_size * 7. + 52.).max(142.);
        let compact = ui.available_width() - nav_width < 445. || s.font_size > 18.;
        if compact {
            if let Some(page) = kit::tabs(ui, self.page, &PAGES.map(|(p, name)| kit::TabItem::new(p, name))) {
                self.page = page;
                self.capture = None;
            }
            ui.add_space(4.);
        }
        ui.horizontal_top(|ui| {
            if !compact {
                ui.vertical(|ui| {
                    ui.set_width(nav_width);
                    let icons =
                        [icon::SETTINGS, icon::DOCUMENT, icon::EDIT, icon::FOLDER, icon::LIST, icon::SAVE, icon::CHART, icon::KEYBOARD];
                    for ((page, label), mark) in PAGES.into_iter().zip(icons) {
                        let p = theme::pal();
                        let selected = self.page == page;
                        let ink = if selected { p.selection_ink() } else { p.ink };
                        let inset = egui::Atom::custom(egui::IdSalt::new("page-icon"), egui::Vec2::splat(18.));
                        let title = RichText::new(label).color(ink);
                        let entry =
                            egui::Button::selectable(selected, (inset, title, egui::Atom::grow())).min_size(egui::vec2(nav_width, 34.));
                        let r = ui.add(entry);
                        let tint = if selected { ink } else { p.muted };
                        kit::glyph(ui, r.rect.left_center() + egui::vec2(17., 0.), mark, 14., tint);
                        if selected {
                            ui.painter().vline(
                                r.rect.left() + 1.,
                                r.rect.top() + 7. ..=r.rect.bottom() - 7.,
                                egui::Stroke::new(3., p.accent),
                            );
                        }
                        kit::focus_ring(ui, &r);
                        if r.clicked() {
                            self.page = page;
                            self.capture = None;
                        }
                    }
                });
                ui.add_space(4.);
            }
            let room = if embedded {
                (ui.available_height() - 24.).max(80.)
            } else {
                (ui.ctx().content_rect().height() - if compact { 220. } else { 134. }).max(120.)
            };
            ui.vertical(|ui| {
                egui::Frame::new().fill(theme::pal().surface).corner_radius(5.).inner_margin(12).show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.spacing_mut().item_spacing.y = 6.;
                    egui::ScrollArea::vertical()
                        .id_salt(("prefs-content", self.page as u8))
                        .max_height(room)
                        .min_scrolled_height(room)
                        .show(ui, |ui| match self.page {
                            Page::General => self.general(ui, s),
                            Page::NewProjects => self.new_projects(ui, s),
                            Page::Editing => self.editing(ui, s),
                            Page::Projects => self.projects(ui, s, out),
                            Page::Fields => self.fields.show(ui),
                            Page::Backup => self.dirty |= self.backup.page(ui, s),
                            Page::Colours => self.colours_page(ui, s),
                            Page::Keys => self.keys(ui, s),
                        });
                });
            });
        });
    }

    fn finish(&mut self, ctx: &egui::Context, mut out: Outcome) -> Outcome {
        if self.dirty && !ctx.input(|i| i.pointer.any_down()) {
            self.dirty = false;
            out.save = true;
        }
        out
    }

    fn general(&mut self, ui: &mut egui::Ui, s: &mut Settings) {
        let ctx = ui.ctx().clone();
        dialog::heading(ui, "Startup");
        self.dirty |= ui.checkbox(&mut s.restore_last, "Reopen the last project on startup").changed();
        // Updates are not a setting: this says what the check at this start found.
        ui.weak(crate::updates::status(&ctx));
        ui.add_space(6.);
        if theme_samples(ui, &mut s.theme, &s.colours) {
            theme::apply_look(&ctx, s.theme, s.font_size);
            self.dirty = true;
        }
        ui.weak("Your custom colours stay in use when you switch themes.");
        ui.add_space(6.0);
        dialog::heading(ui, "Display");
        egui::Grid::new("general").num_columns(2).spacing([12.0, 6.0]).show(ui, |ui| {
            if theme::text_size(ui, &mut s.font_size) {
                theme::apply_look(&ctx, s.theme, s.font_size);
                self.dirty = true;
            }
            ui.end_row();
            let label = ui.label("Hex view zoom");
            let mut pct = s.zoom * 100.0;
            let (lo, hi) = (crate::grid::ZOOM_MIN * 100.0, crate::grid::ZOOM_MAX * 100.0);
            let r = ui.add(egui::DragValue::new(&mut pct).range(lo..=hi).speed(1.0).fixed_decimals(0).suffix(" %")).labelled_by(label.id);
            if r.changed() {
                s.zoom = pct / 100.0;
                self.dirty = true;
            }
            ui.end_row();
            let label = ui.label("Low performance mode");
            let r = egui::ComboBox::from_id_salt("low-performance").selected_text(s.low_performance.label()).show_ui(ui, |ui| {
                for choice in crate::app::settings::LowPerformance::ALL {
                    self.dirty |= ui.selectable_value(&mut s.low_performance, choice, choice.label()).changed();
                }
            });
            r.response.labelled_by(label.id);
            ui.end_row();
        });
        ui.weak("Zoom applies when a project opens. Use Ctrl+wheel to adjust it while editing.");
        ui.weak(
            "Low performance mode limits drawing to 30 frames per second and disables animation. Automatic uses it for software rendering.",
        );
        ui.add_space(6.0);
        self.dirty |= crate::project::export_name::preference(ui, &mut s.export_name);
        self.transfer.buttons(ui, s);
        ui.add_space(6.0);
        self.dirty |= self.network.show(ui, &mut s.proxy, &crate::updates::list_url());
    }

    fn new_projects(&mut self, ui: &mut egui::Ui, s: &mut Settings) {
        dialog::heading(ui, "Cell width");
        ui.horizontal_wrapped(|ui| {
            for (label, width, float) in [("8-bit", 1, false), ("16-bit", 2, false), ("32-bit", 4, false), ("Float", 4, true)] {
                if ui.radio(s.new_width == width && s.new_float == float, label).clicked() {
                    s.new_width = width;
                    s.new_float = float;
                    self.dirty = true;
                }
            }
        });
        ui.add_space(6.0);
        dialog::heading(ui, "Byte order");
        ui.horizontal_wrapped(|ui| {
            self.dirty |= ui.radio_value(&mut s.new_hilo, true, "HiLo (Motorola)").changed();
            self.dirty |= ui.radio_value(&mut s.new_hilo, false, "LoHi (Intel)").changed();
        });
        ui.weak("These settings apply to the first view of a new project.");
    }

    fn editing(&mut self, ui: &mut egui::Ui, s: &mut Settings) {
        dialog::heading(ui, "Step sizes");
        let ctx = ui.ctx().clone();
        egui::Grid::new("steps").num_columns(2).spacing([12.0, 6.0]).show(ui, |ui| {
            let mut changed = false;
            let label = ui.label("+ and − step by");
            changed |= ui.add(egui::DragValue::new(&mut s.step).range(1..=1_000_000)).labelled_by(label.id).changed();
            ui.end_row();
            let label = ui.label("Ctrl++ and Ctrl+− step by");
            changed |= ui.add(egui::DragValue::new(&mut s.big_step).range(1..=1_000_000)).labelled_by(label.id).changed();
            ui.end_row();
            if changed {
                keymap::install(&ctx, s.keymap());
                self.dirty = true;
            }
        });
        ui.weak("Steps are in the shown unit, after factor and offset.");
    }

    fn projects(&mut self, ui: &mut egui::Ui, s: &mut Settings, out: &mut Outcome) {
        dialog::heading(ui, "Project location");
        ui.weak("The project list shows every project in this folder.");
        ui.add_space(6.0);
        let shown = s.projects_root.as_ref().map_or("Not chosen yet".to_string(), |p| p.display().to_string());
        ui.add(egui::Label::new(RichText::new(shown).monospace()).wrap());
        if kit::command(ui, icon::FOLDER_OPEN, "Choose…", true, true).clicked()
            && let Some(root) = (self.pick_root)(s.projects_root.as_deref())
        {
            s.projects_root = Some(root.clone());
            out.root = Some(root);
            self.dirty = true;
        }
        ui.add_space(10.0);
        dialog::heading(ui, "New projects");
        self.dirty |= ui.checkbox(&mut s.offer_similar_maps, "Offer the maps of similar projects after a project is made").changed();
        ui.weak("Looks in this folder for projects with the same or nearly the same file. Nothing leaves this PC, and nothing is imported before you review it.");
        ui.add_space(10.0);
        dialog::heading(ui, "Definitions folder");
        ui.weak("A folder of your own definition files (.ltdef), subfolders included. When a project without maps is opened, a definition made for its file is offered. The folder is only read, nothing leaves this PC, and nothing is imported before you review it.");
        ui.add_space(6.0);
        let shown = s.definitions_folder.as_ref().map_or("Not set".to_string(), |p| p.display().to_string());
        ui.add(egui::Label::new(RichText::new(shown).monospace()).wrap());
        ui.horizontal(|ui| {
            if kit::command(ui, icon::FOLDER_OPEN, "Choose folder…", false, true).clicked() {
                let mut d = rfd::FileDialog::new().set_title("Choose the folder that holds your definition files");
                if let Some(dir) = &s.definitions_folder {
                    d = d.set_directory(dir);
                }
                if let Some(folder) = d.pick_folder() {
                    s.definitions_folder = Some(folder);
                    self.dirty = true;
                }
            }
            if kit::command(ui, icon::CLOSE, "Do not use a folder", false, s.definitions_folder.is_some()).clicked() {
                s.definitions_folder = None;
                self.dirty = true;
            }
        });
    }

    fn colours_page(&mut self, ui: &mut egui::Ui, s: &mut Settings) {
        let base = Colours::for_theme(s.theme);
        let mut now = s.colours.over(base);
        if self.colours.ui(ui, &mut now) {
            s.colours = UserColours::from_diff(&now, &base);
            self.dirty = true;
        }
    }

    fn keys(&mut self, ui: &mut egui::Ui, s: &mut Settings) {
        let ctx = ui.ctx().clone();
        let mut map = s.keymap();
        dialog::heading(ui, "Key bindings");
        ui.weak("Select Change and press an unused key combination. Esc cancels.");
        if let Some((ok, note)) = &self.key_note {
            let text = RichText::new(note);
            ui.label(if *ok { text.weak() } else { text.color(ui.visuals().error_fg_color) });
        }
        let mut changed = false;
        // Reserve space for both actions even for the longest command name.
        let action_width = 6.5 * egui::TextStyle::Button.resolve(ui.style()).size + 72.;
        let col = ((ui.available_width() - action_width) / 2.).max(85.);
        egui::ScrollArea::both().id_salt("keys-list").max_height(420.0).min_scrolled_height(280.).show(ui, |ui| {
            egui::Grid::new("keys").num_columns(4).max_col_width(col).spacing([10.0, 3.0]).striped(true).show(ui, |ui| {
                let mut group = "";
                for a in ACTIONS {
                    if a.group() != group {
                        group = a.group();
                        dialog::heading(ui, group);
                        ui.end_row();
                    }
                    ui.add(egui::Label::new(a.label()).wrap());
                    if self.capture == Some(*a) {
                        ui.label(RichText::new("press a key…").italics());
                    } else {
                        ui.add(egui::Label::new(RichText::new(map.shortcut(*a)).monospace()).wrap());
                    }
                    if ui.button("Change").on_hover_text(format!("Press the new key for “{}”", a.label())).clicked() {
                        self.capture = Some(*a);
                        self.key_note = None;
                    }
                    if ui
                        .add_enabled(!map.is_default(*a), egui::Button::new("Reset"))
                        .on_hover_text(format!("Back to {}", default_label(*a)))
                        .clicked()
                    {
                        match map.reset(*a) {
                            Ok(()) => changed = true,
                            Err(e) => self.key_note = Some((false, e)),
                        }
                    }
                    ui.end_row();
                }
            });
        });
        ui.add_space(6.0);
        if ui.add_enabled(!s.keys.is_empty(), egui::Button::new("Reset all keys")).clicked() {
            map.reset_all();
            changed = true;
            self.key_note = Some((true, "Every key is back to its default".into()));
        }
        if changed {
            s.keys = map.overrides();
            keymap::install(&ctx, s.keymap());
            self.dirty = true;
        }
    }
}

/// Show the same bytes in every theme, including the user's colour overrides.
fn theme_samples(ui: &mut egui::Ui, current: &mut ThemeKind, colours: &UserColours) -> bool {
    let size = egui::TextStyle::Body.resolve(ui.style()).size;
    let width = (ui.available_width() - 2. * ui.spacing().item_spacing.x) / 3.;
    if width < size * 8.5 {
        return theme::theme_picker(ui, current);
    }
    let before = *current;
    dialog::heading(ui, "Theme");
    ui.horizontal(|ui| {
        for kind in ThemeKind::ALL {
            let palette = kind.palette();
            let c = colours.over(Colours::for_theme(kind));
            let selected = kind == *current;
            ui.vertical(|ui| {
                ui.set_width(width);
                let (rect, response) = ui.allocate_exact_size(egui::vec2(width, 54.), egui::Sense::click());
                response
                    .widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, selected, format!("Preview {}", kind.label())));
                let p = ui.painter();
                p.rect_filled(rect, 4., palette.surface);
                for (i, byte) in ["3F", "40", "41", "42"].into_iter().enumerate() {
                    let point = rect.center() + egui::vec2((i as f32 - 1.5) * width * 0.21, 0.);
                    if i == 1 {
                        p.rect_filled(egui::Rect::from_center_size(point, egui::vec2(width * 0.19, 24.)), 2., c.cursor);
                    }
                    let ink = if i == 3 { c.changed } else { palette.ink };
                    p.text(point, egui::Align2::CENTER_CENTER, byte, egui::FontId::monospace(size), ink);
                }
                let edge = if selected || response.hovered() { theme::pal().accent } else { theme::pal().border };
                p.rect_stroke(rect, 4., egui::Stroke::new(if selected { 2. } else { 1. }, edge), egui::StrokeKind::Inside);
                kit::focus_ring(ui, &response);
                if response.clicked() {
                    *current = kind;
                }
                ui.radio_value(current, kind, kind.label());
            });
        }
    });
    *current != before
}

fn default_label(a: Action) -> String {
    let d: Vec<String> = a.defaults().iter().map(|b| b.label()).collect();
    if d.is_empty() { "no key".into() } else { d.join(", ") }
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui_kittest::Harness;
    use egui_kittest::kittest::{NodeT, Queryable};

    type State = (Prefs, Settings, bool);

    fn harness(prefs: Prefs, page: Page) -> Harness<'static, State> {
        let mut prefs = prefs;
        prefs.open_at(page);
        let mut h = crate::test_harness().with_size([900.0, 800.0]).with_context_setup(crate::theme::apply).build_ui_state(
            |ui, (prefs, settings, saved): &mut State| {
                if prefs.show(ui.ctx(), settings).save {
                    *saved = true;
                }
            },
            (prefs, Settings::default(), false),
        );
        h.run();
        h.run();
        h
    }

    fn row(a: Action) -> usize {
        ACTIONS.iter().position(|x| *x == a).unwrap()
    }

    #[test]
    fn capturing_a_shifted_bookmark_digit_rejects_the_symbol() {
        let modifiers = egui::Modifiers::COMMAND | egui::Modifiers::SHIFT;
        let event = Event::Key { key: Key::Exclamationmark, physical_key: Some(Key::Num1), pressed: true, repeat: false, modifiers };
        let binding = pressed_binding(&[event]).unwrap();
        assert_eq!(binding, Binding::ctrl_shift(Key::Num1));
        let mut map = keymap::Keymap::default();
        assert!(map.set(Action::SelectionMode, binding).unwrap_err().contains("Bookmarks"));
        // A previously saved symbol shortcut cannot run alongside a bookmark.
        map.set(Action::SelectionMode, Binding::ctrl_shift(Key::Exclamationmark)).unwrap();
        assert_eq!(map.key_action(Key::Exclamationmark, Some(Key::Num1), modifiers), None);
        assert_eq!(map.key_action(Key::Exclamationmark, None, modifiers), Some(Action::SelectionMode));
    }

    #[test]
    fn a_key_is_rebound_and_a_conflict_refused() {
        let mut h = harness(Prefs::default(), Page::Keys);
        // Find becomes Ctrl+H.
        h.get_all_by_label("Change").nth(row(Action::Find)).unwrap().click();
        h.run();
        assert!(h.state().0.capturing());
        h.key_press_modifiers(egui::Modifiers::CTRL, Key::H);
        h.run();
        h.run();
        assert!(!h.state().0.capturing());
        assert_eq!(h.state().1.keys.get("find"), Some(&vec!["Ctrl+H".to_string()]));
        assert!(h.state().2, "the change is saved");
        assert!(h.query_by_label_contains("is now Ctrl+H").is_some());
        // The context's table follows at once: Ctrl+H finds, Ctrl+F does nothing.
        let map = keymap::get(&h.ctx);
        assert_eq!(map.key_action(Key::H, None, egui::Modifiers::CTRL), Some(Action::Find));
        assert_eq!(map.key_action(Key::F, None, egui::Modifiers::CTRL), None);

        // Undo cannot take Ctrl+G: Go to has it.
        h.state_mut().2 = false;
        h.get_all_by_label("Change").nth(row(Action::Undo)).unwrap().click();
        h.run();
        h.key_press_modifiers(egui::Modifiers::CTRL, Key::G);
        h.run();
        h.run();
        assert!(h.query_by_label_contains("is already “Go to an address”").is_some());
        assert!(!h.state().1.keys.contains_key("undo"), "Undo keeps its key");
        assert_eq!(keymap::get(&h.ctx).key_action(Key::Z, None, egui::Modifiers::CTRL), Some(Action::Undo));

        // A typed key with no name of its own: § for Preferences.
        h.get_all_by_label("Change").nth(row(Action::Preferences)).unwrap().click();
        h.run();
        h.event(Event::Text("§".into()));
        h.run();
        assert_eq!(keymap::get(&h.ctx).typed_action('§'), Some(Action::Preferences));

        // Reset the one, then all.
        h.get_all_by_label("Reset").nth(row(Action::Find)).unwrap().click();
        h.run();
        assert!(!h.state().1.keys.contains_key("find"));
        h.get_by_label("Reset all keys").click();
        h.run();
        assert!(h.state().1.keys.is_empty());
        assert_eq!(*keymap::get(&h.ctx), keymap::Keymap::default());
        assert!(h.get_by_label("Reset all keys").accesskit_node().is_disabled());
    }

    #[test]
    fn switching_theme_changes_the_look_and_keeps_the_users_colours() {
        let mut h = harness(Prefs::default(), Page::General);
        let mine = egui::Color32::from_rgb(1, 2, 3);
        h.state_mut().1.colours.0.insert("hit".into(), mine);
        assert!(!h.ctx.global_style().visuals.dark_mode);
        h.get_by_label("Dark").click();
        h.run();
        h.run();
        assert_eq!(h.state().1.theme, ThemeKind::Dark);
        assert!(h.state().2, "saved");
        assert!(h.ctx.global_style().visuals.dark_mode);
        assert_eq!(h.ctx.global_style().visuals.panel_fill, theme::Palette::DARK.face);
        assert_eq!(theme::kind(), ThemeKind::Dark);
        let now = h.state().1.colours.over(Colours::for_theme(h.state().1.theme));
        assert_eq!(now.hit, mine, "the user's colour stays");
        assert_eq!(now.cursor, Colours::DARK.cursor, "the rest are the dark defaults");

        h.get_by_label("High contrast").click();
        h.run();
        assert_eq!(h.ctx.global_style().visuals.panel_fill, egui::Color32::BLACK);
        // The Colours page offers the high-contrast defaults to reset to.
        h.get_by_label("Colours").click();
        h.run();
        h.get_by_label("Reset all to defaults").click();
        h.run();
        assert!(h.state().1.colours.0.is_empty());
        h.get_by_label("General").click();
        h.run();
        h.get_by_label("Light").click();
        h.run();
        assert_eq!(h.ctx.global_style().visuals.panel_fill, theme::FACE);
        assert_eq!(theme::kind(), ThemeKind::Light);
    }

    #[test]
    fn other_preferences_change_the_settings() {
        let dir = std::env::temp_dir().join(format!("lt-prefs-root-{}", std::process::id()));
        let d = dir.clone();
        let mut h = harness(Prefs::with_folder_picker(Box::new(move |_| Some(d.clone()))), Page::NewProjects);
        h.get_by_label("16-bit").click();
        h.run();
        h.get_by_label("LoHi (Intel)").click();
        h.run();
        assert_eq!(h.state().1.new_mode(), le_core::DataMode::U16LoHi);
        h.get_by_label("Projects folder").click();
        h.run();
        h.get_by_label("Choose…").click();
        h.run();
        assert_eq!(h.state().1.projects_root.as_deref(), Some(dir.as_path()));
        h.get_by_label("Editing").click();
        h.run();
        h.get_by_label("+ and − step by").click();
        h.run();
        assert!(h.state().2);
    }
}
