//! What the user sees before any WinOLS project is sent. Sending needs
//! [`Rights`], and only this screen's Start button makes one.
use super::folder::{self, Plan, Progress, Skip};
use crate::app::background::Background;
use eframe::egui;
use le_ui::dialog;
use std::{
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};

/// Above this many files the user is asked a second time.
const ASK_AGAIN_ABOVE: usize = 500;

/// The user ticked the box and pressed Start.
#[derive(Clone, Copy)]
pub(crate) struct Rights(());

impl Rights {
    pub(crate) fn accepted(self) -> bool {
        true
    }

    #[cfg(test)]
    pub(crate) fn for_test() -> Self {
        Rights(())
    }
}

pub(crate) enum What {
    /// Files the user picked or dropped, and the projects folder.
    Files(Vec<PathBuf>, PathBuf),
    Folder(Plan),
}

pub(crate) enum Answer {
    Open,
    /// Nothing is sent.
    Cancel,
    Failed(String),
    Start(What, Rights),
}

struct Reading {
    folder: PathBuf,
    progress: Arc<Progress>,
    stop: Arc<AtomicBool>,
    job: Background<Result<Plan, String>>,
}

impl Drop for Reading {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
    }
}

enum State {
    Reading(Reading),
    Ready(What),
    Gone,
}

pub(crate) struct Confirm {
    state: State,
    /// Files to send and their size together.
    count: usize,
    size: u64,
    agreed: bool,
    again: bool,
}

impl Confirm {
    fn with(state: State, count: usize, size: u64) -> Self {
        Self { state, count, size, agreed: false, again: false }
    }

    pub(crate) fn files(paths: Vec<PathBuf>, root: PathBuf) -> Self {
        let size = paths.iter().filter_map(|p| p.metadata().ok()).map(|m| m.len()).sum();
        let count = paths.len();
        Self::with(State::Ready(What::Files(paths, root)), count, size)
    }

    /// Read the folder off the UI thread, then ask.
    pub(crate) fn folder(folder: PathBuf, root: PathBuf, ctx: &egui::Context) -> Self {
        let progress = Arc::new(Progress::default());
        let stop = Arc::new(AtomicBool::new(false));
        let (source, seen, halt) = (folder.clone(), progress.clone(), stop.clone());
        let job = Background::spawn(ctx, "winols-folder-scan", move || folder::scan(&source, &root, folder::PATH_LIMIT, &halt, &seen));
        Self::with(State::Reading(Reading { folder, progress, stop, job }), 0, 0)
    }

    #[cfg(test)]
    pub(crate) fn reading(&self) -> bool {
        matches!(self.state, State::Reading(_))
    }

    fn poll(&mut self, ctx: &egui::Context) -> Result<(), String> {
        let State::Reading(reading) = &self.state else { return Ok(()) };
        let Some(answer) = reading.job.poll() else {
            ctx.request_repaint_after(std::time::Duration::from_millis(100));
            return Ok(());
        };
        let plan = answer.map_err(|e| e.message("Reading the folder failed."))??;
        if plan.files.is_empty() {
            return Err(format!("No WinOLS .ols files were found in {}.", plan.source.display()));
        }
        self.count = plan.to_send().count();
        self.size = plan.to_send().map(|f| f.size).sum();
        self.state = State::Ready(What::Folder(plan));
        Ok(())
    }

    /// Draw the screen. `provider` is the signed-in service's name.
    pub(crate) fn show(&mut self, ctx: &egui::Context, provider: &str) -> Answer {
        if let Err(e) = self.poll(ctx) {
            return Answer::Failed(e);
        }
        let mut cancel = false;
        let mut start = false;
        let mut back = false;
        let modal = dialog::modal(ctx, egui::Id::unique(("winols-confirm", ctx.viewport_id()))).show(ctx, |ui| {
            ui.set_width((ctx.content_rect().width() - 56.).clamp(240., 560.));
            let height = (ctx.content_rect().height() - 190.).max(80.);
            if self.again {
                ui.heading(format!("Send {} files?", self.count));
                ui.label(format!("That is more than {ASK_AGAIN_ABOVE} files. Every one of them is sent to the online service."));
                dialog::actions(ui, |ui| {
                    cancel = dialog::secondary(ui, "Cancel", true).clicked();
                    start = dialog::primary(ui, &format!("Send {} files", self.count), true).clicked();
                    back = dialog::secondary(ui, "Back", true).clicked();
                });
                return;
            }
            match &self.state {
                State::Reading(reading) => {
                    ui.heading("Import WinOLS folder");
                    ui.label(reading.folder.display().to_string());
                    ui.horizontal(|ui| {
                        ui.spinner();
                        let p = &reading.progress;
                        ui.label(format!(
                            "Checking files: {} of {} · {} of {}",
                            p.checked.load(Ordering::Relaxed),
                            p.found.load(Ordering::Relaxed),
                            size_text(p.bytes.load(Ordering::Relaxed)),
                            size_text(p.total.load(Ordering::Relaxed)),
                        ));
                    });
                    ui.weak("Nothing is sent while the folder is read.");
                    dialog::actions(ui, |ui| cancel = dialog::secondary(ui, "Cancel", true).clicked());
                }
                State::Ready(what) => {
                    ui.heading(match what {
                        What::Folder(_) => "Import WinOLS folder",
                        What::Files(..) if self.count == 1 => "Import WinOLS project",
                        What::Files(..) => "Import WinOLS projects",
                    });
                    egui::ScrollArea::vertical().max_height(height).show(ui, |ui| {
                        match what {
                            What::Files(paths, _) => {
                                if let [path] = paths.as_slice() {
                                    ui.label(path.file_name().unwrap_or_default().to_string_lossy());
                                }
                            }
                            What::Folder(plan) => {
                                ui.label(plan.source.display().to_string());
                            }
                        }
                        ui.label(match self.count {
                            0 => "There is nothing to send.".to_owned(),
                            1 => format!("1 file will be sent, {}.", size_text(self.size)),
                            n => format!("{n} files will be sent, {} in total.", size_text(self.size)),
                        });
                        if let What::Folder(plan) = what {
                            summary(ui, plan, self.count);
                        }
                        if self.count > 0 {
                            ui.add_space(6.);
                            let (whole, they) = if self.count == 1 { ("The whole file is", "It") } else { ("The whole files are", "They") };
                            let them = if self.count == 1 { "it" } else { "them" };
                            ui.label(format!(
                                "{whole} sent to the {provider} online conversion service to be converted. {they} can contain \
                                 customer details. What happens to {them} there is covered by that service's own terms."
                            ));
                            let these = if self.count == 1 { "this file" } else { "these files" };
                            ui.checkbox(&mut self.agreed, format!("I have the right to use and send {these}"));
                        }
                    });
                    dialog::actions(ui, |ui| {
                        if self.count == 0 {
                            cancel = dialog::secondary(ui, "Close", true).clicked();
                        } else {
                            cancel = dialog::secondary(ui, "Cancel", true).clicked();
                            start = dialog::primary(ui, "Start", self.agreed).clicked();
                        }
                    });
                }
                State::Gone => {}
            }
        });
        if cancel || modal.should_close() {
            return Answer::Cancel;
        }
        if back {
            self.again = false;
        }
        if start && self.agreed && self.count > 0 {
            if self.count > ASK_AGAIN_ABOVE && !self.again {
                self.again = true;
            } else if let State::Ready(what) = std::mem::replace(&mut self.state, State::Gone) {
                return Answer::Start(what, Rights(()));
            }
        }
        Answer::Open
    }
}

/// What is skipped, ignored or not known, and where the projects go.
fn summary(ui: &mut egui::Ui, plan: &Plan, sending: usize) {
    let skipped: Vec<_> = plan.files.iter().filter_map(|f| f.skip.as_ref().map(|skip| (f, skip))).collect();
    if !skipped.is_empty() {
        ui.label(format!("Skipped: {}.", counts(skipped.iter().map(|(_, skip)| *skip))));
        ui.collapsing("Skipped files", |ui| {
            let row = ui.text_style_height(&egui::TextStyle::Body);
            egui::ScrollArea::vertical().id_salt("skipped").max_height(row * 8.).show_rows(ui, row, skipped.len(), |ui, rows| {
                for (file, skip) in &skipped[rows] {
                    let line = format!("{} — {}", file.name, skip.reason());
                    ui.add(egui::Label::new(&line).truncate()).on_hover_text(&line);
                }
            });
        });
    }
    if let Some(text) = ignored(plan) {
        ui.label(text);
    }
    if plan.unread_folders > 0 {
        let n = plan.unread_folders;
        let what = if n == 1 { "folder or entry" } else { "folders or entries" };
        ui.colored_label(ui.visuals().warn_fg_color, format!("{n} {what} could not be read and will be left out."));
    }
    if plan.unchecked {
        ui.colored_label(
            ui.visuals().warn_fg_color,
            "Some of your projects could not be checked, so a file imported before may be sent again.",
        );
    }
    if sending > 0 {
        ui.label(format!("New projects go into {}, in the same subfolders.", plan.root.join(plan.folder_name()).display()));
    }
}

fn counts<'a>(skips: impl Iterator<Item = &'a Skip>) -> String {
    let mut n = [0usize; 6];
    for skip in skips {
        n[match skip {
            Skip::Imported(_) => 0,
            Skip::Same(_) => 1,
            Skip::TooLarge => 2,
            Skip::Empty => 3,
            Skip::Unreadable(_) => 4,
            Skip::LongPath(_) => 5,
        }] += 1;
    }
    let too_large = format!("over {} MiB", le_core::limits::MAX_OLS_BYTES >> 20);
    ["already imported", "with the same content as another file", &too_large, "empty", "unreadable", "with too long a path"]
        .iter()
        .zip(n)
        .filter(|(_, n)| *n > 0)
        .map(|(what, n)| format!("{n} {what}"))
        .collect::<Vec<_>>()
        .join(", ")
}

/// The other files of the folder, `.kp` map packs named apart and first.
fn ignored(plan: &Plan) -> Option<String> {
    let total: usize = plan.other.values().sum();
    let mut kinds: Vec<_> = plan.other.iter().collect();
    // Stable: equal counts stay in name order.
    kinds.sort_by(|a, b| (b.0 == "kp").cmp(&(a.0 == "kp")).then(b.1.cmp(a.1)));
    const NAMED: usize = 5;
    let mut parts: Vec<String> = kinds
        .iter()
        .take(NAMED)
        .map(|(ext, n)| match ext.as_str() {
            "kp" => format!("{n} .kp map {}", if **n == 1 { "pack" } else { "packs" }),
            "" => format!("{n} without an extension"),
            ext => format!("{n} .{ext}"),
        })
        .collect();
    let rest: usize = kinds.iter().skip(NAMED).map(|(_, n)| **n).sum();
    if rest > 0 {
        parts.push(format!("{rest} of other kinds"));
    }
    let what = if total == 1 { "other file is" } else { "other files are" };
    (total > 0).then(|| format!("{total} {what} ignored: {}.", parts.join(", ")))
}

fn size_text(bytes: u64) -> String {
    match bytes {
        0..1024 => format!("{bytes} bytes"),
        1024..1_048_576 => format!("{:.1} KiB", bytes as f64 / 1024.),
        1_048_576..1_073_741_824 => format!("{:.1} MiB", bytes as f64 / 1_048_576.),
        _ => format!("{:.2} GiB", bytes as f64 / 1_073_741_824.),
    }
}

#[cfg(test)]
mod tests;
