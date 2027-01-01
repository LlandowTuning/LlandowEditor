//! Backup of the whole projects folder: the Backup page of the settings, the
//! Restore window, the backups the schedule starts, and the wait for one when
//! the editor closes.
//!
//! The work itself is in `le_core::library_backup` (`docs/BACKUP.md` has the
//! layout of a backup folder and its rules). Here there is one job at a time
//! on a background thread, its progress and its Cancel button, and what the
//! last job said. Nothing in this file writes, moves or deletes a project
//! file.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use eframe::egui::{self, RichText};
use le_core::library_backup::schedule::{self, When};
use le_core::library_backup::{
    self as backup, CheckReport, Contents, Destination, Progress, RestoreReport, RunOptions, RunReport, Selection,
};
use le_ui::dialog;
use serde::{Deserialize, Serialize};

use crate::app::background::Background;
use crate::app::settings::Settings;
use crate::chrome::icon;
use crate::kit;
use crate::theme::pal;

/// How long a replaced or deleted file stays in the backup's history, in
/// days, and how the choice reads. 0 keeps everything.
const KEEP: [(u32, &str); 4] = [(30, "30 days"), (90, "90 days"), (365, "One year"), (0, "Always")];
/// The schedule leaves the editor alone while it starts.
const START_DELAY: Duration = Duration::from_secs(90);
/// After a backup the schedule started, it does not start another before this.
const RETRY: Duration = Duration::from_secs(60 * 60);
/// How long "Stop and close" waits for the job to stop before the close may go on without it.
const STOP_WAIT: Duration = Duration::from_secs(5);

/// The backup's part of the settings file. When any of it cannot be read, all
/// of it is the default, and the default is no backups.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct BackupSettings {
    /// Where the backup is kept: meant to be another disk or a network share.
    pub folder: Option<PathBuf>,
    pub when: When,
    /// How many days a replaced or deleted file stays in the backup's history. 0 keeps them all.
    pub keep_days: u32,
    /// The backup the folder held at the last run. A run refuses a folder that
    /// holds another one, or none: the disk may be a different one today.
    pub backup_id: Option<String>,
    /// The last backup that left nothing out.
    pub last_good: Option<GoodRun>,
    /// Why the last backup was not complete, until one is.
    pub last_problem: Option<Trouble>,
    /// The last check of the whole backup.
    pub last_check: Option<LastCheck>,
}

impl Default for BackupSettings {
    fn default() -> Self {
        Self { folder: None, when: When::Off, keep_days: 90, backup_id: None, last_good: None, last_problem: None, last_check: None }
    }
}

/// A backup that left nothing out. Times are seconds since 1970.
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct GoodRun {
    pub at: i64,
    pub projects: usize,
    pub files: usize,
    /// Every file it copied read back from the backup as it was written.
    pub checked: bool,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct Trouble {
    pub at: i64,
    pub text: String,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct LastCheck {
    pub at: i64,
    pub files: usize,
    /// Files that were damaged or missing.
    pub bad: usize,
}

/// Asks for a folder, given the dialog's title and where to start.
type PickFolder = Box<dyn FnMut(&str, Option<&Path>) -> Option<PathBuf>>;

enum Kind {
    Backup,
    Check,
    Restore { into_library: bool },
}

impl Kind {
    fn doing(&self) -> &'static str {
        match self {
            Kind::Backup => "Backing up",
            Kind::Check => "Checking the backup",
            Kind::Restore { .. } => "Restoring",
        }
    }
}

enum Answer {
    Backup(Result<RunReport, backup::Error>),
    Check(Result<CheckReport, backup::Error>),
    Restore(Result<RestoreReport, backup::Error>),
}

struct Job {
    kind: Kind,
    progress: Arc<Progress>,
    rx: Background<Answer>,
}

/// The editor is closing and a job matters first.
#[derive(Clone, Copy)]
enum Gate {
    Idle,
    /// The close waits for the running job. `stop`: when the user chose to stop it and close.
    Holding {
        stop: Option<Instant>,
    },
    /// The job left something out: the user decides whether to close anyway.
    Asking,
    /// The close may go on. Kept for a moment, until it is seen to.
    Cleared(Instant),
    /// This close has been looked at and is not held.
    Passed,
}

enum Choice {
    Close,
    KeepWorking,
}

/// What a frame asks of the windows.
#[derive(Default)]
pub(crate) struct FrameOut {
    /// Do not close now: a job runs first.
    pub hold: bool,
    /// The job the close waited for is done: close.
    pub exit: bool,
    /// Projects were restored into the projects folder: read the list again.
    pub refresh: bool,
    /// Said once in a session, when the last good backup is clearly too old.
    pub remind: Option<String>,
}

struct RestoreWindow {
    from: Option<PathBuf>,
    /// What the backup holds, once read.
    holds: Option<Result<Contents, String>>,
    reading: Option<Background<Result<Contents, String>>>,
    everything: bool,
    /// One for each project the backup holds.
    ticked: Vec<bool>,
    into_library: bool,
    target: Option<PathBuf>,
    /// The question before restoring into the projects folder in use is open.
    confirm: bool,
}

impl RestoreWindow {
    fn read(&mut self, ctx: &egui::Context) {
        self.holds = None;
        self.ticked.clear();
        self.reading = self
            .from
            .clone()
            .map(|from| Background::spawn(ctx, "lt-backup-contents", move || backup::contents(&from).map_err(|e| e.to_string())));
    }

    fn poll(&mut self) {
        let Some(answer) = self.reading.as_ref().and_then(|job| job.poll()) else { return };
        self.reading = None;
        let holds = answer.unwrap_or_else(|failed| Err(failed.message("The backup could not be read. Choose it again.")));
        self.ticked = vec![false; holds.as_ref().map_or(0, |c| c.projects.len())];
        self.holds = Some(holds);
    }
}

pub(crate) struct BackupUi {
    job: Option<Job>,
    /// What the last job said: what it did, what it could not do, and what else to know.
    done: Vec<String>,
    problems: Vec<String>,
    notes: Vec<String>,
    /// The last job finished and left nothing out.
    last_ok: bool,
    /// The last backup was refused for a reason the user was told within the
    /// last day (the backup disk is not connected, say): closing the editor
    /// does not stop to say it again.
    told_today: bool,
    /// The last backup changed nothing and asked first: it would have moved
    /// much of the backup to history. Only the button under this text lets
    /// such a backup run.
    ask: Option<String>,
    restore: Option<RestoreWindow>,
    pick: PickFolder,
    /// When the editor started.
    opened: Instant,
    /// When the schedule last started a backup, so that one that fails is not tried again at once.
    tried: Option<Instant>,
    reminded: bool,
    gate: Gate,
    refresh: bool,
}

impl Default for BackupUi {
    fn default() -> Self {
        Self {
            job: None,
            done: Vec::new(),
            problems: Vec::new(),
            notes: Vec::new(),
            last_ok: false,
            told_today: false,
            ask: None,
            restore: None,
            pick: Box::new(|title, last| {
                let mut dialog = rfd::FileDialog::new().set_title(title);
                if let Some(dir) = last {
                    dialog = dialog.set_directory(dir);
                }
                dialog.pick_folder()
            }),
            opened: Instant::now(),
            tried: None,
            reminded: false,
            gate: Gate::Idle,
            refresh: false,
        }
    }
}

fn now_secs() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64)
}

fn count(n: usize, one: &str) -> String {
    format!("{n} {one}{}", if n == 1 { "" } else { "s" })
}

fn size(bytes: u64) -> String {
    const UNITS: [(u64, &str); 3] = [(1 << 30, "GB"), (1 << 20, "MB"), (1 << 10, "KB")];
    match UNITS.iter().find(|(unit, _)| bytes >= *unit) {
        Some((unit, name)) => format!("{:.1} {name}", bytes as f64 / *unit as f64),
        None => format!("{bytes} bytes"),
    }
}

/// A time as the status shows it: `2026-12-31 10:15 UTC`.
fn when_text(secs: i64) -> String {
    stamp_text(&le_core::project::fsio::format_utc(secs))
}

fn stamp_text(stamp: &str) -> String {
    let plain = kit::plain_time(stamp);
    format!("{} UTC", plain.get(..16).unwrap_or(&plain))
}

fn keep_text(days: u32) -> String {
    KEEP.iter().find(|(d, _)| *d == days).map_or_else(|| count(days as usize, "day"), |(_, text)| (*text).to_owned())
}

fn last_good_at(s: &Settings) -> Option<i64> {
    s.backup.last_good.as_ref().map(|good| good.at)
}

/// The first few of `names` in a line, and how many more there are.
fn some_of(names: &[String]) -> String {
    let shown: Vec<&str> = names.iter().take(8).map(String::as_str).collect();
    let more = names.len() - shown.len();
    if more == 0 { shown.join(", ") } else { format!("{}, and {more} more", shown.join(", ")) }
}

fn path_text(path: Option<&PathBuf>) -> String {
    path.map_or_else(|| "Not chosen yet".to_owned(), |p| p.display().to_string())
}

impl BackupUi {
    fn clear_lines(&mut self) {
        self.done.clear();
        self.problems.clear();
        self.notes.clear();
    }

    fn start(&mut self, ctx: &egui::Context, kind: Kind, work: impl FnOnce(&Progress) -> Answer + Send + 'static) {
        self.clear_lines();
        self.ask = None;
        let progress = Arc::new(Progress::default());
        let theirs = progress.clone();
        let rx = Background::spawn(ctx, "lt-library-backup", move || work(&theirs));
        self.job = Some(Job { kind, progress, rx });
    }

    /// Start a backup, when the folders are chosen and nothing else is running.
    /// `allow_big_loss`: the user has just said that a backup which moves much
    /// of what the backup holds to its history is meant.
    fn start_backup(&mut self, ctx: &egui::Context, s: &Settings, allow_big_loss: bool) {
        let (Some(library), Some(folder), true) = (s.projects_root.clone(), s.backup.folder.clone(), self.job.is_none()) else { return };
        let expect = s.backup.backup_id.clone();
        let keep_days = (s.backup.keep_days > 0).then_some(s.backup.keep_days);
        self.start(ctx, Kind::Backup, move |progress| {
            let options = RunOptions { library: &library, backup: &folder, expect_id: expect.as_deref(), keep_days, allow_big_loss };
            Answer::Backup(backup::run(&options, progress))
        });
    }

    /// Take a finished job's answer: what it said, and what the settings keep of it.
    fn poll(&mut self, s: &mut Settings) {
        let Some(answer) = self.job.as_ref().and_then(|job| job.rx.poll()) else { return };
        let Some(job) = self.job.take() else { return };
        self.last_ok = false;
        self.told_today = false;
        let now = now_secs();
        match answer {
            Err(failed) => self.problems.push(failed.message("The work stopped unexpectedly. No file was left half written. Try again.")),
            Ok(Answer::Backup(result)) => self.backup_done(result, s, now),
            Ok(Answer::Check(result)) => self.check_done(result, s, now),
            Ok(Answer::Restore(result)) => self.restore_done(result, matches!(job.kind, Kind::Restore { into_library: true })),
        }
    }

    fn backup_done(&mut self, result: Result<RunReport, backup::Error>, s: &mut Settings, now: i64) {
        let b = &mut s.backup;
        let trouble = |text: String| Some(Trouble { at: now, text });
        match result {
            Ok(report) => {
                b.backup_id = Some(report.backup_id.clone());
                if report.cancelled {
                    self.notes.push("Stopped. What was copied until then is kept, and the next backup goes on from there.".into());
                    b.last_problem = trouble("It was stopped before it finished.".into());
                } else {
                    let mut copied = match (report.copied_files, report.to_history) {
                        (0, 0) => "Nothing had changed.".to_owned(),
                        (0, _) => "Nothing was copied.".to_owned(),
                        (n, _) => format!("{} copied ({}).", count(n, "file"), size(report.copied_bytes)),
                    };
                    if report.to_history > 0 {
                        copied
                            .push_str(&format!(" {} moved to the backup's history.", count(report.to_history, "replaced or deleted file")));
                    }
                    self.done.push(format!(
                        "The backup holds {} and {} ({}). {copied}",
                        count(report.projects, "project"),
                        count(report.files, "file"),
                        size(report.bytes)
                    ));
                }
                if report.cleared.removed_files > 0 {
                    self.done.push(format!(
                        "{} ({}) left the backup's history: older than {}.",
                        count(report.cleared.removed_files, "file"),
                        size(report.cleared.removed_bytes),
                        keep_text(b.keep_days)
                    ));
                }
                if report.good() {
                    b.last_good = Some(GoodRun { at: now, projects: report.projects, files: report.files, checked: report.checked });
                    b.last_problem = None;
                    self.last_ok = true;
                } else if let Some(first) = report.problems.first() {
                    let more = report.problems.len() - 1;
                    b.last_problem = trouble(if more == 0 { first.clone() } else { format!("{first} And {more} more.") });
                }
                self.problems = report.problems;
                self.notes.extend(report.notes);
                self.notes.extend(report.cleared.left_alone.into_iter().map(|line| format!("Left in the backup's history: {line}")));
                self.notes.extend(report.skipped);
            }
            Err(backup::Error::Cancelled) => self.notes.push("Stopped before anything was copied.".into()),
            Err(e) => {
                let text = e.to_string();
                let told = b.last_problem.as_ref().is_some_and(|t| t.text == text && now - t.at < 24 * 60 * 60);
                self.told_today = told && matches!(e, backup::Error::Refused(_) | backup::Error::Ask(_));
                if let backup::Error::Ask(why) = &e {
                    self.ask = Some(why.clone());
                }
                // The time of the first telling stays, so that it is said again after a day.
                if !self.told_today {
                    b.last_problem = trouble(text.clone());
                }
                self.problems.push(text);
            }
        }
        s.save();
    }

    fn check_done(&mut self, result: Result<CheckReport, backup::Error>, s: &mut Settings, now: i64) {
        match result {
            Ok(report) => {
                let bad = report.damaged.len() + report.missing.len();
                s.backup.last_check = Some(LastCheck { at: now, files: report.files, bad });
                if report.good() {
                    self.done.push(format!("Checked: all {} in the backup read back as they were copied.", count(report.files, "file")));
                    self.last_ok = true;
                }
                if !report.damaged.is_empty() {
                    self.problems.push(format!("Damaged in the backup: {}.", some_of(&report.damaged)));
                }
                if !report.missing.is_empty() {
                    self.problems.push(format!("Missing from the backup: {}.", some_of(&report.missing)));
                }
                if bad > 0 {
                    let text = format!("A check found {} damaged or missing in the backup.", count(bad, "file"));
                    s.backup.last_problem = Some(Trouble { at: now, text });
                    self.notes.push("The next backup copies these again. A damaged copy is kept in the backup's history.".into());
                }
                if !report.history_damaged.is_empty() {
                    self.problems.push(format!("Damaged in the backup's history: {}.", some_of(&report.history_damaged)));
                }
                s.save();
            }
            Err(backup::Error::Cancelled) => self.notes.push("Stopped. Nothing was changed.".into()),
            Err(e) => self.problems.push(e.to_string()),
        }
    }

    fn restore_done(&mut self, result: Result<RestoreReport, backup::Error>, into_library: bool) {
        // Whatever came back is in the projects folder now, also after a stop.
        self.refresh |= into_library;
        match result {
            Ok(report) => {
                let good = report.damaged.is_empty() && report.problems.is_empty();
                self.last_ok = good;
                self.done.push(format!(
                    "Restored {} ({}, {}) into {}.",
                    count(report.restored.len(), "project"),
                    count(report.files, "file"),
                    size(report.bytes),
                    report.into.display()
                ));
                for (was, name) in report.kept_beside.iter().take(20) {
                    self.notes.push(format!("{was} was already there and was kept. The restored copy is “{name}”."));
                }
                if report.kept_beside.len() > 20 {
                    self.notes.push(format!("{} more were already there and were kept in the same way.", report.kept_beside.len() - 20));
                }
                if !into_library {
                    self.notes.push("To work with the restored projects, choose that folder under Projects folder.".into());
                }
                if !report.damaged.is_empty() {
                    self.problems.push(format!("Damaged or missing in the backup, so left out: {}.", some_of(&report.damaged)));
                }
                self.problems.extend(report.problems);
            }
            Err(backup::Error::Cancelled) => self.notes.push("Stopped. The projects restored until then are kept.".into()),
            Err(e) => self.problems.push(e.to_string()),
        }
    }

    /// The Backup page. `true` when a setting was changed.
    pub(crate) fn page(&mut self, ui: &mut egui::Ui, s: &mut Settings) -> bool {
        self.poll(s);
        let mut changed = false;
        let idle = self.job.is_none();
        dialog::heading(ui, "Backup folder");
        ui.weak(
            "A copy of everything in your projects folder, kept as a plain folder you can read with the file manager. \
             Choose a folder on another disk or a network share.",
        );
        ui.add(egui::Label::new(RichText::new(path_text(s.backup.folder.as_ref())).monospace()).wrap());
        if kit::command(ui, icon::FOLDER_OPEN, "Choose…", s.backup.folder.is_none(), idle).clicked()
            && let Some(folder) = (self.pick)("Choose the folder to keep the backup in", s.backup.folder.as_deref())
        {
            changed |= self.choose_folder(folder, s);
        }
        ui.add_space(6.0);
        dialog::heading(ui, "Schedule");
        egui::Grid::new("backup-schedule").num_columns(2).spacing([12.0, 6.0]).show(ui, |ui| {
            let label = ui.label("Back up");
            let combo = egui::ComboBox::from_id_salt("backup-when").selected_text(s.backup.when.label()).show_ui(ui, |ui| {
                for choice in When::ALL {
                    changed |= ui.selectable_value(&mut s.backup.when, choice, choice.label()).changed();
                }
            });
            combo.response.labelled_by(label.id);
            ui.end_row();
            let label = ui.label("Keep replaced and deleted files for");
            let combo = egui::ComboBox::from_id_salt("backup-keep").selected_text(keep_text(s.backup.keep_days)).show_ui(ui, |ui| {
                for (days, text) in KEEP {
                    changed |= ui.selectable_value(&mut s.backup.keep_days, days, text).changed();
                }
            });
            combo.response.labelled_by(label.id);
            ui.end_row();
        });
        ui.weak(
            "A daily or weekly backup runs while the editor is open, or as it closes. A file that a backup replaces, \
             or that is gone from your projects folder, stays in the backup's history for the time chosen here.",
        );
        ui.add_space(6.0);
        dialog::heading(ui, "Status");
        status(ui, s);
        ui.add_space(4.0);
        let chosen = s.backup.folder.is_some();
        let (mut run, mut check, mut restore) = (false, false, false);
        ui.horizontal_wrapped(|ui| {
            run = kit::command(ui, icon::SAVE, "Back up now", true, idle && chosen && s.projects_root.is_some()).clicked();
            check = kit::command(ui, icon::CHECK, "Check the backup", false, idle && chosen)
                .on_hover_text("Read every file in the backup and compare it with the SHA-256 written down when it was copied")
                .clicked();
            restore = kit::command(ui, icon::HISTORY, "Restore…", false, true)
                .on_hover_text("Bring back the whole projects folder, or chosen projects, from a backup")
                .clicked();
        });
        if run {
            self.start_backup(ui.ctx(), s, false);
        }
        if check && let Some(folder) = s.backup.folder.clone() {
            self.start(ui.ctx(), Kind::Check, move |progress| Answer::Check(backup::check(&folder, progress)));
        }
        if restore {
            self.open_restore(ui.ctx(), s);
        }
        // A restore shows its progress in its own window.
        if !matches!(self.job, Some(Job { kind: Kind::Restore { .. }, .. })) {
            self.progress_row(ui);
        }
        self.lines(ui, "backup-page");
        if idle && self.ask.is_some() {
            kit::notice(
                ui,
                icon::WARNING,
                pal().warning(),
                "That backup changed nothing. If projects are missing from your projects folder by mistake, use Restore… first. \
                 If this is what you mean, the button below backs up and moves what is no longer in your projects folder to the backup's history.",
            );
            if dialog::secondary(ui, "Move them to history and back up", chosen && s.projects_root.is_some()).clicked() {
                self.start_backup(ui.ctx(), s, true);
            }
        }
        changed
    }

    /// Take `folder` as the backup folder, unless it cannot be one.
    fn choose_folder(&mut self, folder: PathBuf, s: &mut Settings) -> bool {
        self.clear_lines();
        self.ask = None;
        let Some(root) = &s.projects_root else {
            self.problems.push("Choose your projects folder first, under Projects folder.".into());
            return false;
        };
        match backup::folder_use(root, &folder) {
            Err(e) => {
                self.problems.push(e.to_string());
                false
            }
            Ok(holds_backup) => {
                use le_core::project::fsio::is_inside;
                // A backup of other projects is not carried on without a word: a run would take them all for deleted.
                let made_from =
                    if holds_backup { backup::contents(&folder).ok().map(|c| c.library).filter(|l| !l.is_empty()) } else { None };
                let elsewhere = made_from.filter(|from| !(is_inside(Path::new(from), root) && is_inside(root, Path::new(from))));
                self.notes.push(match (holds_backup, elsewhere) {
                    (true, Some(from)) => format!(
                        "That folder holds a backup made from “{from}”, not from your projects folder. To get those projects back, use Restore… first. \
                         A backup from here would move them to the backup's history; it asks before it does."
                    ),
                    (true, None) => "That folder already holds a backup. The next backup carries on with it.".into(),
                    (false, _) => "The next backup starts a new backup in that folder.".into(),
                });
                // What is known of the folder used before says nothing about this one.
                s.backup =
                    BackupSettings { folder: Some(folder), when: s.backup.when, keep_days: s.backup.keep_days, ..Default::default() };
                true
            }
        }
    }

    fn progress_row(&self, ui: &mut egui::Ui) {
        let Some(job) = &self.job else { return };
        let now = job.progress.now();
        let stopping = job.progress.cancelled();
        ui.horizontal(|ui| {
            ui.add(egui::Spinner::new().size(14.));
            ui.label(if stopping {
                "Stopping…".to_owned()
            } else if now.files_total == 0 {
                format!("{}…", job.kind.doing())
            } else {
                let done = now.files_done.min(now.files_total);
                format!("{}: {done} of {} files, {} read", job.kind.doing(), now.files_total, size(now.bytes_done))
            });
            if dialog::secondary(ui, "Cancel", !stopping).on_hover_text("Stop after the file in hand. What is finished is kept.").clicked()
            {
                job.progress.cancel();
            }
        });
        if !now.current.is_empty() {
            ui.add(egui::Label::new(RichText::new(now.current).small().weak()).truncate());
        }
        // The numbers move while nothing else redraws the window.
        ui.ctx().request_repaint_after(Duration::from_millis(250));
    }

    fn lines(&self, ui: &mut egui::Ui, salt: &str) {
        for line in &self.done {
            ui.add(egui::Label::new(RichText::new(line).color(pal().success())).wrap());
        }
        if self.problems.is_empty() && self.notes.is_empty() {
            return;
        }
        egui::ScrollArea::vertical().id_salt((salt, "lines")).max_height(120.).show(ui, |ui| {
            for line in &self.problems {
                ui.add(egui::Label::new(RichText::new(line).color(ui.visuals().error_fg_color)).wrap());
            }
            for line in &self.notes {
                ui.add(egui::Label::new(RichText::new(line).weak()).wrap());
            }
        });
    }

    fn open_restore(&mut self, ctx: &egui::Context, s: &Settings) {
        if self.restore.is_some() {
            return;
        }
        if self.job.is_none() {
            self.clear_lines();
        }
        let mut window = RestoreWindow {
            from: s.backup.folder.clone(),
            holds: None,
            reading: None,
            everything: true,
            ticked: Vec::new(),
            into_library: false,
            target: None,
            confirm: false,
        };
        window.read(ctx);
        self.restore = Some(window);
    }

    fn show_restore(&mut self, ctx: &egui::Context, s: &Settings) {
        let Some(mut window) = self.restore.take() else { return };
        window.poll();
        let mut open = true;
        let mut go = false;
        let screen = ctx.content_rect().size();
        dialog::window(ctx, "Restore from a backup")
            .id(egui::Id::unique("library-backup-restore"))
            .open(&mut open)
            .collapsible(false)
            .resizable(true)
            .default_width((screen.x - 60.).clamp(300., 640.))
            .show(ctx, |ui| go = self.restore_contents(ui, &mut window, s, (screen.y - 460.).clamp(70., 240.)));
        if go && window.into_library {
            window.confirm = true;
        } else if go {
            self.start_restore(ctx, &window, s);
        }
        if window.confirm
            && let Some(yes) = confirm_library(ctx, s)
        {
            window.confirm = false;
            if yes {
                self.start_restore(ctx, &window, s);
            }
        }
        // While a restore runs, its window stays to say how it went.
        if open || matches!(self.job, Some(Job { kind: Kind::Restore { .. }, .. })) {
            self.restore = Some(window);
        }
    }

    /// The Restore window. `true` when Restore was chosen.
    fn restore_contents(&mut self, ui: &mut egui::Ui, w: &mut RestoreWindow, s: &Settings, list_height: f32) -> bool {
        let idle = self.job.is_none();
        ui.spacing_mut().item_spacing.y = 6.;
        ui.add(
            egui::Label::new("Restoring copies projects out of a backup. It never replaces or deletes anything where it writes.").wrap(),
        );
        dialog::heading(ui, "Backup");
        ui.add(egui::Label::new(RichText::new(path_text(w.from.as_ref())).monospace()).wrap());
        if dialog::secondary(ui, "Choose the backup…", idle).clicked()
            && let Some(from) = (self.pick)("Choose the backup folder to restore from", w.from.as_deref())
        {
            w.from = Some(from);
            w.read(ui.ctx());
        }
        let contents = match &w.holds {
            Some(Ok(contents)) => contents,
            Some(Err(why)) => {
                ui.add(egui::Label::new(RichText::new(why).color(ui.visuals().error_fg_color)).wrap());
                return false;
            }
            None if w.reading.is_some() => {
                ui.horizontal(|ui| {
                    ui.add(egui::Spinner::new().size(14.));
                    ui.label("Reading the backup…");
                });
                return false;
            }
            None => {
                ui.weak("Choose the folder that holds the backup.");
                return false;
            }
        };
        ui.weak(summary(contents));
        if !contents.unsettled.is_empty() {
            let text = format!(
                "Not whole in this backup: {}. The last backup of these was interrupted, or a check found files damaged or missing. \
                 Restored, they may mix old and new files.",
                some_of(&contents.unsettled)
            );
            kit::notice(ui, icon::WARNING, pal().warning(), &text);
        }
        if contents.last_run.as_ref().is_some_and(|run| !run.complete) {
            kit::notice(
                ui,
                icon::WARNING,
                pal().warning(),
                "The last backup into this folder was not complete, so it may lack your latest work.",
            );
        }
        dialog::heading(ui, "What to restore");
        let all = format!("Everything: {} and {}", count(contents.projects.len(), "project"), count(contents.other_files, "other file"));
        ui.radio_value(&mut w.everything, true, all);
        ui.radio_value(&mut w.everything, false, "Only the projects I tick");
        if !w.everything {
            egui::ScrollArea::vertical().id_salt("backup-restore-projects").max_height(list_height).auto_shrink([false, true]).show(
                ui,
                |ui| {
                    for (project, ticked) in contents.projects.iter().zip(w.ticked.iter_mut()) {
                        ui.checkbox(ticked, format!("{}  ·  {}  ·  {}", project.path, count(project.files, "file"), size(project.bytes)));
                    }
                },
            );
        }
        dialog::heading(ui, "Where to");
        ui.radio_value(&mut w.into_library, false, "A new folder");
        if !w.into_library {
            ui.add(egui::Label::new(RichText::new(path_text(w.target.as_ref())).monospace()).wrap());
            if dialog::secondary(ui, "Choose the folder…", idle).clicked()
                && let Some(target) = (self.pick)("Choose a new or empty folder to restore into", w.target.as_deref())
            {
                w.target = Some(target);
            }
            ui.weak("The folder must be new or empty. Your projects folder is not touched.");
        }
        let root = s.projects_root.as_ref();
        if ui.add_enabled(root.is_some(), egui::RadioButton::new(w.into_library, "Into my projects folder")).clicked() {
            w.into_library = true;
        }
        if let (true, Some(root)) = (w.into_library, root) {
            ui.weak(format!(
                "{}. Nothing there is replaced or deleted. A project that is already there is kept as it is, \
                 and the restored copy is put beside it as “name (restored date)”.",
                root.display()
            ));
        }
        if matches!(self.job, Some(Job { kind: Kind::Restore { .. }, .. })) {
            self.progress_row(ui);
        }
        self.lines(ui, "backup-restore");
        let chosen = w.everything || w.ticked.iter().any(|on| *on);
        let placed = if w.into_library { root.is_some() } else { w.target.is_some() };
        let label = if w.into_library { "Restore…" } else { "Restore" };
        dialog::actions(ui, |ui| dialog::primary(ui, label, idle && chosen && placed).clicked()).inner
    }

    fn start_restore(&mut self, ctx: &egui::Context, w: &RestoreWindow, s: &Settings) {
        let (Some(from), Some(Ok(contents)), true) = (w.from.clone(), &w.holds, self.job.is_none()) else { return };
        let selection = if w.everything {
            Selection::Everything
        } else {
            Selection::Projects(contents.projects.iter().zip(&w.ticked).filter(|(_, on)| **on).map(|(p, _)| p.path.clone()).collect())
        };
        let destination = match (w.into_library, &s.projects_root, &w.target) {
            (true, Some(root), _) => Destination::Library(root.clone()),
            (false, _, Some(target)) => Destination::NewFolder(target.clone()),
            _ => return,
        };
        self.start(ctx, Kind::Restore { into_library: w.into_library }, move |progress| {
            Answer::Restore(backup::restore(&from, &selection, &destination, progress))
        });
    }

    /// The backup's part of a frame of the main window: finished jobs, the
    /// schedule, the Restore window, and the wait when the editor is closing
    /// (`leaving`).
    pub(crate) fn frame(&mut self, ctx: &egui::Context, s: &mut Settings, leaving: bool) -> FrameOut {
        self.poll(s);
        let now = now_secs();
        self.run_schedule(ctx, s, now);
        self.show_restore(ctx, s);
        let (hold, exit) = self.gate_step(ctx, s, leaving, now);
        FrameOut { hold, exit, refresh: std::mem::take(&mut self.refresh), remind: self.reminder(s, now) }
    }

    /// Start a daily or weekly backup that is due. The editor checks for
    /// itself while it runs: there is no system service or scheduled task.
    fn run_schedule(&mut self, ctx: &egui::Context, s: &Settings, now: i64) {
        if !matches!(s.backup.when, When::Daily | When::Weekly) || s.backup.folder.is_none() || s.projects_root.is_none() {
            return;
        }
        // Looked at again within a minute, also while nothing else redraws the window.
        ctx.request_repaint_after(Duration::from_secs(60));
        let waited = self.opened.elapsed() > START_DELAY && self.tried.is_none_or(|at| at.elapsed() > RETRY);
        if waited && self.job.is_none() && matches!(self.gate, Gate::Idle) && schedule::due_now(s.backup.when, last_good_at(s), now) {
            self.tried = Some(Instant::now());
            self.start_backup(ctx, s, false);
        }
    }

    /// Once in a session, when backups are on and the last good one is clearly too old.
    fn reminder(&mut self, s: &Settings, now: i64) -> Option<String> {
        let b = &s.backup;
        if self.reminded || self.job.is_some() || b.folder.is_none() || self.opened.elapsed() < Duration::from_secs(20) {
            return None;
        }
        // A daily or weekly backup is tried first. Only when that did not help is it said.
        if matches!(b.when, When::Daily | When::Weekly) && self.tried.is_none() {
            return None;
        }
        let text = match schedule::overdue_days(b.when, last_good_at(s), now) {
            Some(days) => format!("The last good backup of your projects is {} old. See Settings, Backup.", count(days as usize, "day")),
            None if b.when != When::Off && b.last_good.is_none() && b.last_problem.is_some() => {
                "No backup of your projects has been made yet: the last try did not finish. See Settings, Backup.".to_owned()
            }
            None => return None,
        };
        self.reminded = true;
        Some(text)
    }

    /// A close that starts now would first run a backup: the caller writes the
    /// open projects' pending edits before it, so that the backup has them.
    pub(crate) fn backs_up_at_close(&self, s: &Settings) -> bool {
        matches!(self.gate, Gate::Idle)
            && self.job.is_none()
            && s.backup.folder.is_some()
            && schedule::due_at_close(s.backup.when, last_good_at(s), now_secs())
    }

    /// Whether the close that is under way waits (`hold`), or the one that waited may go on (`exit`).
    fn gate_step(&mut self, ctx: &egui::Context, s: &Settings, leaving: bool, now: i64) -> (bool, bool) {
        match self.gate {
            Gate::Idle if leaving => {
                let due = s.backup.folder.is_some() && schedule::due_at_close(s.backup.when, last_good_at(s), now);
                if due {
                    self.start_backup(ctx, s, false);
                }
                // A job the user started is not cut off by closing either.
                if self.job.is_some() {
                    self.gate = Gate::Holding { stop: None };
                    return (true, false);
                }
                self.gate = Gate::Passed;
            }
            Gate::Idle => {}
            Gate::Passed if !leaving => self.gate = Gate::Idle,
            Gate::Passed => {}
            Gate::Cleared(_) if leaving => self.gate = Gate::Passed,
            Gate::Cleared(at) if at.elapsed() > Duration::from_secs(30) => self.gate = Gate::Idle,
            Gate::Cleared(_) => {}
            Gate::Holding { stop } => {
                if self.job.is_none() {
                    if stop.is_some() || self.last_ok || self.told_today {
                        self.gate = Gate::Cleared(Instant::now());
                        return (false, true);
                    }
                    self.gate = Gate::Asking;
                } else {
                    match self.holding(ctx, stop) {
                        Some(Choice::KeepWorking) => self.gate = Gate::Idle,
                        // Asked to stop a while ago and still not back, as a read from a share
                        // that has gone can be: the close does not wait for it any longer.
                        Some(Choice::Close) if stop.is_some() => {
                            self.gate = Gate::Cleared(Instant::now());
                            return (false, true);
                        }
                        Some(Choice::Close) => {
                            if let Some(job) = &self.job {
                                job.progress.cancel();
                            }
                            self.gate = Gate::Holding { stop: Some(Instant::now()) };
                        }
                        None => {}
                    }
                }
                return (leaving, false);
            }
            Gate::Asking => match self.asking(ctx) {
                Some(Choice::Close) => {
                    self.gate = Gate::Cleared(Instant::now());
                    return (false, true);
                }
                Some(Choice::KeepWorking) => {
                    self.gate = Gate::Idle;
                    return (leaving, false);
                }
                None => return (leaving, false),
            },
        }
        (false, false)
    }

    /// The editor is closing and a job is running: wait for it, or stop it.
    fn holding(&self, ctx: &egui::Context, stop: Option<Instant>) -> Option<Choice> {
        let stopping = stop.is_some();
        let stuck = stop.is_some_and(|at| at.elapsed() > STOP_WAIT);
        let job = self.job.as_ref()?;
        let title = match job.kind {
            Kind::Backup => "Backing up your projects before closing",
            Kind::Check => "Finishing the check of the backup before closing",
            Kind::Restore { .. } => "Finishing the restore before closing",
        };
        let mut choice = None;
        dialog::modal(ctx, egui::Id::unique("library-backup-closing")).show(ctx, |ui| {
            ui.set_width((ctx.content_rect().width() - 56.).clamp(220., 480.));
            ui.spacing_mut().item_spacing.y = 6.;
            ui.heading(title);
            let now = job.progress.now();
            ui.horizontal(|ui| {
                ui.add(egui::Spinner::new().size(14.));
                ui.label(if stopping {
                    "Stopping…".to_owned()
                } else if now.files_total == 0 {
                    "Reading the projects folder…".to_owned()
                } else {
                    format!("{} of {} files", now.files_done.min(now.files_total), now.files_total)
                });
            });
            if !now.current.is_empty() {
                ui.add(egui::Label::new(RichText::new(now.current).small().weak()).truncate());
            }
            ui.weak("The editor closes when this has finished.");
            dialog::actions(ui, |ui| {
                let (label, enabled) = if stuck { ("Close anyway", true) } else { ("Stop and close", !stopping) };
                if dialog::secondary(ui, label, enabled)
                    .on_hover_text("What is finished is kept. The next backup goes on from there.")
                    .clicked()
                {
                    choice = Some(Choice::Close);
                }
                if dialog::primary(ui, "Keep working", !stopping)
                    .on_hover_text("Do not close. The job goes on in the background.")
                    .clicked()
                {
                    choice = Some(Choice::KeepWorking);
                }
            });
        });
        ctx.request_repaint_after(Duration::from_millis(250));
        choice
    }

    /// The job the close waited for left something out: close anyway?
    fn asking(&self, ctx: &egui::Context) -> Option<Choice> {
        let mut choice = None;
        let modal = dialog::modal(ctx, egui::Id::unique("library-backup-closing-problem")).show(ctx, |ui| {
            ui.set_width((ctx.content_rect().width() - 56.).clamp(220., 480.));
            ui.spacing_mut().item_spacing.y = 6.;
            ui.heading("The backup before closing did not finish");
            if self.problems.is_empty() {
                ui.label("It was stopped.");
            }
            self.lines(ui, "backup-closing");
            dialog::actions(ui, |ui| {
                if dialog::secondary(ui, "Close anyway", true).clicked() {
                    choice = Some(Choice::Close);
                }
                if dialog::primary(ui, "Keep working", true).clicked() {
                    choice = Some(Choice::KeepWorking);
                }
            });
        });
        if choice.is_none() && modal.should_close() {
            choice = Some(Choice::KeepWorking);
        }
        choice
    }
}

/// What a backup holds, in a line.
fn summary(contents: &Contents) -> String {
    let holds = format!("{} and {}, {}", count(contents.projects.len(), "project"), count(contents.files, "file"), size(contents.bytes));
    let from = if contents.library.is_empty() { String::new() } else { format!(" Made from {}.", contents.library) };
    match &contents.last_run {
        Some(run) => format!("Last backup {}: {holds}.{from}", stamp_text(&run.finished_at)),
        None => format!("This backup holds {holds}.{from}"),
    }
}

/// How the last backup and the last check went, and whether a backup is overdue.
fn status(ui: &mut egui::Ui, s: &Settings) {
    let b = &s.backup;
    match &b.last_good {
        Some(good) => {
            let checked = if good.checked { "checked" } else { "not every file read back as it was written" };
            let line = format!(
                "Last backup: {}, {}, {}, {checked}.",
                when_text(good.at),
                count(good.projects, "project"),
                count(good.files, "file")
            );
            ui.label(line)
                .on_hover_text("Checked: every file that backup copied was read back from the backup folder and compared by its SHA-256.");
        }
        None if b.folder.is_some() => drop(ui.label("No backup has been made into this folder yet.")),
        None => drop(ui.weak("No backup folder is chosen, so nothing is backed up.")),
    }
    if s.projects_root.is_none() {
        ui.weak("Choose your projects folder first, under Projects folder.");
    }
    if let Some(trouble) = &b.last_problem {
        let text = format!("The backup on {} was not complete. {}", when_text(trouble.at), trouble.text);
        kit::notice(ui, icon::WARNING, pal().warning(), &text);
    }
    if let Some(check) = &b.last_check {
        let on = when_text(check.at);
        if check.bad == 0 {
            ui.label(format!("Whole backup checked on {on}: all {} good.", count(check.files, "file")));
        } else {
            let text = format!("Whole backup checked on {on}: {} of {} damaged or missing.", check.bad, count(check.files, "file"));
            ui.label(RichText::new(text).color(pal().warning()));
        }
    }
    if let Some(days) = schedule::overdue_days(b.when, last_good_at(s), now_secs()) {
        let text = format!(
            "The last good backup is {} old. If the backup folder is on a disk that is not connected, connect it, then choose Back up now.",
            count(days as usize, "day")
        );
        kit::notice(ui, icon::WARNING, pal().warning(), &text);
    }
}

/// The separate question before anything is restored into the projects folder
/// in use. `None` while it is open.
fn confirm_library(ctx: &egui::Context, s: &Settings) -> Option<bool> {
    let (mut yes, mut no) = (false, false);
    let modal = dialog::modal(ctx, egui::Id::unique("library-backup-restore-confirm")).show(ctx, |ui| {
        ui.set_width((ctx.content_rect().width() - 56.).clamp(220., 520.));
        ui.spacing_mut().item_spacing.y = 6.;
        ui.heading("Restore into the projects folder in use?");
        let root = s.projects_root.as_ref().map(|p| p.display().to_string()).unwrap_or_default();
        ui.add(egui::Label::new(format!("What you chose is copied from the backup into {root}.")).wrap());
        ui.add(
            egui::Label::new(
                "Nothing in that folder is replaced or deleted. Where a project of the same name is already there, it is kept \
                 as it is and the restored copy is put beside it as “name (restored date)”. You then have both, and can \
                 delete the one you do not want.",
            )
            .wrap(),
        );
        dialog::actions(ui, |ui| {
            no = dialog::secondary(ui, "Cancel", true).clicked();
            yes = dialog::primary(ui, "Restore into my projects folder", true).clicked();
        });
    });
    if yes {
        Some(true)
    } else if no || modal.should_close() {
        Some(false)
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui_kittest::Harness;
    use egui_kittest::kittest::{NodeT, Queryable};

    /// The page, the settings, whether the editor is closing, and what the frames asked:
    /// `hold` of the last one, `exit` of any since it was last cleared.
    type State = (BackupUi, Settings, bool, FrameOut);

    fn wait(h: &mut Harness<'static, State>, done: impl Fn(&State) -> bool) {
        let start = Instant::now();
        h.step();
        while !done(h.state()) {
            assert!(start.elapsed() < Duration::from_secs(180), "the worker did not finish");
            std::thread::sleep(Duration::from_millis(2));
            h.step();
        }
    }

    #[test]
    fn the_page_backs_up_into_the_chosen_folder_and_closing_waits_for_a_backup_that_is_due() {
        let temp = tempfile::tempdir().unwrap();
        let (library, folder) = (temp.path().join("library"), temp.path().join("backup"));
        std::fs::create_dir_all(library.join("Golf.ltproj")).unwrap();
        std::fs::write(library.join("Golf.ltproj").join("project.json"), "golf").unwrap();
        let chosen = folder.clone();
        let page = BackupUi { pick: Box::new(move |_, _| Some(chosen.clone())), ..BackupUi::default() };
        let settings = Settings { projects_root: Some(library.clone()), ..Settings::default() };
        let mut h = Harness::builder().with_size([900., 800.]).with_max_steps(64).with_context_setup(crate::theme::apply).build_ui_state(
            |ui, (page, settings, leaving, out): &mut State| {
                page.page(ui, settings);
                let now = page.frame(ui.ctx(), settings, *leaving);
                out.hold = now.hold;
                out.exit |= now.exit;
            },
            (page, settings, false, FrameOut::default()),
        );
        h.run();
        // With backups off and nothing running, closing is not held.
        assert!(h.get_by_label("Back up now").accesskit_node().is_disabled());
        h.state_mut().2 = true;
        h.step();
        assert!(!h.state().3.hold && !h.state().3.exit);
        h.state_mut().2 = false;
        h.run();

        h.get_by_label("Choose…").click();
        h.run();
        assert_eq!(h.state().1.backup.folder.as_deref(), Some(folder.as_path()));
        h.get_by_label("Back up now").click();
        // The press and the release, each in a frame of its own if need be.
        h.step();
        wait(&mut h, |state| state.0.job.is_none());
        h.run();
        assert!(h.state().0.problems.is_empty(), "{:?}", h.state().0.problems);
        assert_eq!(std::fs::read(folder.join("current").join("Golf.ltproj").join("project.json")).unwrap(), b"golf");
        let kept = &h.state().1.backup;
        assert!(kept.backup_id.is_some() && kept.last_problem.is_none());
        assert_eq!(kept.last_good.as_ref().map(|good| (good.projects, good.files, good.checked)), Some((1, 1, true)));
        assert!(h.query_by_label_contains("Last backup:").is_some());
        assert!(h.query_by_label_contains("1 project, 1 file, checked").is_some());

        // Set to back up as the editor closes: the close waits, and goes on by itself when the backup is done.
        std::fs::write(library.join("Golf.ltproj").join("notes.txt"), "later work").unwrap();
        h.state_mut().1.backup.when = When::OnClose;
        h.state_mut().2 = true;
        h.step();
        assert!(h.state().3.hold, "the close waits for the backup");
        h.state_mut().2 = false;
        // A new window is measured in its first frame and drawn in the second.
        h.step();
        h.step();
        // Still running after those: the second one showed the wait.
        if h.state().0.job.is_some() {
            assert!(h.query_by_label_contains("before closing").is_some());
        }
        wait(&mut h, |state| state.3.exit);
        assert_eq!(std::fs::read(folder.join("current").join("Golf.ltproj").join("notes.txt")).unwrap(), b"later work");
        // The close that follows is not held a second time.
        h.state_mut().3.exit = false;
        h.state_mut().2 = true;
        h.step();
        assert!(!h.state().3.hold && !h.state().3.exit);
        assert!(h.state().0.job.is_none());
    }
}
