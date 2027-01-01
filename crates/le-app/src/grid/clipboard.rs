use super::*;
use eframe::egui;
use le_core::maps::paste::Mode;

// A single hex byte looks exactly like one TSV cell. Keep just that
// ambiguous case in egui's shared memory, leaving clipboard text portable.
fn single_hex_id() -> egui::Id {
    egui::Id::unique("hex-grid-single-byte")
}

impl HexGrid {
    /// The selected cells (or the cursor cell) as clipboard text.
    pub fn copy_text(&self, format: ClipFormat) -> String {
        clip::copy(self.image.data(), &self.target_ranges(), &self.layout(), &self.view, format)
    }

    /// The keyboard, toolbar and context menu use the same clipboard format.
    pub fn copy_to_clipboard(&mut self, ctx: &egui::Context, format: ClipFormat) {
        let text = self.copy_text(format);
        let cells = self.target_ranges().iter().map(|r| r.len()).sum::<usize>() / self.view.mode.width();
        #[cfg(test)]
        {
            self.marks.copied = Some(text.clone());
        }
        ctx.data_mut(|d| {
            if format == ClipFormat::Hex && text.len() == 2 {
                d.insert_temp(single_hex_id(), text.clone());
            } else {
                d.remove::<String>(single_hex_id());
            }
        });
        ctx.copy_text(text);
        self.note = Some(format!("copied {cells} cell{} as {}", if cells == 1 { "" } else { "s" }, format.label().to_lowercase()));
    }

    /// Only use the copy hint for matching text, including across editor windows.
    pub(crate) fn paste_from_clipboard(&mut self, ctx: &egui::Context, text: String, at: usize) {
        if let Some(byte) = ctx.data(|d| d.get_temp::<String>(single_hex_id())) {
            if text == byte {
                self.prepare_paste(text, at, ClipFormat::Hex, Mode::Replace);
                return;
            }
            ctx.data_mut(|d| d.remove::<String>(single_hex_id()));
        }
        self.start_paste_at(text, at);
    }

    #[cfg(all(test, feature = "render-tests"))]
    pub fn start_paste(&mut self, text: String) {
        self.start_paste_at(text, self.cursor);
    }

    /// A toolbar paste uses the cursor position at the time of the click.
    pub fn start_paste_at(&mut self, text: String, at: usize) {
        let format = clip::detect(&text);
        self.prepare_paste(text, at, format, Mode::Replace);
    }

    /// Only tab-separated values are combined with the cells. The other formats
    /// are data to write as it is.
    fn prepare_paste(&mut self, text: String, at: usize, format: ClipFormat, mode: Mode) {
        let mode = if format == ClipFormat::Tsv { mode } else { Mode::Replace };
        let layout = self.layout();
        let rows = self.shown_rows();
        let result = if format != ClipFormat::Hex && self.align(at) != at {
            Err("The destination no longer starts a cell. Move the cursor and paste again.".into())
        } else {
            let read = match mode {
                Mode::Replace => clip::parse(&text, format, at, &layout, &self.view, self.image.data()),
                _ => clip::parse_special(&text, mode, at, &layout, &self.view, &self.image),
            };
            read.and_then(|paste| {
                if rows.is_some() && paste.writes.iter().any(|(offset, _)| !self.row_shown(*offset)) {
                    Err("This paste would change hidden rows. Clear the row filter to review it.".into())
                } else {
                    Ok(paste)
                }
            })
        };
        self.marks.paste = Some(PastePlan {
            text,
            format,
            mode,
            at,
            result,
            layout,
            rows,
            view: self.view.clone(),
            revision: self.image.revision(),
            updated: false,
        });
    }

    /// Read the waiting paste again as another format.
    pub fn reparse_paste(&mut self, format: ClipFormat) {
        if let Some(p) = self.marks.paste.take() {
            self.prepare_paste(p.text, p.at, format, p.mode);
        }
    }

    /// Work the waiting paste out again with another way to combine the values.
    pub fn set_paste_mode(&mut self, mode: Mode) {
        if let Some(p) = self.marks.paste.take() {
            self.prepare_paste(p.text, p.at, p.format, mode);
        }
    }

    /// The preview and Apply both check the inputs, including changes made
    /// after the last frame. Keep the initial byte address and format choice.
    fn refresh_paste(&mut self) -> bool {
        let Some(p) = &self.marks.paste else { return false };
        if p.view == self.view && p.layout == self.layout() && p.revision == self.image.revision() && p.rows == self.shown_rows() {
            return false;
        }
        self.reparse_paste(p.format);
        self.marks.paste.as_mut().unwrap().updated = true;
        true
    }

    /// Write the waiting paste as one undo step.
    pub fn apply_paste(&mut self) {
        if self.refresh_paste() {
            return;
        }
        let Some(plan) = self.marks.paste.take() else { return };
        match plan.result {
            Ok(p) => {
                let mut proposal = p.proposal(&self.image);
                if plan.mode != Mode::Replace {
                    proposal.label = plan.mode.step_label().into();
                }
                self.note = Some(proposal.summary());
                self.changes.seal();
                self.commit(proposal);
                self.changes.seal();
            }
            Err(e) => self.note = Some(e),
        }
    }

    /// The paste preview: what was read, how much, and where it goes.
    pub fn paste_window(&mut self, ctx: &egui::Context) {
        use le_ui::dialog;
        let refreshed = self.refresh_paste();
        if refreshed {
            ctx.request_repaint();
        }
        let Some(plan) = &self.marks.paste else { return };
        let mut open = true;
        let (mut apply, mut cancel, mut format) = (false, false, plan.format);
        let mut mode = plan.mode;
        let w = self.view.mode.width();
        dialog::window(ctx, "Paste")
            .default_width(380.)
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_TOP, egui::vec2(0.0, crate::app::placing::tool_top(ctx)))
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    let l = ui.label("Read as");
                    let r = egui::ComboBox::from_id_salt("paste-format").selected_text(format.label()).show_ui(ui, |ui| {
                        for f in ClipFormat::ALL {
                            ui.selectable_value(&mut format, f, f.label());
                        }
                    });
                    r.response.labelled_by(l.id);
                });
                if plan.format == ClipFormat::Tsv {
                    ui.horizontal(|ui| {
                        let l = ui.label("How");
                        let r = egui::ComboBox::from_id_salt("paste-mode").selected_text(mode.label()).show_ui(ui, |ui| {
                            for m in Mode::ALL {
                                ui.selectable_value(&mut mode, m, m.label()).on_hover_text(m.tip());
                            }
                        });
                        r.response.labelled_by(l.id);
                    });
                }
                if plan.updated {
                    ui.label("The view or data changed. Review the updated preview.");
                }
                ui.add_space(4.);
                dialog::preview(ui, |ui| match &plan.result {
                    Ok(p) => {
                        let span = p.span().unwrap_or(plan.at..plan.at);
                        let cells = if p.format == ClipFormat::Hex { p.bytes() } else { p.writes.len() };
                        let unit = if p.format == ClipFormat::Hex { "byte" } else { "cell" };
                        let size = if p.format == ClipFormat::Hex { String::new() } else { format!(" ({} bytes)", p.bytes()) };
                        dialog::heading(ui, &format!("{cells} {unit}{}{size}", if cells == 1 { "" } else { "s" }));
                        if p.format == ClipFormat::Tsv {
                            ui.label(format!(
                                "{} row{} × {} column{} · {} · {}",
                                p.rows,
                                if p.rows == 1 { "" } else { "s" },
                                p.columns,
                                if p.columns == 1 { "" } else { "s" },
                                self.view.mode.label(),
                                if self.view.scaled() { "Scaled" } else { self.view.base.label() },
                            ));
                        } else if p.format == ClipFormat::CArray {
                            ui.label(format!(
                                "{} · {w} byte{} per value, one after another",
                                self.view.mode.label(),
                                if w == 1 { "" } else { "s" }
                            ));
                        }
                        if !p.writes.is_empty() {
                            ui.horizontal_wrapped(|ui| {
                                ui.weak("Destination");
                                ui.monospace(format!("{:08X}–{:08X}", span.start, span.end.saturating_sub(1)));
                            });
                        }
                        for (offset, bytes) in p.writes.iter().take(2) {
                            let encoded = bytes.iter().map(|b| format!("{b:02X}")).collect::<Vec<_>>().join(" ");
                            ui.monospace(format!("{offset:08X}  →  {encoded}"));
                        }
                        let changes = p.proposal(&self.image).cells;
                        ui.label(format!("{changes} cell{} will change", if changes == 1 { "" } else { "s" }));
                    }
                    Err(e) => {
                        ui.colored_label(ui.visuals().error_fg_color, e);
                    }
                });
                dialog::actions(ui, |ui| {
                    cancel = dialog::secondary(ui, "Cancel", true).clicked();
                    if plan.result.is_ok() {
                        apply = dialog::primary(ui, "Apply", !refreshed && format == plan.format && mode == plan.mode)
                            .on_hover_text("One undo step")
                            .clicked();
                    }
                });
            });
        if format != plan.format {
            self.reparse_paste(format);
        } else if mode != plan.mode {
            self.set_paste_mode(mode);
        }
        if apply {
            self.apply_paste();
        } else if cancel || !open || ctx.input(|i| i.key_pressed(Key::Escape)) {
            self.marks.paste = None;
        }
    }
}

/// A paste waiting for Apply (`Ctrl+V`).
pub struct PastePlan {
    pub text: String,
    pub format: ClipFormat,
    /// How the values are combined with the cells (tab-separated only).
    pub mode: Mode,
    /// Where it goes: the cursor when it was pasted.
    pub at: usize,
    pub result: Result<Pasted, String>,
    view: DataView,
    layout: Layout,
    rows: Option<std::rc::Rc<Vec<usize>>>,
    revision: u64,
    updated: bool,
}
