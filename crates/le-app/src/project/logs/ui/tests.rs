use super::*;
use crate::services::extensions::tests::TempDir;
use egui_kittest::{
    Harness,
    kittest::{NodeT, Queryable},
};
use le_core::project::VersionProps;

struct Fixture {
    dir: TempDir,
    root: PathBuf,
    base: String,
    stage: String,
}

/// A project with its Original and a "Stage 1" version, and no logs.
fn fixture(name: &str) -> (Fixture, Project) {
    let dir = TempDir::new(name);
    let root = dir.0.join("Dyno.ltproj");
    let mut p = Project::create(&root, "Dyno", vec![0; 32]).unwrap();
    let base = p.root_version_id().to_owned();
    let stage = p.import_version(&base, 0, vec![9; 32], VersionProps::named("Stage 1")).unwrap();
    (Fixture { dir, root, base, stage }, p)
}

impl Fixture {
    fn recording(&self, name: &str, speed: u32) -> PathBuf {
        let path = self.dir.0.join(name);
        std::fs::write(&path, format!("Time (sec),Engine speed (rpm)\n0.0,750\n0.25,{speed}\n")).unwrap();
        path
    }

    fn review(&self, version: Option<&str>, name: &str) -> Review {
        let request = Request::file(&self.root, version, None, self.recording(name, 1400));
        let Ready::Review(r) = request.prepare().unwrap() else { panic!("expected recording review") };
        r
    }

    fn attach(&self, p: &mut Project, version: &str, name: &str, speed: u32) -> Attachment {
        let request = Request::file(&self.root, Some(version), None, self.recording(name, speed));
        let Ready::Review(r) = request.prepare().unwrap() else { panic!("expected recording review") };
        r.accept().unwrap().save(p).unwrap()
    }
}

struct List {
    root: PathBuf,
    summary: Summary,
    files: Vec<Attachment>,
    selected: Option<String>,
    writable: bool,
    asked: Option<Request>,
}

fn list_of(f: &Fixture, p: &Project, selected: &str, writable: bool) -> Harness<'static, List> {
    let state = List {
        root: f.root.clone(),
        summary: p.summary(),
        files: p.attachments().unwrap(),
        selected: Some(selected.to_owned()),
        writable,
        asked: None,
    };
    let mut h = crate::test_harness().with_size([700.0, 700.0]).with_context_setup(crate::theme::apply).build_ui_state(
        |ui, s: &mut List| {
            if let Some(r) = list(ui, &s.root, &s.summary, &s.files, s.selected.as_deref(), None, s.writable) {
                s.asked = Some(r);
            }
        },
        state,
    );
    h.run();
    h
}

fn top<S>(h: &Harness<'_, S>, label: &str) -> f32 {
    h.get_by_label(label).rect().top()
}

#[test]
fn a_recording_is_summarised_with_its_channels_length_and_start() {
    let mut info = LogInfo { original_name: "a".into(), format: "CSV".into(), duration_ms: 1500, channels: 1, start_utc_ms: None };
    assert_eq!(describe(&info), "CSV · 1 channel · 1.50 s");
    info.channels = 3;
    info.start_utc_ms = Some(946_684_800_000);
    let text = describe(&info);
    assert!(text.starts_with("CSV · 3 channels · 1.50 s · 2000-01-01"), "{text}");
    assert!(text.ends_with(" UTC"), "{text}");
    // A moment before 1970 rounds towards the past, not towards zero.
    info.start_utc_ms = Some(-1);
    assert!(describe(&info).contains("1969-12-31"), "{}", describe(&info));
}

#[test]
fn a_project_without_logs_explains_how_to_add_one() {
    let (f, p) = fixture("log-list-empty");
    let h = list_of(&f, &p, &f.base, true);
    h.get_by_label("Add a recording and choose the binary you tested.");
    assert!(!h.get_by_label("Add log…").accesskit_node().is_disabled());
    assert!(h.query_by_label_contains("Only ").is_none());
    let h = list_of(&f, &p, &f.base, false);
    assert!(h.get_by_label("Add log…").accesskit_node().is_disabled());
}

#[test]
fn logs_of_the_selected_version_come_first_and_can_be_shown_alone() {
    let (f, mut p) = fixture("log-list-filter");
    f.attach(&mut p, &f.stage, "stage.csv", 2000);
    f.attach(&mut p, &f.base, "older base.csv", 2100);
    f.attach(&mut p, &f.base, "newer base.csv", 2200);
    let mut h = list_of(&f, &p, &f.stage, true);
    assert!(top(&h, "stage.csv") < top(&h, "newer base.csv"), "the selected version leads");
    assert!(top(&h, "newer base.csv") < top(&h, "older base.csv"), "then the newest first");
    h.get_by_label("Only Stage 1").click();
    h.run();
    h.get_by_label("stage.csv");
    assert!(h.query_by_label("newer base.csv").is_none());
    assert!(h.query_by_label("older base.csv").is_none());
    h.get_by_label("Only Stage 1").click();
    h.run();
    h.get_by_label("older base.csv");
}

#[test]
fn filtering_a_version_that_has_no_logs_says_so() {
    let (f, mut p) = fixture("log-list-none");
    f.attach(&mut p, &f.base, "base.csv", 2000);
    let mut h = list_of(&f, &p, &f.stage, true);
    assert!(h.query_by_label("No native logs for this version.").is_none());
    h.get_by_label("Only Stage 1").click();
    h.run();
    h.get_by_label("No native logs for this version.");
    assert!(h.query_by_label("base.csv").is_none());
}

#[test]
fn a_log_whose_version_or_memory_has_gone_is_labelled_as_missing() {
    let (f, mut p) = fixture("log-list-missing");
    f.attach(&mut p, &f.base, "base.csv", 2000);
    let mut h = list_of(&f, &p, &f.base, true);
    h.state_mut().files[0].version_id = Some("gone".into());
    h.state_mut().files[0].log.as_mut().unwrap().element_id = "gone".into();
    h.run();
    h.get_by_label_contains("Missing version · Missing memory · ");
}

#[test]
fn a_log_row_asks_to_analyse_it_or_to_change_its_binary() {
    let (f, mut p) = fixture("log-list-actions");
    let a = f.attach(&mut p, &f.base, "base.csv", 2000);
    let mut h = list_of(&f, &p, &f.base, true);
    h.get_by_label("Analyse").click();
    h.run();
    assert!(matches!(&h.state().asked, Some(Request { input: Input::Analyse(row), .. }) if *row == a));
    h.get_by_label("Change binary…").click();
    h.run();
    assert!(matches!(&h.state().asked, Some(Request { input: Input::Reassign(row), .. }) if *row == a));

    // A read-only project can still be looked at, not changed.
    let mut h = list_of(&f, &p, &f.base, false);
    assert!(h.get_by_label("Change binary…").accesskit_node().is_disabled());
    h.get_by_label("Analyse").click();
    h.run();
    assert!(h.state().asked.is_some());
}

#[test]
fn a_linked_log_file_is_listed_for_conversion() {
    let (f, mut p) = fixture("log-list-linked");
    let linked = p.attach_file(Some(&f.base), &f.recording("linked.csv", 900)).unwrap();
    let mut h = list_of(&f, &p, &f.base, true);
    h.get_by_label(&format!("Linked · {}", linked.file_name));
    h.get_by_label("Add a recording and choose the binary you tested.");
    h.get_by_label("Convert…").click();
    h.run();
    assert!(matches!(&h.state().asked, Some(Request { input: Input::Legacy(row), .. }) if *row == linked));
}

type Asked = Harness<'static, (Review, Option<&'static str>)>;

fn review_dialog(r: Review) -> Asked {
    let mut h = crate::test_harness().with_size([860.0, 700.0]).with_context_setup(crate::theme::apply).build_ui_state(
        |ui, (r, choice): &mut (Review, Option<&'static str>)| {
            if let Some(answer) = r.draw(ui.ctx()) {
                *choice = Some(match answer {
                    Decision::Save => "save",
                    Decision::JustOpen => "open",
                    Decision::Cancel => "cancel",
                });
            }
        },
        (r, None),
    );
    h.run_steps(3);
    h
}

fn disabled(h: &Asked, label: &str) -> bool {
    h.get_by_label(label).accesskit_node().is_disabled()
}

#[test]
fn a_new_recording_cannot_be_added_until_a_saved_version_is_chosen() {
    let (f, _p) = fixture("log-review-choose");
    let mut h = review_dialog(f.review(None, "pull.csv"));
    h.get_by_label("Add recording to project");
    h.get_by_label("pull.csv");
    assert!(disabled(&h, "Add to project"));
    h.state_mut().0.target.version = Some(f.stage.clone());
    h.state_mut().0.target.normalize();
    h.run_steps(3);
    assert!(!disabled(&h, "Add to project"), "the only memory is filled in");
    h.get_by_label("Open in Analyser after saving").click();
    h.run_steps(3);
    assert!(!h.state().0.open);
}

#[test]
fn cancel_and_escape_leave_the_recording_unsaved() {
    let (f, p) = fixture("log-review-cancel");
    let mut h = review_dialog(f.review(Some(&f.base), "pull.csv"));
    h.get_by_label("Cancel").click();
    h.run_steps(3);
    assert_eq!(h.state().1, Some("cancel"));
    h.state_mut().1 = None;
    h.key_press(egui::Key::Escape);
    h.run_steps(3);
    assert_eq!(h.state().1, Some("cancel"));
    assert!(p.attachments().unwrap().is_empty());
}

#[test]
fn changing_a_tested_binary_names_the_previous_one_and_has_no_open_only() {
    let (f, mut p) = fixture("log-review-change");
    let a = f.attach(&mut p, &f.base, "pull.csv", 1400);
    let Ready::Review(r) = Request::existing(&f.root, &a, true).prepare().unwrap() else { panic!() };
    let h = review_dialog(r);
    h.get_by_label("Change tested binary");
    h.get_by_label_contains("Previously linked binary · ");
    assert!(!disabled(&h, "Change association"));
    assert!(h.query_by_label("Open only").is_none());
    assert!(h.query_by_label("Add to project").is_none());
}

#[test]
fn a_failed_refresh_holds_the_save_and_offers_another_try() {
    let (f, _p) = fixture("log-review-unavailable");
    let mut r = f.review(Some(&f.base), "pull.csv");
    r.retry = Retry::Checking(Background::finished(Err("The project is busy.".into())));
    r.warnings = vec!["A channel had no unit.".into()];
    let mut h = review_dialog(r);
    h.get_by_label("The project is busy.");
    h.get_by_label("A channel had no unit.");
    assert!(disabled(&h, "Add to project"));
    h.get_by_label("Refresh versions").click();
    let start = std::time::Instant::now();
    while h.query_by_label("The project is busy.").is_some() || disabled(&h, "Add to project") {
        assert!(start.elapsed().as_secs() < 30, "the refresh never answered");
        h.step();
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    assert!(h.state().0.accept().is_ok());
}

#[test]
fn a_refresh_that_loses_the_tested_binary_asks_for_it_again() {
    let (f, p) = fixture("log-review-changed");
    let mut r = f.review(Some(&f.base), "pull.csv");
    let gone = BinaryTarget::new(&p, None, None);
    r.retry = Retry::Checking(Background::finished(Ok(("Renamed".into(), gone))));
    let h = review_dialog(r);
    h.get_by_label("Renamed");
    h.get_by_label_contains("changed or is no longer available");
    assert!(disabled(&h, "Add to project"));
}

/// The app with the fixture's project open.
fn editor(f: &Fixture) -> EditorWindow {
    let mut app = crate::tests::app(&egui::Context::default());
    assert!(app.load_project(crate::ProjectTarget::Open(f.root.clone())));
    app
}

fn logs_window(app: EditorWindow) -> Harness<'static, EditorWindow> {
    let mut h = crate::test_harness()
        .with_size([900.0, 800.0])
        .with_context_setup(crate::theme::apply)
        .build_ui_state(|ui, app: &mut EditorWindow| app.project_logs_ui(ui.ctx()), app);
    h.run_steps(3);
    h
}

fn press(h: &mut Harness<'static, EditorWindow>, label: &str) {
    h.get_by_label(label).click();
    h.run_steps(3);
}

#[test]
fn a_second_recording_waits_for_the_first_review_to_finish() {
    let (f, p) = fixture("log-panel-busy");
    drop(p);
    let ctx = egui::Context::default();
    for reviewing in [false, true] {
        let mut panel = Panel::default();
        if reviewing {
            panel.review = Some(f.review(Some(&f.base), "one.csv"));
        } else {
            panel.pending = Some(Background::waiting().0);
        }
        panel.start(&ctx, Request::file(&f.root, None, None, f.recording("two.csv", 800)));
        assert_eq!(panel.message.as_deref(), Some("Finish the current recording review first."));
        assert_eq!(panel.pending.is_some(), !reviewing);
    }
}

#[test]
fn an_open_log_list_follows_changes_to_its_own_project_only() {
    let (f, mut p) = fixture("log-panel-refresh");
    let other = Project::create(&f.dir.0.join("Other.ltproj"), "Other", vec![0; 32]).unwrap();
    let mut panel = Panel::default();
    panel.refresh(&p);
    assert!(panel.library.is_none(), "a closed list stays closed");
    panel.load_library(&p);
    f.attach(&mut p, &f.base, "pull.csv", 1400);
    panel.refresh(&other);
    assert!(panel.library.as_ref().unwrap().rows.is_empty());
    panel.refresh(&p);
    assert_eq!(panel.library.as_ref().unwrap().rows.len(), 1);
}

#[test]
fn the_log_list_opens_for_the_project_and_closes_with_it() {
    let (f, p) = fixture("log-library");
    drop(p);
    let mut app = editor(&f);
    app.show_recordings();
    let mut h = logs_window(app);
    h.get_by_label("Data logs");
    press(&mut h, "Close");
    assert!(h.state().logs.library.is_none());
    h.state_mut().show_recordings();
    h.run_steps(3);
    h.state_mut().project = None;
    h.run_steps(3);
    assert!(h.state().logs.library.is_none());
    assert!(h.query_by_label("Data logs").is_none());
}

#[test]
fn a_problem_stays_up_until_it_is_acknowledged() {
    let (f, p) = fixture("log-notice");
    drop(p);
    let mut app = editor(&f);
    app.logs.pending = Some(Background::finished(Err("The recording is empty.".into())));
    let mut h = logs_window(app);
    h.get_by_label("The recording is empty.");
    assert!(h.state().logs.pending.is_none());
    press(&mut h, "OK");
    assert!(h.state().logs.message.is_none());
    assert!(h.query_by_label("The recording is empty.").is_none());
}

#[test]
fn a_recording_still_being_read_can_be_given_up() {
    let (f, p) = fixture("log-reading");
    drop(p);
    let mut app = editor(&f);
    let (job, reply) = Background::waiting();
    app.logs.pending = Some(job);
    let mut h = logs_window(app);
    h.get_by_label("Checking project and recording…");
    press(&mut h, "Cancel");
    assert!(h.state().logs.pending.is_none());
    assert!(h.state().logs.message.is_none());
    drop(reply);
}

#[test]
fn a_recording_reader_that_stops_is_reported() {
    let (f, p) = fixture("log-lost");
    drop(p);
    let mut app = editor(&f);
    let (job, reply) = Background::waiting();
    app.logs.pending = Some(job);
    drop(reply);
    let h = logs_window(app);
    h.get_by_label("Recording worker stopped unexpectedly.");
}

#[test]
fn a_recording_whose_link_changed_while_it_was_read_is_not_opened() {
    let (f, mut p) = fixture("log-stale");
    let mut stale = f.attach(&mut p, &f.base, "pull.csv", 1400);
    stale.sha256 = "0".repeat(64);
    drop(p);
    let mut app = editor(&f);
    let recording = LinkedRecording::new(app.project.as_ref().unwrap(), stale);
    let ready = Ready::Open(Verified { recording, path: f.dir.0.join("pull.ltlog"), label: "pull".into() });
    app.logs.pending = Some(Background::finished(Ok(ready)));
    let h = logs_window(app);
    h.get_by_label_contains("The recording association changed.");
}

#[test]
fn adding_a_recording_saves_it_to_the_open_project_and_says_so() {
    let (f, p) = fixture("log-save-open");
    drop(p);
    let mut app = editor(&f);
    let mut r = f.review(Some(&f.base), "pull.csv");
    r.open = false;
    app.logs.pending = Some(Background::finished(Ok(Ready::Review(r))));
    let mut h = logs_window(app);
    press(&mut h, "Add to project");
    h.get_by_label_contains("pull.ltlog is associated with the tested binary");
    assert!(h.state().logs.review.is_none());
    assert_eq!(h.state().project.as_ref().unwrap().attachments().unwrap().len(), 1);
}

#[test]
fn a_recording_for_a_closed_project_is_saved_directly_or_handed_to_the_workspace() {
    let (f, p) = fixture("log-save-closed");
    drop(p);
    for workspace in [false, true] {
        let mut app = crate::tests::app(&egui::Context::default());
        app.workspace.enabled = workspace;
        let mut r = f.review(Some(&f.base), "pull.csv");
        r.open = false;
        app.logs.review = Some(r);
        let mut h = logs_window(app);
        press(&mut h, "Add to project");
        let saved = Project::open_read_only(&f.root).unwrap().attachments().unwrap().len();
        if workspace {
            assert_eq!(saved, 1, "nothing is written past the workspace's writer");
            assert!(matches!(h.state().asks.as_slice(), [crate::windows::Ask::SaveProjectLog(_)]));
            assert!(h.state().logs.review.is_some(), "the review waits for the answer");
        } else {
            assert_eq!(saved, 1);
            assert!(h.state().logs.review.is_none());
        }
    }
}

#[test]
fn a_refused_save_keeps_the_recording_and_says_why() {
    let (f, p) = fixture("log-save-refused");
    drop(p);
    let mut app = editor(&f);
    let write = f.review(Some(&f.base), "pull.csv").accept().unwrap();
    app.log_saved(&write, Err("The disk is full.".into()));
    let message = app.logs.message.as_deref().unwrap();
    assert!(message.starts_with("Could not save the project log. The disk is full."), "{message}");
}

#[test]
fn a_saved_recording_tells_the_other_windows_about_it() {
    let (f, mut p) = fixture("log-saved-managed");
    let a = f.attach(&mut p, &f.base, "pull.csv", 1400);
    drop(p);
    let mut app = editor(&f);
    app.session.managed = true;
    let mut write = f.review(Some(&f.base), "pull.csv").accept().unwrap();
    write.open = false;
    app.log_saved(&write, Ok(a));
    assert!(app.asks.iter().any(|a| matches!(a, crate::windows::Ask::AttachmentsChanged(root) if *root == f.root)));
}

#[test]
fn a_recording_dropped_on_an_open_project_goes_to_review_for_it() {
    let (f, p) = fixture("log-drop-review");
    drop(p);
    let mut app = editor(&f);
    app.open_recording(f.recording("pull.csv", 1400));
    assert!(app.logs.pending.is_some());
    let h = {
        let mut h = logs_window(app);
        let start = std::time::Instant::now();
        while h.state().logs.pending.is_some() {
            assert!(start.elapsed().as_secs() < 30, "the recording was never read");
            h.step();
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        h
    };
    let review = h.state().logs.review.as_ref().expect("a review");
    assert_eq!(review.target.version.as_deref(), Some(f.base.as_str()));
    assert!(review.target.can_associate());
}
