//! The Colours window (SPEC3 §5.9): every colour the hex view, the 2D view
//! and a map's cells paint with, one row each, with a picker, the value as
//! text, and a reset. A preview under the rows shows them as the views will.
//! Ready-made sets for colour-blind users change the colours that tell values
//! and changes apart. The scheme can be exported to a JSON file and imported
//! again.
//!
//! The defaults are the theme's (light, dark or high contrast); what the user
//! changes is kept on top of them. In the app this is the Colours page of the
//! Preferences window.

use std::path::{Path, PathBuf};

use eframe::egui::{self, Align2, FontId, Pos2, Rect, RichText, Stroke, StrokeKind, Vec2};
use le_ui::dialog;

use crate::theme::{COLOUR_SLOTS, Colours, READY_SETS, from_hex, to_hex};

/// Which file dialog to show.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum FileOp {
    Export,
    Import,
}

/// Asks the user for a file. The app uses the system dialog; tests answer it.
pub type PickFile = Box<dyn FnMut(FileOp, Option<&Path>) -> Option<PathBuf>>;

pub struct ColoursWindow {
    pub open: bool,
    /// The text in each row's field, while the user is typing in it.
    text: Vec<String>,
    /// The last file exported to or imported from.
    pub path: Option<PathBuf>,
    /// What the last export or import did.
    note: Option<(bool, String)>,
    /// Changed since the settings were last saved.
    dirty: bool,
    pick: PickFile,
}

impl Default for ColoursWindow {
    fn default() -> Self {
        Self {
            open: false,
            text: vec![String::new(); COLOUR_SLOTS.len()],
            path: None,
            note: None,
            dirty: false,
            pick: Box::new(system_dialog),
        }
    }
}

fn system_dialog(op: FileOp, last: Option<&Path>) -> Option<PathBuf> {
    let mut d = rfd::FileDialog::new().add_filter("Colour scheme", &["json"]);
    if let Some(dir) = last.and_then(Path::parent) {
        d = d.set_directory(dir);
    }
    match op {
        FileOp::Export => d.set_title("Export colours").set_file_name("colours.json").save_file(),
        FileOp::Import => d.set_title("Import colours").pick_file(),
    }
}

/// Write the scheme as JSON.
pub fn export_to(path: &Path, colours: &Colours) -> Result<(), String> {
    let bytes = serde_json::to_vec_pretty(&colours.to_json()).map_err(|e| e.to_string())?;
    le_core::project::fsio::atomic_write(path, &bytes).map_err(|e| e.to_string())
}

/// Read a scheme. A file that is not JSON is refused; entries that are missing
/// or unreadable keep their default in `base`.
pub fn import_from(path: &Path, base: Colours) -> Result<Colours, String> {
    let bytes = le_core::project::fsio::read_bounded(path, le_core::limits::MAX_SMALL_FILE_BYTES).map_err(|e| e.to_string())?;
    let v: serde_json::Value = serde_json::from_slice(&bytes).map_err(|e| format!("not a colour scheme: {e}"))?;
    if !v.is_object() {
        return Err("not a colour scheme".into());
    }
    Ok(Colours::from_json_or(&v, base))
}

impl ColoursWindow {
    /// Replace the file dialog (tests).
    #[cfg(test)]
    pub fn with_picker(pick: PickFile) -> Self {
        Self { pick, ..Self::default() }
    }

    /// Show the window if it is open. Returns true when the colours should be
    /// saved: they changed and no drag of a picker is still going on.
    #[cfg_attr(not(test), allow(dead_code))]
    pub fn show(&mut self, ctx: &egui::Context, colours: &mut Colours) -> bool {
        if self.open {
            let mut open = true;
            dialog::window(ctx, "Colours").open(&mut open).resizable(false).collapsible(false).default_width(514.).show(ctx, |ui| {
                if self.ui(ui, colours) {
                    self.dirty = true;
                }
            });
            self.open &= open;
        }
        if self.dirty && !ctx.input(|i| i.pointer.any_down()) {
            self.dirty = false;
            return true;
        }
        false
    }

    /// The window's contents. Returns true if a colour changed.
    pub fn ui(&mut self, ui: &mut egui::Ui, colours: &mut Colours) -> bool {
        let defaults = Colours::for_theme(crate::theme::kind());
        let mut changed = false;
        let height = (ui.ctx().content_rect().height() - 398.).clamp(110., 350.);
        let mono = egui::TextStyle::Monospace.resolve(ui.style());
        let hex_width = ui.fonts_mut(|fonts| fonts.glyph_width(&mono, '0')) * 9. + 16.;
        let mut invalid = false;
        dialog::heading(ui, "Editor colours");
        egui::ScrollArea::both().id_salt("scheme-list").max_height(height).min_scrolled_height(height).show(ui, |ui| {
            egui::Grid::new("colour-rows").num_columns(4).spacing([12.0, 5.0]).striped(true).show(ui, |ui| {
                for (i, slot) in COLOUR_SLOTS.iter().enumerate() {
                    let label = ui.add(egui::Label::new(slot.label).extend());
                    let c = (slot.get_mut)(colours);
                    if ui.color_edit_button_srgba(c).on_hover_text("Pick a colour").changed() {
                        changed = true;
                    }
                    let field = ui
                        .add(
                            egui::TextEdit::singleline(&mut self.text[i])
                                .min_size(Vec2::new(hex_width, 0.))
                                .desired_width(hex_width)
                                .font(egui::TextStyle::Monospace),
                        )
                        .labelled_by(label.id);
                    if field.has_focus() {
                        invalid |= from_hex(&self.text[i]).is_none();
                        if field.changed()
                            && let Some(new) = from_hex(&self.text[i])
                        {
                            *c = new;
                            changed = true;
                        }
                    } else {
                        // Not being typed in: show the colour as it is.
                        self.text[i] = to_hex(*c);
                    }
                    let default = (slot.get)(&defaults);
                    if ui
                        .add_enabled(*c != default, egui::Button::new("Reset"))
                        .on_hover_text(format!("Back to {}", to_hex(default)))
                        .clicked()
                    {
                        *c = default;
                        self.text[i] = to_hex(default);
                        changed = true;
                    }
                    ui.end_row();
                }
            });
        });
        if invalid {
            ui.colored_label(ui.visuals().error_fg_color, "Use six or eight hex digits, for example #0F6CBD or #0F6CBD80.");
        }
        ui.add_space(3.0);
        dialog::heading(ui, "Preview");
        preview(ui, colours);
        ui.add_space(3.0);
        ui.horizontal_wrapped(|ui| {
            ui.label("Sets for colour-blind users:");
            for set in READY_SETS {
                let with = (set.apply)(*colours);
                if dialog::secondary(ui, set.name, with != *colours)
                    .on_hover_text(set.about)
                    .on_disabled_hover_text("These colours are in use")
                    .clicked()
                {
                    *colours = with;
                    changed = true;
                }
            }
        });
        ui.horizontal_wrapped(|ui| {
            if dialog::secondary(ui, "Reset all to defaults", *colours != defaults).clicked() {
                *colours = defaults;
                changed = true;
            }
            ui.separator();
            if dialog::secondary(ui, "Export…", true).on_hover_text("Save these colours to a JSON file").clicked()
                && let Some(path) = (self.pick)(FileOp::Export, self.path.as_deref())
            {
                self.note = Some(match export_to(&path, colours) {
                    Ok(()) => (true, format!("Exported to {}", path.display())),
                    Err(e) => (false, format!("Could not export: {e}")),
                });
                self.path = Some(path);
            }
            if dialog::secondary(ui, "Import…", true).on_hover_text("Load colours from a JSON file").clicked()
                && let Some(path) = (self.pick)(FileOp::Import, self.path.as_deref())
            {
                self.note = Some(match import_from(&path, defaults) {
                    Ok(c) => {
                        *colours = c;
                        changed = true;
                        (true, format!("Imported from {}", path.display()))
                    }
                    Err(e) => (false, format!("Could not import: {e}")),
                });
                self.path = Some(path);
            }
        });
        if let Some((ok, note)) = &self.note {
            let text = RichText::new(note).small();
            ui.label(if *ok { text.weak() } else { text.color(ui.visuals().error_fg_color) });
        }
        changed
    }
}

/// A few hex cells, the overview bar, the value colours and a stretch of plot, in the colours.
fn preview(ui: &mut egui::Ui, c: &Colours) {
    let font = egui::TextStyle::Monospace.resolve(ui.style());
    let row_h = ui.fonts_mut(|f| f.row_height(&font) + 4.0);
    let cells: [(&str, &str); 13] = [
        ("plain", "3F"),
        ("cursor", "40"),
        ("editing", "4"),
        ("selection", "41"),
        ("hit", "42"),
        ("map", "43"),
        ("axis", "44"),
        ("defining", "45"),
        ("changed", "46"),
        ("higher", "47"),
        ("lower", "48"),
        ("raised", "49"),
        ("lowered", "4A"),
    ];
    let width = ui.available_width();
    let cell_w = (width - 12.).max(1.) / cells.len() as f32;
    let legend = FontId::proportional(10.5);
    let labels = cell_w >= 30.;
    let legend_height = if labels { 30. } else { 4. };
    let height = row_h + legend_height + 75.;
    let (rect, response) = ui.allocate_exact_size(Vec2::new(width, height), egui::Sense::hover());
    let v = ui.visuals();
    let p = ui.painter_at(rect);
    p.rect_filled(rect, 4.0, v.extreme_bg_color);
    p.rect_stroke(rect, 4.0, Stroke::new(1.0, v.widgets.noninteractive.bg_stroke.color), StrokeKind::Inside);
    let (text, weak) = (v.text_color(), v.weak_text_color());
    let dark = v.dark_mode;
    let y = rect.top() + 6.0;
    for (i, (name, hex)) in cells.iter().enumerate() {
        let x = rect.left() + 6.0 + i as f32 * cell_w;
        let cell = Rect::from_min_size(Pos2::new(x, y), Vec2::new(cell_w - 2.0, row_h));
        let mut colour = text;
        match *name {
            "cursor" => {
                p.rect_filled(cell, 2.0, c.cursor);
            }
            "editing" => {
                p.rect_filled(cell, 2.0, c.cursor);
                p.rect_stroke(cell, 2.0, Stroke::new(1.5, c.edit), StrokeKind::Inside);
            }
            "selection" => {
                p.rect_filled(cell, 0.0, c.selection.gamma_multiply(0.45));
            }
            "hit" => {
                p.rect_filled(cell, 0.0, c.hit.gamma_multiply(if dark { 0.30 } else { 0.45 }));
            }
            "map" => {
                p.rect_filled(cell, 0.0, c.map.gamma_multiply(if dark { 0.22 } else { 0.30 }));
            }
            "axis" => {
                p.rect_filled(cell, 0.0, c.map_axis.gamma_multiply(if dark { 0.22 } else { 0.30 }));
            }
            "defining" => {
                p.rect_filled(cell, 0.0, c.map_preview.gamma_multiply(0.30));
                p.rect_filled(Rect::from_min_size(cell.min, Vec2::new(3.0, row_h)), 0.0, c.map_preview);
            }
            "higher" => {
                p.rect_filled(cell, 0.0, crate::compare::common::shade_colour(c.higher, 0.7));
            }
            "lower" => {
                p.rect_filled(cell, 0.0, crate::compare::common::shade_colour(c.lower, 0.7));
            }
            // A map's cells coloured by change, at their strongest.
            "raised" => {
                p.rect_filled(cell, 0.0, c.raised.gamma_multiply(0.44));
            }
            "lowered" => {
                p.rect_filled(cell, 0.0, c.lowered.gamma_multiply(0.44));
            }
            "changed" => {
                colour = c.changed;
                p.rect_filled(
                    Rect::from_min_size(Pos2::new(cell.left() + 3., y + row_h - 2.), Vec2::new((cell.width() - 6.).max(1.), 1.5)),
                    0.0,
                    c.changed,
                );
            }
            _ => {}
        }
        p.text(cell.center(), Align2::CENTER_CENTER, hex, FontId::monospace(font.size.min(cell_w * 0.68)), colour);
        if labels {
            let top = y + row_h + 1. + (i % 2) as f32 * 13.;
            p.text(Pos2::new(cell.center().x, top), Align2::CENTER_TOP, *name, legend.clone(), weak);
        }
        if response.hover_pos().is_some_and(|pos| cell.contains(pos)) {
            response.clone().on_hover_text(*name);
        }
    }
    // The overview bar: data, code, empty, with difference and hit ticks.
    let bar = Rect::from_min_size(Pos2::new(rect.left() + 6.0, y + row_h + legend_height), Vec2::new(rect.width() - 12.0, 8.0));
    let seg = bar.width() / 6.0;
    for (i, col) in [Some(c.data), Some(c.code), None, Some(c.data), Some(c.code), Some(c.data)].into_iter().enumerate() {
        if let Some(col) = col {
            p.rect_filled(Rect::from_min_size(Pos2::new(bar.left() + i as f32 * seg, bar.top()), Vec2::new(seg, bar.height())), 0.0, col);
        }
    }
    p.rect_filled(Rect::from_min_size(Pos2::new(bar.left() + seg * 1.3, bar.top()), Vec2::new(3.0, 3.0)), 0.0, c.hit);
    p.rect_filled(Rect::from_min_size(Pos2::new(bar.left() + seg * 4.4, bar.bottom() - 3.0), Vec2::new(3.0, 3.0)), 0.0, c.changed);
    p.rect_filled(Rect::from_min_size(Pos2::new(bar.left() + seg * 2.6, bar.bottom() - 3.0), Vec2::new(3.0, 3.0)), 0.0, c.between);
    // The value colours from lowest to highest, as faint as cells show them.
    let scale = Rect::from_min_size(Pos2::new(bar.left(), bar.bottom() + 5.0), Vec2::new(bar.width(), 8.0));
    let steps = 32;
    let step_w = scale.width() / steps as f32;
    for i in 0..steps {
        let at = Rect::from_min_size(Pos2::new(scale.left() + i as f32 * step_w, scale.top()), Vec2::new(step_w, scale.height()));
        p.rect_filled(at, 0.0, c.value_tint(i as f32 / (steps - 1) as f32, dark));
    }
    // A stretch of plot: the trace, with a changed part.
    let plot = Rect::from_min_max(Pos2::new(rect.left() + 6.0, scale.bottom() + 6.0), Pos2::new(rect.right() - 6.0, rect.bottom() - 6.0));
    let n = 40;
    let pts: Vec<Pos2> = (0..=n)
        .map(|i| {
            let t = i as f32 / n as f32;
            Pos2::new(plot.left() + t * plot.width(), plot.center().y - (t * 9.0).sin() * plot.height() * 0.35)
        })
        .collect();
    // The other side's curve, a little lower in one place, with the fill between.
    let other: Vec<Pos2> =
        pts.iter().enumerate().map(|(i, q)| if (8..14).contains(&i) { *q + Vec2::new(0.0, plot.height() * 0.15) } else { *q }).collect();
    for (i, (q, o)) in pts.iter().zip(&other).enumerate().take(n) {
        if q.y != o.y {
            let x1 = pts[i + 1].x;
            p.rect_filled(
                Rect::from_min_max(Pos2::new(q.x, q.y.min(o.y)), Pos2::new(x1, q.y.max(o.y))),
                0.0,
                c.higher.gamma_multiply(0.45),
            );
        }
    }
    for w in other.windows(2) {
        p.line_segment([w[0], w[1]], Stroke::new(1.0, c.other_trace));
    }
    for (i, w) in pts.windows(2).enumerate() {
        let col = if (24..32).contains(&i) { c.changed } else { c.trace };
        p.line_segment([w[0], w[1]], Stroke::new(1.5, col));
    }
    p.rect_filled(
        Rect::from_min_size(Pos2::new(plot.left() + plot.width() * 0.4, plot.top()), Vec2::new(4.0, plot.height())),
        0.0,
        c.cursor.gamma_multiply(0.6),
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use eframe::egui::Color32;
    use egui_kittest::Harness;
    use egui_kittest::kittest::{NodeT, Queryable};

    type State = (ColoursWindow, Colours, bool);

    fn harness(win: ColoursWindow) -> Harness<'static, State> {
        let mut win = win;
        win.open = true;
        let mut h = crate::test_harness().with_size([700.0, 800.0]).with_context_setup(crate::theme::apply).build_ui_state(
            |ui, (win, colours, saved): &mut State| {
                if win.show(ui.ctx(), colours) {
                    *saved = true;
                }
            },
            (win, Colours::default(), false),
        );
        h.run();
        h
    }

    fn slot(key: &str) -> usize {
        COLOUR_SLOTS.iter().position(|s| s.key == key).unwrap()
    }

    /// Type a value into the text field of a row, replacing what is there.
    fn type_hex(h: &mut Harness<'static, State>, key: &str, hex: &str) {
        let i = slot(key);
        h.get_all_by_role(egui::accesskit::Role::TextInput).nth(i).unwrap().click();
        h.run();
        h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
        h.run();
        h.get_all_by_role(egui::accesskit::Role::TextInput).nth(i).unwrap().type_text(hex);
        h.run();
        h.key_press(egui::Key::Enter);
        h.run();
    }

    fn reset_button<'a>(h: &'a Harness<'static, State>, key: &str) -> egui_kittest::Node<'a> {
        h.get_all_by_label("Reset").nth(slot(key)).unwrap()
    }

    #[test]
    fn a_colour_changes_resets_and_is_saved() {
        let mut h = harness(ColoursWindow::default());
        assert!(h.query_by_label("Colours").is_some());
        assert!(reset_button(&h, "hit").accesskit_node().is_disabled());
        type_hex(&mut h, "hit", "#102030");
        assert_eq!(h.state().1.hit, Color32::from_rgb(0x10, 0x20, 0x30));
        assert!(h.state().2, "a change asks for the settings to be saved");
        // The field shows the colour back, the rest are untouched.
        assert_eq!(h.get_all_by_role(egui::accesskit::Role::TextInput).nth(slot("hit")).unwrap().value().as_deref(), Some("#102030"));
        let width = h.get_all_by_role(egui::accesskit::Role::TextInput).nth(slot("hit")).unwrap().rect().width();
        assert!(width >= 72., "the hex field must show the whole colour, got {width} points");
        assert_eq!(h.state().1.changed, Colours::LIGHT.changed);

        h.state_mut().2 = false;
        reset_button(&h, "hit").click();
        h.run();
        assert_eq!(h.state().1.hit, Colours::LIGHT.hit);
        assert!(h.state().2);

        // Reset all.
        type_hex(&mut h, "map", "#000000");
        type_hex(&mut h, "cursor", "#FFFFFF80");
        assert_eq!(h.state().1.cursor, Color32::from_rgba_unmultiplied(255, 255, 255, 128));
        h.get_by_label("Reset all to defaults").click();
        h.run();
        assert_eq!(h.state().1, Colours::LIGHT);
        assert!(h.get_by_label("Reset all to defaults").accesskit_node().is_disabled());
    }

    #[test]
    fn a_ready_set_changes_the_cell_colours_and_is_saved() {
        let mut h = harness(ColoursWindow::default());
        h.get_by_label("Red-green").click();
        h.run();
        assert_eq!(h.state().1, Colours::LIGHT.red_green_safe());
        assert!(h.state().2, "a change asks for the settings to be saved");
        assert!(h.get_by_label("Red-green").accesskit_node().is_disabled(), "it is in use");
        h.get_by_label("Reset all to defaults").click();
        h.run();
        assert_eq!(h.state().1, Colours::LIGHT);
    }

    #[test]
    fn text_that_is_not_a_colour_changes_nothing() {
        let mut h = harness(ColoursWindow::default());
        type_hex(&mut h, "edit", "orange");
        assert_eq!(h.state().1, Colours::LIGHT);
        assert!(!h.state().2);
    }

    #[test]
    fn export_then_import_round_trips() {
        let dir = std::env::temp_dir().join(format!("lt-colours-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("scheme.json");
        let f = file.clone();
        let mut h = harness(ColoursWindow::with_picker(Box::new(move |_, _| Some(f.clone()))));
        type_hex(&mut h, "changed", "#0A0B0C");
        type_hex(&mut h, "data", "#11223344");
        let chosen = h.state().1;
        h.get_by_label("Export…").click();
        h.run();
        let written: serde_json::Value = serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
        assert_eq!(written["changed"], "#0A0B0C");
        // Translucent colours are kept premultiplied, so compare with what is held.
        assert_eq!(written["data"], to_hex(chosen.data).as_str());

        h.get_by_label("Reset all to defaults").click();
        h.run();
        assert_eq!(h.state().1, Colours::LIGHT);
        h.get_by_label("Import…").click();
        h.run();
        assert_eq!(h.state().1, chosen);
        assert!(h.query_by_label_contains("Imported from").is_some());

        // A file that is not a scheme is refused and changes nothing.
        std::fs::write(&file, b"not json").unwrap();
        h.get_by_label("Import…").click();
        h.run();
        assert_eq!(h.state().1, chosen);
        assert!(h.query_by_label_contains("Could not import").is_some());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_grid_and_plot_paint_with_the_scheme() {
        // Painting with a changed scheme must not panic, and the grid keeps it.
        use le_core::Image;
        let mut grid = crate::grid::HexGrid::new(Image::new((0..=255u8).cycle().take(8192).collect()));
        grid.colours.changed = Color32::from_rgb(1, 2, 3);
        let mut h = crate::test_harness().with_size([900.0, 600.0]).with_context_setup(crate::theme::apply).build_ui_state(
            |ui, (grid, plot): &mut (crate::grid::HexGrid, crate::plot::Plot2D)| {
                crate::plot::show_linked(ui, grid, Some(plot));
            },
            (grid, crate::plot::Plot2D::default()),
        );
        h.run();
        assert_eq!(h.state().0.colours.changed, Color32::from_rgb(1, 2, 3));
    }
}
