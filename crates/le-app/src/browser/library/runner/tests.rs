use super::*;
use crate::services::extensions::tests::TempDir;
use egui_kittest::{Harness, kittest::Queryable};
use le_core::index::keys;
use le_core::project::VersionProps;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::{Duration, Instant};

/// Only stops a hang: a busy disk can take minutes over a handful of projects.
const LONG: Duration = Duration::from_secs(600);

/// A kind of job that exists only here: it marks projects, and obeys its item.
struct Mark {
    started: Sender<String>,
    /// Each `hold` item waits for one message.
    release: Mutex<Receiver<()>>,
    at_once: usize,
}

struct Item {
    name: String,
    planned: Option<Planned>,
}

impl Work for Mark {
    type Item = Item;

    fn label(&self, item: &Item) -> String {
        item.name.clone()
    }

    fn project<'a>(&self, item: &'a Item) -> Option<&'a Planned> {
        item.planned.as_ref()
    }

    fn run(&self, item: &Item, project: Option<&mut Project>) -> Result<String, Refusal> {
        self.started.send(item.name.clone()).unwrap();
        if item.name.starts_with("hold") {
            self.release.lock().unwrap().recv_timeout(LONG).unwrap();
        }
        match item.name.as_str() {
            "bad" => return Err(Refusal::Failed("No luck.".into())),
            "boring" => return Err(Refusal::Skipped("Nothing to do.".into())),
            "panic" => panic!("on purpose"),
            _ => {}
        }
        if let Some(p) = project {
            p.set_property(keys::CLIENT_NAME, "Marked").map_err(|e| e.to_string())?;
        }
        Ok("Marked".into())
    }

    fn at_once(&self) -> usize {
        self.at_once
    }
}

struct Fixture {
    ctx: egui::Context,
    started: Receiver<String>,
    release: Sender<()>,
}

impl Fixture {
    fn new() -> (Self, Mark) {
        let (started, seen) = channel();
        let (release, held) = channel();
        let work = Mark { started, release: Mutex::new(held), at_once: 1 };
        (Self { ctx: egui::Context::default(), started: seen, release }, work)
    }

    fn next(&self) -> String {
        self.started.recv_timeout(LONG).unwrap()
    }

    fn stop(&self) {
        lock(&Slot::of(&self.ctx).0).as_ref().unwrap().stop.store(true, Ordering::Release);
    }

    fn changed(&self) -> Vec<PathBuf> {
        lock(&lock(&Slot::of(&self.ctx).0).as_ref().unwrap().board).changed.clone()
    }

    fn finished_text(&self) -> String {
        finished_text(&self.ctx)
    }
}

/// Wait for the job of `ctx` to end and give its result text.
pub(in super::super) fn finished_text(ctx: &egui::Context) -> String {
    let start = Instant::now();
    loop {
        {
            let slot = Slot::of(ctx);
            let mut current = lock(&slot.0);
            let job = current.as_mut().expect("a job");
            job.poll();
            if job.worker.is_none() {
                return job.text();
            }
        }
        assert!(start.elapsed() < LONG, "the job did not end");
        std::thread::sleep(Duration::from_millis(2));
    }
}

fn files(names: &[&str]) -> Vec<Item> {
    names.iter().map(|name| Item { name: (*name).to_owned(), planned: None }).collect()
}

fn project(dir: &TempDir, name: &str) -> (PathBuf, Item) {
    let path = dir.0.join(format!("{name}.ltproj"));
    let p = Project::create(&path, name, vec![1; 16]).unwrap();
    let planned = Some(Planned::of(&p).unwrap());
    (path, Item { name: name.to_owned(), planned })
}

fn marked(path: &Path) -> bool {
    Project::open_read_only(path).unwrap().manifest().properties.get(keys::CLIENT_NAME).is_some_and(|v| v == "Marked")
}

#[test]
fn items_run_in_order_and_one_that_fails_does_not_stop_the_rest() {
    let (f, work) = Fixture::new();
    start(&f.ctx, "Mark files", files(&["one", "bad", "boring", "panic", "five"]), work).unwrap();
    assert_eq!(
        f.finished_text(),
        "Mark files: 2 done, 1 skipped, 2 failed, 0 not done\n\
         one · Marked\n\
         bad · Failed · No luck.\n\
         boring · Skipped · Nothing to do.\n\
         panic · Failed · The work stopped unexpectedly.\n\
         five · Marked\n"
    );
    assert_eq!(f.started.try_iter().collect::<Vec<_>>(), ["one", "bad", "boring", "panic", "five"]);
}

#[test]
fn stop_leaves_the_current_item_whole_and_starts_no_more() {
    let (f, work) = Fixture::new();
    start(&f.ctx, "Mark files", files(&["hold", "two", "three"]), work).unwrap();
    assert_eq!(f.next(), "hold");
    f.stop();
    f.release.send(()).unwrap();
    assert_eq!(f.finished_text(), "Mark files: 1 done, 0 skipped, 0 failed, 2 not done\nhold · Marked\ntwo · Not done\nthree · Not done\n");
    assert!(f.started.try_recv().is_err());
}

#[test]
fn a_project_is_checked_again_when_its_turn_comes() {
    let dir = TempDir::new("runner-fresh");
    let (f, work) = Fixture::new();
    let (plain, a) = project(&dir, "plain");
    let (renamed, b) = project(&dir, "renamed");
    let (saved, c) = project(&dir, "saved");
    let (locked, d) = project(&dir, "locked");
    let (gone, e) = project(&dir, "gone");
    let (replaced, g) = project(&dir, "replaced");
    let (last, h) = project(&dir, "last");
    let hold = Item { name: "hold".into(), planned: None };
    start(&f.ctx, "Mark projects", vec![hold, a, b, c, d, e, g, h], work).unwrap();
    assert_eq!(f.next(), "hold");
    // All of this happens after the job was planned and started.
    Project::open(&renamed).unwrap().set_property(keys::VIN, "VIN").unwrap();
    {
        let mut p = Project::open(&saved).unwrap();
        let root = p.root_version_id().to_string();
        p.import_version(&root, 0, vec![2; 16], VersionProps::named("Later")).unwrap();
    }
    let held = Project::open(&locked).unwrap();
    std::fs::rename(&gone, dir.0.join("moved.ltproj")).unwrap();
    std::fs::rename(&replaced, dir.0.join("old.ltproj")).unwrap();
    drop(Project::create(&replaced, "replaced", vec![1; 16]).unwrap());
    f.release.send(()).unwrap();
    assert_eq!(
        f.finished_text(),
        "Mark projects: 3 done, 5 skipped, 0 failed, 0 not done\n\
         hold · Marked\n\
         plain · Marked\n\
         renamed · Skipped · The project changed after the job was planned.\n\
         saved · Skipped · The project changed after the job was planned.\n\
         locked · Skipped · The project is open, in this editor or another one.\n\
         gone · Skipped · The project is no longer there.\n\
         replaced · Skipped · Another project is now in this folder.\n\
         last · Marked\n"
    );
    drop(held);
    assert!(marked(&plain) && marked(&last));
    assert!(!marked(&renamed) && !marked(&saved) && !marked(&locked) && !marked(&replaced));
    assert!(!gone.exists(), "a missing project is not made again");
    assert_eq!(f.changed(), [plain, last]);
}

#[test]
fn a_second_job_is_refused_by_name_until_the_first_is_closed() {
    let (f, work) = Fixture::new();
    assert_eq!(refusal(&f.ctx), None);
    start(&f.ctx, "Mark files", files(&["hold"]), work).unwrap();
    assert_eq!(f.next(), "hold");
    let (_, other) = Fixture::new();
    let why = start(&f.ctx, "Other", files(&["x"]), other).unwrap_err();
    assert_eq!(why, "“Mark files” is still running. Wait for it to finish, or stop it, before starting another job.");
    f.release.send(()).unwrap();
    f.finished_text();
    let (_, other) = Fixture::new();
    let why = start(&f.ctx, "Other", files(&["x"]), other).unwrap_err();
    assert_eq!(why, "Close the finished “Mark files” window before starting another job.");
}

#[test]
fn a_job_with_no_items_is_not_started() {
    let (f, work) = Fixture::new();
    assert_eq!(start(&f.ctx, "Mark files", Vec::new(), work), Err("There is nothing to do.".into()));
    assert_eq!(refusal(&f.ctx), None);
}

#[test]
fn a_job_may_run_two_items_at_once() {
    let (f, mut work) = Fixture::new();
    work.at_once = 2;
    start(&f.ctx, "Mark files", files(&["hold 1", "hold 2", "three"]), work).unwrap();
    let mut first = [f.next(), f.next()];
    first.sort();
    assert_eq!(first, ["hold 1", "hold 2"]);
    assert!(f.started.recv_timeout(Duration::from_millis(100)).is_err(), "no third worker");
    f.release.send(()).unwrap();
    assert_eq!(f.next(), "three");
    f.release.send(()).unwrap();
    assert!(f.finished_text().starts_with("Mark files: 3 done"));
}

#[test]
fn the_window_shows_progress_stops_copies_and_closes() {
    let (f, work) = Fixture::new();
    let mut h = Harness::builder().with_size([760., 520.]).with_context_setup(crate::theme::apply).build_ui(|ui| {
        show(ui.ctx());
    });
    start(&h.ctx, "Mark files", files(&["hold", "two"]), work).unwrap();
    assert_eq!(f.next(), "hold");
    h.run_steps(3);
    h.get_by_label("0 of 2");
    h.get_by_label("Now · hold");
    h.get_by_label("two · Waiting");
    assert!(h.query_by_label("Close").is_none());
    h.get_by_label("Stop").click();
    h.run_steps(2);
    h.get_by_label("Stopping after the current item · hold");
    f.release.send(()).unwrap();
    finished_text(&h.ctx);
    h.run_steps(3);
    h.get_by_label("1 of 2");
    h.get_by_label("1 done, 0 skipped, 0 failed, 1 not done");
    h.get_by_label("two · Not done");
    h.get_by_label("Save results…");
    h.get_by_label("Copy results").click();
    h.step();
    let copied = h.output().platform_output.commands.iter().find_map(|c| match c {
        egui::OutputCommand::CopyText(text) => Some(text.clone()),
        _ => None,
    });
    assert_eq!(copied.as_deref(), Some("Mark files: 1 done, 0 skipped, 0 failed, 1 not done\nhold · Marked\ntwo · Not done\n"));
    h.get_by_label("Close").click();
    h.run_steps(3);
    assert!(h.query_by_label("two · Not done").is_none());
    assert_eq!(refusal(&h.ctx), None);
}

#[test]
fn the_results_are_saved_as_text_but_not_into_a_project() {
    let dir = TempDir::new("runner-save");
    let file = dir.0.join("Results.txt");
    assert!(save_text(&file, "a · b\n").unwrap().starts_with("Saved to "));
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "a · b\n");
    let inside = dir.0.join("x.ltproj");
    std::fs::create_dir(&inside).unwrap();
    assert_eq!(save_text(&inside.join("Results.txt"), "a"), Err("Choose a folder outside project directories.".into()));
    assert!(!inside.join("Results.txt").exists());
}
