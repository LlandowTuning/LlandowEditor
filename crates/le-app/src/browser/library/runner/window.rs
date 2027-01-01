//! The window of the one job, the same for every kind of job.

use super::{Current, Slot, State, lock, save_text};
use eframe::egui;
use le_ui::dialog;
use std::path::PathBuf;
use std::sync::atomic::Ordering;

/// Draw the job window, if there is a job. Returns the projects the job has
/// changed since the last call, so that lists can read them again.
pub(in super::super) fn show(ctx: &egui::Context) -> Vec<PathBuf> {
    let slot = Slot::of(ctx);
    let mut current = lock(&slot.0);
    let Some(job) = current.as_mut() else { return Vec::new() };
    job.poll();
    let changed = std::mem::take(&mut lock(&job.board).changed);
    let ended = job.worker.is_none();
    let mut open = true;
    let mut close = false;
    let height = (ctx.content_rect().height() - 220.).clamp(60., 320.);
    let mut window = dialog::window(ctx, job.title.clone()).id(egui::Id::unique("job-window")).resizable(true).default_width(560.);
    // Only a finished job can be closed: a running one must stay reachable.
    if ended {
        window = window.open(&mut open);
    }
    window.show(ctx, |ui| {
        heading(ui, job);
        rows(ui, job, height);
        if let Some(note) = &job.note {
            match note {
                Ok(saved) => ui.label(saved),
                Err(why) => ui.colored_label(ui.visuals().error_fg_color, why),
            };
        }
        ui.horizontal_wrapped(|ui| {
            if ended {
                close = dialog::primary(ui, "Close", true).clicked();
                if dialog::secondary(ui, "Copy results", true).clicked() {
                    ui.ctx().copy_text(job.text());
                }
                if dialog::secondary(ui, "Save results…", true).clicked()
                    && let Some(path) = rfd::FileDialog::new()
                        .set_title("Save results")
                        .add_filter("Text", &["txt"])
                        .set_file_name("Results.txt")
                        .save_file()
                {
                    job.note = Some(save_text(&path, &job.text()));
                }
            } else {
                let stopping = job.stop.load(Ordering::Acquire);
                if dialog::secondary(ui, "Stop", !stopping).clicked() {
                    job.stop.store(true, Ordering::Release);
                }
            }
        });
    });
    if close || !open {
        *current = None;
    }
    changed
}

/// Done of total, and what is being worked on or what came of it.
fn heading(ui: &mut egui::Ui, job: &Current) {
    let board = lock(&job.board);
    let total = board.rows.len();
    let [done, skipped, failed, left] = Current::counts(&board);
    let finished = total - left;
    ui.label(format!("{finished} of {total}"));
    ui.add(egui::ProgressBar::new(finished as f32 / total.max(1) as f32));
    if job.worker.is_some() {
        let now: Vec<_> = board.rows.iter().filter(|r| r.state == State::Running).map(|r| r.label.as_str()).collect();
        let text = if job.stop.load(Ordering::Acquire) {
            format!("Stopping after {}", if now.len() > 1 { "the current items" } else { "the current item" })
        } else {
            "Now".to_owned()
        };
        ui.add(egui::Label::new(format!("{text} · {}", now.join(", "))).truncate());
    } else {
        ui.strong(format!("{done} done, {skipped} skipped, {failed} failed, {left} not done"));
        if let Some(why) = &job.broken {
            ui.colored_label(ui.visuals().error_fg_color, why);
        }
    }
}

fn rows(ui: &mut egui::Ui, job: &Current, height: f32) {
    let board = lock(&job.board);
    let ended = job.worker.is_none();
    let row_height = ui.spacing().interact_size.y;
    egui::ScrollArea::vertical().id_salt("job-rows").max_height(height).show_rows(ui, row_height, board.rows.len(), |ui, range| {
        for row in &board.rows[range] {
            let line = Current::line(row, ended);
            let text = egui::RichText::new(&line);
            let text = if matches!(row.state, State::Failed(_)) { text.color(ui.visuals().error_fg_color) } else { text };
            ui.add(egui::Label::new(text).truncate()).on_hover_text(line);
        }
    });
}
