use super::*;
use crate::app::start::Choice;
use crate::services::converting::{NEED_NATIVE, fake::WinOlsFake};
use crate::services::extensions::{Guarded, tests::TestAccount};
use egui_kittest::{Harness, kittest::Queryable};
use le_core::project::Project;
use std::fs;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const TICK: &str = "I have the right to use and send these files";

struct World {
    dir: tempfile::TempDir,
    fake: Arc<WinOlsFake>,
    state: Arc<Mutex<ProviderState>>,
    h: Harness<'static, EditorWindow>,
}

/// An editor with a signed-in stand-in service, and a folder of made-up files.
fn world(files: &[(&str, &str)]) -> World {
    let dir = tempfile::tempdir().unwrap();
    let (fake, services) = WinOlsFake::new(&[256]).shared();
    fs::create_dir_all(dir.path().join("projects")).unwrap();
    for (name, tag) in files {
        let path = dir.path().join("Jobs").join(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, fake.file(tag)).unwrap();
    }
    let mut app = crate::tests::app(&egui::Context::default());
    app.settings.projects_root = Some(dir.path().join("projects"));
    let state = Arc::new(Mutex::new(ProviderState::Ready));
    app.application.attach(Guarded::new(Box::new(TestAccount { state: state.clone(), services })), &app.ctx);
    let h = crate::test_harness()
        .with_size([900., 700.])
        .with_context_setup(crate::theme::apply)
        .build_ui_state(|ui, a: &mut EditorWindow| a.drive_incoming(ui.ctx()), app);
    World { dir, fake, state, h }
}

impl World {
    fn jobs(&self) -> PathBuf {
        self.dir.path().join("Jobs")
    }

    fn projects(&self) -> Vec<String> {
        le_core::index::find_projects(&self.dir.path().join("projects"))
    }

    fn step_until(&mut self, what: &str, done: impl Fn(&Harness<'static, EditorWindow>) -> bool) {
        let start = Instant::now();
        loop {
            self.h.run_steps(2);
            if done(&self.h) {
                return;
            }
            assert!(start.elapsed() < Duration::from_secs(30), "never happened: {what}");
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    /// Drop the folder and wait for the question about it.
    fn drop_folder(&mut self) {
        let jobs = self.jobs();
        self.h.state_mut().drop_file(jobs);
        self.step_until("the question", |h| h.state().tools.ols_confirm.as_ref().is_some_and(|ask| !ask.reading()));
        // Let the screen settle at its new size before anything is clicked.
        self.h.run_steps(4);
    }

    fn click(&mut self, label: &str) {
        self.h.get_by_label(label).click();
        self.h.run_steps(3);
    }

    /// Wait for the run to end. Its window stays, with the results.
    fn finish(&mut self) {
        self.step_until("the run", |h| h.state().tools.ols_import.as_ref().is_some_and(|job| !job.running()));
        self.h.run_steps(3);
    }

    fn shows(&self, text: &str) -> bool {
        self.h.query_all_by_label_contains(text).next().is_some()
    }
}

fn problem(app: &EditorWindow) -> Option<String> {
    app.browser.as_ref().and_then(|b| b.problem.clone()).or_else(|| app.project_problem.clone())
}

#[test]
fn nothing_is_sent_before_the_tick_and_start() {
    let mut w = world(&[("a.ols", "a"), ("VW/b.ols", "b")]);
    w.drop_folder();
    assert_eq!(w.fake.count(), 0);
    w.click("Start");
    assert_eq!(w.fake.count(), 0);
    w.click(TICK);
    assert_eq!(w.fake.count(), 0);
    assert!(w.h.state().tools.ols_import.is_none() && w.projects().is_empty());
    w.click("Cancel");
    assert!(w.h.state().tools.ols_confirm.is_none() && w.h.state().tools.ols_import.is_none());
    assert_eq!(w.fake.count(), 0);
    assert_eq!(fs::read_dir(w.dir.path().join("projects")).unwrap().count(), 0, "not even the folder for the run");
}

#[test]
fn a_folder_is_mirrored_and_a_second_run_sends_only_what_did_not_import() {
    let mut w = world(&[("a.ols", "a"), ("VW/Golf/b.ols", "b"), ("VW/bad.ols", "bad")]);
    *w.fake.refuse.lock().unwrap() = Some(b"bad");
    w.drop_folder();
    w.click(TICK);
    w.click("Start");
    w.finish();
    assert_eq!(w.fake.count(), 3);
    assert_eq!(w.projects(), ["Jobs/VW/Golf/b.ltproj", "Jobs/a.ltproj"]);
    let saved = Project::open_read_only(&w.dir.path().join("projects/Jobs/a.ltproj")).unwrap();
    let sent = le_core::project::fsio::sha256_hex(&w.fake.file("a"));
    assert_eq!(saved.manifest().properties.get("importSha256"), Some(&sent));
    drop(saved);

    *w.fake.refuse.lock().unwrap() = None;
    w.drop_folder();
    w.h.get_by_label_contains("1 file will be sent");
    w.h.get_by_label("Skipped: 2 already imported.");
    w.click("I have the right to use and send this file");
    w.click("Start");
    w.finish();
    assert_eq!(w.fake.count(), 4);
    assert_eq!(w.fake.sent.lock().unwrap()[3], w.fake.file("bad"));
    assert_eq!(w.projects(), ["Jobs (2)/VW/bad.ltproj", "Jobs/VW/Golf/b.ltproj", "Jobs/a.ltproj"]);
}

#[test]
fn a_service_that_goes_away_stops_the_run_and_the_rest_can_be_sent_later() {
    let names: Vec<String> = (0..6).map(|n| format!("{n}.ols")).collect();
    let files: Vec<_> = names.iter().map(|n| (n.as_str(), n.as_str())).collect();
    let mut w = world(&files);
    *w.fake.leave_after.lock().unwrap() = Some(1);
    w.drop_folder();
    w.click(TICK);
    w.click("Start");
    w.finish();
    assert!(w.shows("online services became unavailable"));
    // Two files can have been on their way.
    let sent = w.fake.count();
    assert!((1..=2).contains(&sent), "{sent}");
    let saved = w.projects().len();

    *w.fake.leave_after.lock().unwrap() = None;
    w.drop_folder();
    w.click(TICK);
    w.click("Start");
    w.finish();
    assert_eq!(w.fake.count() - sent, 6 - saved);
    assert_eq!(w.projects().len(), 6);
}

#[test]
fn without_the_conversion_nothing_is_read_or_sent_and_the_reason_is_given() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("a.ols"), b"a").unwrap();
    let mut app = crate::tests::app(&egui::Context::default());
    app.settings.projects_root = Some(dir.path().join("projects"));
    app.choose(Choice::ImportOlsFolder);
    assert_eq!(problem(&app).as_deref(), Some(NEED_NATIVE));
    app.project_problem = None;
    app.drop_file(dir.path().to_path_buf());
    assert_eq!(problem(&app).as_deref(), Some(NEED_NATIVE));
    assert!(app.tools.ols_confirm.is_none() && app.tools.ols_import.is_none());
}

#[test]
fn a_signed_out_account_is_told_to_sign_in() {
    let mut w = world(&[("a.ols", "a")]);
    *w.state.lock().unwrap() = ProviderState::NeedsSignIn { message: "Signed out".into() };
    w.h.state_mut().choose(Choice::ImportOlsFolder);
    assert_eq!(problem(w.h.state()).as_deref(), Some(SIGN_IN));
    let jobs = w.jobs();
    w.h.state_mut().drop_file(jobs);
    assert!(w.h.state().tools.ols_confirm.is_none());
    assert_eq!(w.fake.count(), 0);
}

#[test]
fn signing_out_at_the_question_closes_it() {
    let mut w = world(&[("a.ols", "a")]);
    w.drop_folder();
    *w.state.lock().unwrap() = ProviderState::NeedsSignIn { message: "Signed out".into() };
    w.h.run_steps(3);
    assert!(w.h.state().tools.ols_confirm.is_none() && w.h.state().tools.ols_import.is_none());
    assert_eq!(problem(w.h.state()).as_deref(), Some(SIGN_IN));
    assert_eq!(w.fake.count(), 0);
}

#[test]
fn picked_files_are_asked_about_too() {
    let mut w = world(&[("a.ols", "a"), ("b.ols", "b")]);
    let paths = vec![w.jobs().join("a.ols"), w.jobs().join("b.ols")];
    w.h.state_mut().import_ols_projects(paths);
    w.h.run_steps(3);
    w.h.get_by_label_contains("2 files will be sent");
    assert_eq!(w.fake.count(), 0);
    w.click(TICK);
    w.click("Start");
    w.finish();
    assert_eq!(w.fake.count(), 2);
    assert_eq!(w.projects(), ["a.ltproj", "b.ltproj"]);
}

#[test]
fn a_dropped_folder_without_winols_files_says_so() {
    let mut w = world(&[("a.kp", "a")]);
    let jobs = w.jobs();
    w.h.state_mut().drop_file(jobs);
    w.step_until("the answer", |h| h.state().tools.ols_confirm.is_none());
    let text = problem(w.h.state()).unwrap();
    assert!(text.starts_with("No WinOLS .ols files were found in "), "{text}");
}

#[test]
fn retry_sends_only_the_files_that_did_not_import_and_nothing_while_signed_out() {
    // `same.ols` has the content of `a.ols`, so it is skipped and never sent.
    let mut w = world(&[("a.ols", "a"), ("VW/bad.ols", "bad"), ("same.ols", "a")]);
    *w.fake.refuse.lock().unwrap() = Some(b"bad");
    w.drop_folder();
    w.click(TICK);
    w.click("Start");
    w.finish();
    assert_eq!(w.fake.count(), 2);
    assert_eq!(w.projects(), ["Jobs/a.ltproj"]);
    assert!(w.shows("1 imported, 1 skipped, 1 failed"));
    assert!(w.shows("The service refused this file."));
    assert!(!w.h.state().import_busy(), "an ended run blocks nothing");

    // Signed out, the button sends nothing and the window says why.
    *w.state.lock().unwrap() = ProviderState::NeedsSignIn { message: "Signed out".into() };
    w.click("Retry 1 file");
    assert_eq!(w.fake.count(), 2);
    assert!(!w.h.state().tools.ols_import.as_ref().unwrap().running());
    w.h.get_by_label(SIGN_IN);

    *w.state.lock().unwrap() = ProviderState::Ready;
    *w.fake.refuse.lock().unwrap() = None;
    w.click("Retry 1 file");
    w.finish();
    assert_eq!(w.fake.count(), 3);
    assert_eq!(w.fake.sent.lock().unwrap()[2], w.fake.file("bad"));
    // The project joins the others of this run, in the same folder.
    assert_eq!(w.projects(), ["Jobs/VW/bad.ltproj", "Jobs/a.ltproj"]);
    assert!(w.shows("2 imported, 1 skipped"));
    assert!(w.h.query_by_label_contains("Retry").is_none());

    // Closing the results forgets the run.
    w.click("Close");
    assert!(w.h.state().tools.ols_import.is_none());
}

#[test]
fn a_second_import_waits_for_the_one_that_is_running_and_its_window_comes_back() {
    let mut w = world(&[("a.ols", "a")]);
    let (job, release) = OlsImport::held_for_test(["x.ols", "y.ols"]);
    w.h.state_mut().tools.ols_import = Some(job);
    w.h.run_steps(3);
    assert!(!w.h.state().import_busy(), "other work goes on beside the run");
    w.click("Close window");
    assert!(w.h.query_by_label("Stop").is_none());
    w.h.get_by_label("WinOLS import: 0 of 2");

    let jobs = w.jobs();
    w.h.state_mut().drop_file(jobs);
    w.h.run_steps(3);
    assert_eq!(problem(w.h.state()).as_deref(), Some(ONE_AT_A_TIME));
    assert!(w.h.state().tools.ols_confirm.is_none());
    w.h.get_by_label("Stop");
    assert_eq!(w.fake.count(), 0);
    drop(release);
    w.finish();
}
