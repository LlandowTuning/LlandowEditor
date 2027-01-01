//! One action over many projects or files, in the background. There is one job
//! at a time for the whole program; its window stays until the user closes it.
//! A new kind of job implements [`Work`] and calls [`start`].

use crate::app::background::Background;
use eframe::egui;
use le_core::project::{MANIFEST, Project, ReadOnlyReason, upkeep};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::sync::{
    Arc, Mutex, MutexGuard,
    atomic::{AtomicBool, AtomicUsize, Ordering},
};

mod window;
pub(super) use window::show;
#[cfg(test)]
pub(super) mod tests;

/// Why an item was not done. A skipped item was left alone on purpose.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Refusal {
    Skipped(String),
    Failed(String),
}

impl From<String> for Refusal {
    fn from(why: String) -> Self {
        Refusal::Failed(why)
    }
}

/// A project that a job will change, as it was when the job was planned.
#[derive(Debug, Clone)]
pub(super) struct Planned {
    path: PathBuf,
    project_id: String,
    manifest: String,
    versions: String,
    /// Set once the project has been opened for writing, which can itself repair it.
    opened: Arc<AtomicBool>,
}

impl Planned {
    pub(super) fn of(project: &Project) -> Result<Self, String> {
        Ok(Self {
            path: project.root().to_path_buf(),
            project_id: project.manifest().project_id.clone(),
            manifest: project.manifest_fingerprint().ok_or("Cannot confirm project properties.")?.to_string(),
            versions: project.versions_fingerprint().ok_or("Cannot confirm saved version history.")?.to_string(),
            opened: Arc::default(),
        })
    }

    /// Open the project to change it, only if it is still the one planned for
    /// and nothing else has it open.
    fn open(&self) -> Result<Project, Refusal> {
        let skip = |why: &str| Refusal::Skipped(why.to_owned());
        if !self.path.join(MANIFEST).is_file() {
            return Err(skip("The project is no longer there."));
        }
        // Opening for writing repairs what it finds, so a project that is in use
        // or no longer the one planned for is told from its files, and not opened.
        const OPEN: &str = "The project is open, in this editor or another one.";
        const CHANGED: &str = "The project changed after the job was planned.";
        let cannot = |e: le_core::project::Error| Refusal::Skipped(format!("The project cannot be opened. {e}"));
        if upkeep::has_writer(&self.path).map_err(cannot)? {
            return Err(skip(OPEN));
        }
        let stored = upkeep::Stored::read(&self.path).map_err(cannot)?;
        if stored.project_id != self.project_id {
            return Err(skip("Another project is now in this folder."));
        }
        if stored.manifest != self.manifest || stored.versions != self.versions {
            return Err(skip(CHANGED));
        }
        let project = Project::open(&self.path).map_err(cannot)?;
        self.opened.store(true, Ordering::Release);
        // From here on the open may have changed the project: a skip says what it did.
        let skip = |why: &str| Refusal::Skipped(with_notices(why.to_owned(), &project));
        match &project.report().read_only {
            Some(ReadOnlyReason::OtherWriter { .. }) => return Err(skip(OPEN)),
            Some(why) => return Err(skip(&format!("The project is read-only: {why}."))),
            None if !project.is_writable() => return Err(skip("The project is read-only.")),
            None => {}
        }
        if project.manifest().project_id != self.project_id {
            return Err(skip("Another project is now in this folder."));
        }
        // The open tidies the list of unsaved drafts in the version list by itself: that is not a change.
        let versions = project.versions_fingerprint() == Some(&self.versions) || stored.same_versions(&project);
        if project.manifest_fingerprint() != Some(&self.manifest) || !versions {
            return Err(skip(CHANGED));
        }
        Ok(project)
    }
}

/// `text`, and what opening the project for writing did by itself.
fn with_notices(mut text: String, project: &Project) -> String {
    for notice in upkeep::open_notices(project.report()) {
        text.push_str(" · ");
        text.push_str(&notice);
    }
    text
}

/// What one kind of job does to each of its items.
pub(super) trait Work: Send + Sync + 'static {
    /// A project, a file to turn into one, or whatever else the action needs.
    type Item: Send + Sync + 'static;

    /// The item's name in the window and in the result text.
    fn label(&self, item: &Self::Item) -> String;

    /// The project the item changes. The runner opens it when the item's turn
    /// comes and skips the item if the check fails. `None`: nothing is opened.
    fn project<'a>(&self, _item: &'a Self::Item) -> Option<&'a Planned> {
        None
    }

    /// Do one item and say what was done. Not interrupted by Stop.
    fn run(&self, item: &Self::Item, project: Option<&mut Project>) -> Result<String, Refusal>;

    /// How many items may run together. Items are started in order.
    fn at_once(&self) -> usize {
        1
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum State {
    Waiting,
    Running,
    Done(String),
    Skipped(String),
    Failed(String),
}

struct Row {
    label: String,
    state: State,
}

#[derive(Default)]
struct Board {
    rows: Vec<Row>,
    /// Projects that were opened to be changed, for the lists to read again.
    changed: Vec<PathBuf>,
}

struct Current {
    title: String,
    board: Arc<Mutex<Board>>,
    stop: Arc<AtomicBool>,
    /// `None` once the job has ended.
    worker: Option<Background<()>>,
    /// Why the job ended without finishing its work.
    broken: Option<String>,
    /// What came of saving the result text.
    note: Option<Result<String, String>>,
}

impl Current {
    fn poll(&mut self) {
        if let Some(answer) = self.worker.as_ref().and_then(Background::poll) {
            self.worker = None;
            self.broken = answer.err().map(|failed| failed.message("The job stopped unexpectedly."));
        }
    }

    fn counts(board: &Board) -> [usize; 4] {
        let mut n = [0; 4];
        for row in &board.rows {
            let at = match row.state {
                State::Done(_) => 0,
                State::Skipped(_) => 1,
                State::Failed(_) => 2,
                State::Waiting | State::Running => 3,
            };
            n[at] += 1;
        }
        n
    }

    fn line(row: &Row, ended: bool) -> String {
        let label = &row.label;
        match &row.state {
            State::Waiting if ended => format!("{label} · Not done"),
            State::Waiting => format!("{label} · Waiting"),
            State::Running if ended => format!("{label} · Failed · The job stopped unexpectedly."),
            State::Running => format!("{label} · Running"),
            State::Done(what) => format!("{label} · {what}"),
            State::Skipped(why) => format!("{label} · Skipped · {why}"),
            State::Failed(why) => format!("{label} · Failed · {why}"),
        }
    }

    /// The result list as text: the job, its counts and one line per item.
    fn text(&self) -> String {
        let board = lock(&self.board);
        let [done, skipped, failed, left] = Self::counts(&board);
        let mut text = format!("{}: {done} done, {skipped} skipped, {failed} failed, {left} not done\n", self.title);
        if let Some(why) = &self.broken {
            text.push_str(why);
            text.push('\n');
        }
        for row in &board.rows {
            text.push_str(&Self::line(row, self.worker.is_none()));
            text.push('\n');
        }
        text
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// The one job, kept with the program's egui context so that every window sees it.
#[derive(Clone, Default)]
struct Slot(Arc<Mutex<Option<Current>>>);

impl Slot {
    fn of(ctx: &egui::Context) -> Self {
        ctx.data_mut(|d| d.get_temp_mut_or_default::<Slot>(egui::Id::unique("job-runner")).clone())
    }
}

/// Why a new job cannot start now. Ask before giving up what the job is made from.
pub(super) fn refusal(ctx: &egui::Context) -> Option<String> {
    let slot = Slot::of(ctx);
    let mut current = lock(&slot.0);
    let job = current.as_mut()?;
    job.poll();
    let title = &job.title;
    Some(if job.worker.is_some() {
        format!("“{title}” is still running. Wait for it to finish, or stop it, before starting another job.")
    } else {
        format!("Close the finished “{title}” window before starting another job.")
    })
}

/// Start a job over `items`, in this order. Refused while another job is
/// running or its results are still open.
pub(super) fn start<W: Work>(ctx: &egui::Context, title: &str, items: Vec<W::Item>, work: W) -> Result<(), String> {
    if let Some(why) = refusal(ctx) {
        return Err(why);
    }
    if items.is_empty() {
        return Err("There is nothing to do.".into());
    }
    let rows = items.iter().map(|item| Row { label: work.label(item), state: State::Waiting }).collect();
    let board = Arc::new(Mutex::new(Board { rows, changed: Vec::new() }));
    let stop = Arc::new(AtomicBool::new(false));
    let worker = {
        let (board, stop, ctx) = (board.clone(), stop.clone(), ctx.clone());
        Background::spawn(&ctx.clone(), "lt-job", move || drain(&work, &items, &board, &stop, &ctx))
    };
    let job = Current { title: title.to_owned(), board, stop, worker: Some(worker), broken: None, note: None };
    *lock(&Slot::of(ctx).0) = Some(job);
    ctx.request_repaint();
    Ok(())
}

fn drain<W: Work>(work: &W, items: &[W::Item], board: &Mutex<Board>, stop: &AtomicBool, ctx: &egui::Context) {
    let next = AtomicUsize::new(0);
    let take = || {
        while !stop.load(Ordering::Acquire) {
            let i = next.fetch_add(1, Ordering::Relaxed);
            let Some(item) = items.get(i) else { break };
            lock(board).rows[i].state = State::Running;
            ctx.request_repaint();
            let state = match catch_unwind(AssertUnwindSafe(|| turn(work, item))) {
                Ok(Ok(what)) => State::Done(what),
                Ok(Err(Refusal::Skipped(why))) => State::Skipped(why),
                Ok(Err(Refusal::Failed(why))) => State::Failed(why),
                Err(_) => State::Failed("The work stopped unexpectedly.".into()),
            };
            let mut board = lock(board);
            // A project that was not opened was not touched; any other may have been written.
            if let Some(planned) = work.project(item)
                && planned.opened.load(Ordering::Acquire)
            {
                board.changed.push(planned.path.clone());
            }
            board.rows[i].state = state;
            drop(board);
            ctx.request_repaint();
        }
    };
    std::thread::scope(|scope| {
        for _ in 1..work.at_once().min(items.len()) {
            // This thread takes work too, so a thread that cannot start only slows the job.
            if std::thread::Builder::new().name("lt-job".into()).spawn_scoped(scope, take).is_err() {
                break;
            }
        }
        take();
    });
}

/// One item: the fresh check of its project, then the action.
fn turn<W: Work>(work: &W, item: &W::Item) -> Result<String, Refusal> {
    match work.project(item) {
        Some(planned) => {
            let mut project = planned.open()?;
            match work.run(item, Some(&mut project)) {
                Ok(what) => Ok(with_notices(what, &project)),
                Err(Refusal::Skipped(why)) => Err(Refusal::Skipped(with_notices(why, &project))),
                Err(Refusal::Failed(why)) => Err(Refusal::Failed(with_notices(why, &project))),
            }
        }
        None => work.run(item, None),
    }
}

/// Save the result text, never inside a project folder.
fn save_text(path: &Path, text: &str) -> Result<String, String> {
    let parent = path.parent().ok_or("Choose a file name.")?;
    let parent = parent.canonicalize().map_err(|e| format!("Choose an existing folder. {e}"))?;
    if parent.ancestors().any(|d| d.extension().is_some_and(|x| x.eq_ignore_ascii_case("ltproj"))) {
        return Err("Choose a folder outside project directories.".into());
    }
    le_core::project::fsio::atomic_write(path, text.as_bytes()).map_err(|e| format!("The results were not saved. {e}"))?;
    Ok(format!("Saved to {}", path.display()))
}
