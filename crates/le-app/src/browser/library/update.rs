//! "Update projects": ticked jobs over the projects as listed, or over the ones
//! ticked in the search results. Preview only reads, and says what each job
//! would do to each project. Start hands the reviewed work to the job runner.

use super::runner;
use crate::app::background::Background;
use crate::browser::Browser;
use eframe::egui;
use jobs::{Job, Listed, Progress, Row, What, count};
use le_ui::dialog;
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

mod jobs;
#[cfg(test)]
mod tests;

/// The preview being read in the background. Dropping it stops the reading.
struct Reading {
    progress: Arc<Progress>,
    total: usize,
    worker: Background<Result<Vec<Row>, String>>,
}

impl Drop for Reading {
    fn drop(&mut self) {
        self.progress.stop.store(true, Ordering::Relaxed);
    }
}

#[derive(Clone, Copy)]
enum Look {
    Plain,
    Weak,
    Warn,
    Bad,
}

/// One line of the preview as it is drawn.
enum Shown {
    /// The project of this row, with its tick.
    Project(usize),
    Line {
        text: String,
        look: Look,
    },
}

/// What every ticked job would do to every project, made once when the
/// reading ends.
struct Preview {
    rows: Vec<Row>,
    shown: Vec<Shown>,
    counts: String,
}

impl Preview {
    fn of(rows: Vec<Row>) -> Self {
        let mut shown = Vec::new();
        for (i, row) in rows.iter().enumerate() {
            shown.push(Shown::Project(i));
            if let Some(why) = &row.unreadable {
                shown.push(Shown::Line { text: why.clone(), look: Look::Bad });
            }
            for line in &row.lines {
                let (look, text) = match &line.what {
                    What::Will(text) => (Look::Plain, text.clone()),
                    What::Nothing(text) => (Look::Weak, text.clone()),
                    What::Skip(why) => (Look::Warn, format!("Skipped · {why}")),
                    What::Problem(text) => (Look::Bad, text.clone()),
                };
                shown.push(Shown::Line { text: format!("{} · {text}", line.job.short()), look });
            }
        }
        let work = rows.iter().filter(|r| !r.steps.is_empty()).count();
        let skipped = rows.iter().filter(|r| r.lines.iter().any(|l| matches!(l.what, What::Skip(_)))).count();
        let counts = format!("{work} of {} with work to do · {skipped} with a job skipped", count(rows.len(), "project"));
        let problem = |r: &&Row| r.unreadable.is_some() || r.lines.iter().any(|l| matches!(l.what, What::Problem(_)));
        let problems = rows.iter().filter(problem).count();
        let counts = format!("{counts} · {problems} with a problem");
        Self { rows, shown, counts }
    }

    fn show(&mut self, ui: &mut egui::Ui, height: f32) {
        ui.strong(&self.counts);
        ui.horizontal_wrapped(|ui| {
            for (label, value) in [("Tick all", true), ("Untick all", false)] {
                if ui.small_button(label).clicked() {
                    for row in &mut self.rows {
                        row.include = value && row.has_work();
                    }
                }
            }
        });
        let row_height = ui.spacing().interact_size.y;
        egui::ScrollArea::vertical().id_salt("update-preview").max_height(height).auto_shrink([false, true]).show_rows(
            ui,
            row_height,
            self.shown.len(),
            |ui, range| {
                for shown in &self.shown[range] {
                    match shown {
                        Shown::Project(i) => {
                            let row = &mut self.rows[*i];
                            let name = egui::RichText::new(&row.listed.name).strong();
                            ui.add_enabled(row.has_work(), egui::Checkbox::new(&mut row.include, name))
                                .on_hover_text(row.listed.path.display().to_string())
                                .on_disabled_hover_text("There is nothing to do for this project.");
                        }
                        Shown::Line { text, look } => {
                            ui.horizontal(|ui| {
                                ui.add_space(24.);
                                let rich = egui::RichText::new(text);
                                let rich = match look {
                                    Look::Plain => rich,
                                    Look::Weak => rich.weak(),
                                    Look::Warn => rich.color(ui.visuals().warn_fg_color),
                                    Look::Bad => rich.color(ui.visuals().error_fg_color),
                                };
                                ui.add(egui::Label::new(rich).truncate()).on_hover_text(text);
                            });
                        }
                    }
                }
            },
        );
    }
}

struct Window {
    /// Where the projects come from, in words.
    source: String,
    listed: Vec<Listed>,
    ticked: Vec<(Job, bool)>,
    reading: Option<Reading>,
    preview: Option<Preview>,
    problem: Option<String>,
}

/// The one window, kept with the program's egui context as the job is.
#[derive(Clone, Default)]
struct Slot(Arc<Mutex<Option<Window>>>);

impl Slot {
    fn of(ctx: &egui::Context) -> Self {
        ctx.data_mut(|d| d.get_temp_mut_or_default::<Slot>(egui::Id::unique("update-projects")).clone())
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

fn open(ctx: &egui::Context, source: String, listed: Vec<Listed>) {
    let ticked = Job::ALL.iter().map(|&job| (job, job.starts_ticked())).collect();
    *lock(&Slot::of(ctx).0) = Some(Window { source, listed, ticked, reading: None, preview: None, problem: None });
}

impl Browser {
    /// "Update projects…" above the project list: the projects as they are listed now.
    pub(in crate::browser) fn update_projects(&mut self, ctx: &egui::Context) {
        self.rows();
        let entries = self.rows.iter().map(|&i| &self.index.entries[i]);
        let listed: Vec<Listed> = entries.filter_map(|e| Some(Listed { path: self.entry_path(e)?, name: e.name().to_owned() })).collect();
        open(ctx, format!("{} from the list", count(listed.len(), "project")), listed);
    }
}

impl super::Library {
    /// "Update projects…" under the search results: the projects ticked there.
    pub(super) fn update_ticked(&self, ctx: &egui::Context) {
        let ticked = self.hits.iter().filter(|h| h.selected);
        let mut listed: Vec<Listed> = ticked.map(|h| Listed { path: h.path.clone(), name: h.project.clone() }).collect();
        listed.sort_by(|a, b| a.path.cmp(&b.path));
        listed.dedup_by(|a, b| a.path == b.path);
        open(ctx, format!("{} ticked in the search results", count(listed.len(), "project")), listed);
    }
}

/// Draw the window, if it is open.
pub(super) fn show(ctx: &egui::Context) {
    let slot = Slot::of(ctx);
    let mut held = lock(&slot.0);
    let Some(window) = held.as_mut() else { return };
    window.poll(ctx);
    let mut open = true;
    let mut started = false;
    // The preview list gets what the jobs above it and the buttons below it leave.
    let room = ctx.content_rect().height() - 110.;
    let height = (room - 320.).clamp(80., 420.);
    dialog::window(ctx, "Update projects")
        .id(egui::Id::unique("update-projects-window"))
        .open(&mut open)
        .resizable(true)
        .default_size([660., room.clamp(320., 760.)])
        .show(ctx, |ui| started = window.contents(ui, height));
    // The job window takes over once the work has started.
    if started || !open {
        *held = None;
    }
}

impl Window {
    fn poll(&mut self, ctx: &egui::Context) {
        let Some(reading) = &self.reading else { return };
        let Some(answer) = reading.worker.answer("The preview stopped unexpectedly.") else {
            ctx.request_repaint_after(Duration::from_millis(100));
            return;
        };
        self.reading = None;
        match answer {
            Ok(rows) => self.preview = Some(Preview::of(rows)),
            Err(why) => self.problem = Some(why),
        }
    }

    fn jobs(&self) -> Vec<Job> {
        self.ticked.iter().filter(|(_, on)| *on).map(|(job, _)| *job).collect()
    }

    /// Read the projects in the background and say what the ticked jobs would do.
    fn read(&mut self, ctx: &egui::Context) {
        self.problem = None;
        self.preview = None;
        let progress = Arc::new(Progress::default());
        let (listed, jobs, seen) = (self.listed.clone(), self.jobs(), progress.clone());
        let worker = Background::spawn(ctx, "lt-update-preview", move || jobs::plan(listed, &jobs, &seen));
        self.reading = Some(Reading { progress, total: self.listed.len(), worker });
    }

    /// Hand the ticked projects of the preview to the job runner. True when the job has started.
    fn start(&mut self, ctx: &egui::Context) -> bool {
        // The reviewed preview is kept while another job is in the way.
        self.problem = runner::refusal(ctx);
        if self.problem.is_some() {
            return false;
        }
        let Some(preview) = self.preview.take() else { return false };
        let items = preview.rows.into_iter().filter_map(Row::into_item).collect();
        self.problem = runner::start(ctx, "Update projects", items, jobs::Updating).err();
        self.problem.is_none()
    }

    fn contents(&mut self, ui: &mut egui::Ui, height: f32) -> bool {
        ui.label(&self.source);
        let reading = self.reading.is_some();
        let mut changed = false;
        ui.add_enabled_ui(!reading, |ui| {
            for (job, on) in &mut self.ticked {
                changed |= ui.checkbox(on, job.label()).on_hover_text(job.hint()).changed();
            }
        });
        // A preview is of the jobs that were ticked when it was made.
        if changed {
            self.preview = None;
            self.problem = None;
        }
        ui.weak("Preview reads the projects and changes nothing. A project that is open or read-only is never changed, and one that changes after the preview is skipped.");
        ui.separator();
        if let Some(reading) = &self.reading {
            let n = reading.progress.count.load(Ordering::Relaxed);
            ui.label(format!("Reading projects · {n} of {}", reading.total));
            ui.add(egui::ProgressBar::new(n as f32 / reading.total.max(1) as f32));
        } else if let Some(preview) = &mut self.preview {
            preview.show(ui, height);
        }
        if let Some(why) = &self.problem {
            ui.colored_label(ui.visuals().error_fg_color, why);
        }
        let mut started = false;
        ui.horizontal_wrapped(|ui| {
            if reading {
                if dialog::secondary(ui, "Stop", true).clicked() {
                    self.reading = None;
                }
                return;
            }
            let previewed = self.preview.is_some();
            let button: fn(&mut egui::Ui, &str, bool) -> egui::Response = if previewed { dialog::secondary } else { dialog::primary };
            if button(ui, "Preview", !self.listed.is_empty() && !self.jobs().is_empty()).clicked() {
                self.read(ui.ctx());
            }
            let ready = self.preview.as_ref().is_some_and(|p| p.rows.iter().any(|r| r.include && !r.steps.is_empty()));
            let hint = if previewed { "Tick a project that has work to do." } else { "Preview first." };
            if dialog::primary(ui, "Start", ready).on_disabled_hover_text(hint).clicked() {
                started = self.start(ui.ctx());
            }
        });
        started
    }
}
