//! One bounded pool per selection. Workers read the next archive only when free.
//! The run goes on beside the rest of the program, and its files stay with it
//! afterwards, so that the ones that were not imported can be sent again.
use super::{
    NEED_NATIVE, Rights,
    folder::{self, Plan},
    ols,
    ols::{Imported, Job},
};
use eframe::egui;
use le_services::{Services, project_import::Format};
use std::{
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicUsize, Ordering},
        mpsc::{Receiver, TryRecvError, channel},
    },
};

mod results;
#[cfg(test)]
mod tests;
mod window;
pub(crate) use window::Wish;

const WORKERS: usize = 5;
/// A folder can hold hundreds of files: leave the service room for others.
const FOLDER_WORKERS: usize = 2;
const OFFLINE: &str = "Import interrupted because online services became unavailable.";
const CANCELLED: &str = "Import cancelled.";
const BROKEN: &str = "The WinOLS import stopped unexpectedly.";

/// The one test of whether WinOLS projects can be converted now.
pub(crate) fn ols_service(services: Option<Services>) -> Result<Services, &'static str> {
    services.filter(|s| s.supports_native_project(Format::Ols)).ok_or(NEED_NATIVE)
}

enum Event {
    Stage(usize, String),
    Finished(usize, Result<Imported, String>),
    Done,
}

struct File {
    name: String,
    stage: String,
    step: usize,
    result: Option<Result<Imported, String>>,
    /// Why this file was never going to be sent.
    skipped: Option<String>,
    /// A round ended before this file had its turn: why. It is not part of a retry.
    left: Option<&'static str>,
}

impl File {
    fn queued(name: &str) -> Self {
        Self { name: name.to_owned(), stage: String::new(), step: 0, result: None, skipped: None, left: None }
    }
}

/// The workers of one go at the files: the first, or a retry.
struct Round {
    stop: Arc<AtomicBool>,
    events: Receiver<Event>,
}

impl Drop for Round {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
    }
}

pub(crate) struct OlsImport {
    /// The files to send. A skipped file has no job, so it cannot be sent.
    jobs: Arc<Vec<Job>>,
    /// One per job, in job order, followed by the skipped ones.
    files: Vec<File>,
    workers: usize,
    /// The user's tick and Start, given for the files of this run.
    rights: Rights,
    /// `None` when no file is under way: before a retry, and at the end.
    round: Option<Round>,
    stop_reason: Option<&'static str>,
    /// The workers went away without saying that they were done.
    broken: bool,
    /// The files that have a result, in the order they got it.
    finished: Vec<usize>,
    /// Every file, in the order of the result table: what needs a look first.
    listed: Vec<usize>,
    /// Projects made since they were last asked for.
    created: Vec<PathBuf>,
    /// How the last round ended, until it is asked for.
    ended: Option<Result<(), String>>,
    saved: Vec<PathBuf>,
    /// The folder made for a folder run.
    run: Option<PathBuf>,
    /// Whether the window is shown: it can be closed while the run goes on.
    open: bool,
    /// What came of the last thing asked of the window.
    note: Option<String>,
}

impl OlsImport {
    /// Files the user picked, into the projects folder.
    pub(crate) fn start(
        paths: Vec<PathBuf>,
        root: PathBuf,
        rights: Rights,
        services: Services,
        ctx: &egui::Context,
    ) -> Result<Self, String> {
        let jobs = paths.into_iter().map(|path| Job::in_root(path, &root)).collect();
        Self::send(jobs, vec![], None, rights, services, ctx)
    }

    /// What the plan says to send, into a new folder that mirrors the chosen one.
    pub(crate) fn start_folder(plan: Plan, rights: Rights, services: Services, ctx: &egui::Context) -> Result<Self, String> {
        let run = folder::reserve(&plan.root, &plan.folder_name())?;
        let mut jobs = Vec::new();
        let mut skipped = Vec::new();
        for file in plan.files {
            if let Some(skip) = file.skip {
                skipped.push((file.name, skip.reason()));
                continue;
            }
            let place = folder::place(&file.name);
            jobs.push(Job {
                path: file.path,
                name: file.name,
                base: run.clone(),
                folders: place.folders,
                title: place.title,
                sha256: Some(file.sha256),
            });
        }
        let job = Self::send(jobs, skipped, Some(run.clone()), rights, services, ctx);
        if job.is_err() {
            folder::remove_empty(&run);
        }
        job
    }

    fn send(
        jobs: Vec<Job>,
        skipped: Vec<(String, String)>,
        run: Option<PathBuf>,
        rights: Rights,
        services: Services,
        ctx: &egui::Context,
    ) -> Result<Self, String> {
        let service = ols_service(Some(services))?;
        let workers = if run.is_some() { FOLDER_WORKERS } else { WORKERS };
        Self::spawn(jobs, skipped, run, workers, rights, ctx, sender(rights, service))
    }

    fn spawn(
        jobs: Vec<Job>,
        skipped: Vec<(String, String)>,
        run: Option<PathBuf>,
        workers: usize,
        rights: Rights,
        ctx: &egui::Context,
        import: impl Fn(&Job, &Arc<AtomicBool>, &dyn Fn(&str)) -> Result<Imported, String> + Send + Sync + 'static,
    ) -> Result<Self, String> {
        if jobs.is_empty() {
            return Err("Choose a WinOLS project file.".into());
        }
        // Index by selection slot. Completion order and duplicate basenames cannot mix up results.
        let mut files: Vec<_> = jobs.iter().map(|job| File::queued(&job.name)).collect();
        files.extend(skipped.into_iter().map(|(name, why)| File { skipped: Some(why), ..File::queued(&name) }));
        let all = (0..jobs.len()).collect();
        let mut job = Self {
            jobs: Arc::new(jobs),
            files,
            workers,
            rights,
            round: None,
            stop_reason: None,
            broken: false,
            finished: Vec::new(),
            listed: Vec::new(),
            created: Vec::new(),
            ended: None,
            saved: Vec::new(),
            run,
            open: true,
            note: None,
        };
        job.begin(all, ctx, import)?;
        Ok(job)
    }

    /// Start the workers on the files at `todo`, which have no result or lose it.
    fn begin(
        &mut self,
        todo: Vec<usize>,
        ctx: &egui::Context,
        import: impl Fn(&Job, &Arc<AtomicBool>, &dyn Fn(&str)) -> Result<Imported, String> + Send + Sync + 'static,
    ) -> Result<(), String> {
        let (tx, events) = channel();
        let stop = Arc::new(AtomicBool::new(false));
        let (jobs, run, workers, halt, ctx, slots) =
            (self.jobs.clone(), self.run.clone(), self.workers, stop.clone(), ctx.clone(), todo.clone());
        std::thread::Builder::new()
            .name("ols-project-import".into())
            .spawn(move || {
                let send = |event| {
                    let _ = tx.send(event);
                    ctx.request_repaint();
                };
                let next = AtomicUsize::new(0);
                let worker = || {
                    while !halt.load(Ordering::Acquire) {
                        let Some(&i) = slots.get(next.fetch_add(1, Ordering::Relaxed)) else { break };
                        send(Event::Stage(i, "Reading file…".into()));
                        let result = import(&jobs[i], &halt, &|stage| send(Event::Stage(i, stage.into())));
                        send(Event::Finished(i, result));
                    }
                };
                std::thread::scope(|scope| {
                    for i in 1..slots.len().min(workers) {
                        // This thread also takes work. If Windows runs out of threads,
                        // the already started workers can still drain the selection.
                        let thread = std::thread::Builder::new().name(format!("ols-project-import-{i}"));
                        if thread.spawn_scoped(scope, worker).is_err() {
                            break;
                        }
                    }
                    worker();
                });
                // Failed files leave no empty folders in the mirror.
                if let Some(run) = &run {
                    folder::remove_empty(run);
                }
                send(Event::Done);
            })
            .map_err(|e| e.to_string())?;
        for &i in &todo {
            let file = &mut self.files[i];
            (file.result, file.step, file.left) = (None, 0, None);
            file.stage.clear();
        }
        self.finished.retain(|&i| self.files[i].result.is_some());
        self.round = Some(Round { stop, events });
        (self.stop_reason, self.broken, self.ended, self.note) = (None, false, None, None);
        Ok(())
    }

    /// The files of this run that were sent, or were being read to be sent, and failed.
    fn to_retry(&self) -> Vec<usize> {
        (0..self.jobs.len()).filter(|&i| matches!(self.files[i].result, Some(Err(_)))).collect()
    }

    /// Send again what failed, and nothing else: an imported file and one that
    /// never had its turn are left out here, and a skipped one has no job to
    /// send. The user's tick and Start were given for exactly these files.
    pub(crate) fn retry(&mut self, services: Services, ctx: &egui::Context) -> Result<(), String> {
        if self.round.is_some() {
            return Err("The import is still running.".into());
        }
        let service = ols_service(Some(services))?;
        let todo = self.to_retry();
        if todo.is_empty() {
            return Err("No file of this import failed.".into());
        }
        // A run that imported nothing has taken its empty folder away.
        if let Some(run) = &self.run {
            std::fs::create_dir_all(run).map_err(|e| format!("Could not make the folder {}: {e}", run.display()))?;
        }
        self.begin(todo, ctx, sender(self.rights, service))
    }

    /// The folder made for a folder run.
    pub(crate) fn run_folder(&self) -> Option<&Path> {
        self.run.as_deref()
    }

    /// Files are under way or waiting for their turn.
    pub(crate) fn running(&self) -> bool {
        self.round.is_some()
    }

    /// While files are under way: how many of them are not yet imported or failed.
    pub(crate) fn unfinished(&self) -> Option<usize> {
        self.round.as_ref()?;
        Some(self.files[..self.jobs.len()].iter().filter(|file| file.result.is_none() && file.left.is_none()).count())
    }

    /// Stop further work but let the UI drain any results already in flight.
    pub(crate) fn interrupt(&mut self) {
        self.request_stop(OFFLINE);
    }

    /// The user's own Stop.
    pub(crate) fn stop(&mut self) {
        self.request_stop(CANCELLED);
    }

    fn request_stop(&mut self, reason: &'static str) {
        let Some(round) = &self.round else { return };
        self.stop_reason.get_or_insert(reason);
        round.stop.store(true, Ordering::Release);
    }

    fn stopping(&self) -> bool {
        self.round.as_ref().is_some_and(|round| round.stop.load(Ordering::Acquire))
    }

    /// Show the window again after it was closed.
    pub(crate) fn reopen(&mut self) {
        self.open = true;
    }

    /// Say in the window why something asked of it was not done.
    pub(crate) fn tell(&mut self, note: String) {
        self.note = Some(note);
    }

    fn outcome(&mut self, disconnected: bool) -> Result<(), String> {
        let mut details = Vec::new();
        let mut missing = Vec::new();
        let (mut total, mut skipped) = (0, 0);
        self.saved.clear();
        for file in &self.files {
            if let Some(why) = &file.skipped {
                skipped += 1;
                details.push(format!("{} — skipped: {why}", file.name));
                continue;
            }
            total += 1;
            match &file.result {
                Some(Ok(done)) => {
                    self.saved.push(done.folder.clone());
                    if !done.left_out.is_empty() {
                        details.push(format!("{} — imported, left out: {}", file.name, done.left_out.join(", ")));
                    }
                }
                Some(Err(reason)) => details.push(format!("{} — {reason}", file.name)),
                None => missing.push(file.name.as_str()),
            }
        }
        if !disconnected && self.saved.len() == total && details.is_empty() {
            return Ok(());
        }
        if disconnected {
            details.push(BROKEN.into());
        } else if let Some(reason) = self.stop_reason {
            details.push(reason.into());
        }
        if !missing.is_empty() {
            details.push(format!("Not imported: {}", missing.join(", ")));
        }
        let skipped = if skipped > 0 { format!(" {skipped} skipped.") } else { String::new() };
        Err(format!("{} of {total} projects imported.{skipped} {}", self.saved.len(), details.join("\n")))
    }

    /// Every project this run has made, in the order of its files.
    pub(crate) fn saved(&self) -> &[PathBuf] {
        &self.saved
    }

    /// Take in what the workers have sent. Safe to call from anywhere, any number of times.
    pub(crate) fn pump(&mut self) {
        let Some(round) = &self.round else { return };
        let disconnected = loop {
            match round.events.try_recv() {
                Ok(Event::Stage(i, stage)) => {
                    let file = &mut self.files[i];
                    file.stage = stage;
                    file.step += 1;
                }
                Ok(Event::Finished(i, result)) => {
                    if result.as_ref().is_err_and(|e| e == OFFLINE) {
                        self.stop_reason.get_or_insert(OFFLINE);
                        round.stop.store(true, Ordering::Release);
                    }
                    if let Ok(done) = &result {
                        self.created.push(done.folder.clone());
                    }
                    self.files[i].result = Some(result);
                    self.finished.push(i);
                }
                Ok(Event::Done) => break false,
                Err(TryRecvError::Disconnected) => break true,
                Err(TryRecvError::Empty) => return,
            }
        };
        self.round = None;
        self.broken = disconnected;
        self.ended = Some(self.outcome(disconnected));
        // What had no turn stays not imported, with the reason of the round that left it.
        let why = self.why_ended().unwrap_or_default();
        for file in self.files[..self.jobs.len()].iter_mut().filter(|file| file.result.is_none() && file.left.is_none()) {
            (file.left, file.step) = (Some(why), 0);
            file.stage.clear();
        }
        let mut listed: Vec<usize> = (0..self.files.len()).collect();
        // Stable: within each kind the files keep the order of the run.
        listed.sort_by_key(|&i| self.rank(i));
        self.listed = listed;
    }

    /// The projects made since the last call, for the project list to read.
    pub(crate) fn take_created(&mut self) -> Vec<PathBuf> {
        std::mem::take(&mut self.created)
    }

    /// Once for each round that has ended: `Err` holds what did not go well.
    pub(crate) fn take_ended(&mut self) -> Option<Result<(), String>> {
        self.ended.take()
    }

    /// A run of made-up files that stays under way until the sender is used or dropped.
    #[cfg(test)]
    pub(crate) fn held_for_test<const N: usize>(names: [&str; N]) -> (Self, std::sync::mpsc::Sender<()>) {
        use std::time::Duration;
        let (release, wait) = channel();
        let (begun, under_way) = channel();
        let wait = std::sync::Mutex::new(wait);
        let jobs = names.iter().map(|name| Job::in_root(name.into(), Path::new("projects"))).collect();
        let job = Self::spawn(jobs, vec![], None, 1, Rights::for_test(), &egui::Context::default(), move |_, _, _| {
            let _ = begun.send(());
            let _ = wait.lock().unwrap().recv_timeout(Duration::from_secs(20));
            Err("Stopped".into())
        });
        // An editor that is offline stops a run at once: the first file is under way before that.
        under_way.recv_timeout(Duration::from_secs(20)).expect("the first file never started");
        (job.unwrap(), release)
    }
}

/// Send one file with the user's word for it, unless the service has gone.
fn sender(rights: Rights, service: Services) -> impl Fn(&Job, &Arc<AtomicBool>, &dyn Fn(&str)) -> Result<Imported, String> + Send + Sync {
    move |job, stop, progress| {
        // A provider that has gone takes nothing more.
        if ols_service(Some(service.clone())).is_err() {
            stop.store(true, Ordering::Release);
            return Err(OFFLINE.into());
        }
        ols::import_one(job, rights, &service, stop, progress)
    }
}
