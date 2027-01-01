use super::*;
use maps::paste::{Mode, Preview};

pub(in crate::maps_ui) struct PasteReview {
    pub(super) target: HeldEdit,
    /// Kept to work the preview out again when the mode changes.
    pub(super) text: String,
    pub(super) mode: Mode,
    pub(super) preview: Result<Preview, String>,
    /// The copied values are in another unit. Percentages do not depend on it.
    pub(super) units: Option<String>,
    pub(super) allow_clipped: bool,
}

/// How long a Paste special command waits for the clipboard to arrive. A
/// clipboard without text sends nothing, and a later Ctrl+V must not inherit it.
const SPECIAL_WAIT: f64 = 1.5;

impl MapWindow {
    /// Ask for the clipboard. It arrives as a paste event, which the table's
    /// keys take.
    pub(in crate::maps_ui) fn request_paste(&mut self, ctx: &egui::Context, special: bool) {
        self.paste_special = special.then(|| ctx.input(|i| i.time) + SPECIAL_WAIT);
        ctx.send_viewport_cmd(egui::ViewportCommand::RequestPaste);
        if special {
            // Come back to say so when nothing arrives.
            ctx.request_repaint_after(std::time::Duration::from_secs_f64(SPECIAL_WAIT + 0.05));
        }
    }

    /// Paste special was asked for and no clipboard text came: give up, once.
    pub(super) fn paste_special_lapsed(&mut self, now: f64) -> bool {
        let lapsed = self.paste_special.is_some_and(|until| now > until);
        if lapsed {
            self.paste_special = None;
        }
        lapsed
    }

    pub(super) fn take_paste_special(&mut self, now: f64) -> bool {
        self.paste_special.take().is_some_and(|until| now <= until)
    }
}

/// Paste, for the menus: what Ctrl+V does.
pub(in crate::maps_ui) fn paste_item(ui: &mut Ui, win: &mut MapWindow) -> bool {
    let tip = "Paste the copied values from the cursor's cell on. One copied number goes into every selected cell.";
    let clicked = ui.add(egui::Button::new("Paste").shortcut_text("Ctrl+V")).on_hover_text(tip).clicked();
    if clicked {
        win.request_paste(ui.ctx(), false);
    }
    clicked
}

/// Paste special: a preview for a plain block too, with the choice of how the
/// values are combined.
pub(in crate::maps_ui) fn paste_special(map: &MapDef, win: &mut MapWindow, grid: &HexGrid, text: &str, units: Option<String>) {
    if !clear_for_paste(win) {
        return;
    }
    match maps::paste::prepare_special(map, &grid.image, win.corners(), text, Mode::Replace) {
        Ok(preview) => open_review(map, win, grid, text, preview, units),
        Err(e) => win.note = Some(format!("not pasted: {e}")),
    }
}

pub(super) fn open_review(map: &MapDef, win: &mut MapWindow, grid: &HexGrid, text: &str, preview: Preview, units: Option<String>) {
    win.note = None;
    win.axis_edit = None;
    win.resample = None;
    let target = HeldEdit::new(map, win, grid, None, preview.values_only.clone());
    win.paste_review =
        Some(PasteReview { target, text: text.to_owned(), mode: Mode::Replace, preview: Ok(preview), units, allow_clipped: false });
}

/// The changes a paste would make, one line each.
fn changes(ui: &mut Ui, p: &Preview, mode: Mode) {
    // Every other mode leaves the breakpoints alone.
    let headings = if mode == Mode::Replace { p.headings.as_slice() } else { &[] };
    egui::ScrollArea::both().id_salt("paste_preview").max_height(92.).show_rows(
        ui,
        ui.text_style_height(&egui::TextStyle::Monospace),
        headings.len() + p.values.len(),
        |ui, rows| {
            for i in rows {
                if let Some(&maps::paste::Heading { dir, index, old, new: requested }) = headings.get(i) {
                    let stored = p.stored_headings.get(i).copied();
                    let rounded = stored.filter(|&v| v != requested).map_or_else(String::new, |v| format!(" (stored as {v})"));
                    ui.monospace(format!("{} {}   {old} → {requested}{rounded}", dir.label(), index + 1));
                } else {
                    let maps::paste::PastedCell { row, col, old, stored: new } = p.values[i - headings.len()];
                    let old = if old.is_nan() { "no value".to_owned() } else { old.to_string() };
                    ui.monospace(format!("R{} C{}   {old} → {new}", row + 1, col + 1));
                }
            }
        },
    );
}

pub(in crate::maps_ui) fn paste_box(ui: &mut Ui, map: &MapDef, win: &mut MapWindow, grid: &mut HexGrid, project: &Project) -> bool {
    let Some(mut review) = win.paste_review.take() else { return false };
    let mut close = false;
    let mut apply = None;
    let mut mode = review.mode;
    egui::Frame::new().fill(crate::theme::pal().checked).corner_radius(4.0).inner_margin(egui::Margin::same(6)).show(ui, |ui| {
        if let Ok(p) = &review.preview {
            ui.strong(format!("Paste {} × {}   ·   {} changed   ·   {} masked", p.width, p.height, p.values_only.cells, p.masked));
        } else {
            ui.strong("Paste");
        }
        ui.horizontal_wrapped(|ui| {
            ui.label("How");
            for m in Mode::ALL {
                ui.selectable_value(&mut mode, m, m.label()).on_hover_text(m.tip());
            }
        });
        let units = review.units.as_ref().filter(|_| review.mode != Mode::Percent);
        if let Some(warning) = units {
            ui.colored_label(ui.visuals().warn_fg_color, warning);
        }
        let mut matching = false;
        match &review.preview {
            Ok(p) => {
                matching = review.mode == Mode::Replace && p.headers && p.headings.is_empty();
                if matching {
                    ui.label("Headings match. Breakpoints will stay unchanged.");
                } else if p.headers && review.mode != Mode::Replace {
                    ui.label("Only values change. The headings are ignored and breakpoints stay unchanged.");
                } else if p.headers {
                    ui.label(format!("{} headings differ. Pasting values only ignores the headings.", p.headings.len()));
                    if let Err(e) = &p.axes {
                        ui.colored_label(ui.visuals().warn_fg_color, e);
                    }
                }
                changes(ui, p, review.mode);
                if p.values_only.clamped > 0 {
                    let label = format!("Allow clipping {} values to the storage range", p.values_only.clamped);
                    ui.checkbox(&mut review.allow_clipped, label);
                }
                controls::shared_axes(ui, project, map, &win.pack_id, &p.changed_axis_offsets(), "Pasting breakpoints also changes");
            }
            Err(e) => {
                ui.colored_label(ui.visuals().warn_fg_color, e);
            }
        }
        ui.horizontal_wrapped(|ui| {
            if let Ok(p) = &review.preview {
                let enabled = project.is_writable() && units.is_none() && (p.values_only.clamped == 0 || review.allow_clipped);
                let label = if matching { "Paste with matching axes" } else { "Paste values only" };
                if ui.add_enabled(enabled && !p.values_only.is_empty(), egui::Button::new(label)).clicked() {
                    apply = Some(false);
                }
                if p.axes.as_ref().is_ok_and(|a| !a.is_empty())
                    && ui.add_enabled(enabled, egui::Button::new("Paste values and axes")).clicked()
                {
                    apply = Some(true);
                }
            }
            close = ui.button("Cancel paste").clicked();
        });
    });
    if let Some(include_axes) = apply {
        if !review.target.current(map, win, grid) || !project.is_writable() {
            win.note = Some(EXPIRED.into());
            return true;
        }
        match review.preview.and_then(|p| p.proposal(include_axes)) {
            Ok(p) => {
                grid.changes.seal();
                win.commit_cells(grid, p);
            }
            Err(e) => win.note = Some(e),
        }
        return true;
    }
    if close {
        return true;
    }
    let changed = mode != review.mode;
    if changed {
        // Clipping was accepted for the other mode's values, not for these.
        review.mode = mode;
        review.allow_clipped = false;
        review.preview = maps::paste::prepare_special(map, &grid.image, win.corners(), &review.text, mode);
        ui.ctx().request_repaint();
    }
    win.paste_review = Some(review);
    changed
}
