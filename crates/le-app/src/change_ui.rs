//! The change dialog (`=`, `%`, `Enter` outside plain hex, `Ctrl+Alt+R`):
//! set, add, percent, round, limit and shift over the selection or cursor cell.
//!
//! It goes through the same propose → preview → apply path as every other
//! edit (`le_core::edit`): the preview line is the proposal's own summary.

use eframe::egui::{self, Key, Modifiers};
use le_core::edit::{Op, Source};
use le_ui::dialog;

use crate::grid::{ChangeTab, HexGrid};
use crate::kit::{TabItem, tabs};

#[derive(Default)]
pub struct ChangeDialog {
    pub open: bool,
    tab: Option<ChangeTab>,
    text: String,
    /// The upper limit, for Limit.
    text2: String,
    source: Source,
    digits: u8,
    /// For Shift: values pushed off one end come round to the other.
    wrap: bool,
    focus: bool,
    /// Inputs and the preview worked out for them.
    preview: Option<(String, Result<String, String>)>,
}

impl ChangeDialog {
    pub fn open(&mut self, tab: ChangeTab, grid: &HexGrid) {
        self.open = true;
        self.tab = Some(tab);
        self.text = match tab {
            // Start from the cursor's value, so a small change is a small edit.
            ChangeTab::Set => grid.image.read(grid.cursor, grid.view.mode).map(|raw| grid.view.format_value(raw)).unwrap_or_default(),
            _ => String::new(),
        };
        self.text2.clear();
        self.focus = true;
        self.preview = None;
    }

    fn op(&self, grid: &HexGrid) -> Result<Op, String> {
        let number = |t: &str, what: &str| -> Result<Option<f64>, String> {
            let t = t.trim();
            if t.is_empty() {
                return Ok(None);
            }
            t.replace(',', ".").parse::<f64>().map(Some).map_err(|_| format!("{what}: \"{t}\" is not a number"))
        };
        let need = |v: Option<f64>| v.ok_or_else(|| "type a value".to_string());
        match self.tab.unwrap_or(ChangeTab::Set) {
            ChangeTab::Set => {
                // The view reads the value the way cells are shown: hex, binary, or decimal with factor.
                let current = grid.image.read(grid.cursor, grid.view.mode).unwrap_or(0);
                grid.view.parse(&self.text, current).map(Op::SetRaw)
            }
            ChangeTab::Add => Ok(Op::Add(need(number(&self.text, "amount")?)?)),
            ChangeTab::Percent => Ok(Op::Percent(need(number(&self.text, "percent")?)?)),
            ChangeTab::Round => Ok(Op::Round(self.digits)),
            ChangeTab::Limit => {
                let (min, max) = (number(&self.text, "lowest")?, number(&self.text2, "highest")?);
                if min.is_none() && max.is_none() {
                    return Err("type a lowest or highest value".into());
                }
                Ok(Op::Limit { min, max })
            }
            ChangeTab::Shift => {
                let t = self.text.trim();
                if t.is_empty() {
                    return Err("type how many cells to move".into());
                }
                let by = t.strip_prefix('+').unwrap_or(t).parse::<i64>().map_err(|_| format!("\"{t}\" is not a whole number of cells"))?;
                if by == 0 {
                    return Err("a shift of 0 cells changes nothing".into());
                }
                Ok(Op::Shift { by, wrap: self.wrap })
            }
        }
    }

    pub fn show(&mut self, ctx: &egui::Context, grid: &mut HexGrid) {
        if !self.open {
            return;
        }
        let mut open = true;
        let mut apply = false;
        dialog::window(ctx, "Change values")
            .default_width(456.)
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_TOP, egui::vec2(0.0, crate::app::placing::tool_top(ctx)))
            .show(ctx, |ui| {
                ui.spacing_mut().item_spacing.y = 6.;
                let operations = [
                        (ChangeTab::Set, "Set", "Set to a value  (= or Enter)"),
                        (ChangeTab::Add, "Add", "Add or subtract, in the shown unit"),
                        (ChangeTab::Percent, "Percent", "Change by a percentage  (%)"),
                        (ChangeTab::Round, "Round", "Round the shown value  (Ctrl+Alt+R)"),
                        (ChangeTab::Limit, "Limit", "Keep values between a lowest and highest"),
                        (ChangeTab::Shift, "Shift", "Move the values along each selected run of cells"),
                ].map(|(tab, label, tip)| TabItem { tip: Some(tip), ..TabItem::new(tab, label) });
                if let Some(tab) = tabs(ui, self.tab.unwrap_or(ChangeTab::Set), &operations) {
                    self.tab = Some(tab);
                    self.text.clear();
                    self.text2.clear();
                    self.focus = true;
                }
                let field = |ui: &mut egui::Ui, label: &str, text: &mut String, hint: &str| {
                    let l = ui.label(label);
                    ui.add(egui::TextEdit::singleline(text).hint_text(hint).desired_width(128.).margin(egui::Margin::symmetric(7, 5)).font(egui::TextStyle::Monospace))
                        .labelled_by(l.id)
                };
                let mut entered = None;
                match self.tab.unwrap_or(ChangeTab::Set) {
                    ChangeTab::Set => {
                        let unit = grid.view.unit.clone();
                        ui.horizontal(|ui| {
                            entered = Some(field(ui, "New value", &mut self.text, ""));
                            ui.label(unit);
                        });
                    }
                    tab @ (ChangeTab::Add | ChangeTab::Percent) => {
                        ui.horizontal(|ui| {
                            let (label, hint) = if tab == ChangeTab::Add { ("Add", "e.g. 5 or -2.5") } else { ("Change by", "e.g. 10 or -5") };
                            entered = Some(field(ui, label, &mut self.text, hint));
                            ui.label(if tab == ChangeTab::Add { grid.view.unit.clone() } else { "%".into() });
                        });
                        ui.horizontal_wrapped(|ui| {
                            ui.label("Starting from");
                            ui.radio_value(&mut self.source, Source::Current, "current values");
                            ui.radio_value(&mut self.source, Source::Original, "original values");
                        });
                    }
                    ChangeTab::Round => {
                        ui.horizontal(|ui| {
                            let digits = ui.label("Digits after the point");
                            ui.add(crate::spin::Spin::new(&mut self.digits).range(0..=6)).labelled_by(digits.id);
                        });
                    }
                    ChangeTab::Shift => {
                        ui.horizontal(|ui| {
                            entered = Some(field(ui, "Move by", &mut self.text, "e.g. 2 or -2"));
                            ui.label("cells");
                        });
                        ui.checkbox(&mut self.wrap, "Wrap round").on_hover_text("Values pushed off one end of a run come back at the other. Otherwise the end value repeats into the cells left behind.");
                        ui.label(egui::RichText::new("Positive moves towards higher addresses. Each unbroken run of selected cells moves on its own, so the rows of a block narrower than the view move separately.").weak());
                    }
                    ChangeTab::Limit => {
                        ui.horizontal_wrapped(|ui| {
                            entered = Some(field(ui, "Lowest", &mut self.text, "none"));
                            let r = field(ui, "Highest", &mut self.text2, "none");
                            if r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) {
                                apply = true;
                            }
                        });
                    }
                }
                if let Some(r) = &entered {
                    if self.focus {
                        r.request_focus();
                        self.focus = false;
                    }
                    if r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) {
                        apply = true;
                    }
                }

                // Preview, worked out again only when something it depends on changes.
                let key = format!(
                    "{:?}|{}|{}|{:?}|{}|{}|{}|{:?}|{}|{:?}",
                    self.tab,
                    self.text,
                    self.text2,
                    self.source,
                    self.digits,
                    self.wrap,
                    grid.image.revision(),
                    grid.selection(),
                    grid.selected_cells(),
                    grid.view
                );
                if self.preview.as_ref().is_none_or(|(k, _)| *k != key) {
                    let shown = self.op(grid).and_then(|op| grid.preview(&op, self.source)).map(|p| {
                        let mut s = p.summary();
                        if let Some(first) = p.patches.first() {
                            let mode = grid.view.mode;
                            let w = mode.width();
                            let (a, b) = (le_core::decode(&first.before, 0, mode), le_core::decode(&first.after, 0, mode));
                            if let (Some(a), Some(b), true) = (a, b, first.after.len() >= w) {
                                s.push_str(&format!("\nfirst at {:08X}: {} → {}", first.offset, grid.view.format_value(a), grid.view.format_value(b)));
                            }
                        }
                        s
                    });
                    self.preview = Some((key, shown));
                }
                dialog::preview(ui, |ui| {
                    if grid.has_selection() {
                        dialog::heading(ui, &format!("{} selected cells", grid.selected_cells()));
                    } else {
                        ui.horizontal(|ui| {
                            dialog::heading(ui, "Cursor cell");
                            ui.monospace(format!("{:08X}", grid.cursor));
                        });
                    }
                    match &self.preview {
                        Some((_, Ok(text))) => {
                            if let Some((summary, first)) = text.split_once('\n') {
                                ui.label(summary);
                                ui.monospace(first);
                            } else {
                                ui.label(text);
                            }
                        }
                        Some((_, Err(e))) if self.text.is_empty() && self.text2.is_empty() => { ui.weak(e); }
                        Some((_, Err(e))) => { ui.colored_label(ui.visuals().error_fg_color, e); }
                        None => {}
                    }
                });
                let ok = matches!(self.preview, Some((_, Ok(_))));
                dialog::actions(ui, |ui| {
                    if dialog::secondary(ui, "Close", true).clicked() {
                        self.open = false;
                    }
                    apply |= dialog::primary(ui, "Apply", ok).on_hover_text("Enter to apply. Ctrl+Z undoes, F9 repeats on another selection.").clicked();
                });
                apply &= ok;
            });
        if apply {
            if let Ok(op) = self.op(grid) {
                grid.run_op(op, self.source);
            }
            self.open = false;
            // The Enter that applied must not also reach the hex view.
            ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Enter));
        }
        // Esc closes the dialog only; the selection stays.
        if ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape)) || !open {
            self.open = false;
        }
    }
}
