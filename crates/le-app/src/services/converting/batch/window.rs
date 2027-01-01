//! The window of a WinOLS import. It blocks nothing: the user works beside it,
//! and may close it and bring it back while the run goes on. When the run has
//! ended it holds the result table until it is closed.
use super::{OlsImport, results::COLUMNS};
use eframe::egui;
use egui_extras::{Column, TableBuilder};
use le_ui::dialog;
use std::path::{Path, PathBuf};

/// What the user asked for that the window cannot do by itself.
pub(crate) enum Wish {
    Nothing,
    /// Send again the files that were not imported.
    Retry,
    OpenFolder(PathBuf),
    /// The run has ended and its results were closed: forget them.
    Dismiss,
}

impl OlsImport {
    /// Draw the window, or the small box that brings it back.
    pub(crate) fn show(&mut self, ctx: &egui::Context) -> Wish {
        if !self.open {
            return self.corner(ctx);
        }
        let running = self.round.is_some();
        let mut open = true;
        let mut wish = Wish::Nothing;
        let height = (ctx.content_rect().height() - 320.).clamp(80., 360.);
        dialog::window(ctx, "WinOLS import")
            .id(egui::Id::unique(("ols-import", ctx.viewport_id())))
            .open(&mut open)
            .resizable(true)
            .default_width((ctx.content_rect().width() - 56.).clamp(280., 640.))
            .show(ctx, |ui| {
                if running {
                    self.progress(ui);
                } else {
                    self.verdict(ui);
                }
                self.table(ui, height);
                if let Some(note) = &self.note {
                    ui.colored_label(ui.visuals().error_fg_color, note);
                }
                ui.add_space(4.);
                ui.horizontal_wrapped(|ui| wish = self.buttons(ui));
            });
        if !open && running {
            // The run goes on without its window.
            self.open = false;
        } else if !open {
            return Wish::Dismiss;
        }
        wish
    }

    /// Done of total, and the files that are under way with their stage.
    fn progress(&self, ui: &mut egui::Ui) {
        let n = self.counts();
        let total = self.jobs.len();
        let done = n.imported + n.failed;
        let stopping = self.stopping();
        let active: Vec<_> = self.files.iter().filter(|file| file.result.is_none() && file.step > 0).collect();
        ui.horizontal_wrapped(|ui| {
            ui.spinner();
            if stopping {
                ui.label("Stopping…");
            } else if active.is_empty() {
                ui.label("Preparing…");
            } else {
                ui.label(format!("{} running", active.len()));
            }
            ui.weak(format!("{done} of {total} complete"));
            if n.skipped > 0 {
                ui.weak(format!("{} skipped", n.skipped));
            }
            if n.failed > 0 {
                ui.colored_label(ui.visuals().error_fg_color, format!("{} failed", n.failed));
            }
        });
        ui.add(egui::ProgressBar::new(done as f32 / total.max(1) as f32).desired_height(6.));
        for file in active {
            ui.add_space(6.);
            ui.horizontal(|ui| {
                let size = egui::vec2(ui.available_width() * 0.51, ui.spacing().interact_size.y);
                ui.add_sized(size, egui::Label::new(&file.name).truncate()).on_hover_text(&file.name);
                ui.add(egui::Label::new(&file.stage).truncate()).on_hover_text(&file.stage);
            });
            // The last step is installing the verified project.
            let fraction = file.step.min(4) as f32 / 5.;
            ui.add(egui::ProgressBar::new(fraction).desired_height(5.).animate(!stopping));
        }
        ui.add_space(6.);
        ui.weak("You can go on working. Closing this window does not stop the import.");
    }

    /// How the run ended.
    fn verdict(&self, ui: &mut egui::Ui) {
        ui.strong(self.summary());
        if let Some(why) = self.why_ended() {
            ui.label(why);
        }
        if self.counts().open > 0 {
            // Retry is for the files that failed: these did not get that far.
            ui.weak("To get the files that are not imported, import them again.");
        }
        if let Some(folder) = self.new_projects_folder() {
            let text = format!("New projects are in {}", folder.display());
            ui.add(egui::Label::new(egui::RichText::new(&text).weak()).truncate()).on_hover_text(&text);
        }
    }

    /// While the run goes on: a line per file as it finishes, the latest last.
    /// Afterwards: every file of the run, those that need a look first.
    fn table(&self, ui: &mut egui::Ui, height: f32) {
        let running = self.round.is_some();
        let rows = if running { &self.finished } else { &self.listed };
        let count = rows.len();
        if count == 0 {
            return;
        }
        ui.add_space(6.);
        let line = ui.text_style_height(&egui::TextStyle::Body).max(ui.spacing().interact_size.y);
        // A narrow window keeps room for the project or the reason.
        let text = Column::initial((ui.available_width() * 0.26).clamp(60., 190.)).at_least(60.).clip(true);
        TableBuilder::new(ui)
            // The results start at their top, wherever the progress list stood.
            .id_salt(if running { "ols-import-progress" } else { "ols-import-results" })
            .striped(true)
            .resizable(true)
            .cell_layout(egui::Layout::left_to_right(egui::Align::Center))
            .min_scrolled_height(0.)
            .max_scroll_height(height)
            .stick_to_bottom(running)
            .column(text)
            .column(Column::initial(96.).at_least(60.).clip(true))
            .column(Column::remainder().at_least(100.).clip(true))
            .column(text)
            .header(line, |mut header| {
                for title in COLUMNS {
                    header.col(|ui| {
                        ui.strong(title);
                    });
                }
            })
            .body(|body| {
                body.rows(line, count, |mut row| {
                    let i = rows[row.index()];
                    let shown = self.row(i, true);
                    let cell = |ui: &mut egui::Ui, text: &str, hover: &str| {
                        let label = ui.add(egui::Label::new(text).truncate());
                        if !hover.is_empty() {
                            label.on_hover_text(hover);
                        }
                    };
                    row.col(|ui| cell(ui, &shown.file, &shown.file));
                    row.col(|ui| {
                        let ink = match shown.result {
                            "Failed" => ui.visuals().error_fg_color,
                            "Not imported" => ui.visuals().warn_fg_color,
                            _ => ui.visuals().text_color(),
                        };
                        ui.colored_label(ink, shown.result);
                    });
                    row.col(|ui| cell(ui, &shown.detail, &self.row(i, false).detail));
                    row.col(|ui| cell(ui, &shown.left_out, &shown.left_out));
                });
            });
    }

    fn buttons(&mut self, ui: &mut egui::Ui) -> Wish {
        if self.round.is_some() {
            let stop = dialog::secondary(ui, "Stop", !self.stopping())
                .on_hover_text("Files that are under way may still finish. The rest stay not imported.");
            if stop.clicked() {
                self.stop();
            }
            return Wish::Nothing;
        }
        let mut wish = Wish::Nothing;
        if dialog::primary(ui, "Close", true).clicked() {
            wish = Wish::Dismiss;
        }
        // The files that failed, and no other: see `to_retry`.
        let again = self.counts().failed;
        if again > 0 {
            let (label, files) = if again == 1 { ("Retry 1 file".to_owned(), "file") } else { (format!("Retry {again} files"), "files") };
            let hint = format!("Send the {again} {files} that failed to the online service again. No other file is sent.");
            if dialog::secondary(ui, &label, true).on_hover_text(hint).clicked() {
                wish = Wish::Retry;
            }
        }
        if dialog::secondary(ui, "Copy results", true).clicked() {
            ui.ctx().copy_text(self.text());
        }
        if dialog::secondary(ui, "Save results…", true).clicked() {
            self.note = crate::csv_file::save_as("Save import results", "WinOLS import.csv".into(), &self.csv()).err();
        }
        if let Some(folder) = self.new_projects_folder()
            && dialog::secondary(ui, "Open the folder of new projects", true).clicked()
        {
            wish = Wish::OpenFolder(folder);
        }
        wish
    }

    /// Where this run's projects are, once it has made one.
    fn new_projects_folder(&self) -> Option<PathBuf> {
        let last = self.saved.last()?;
        self.run.clone().or_else(|| last.parent().map(Path::to_owned))
    }

    /// The window is closed: a small box in the corner says how far the run
    /// is and brings the window back.
    fn corner(&mut self, ctx: &egui::Context) -> Wish {
        let running = self.round.is_some();
        let text = if running {
            let n = self.counts();
            format!("WinOLS import: {} of {}", n.imported + n.failed, self.jobs.len())
        } else {
            format!("WinOLS import ended: {}", self.summary())
        };
        let (mut show, mut dismiss) = (false, false);
        // Above the place of the notice about a new release.
        egui::Area::new(egui::Id::unique(("ols-import-corner", ctx.viewport_id())))
            .anchor(egui::Align2::RIGHT_BOTTOM, egui::vec2(-12., -84.))
            .order(egui::Order::Foreground)
            .show(ctx, |ui| {
                egui::Frame::popup(ui.style()).show(ui, |ui| {
                    ui.horizontal(|ui| {
                        if running {
                            ui.spinner();
                        }
                        ui.label(text);
                        show = ui.button("Show").clicked();
                        if !running {
                            dismiss = crate::kit::icon_button(ui, crate::chrome::icon::CLOSE, "Forget this import", true, false).clicked();
                        }
                    });
                });
            });
        self.open = show;
        if dismiss { Wish::Dismiss } else { Wish::Nothing }
    }
}
