use super::*;
use egui_kittest::{Harness, kittest::Queryable};
use std::time::{Duration, Instant};

fn jobs<const N: usize>(names: [&str; N]) -> Vec<Job> {
    names.iter().map(|name| Job::in_root(name.into(), Path::new("projects"))).collect()
}

fn queue(
    jobs: Vec<Job>,
    import: impl Fn(&Job, &Arc<AtomicBool>, &dyn Fn(&str)) -> Result<Imported, String> + Send + Sync + 'static,
) -> OlsImport {
    OlsImport::spawn(jobs, vec![], None, WORKERS, Rights::for_test(), &egui::Context::default(), import).unwrap()
}

/// Follow the run to its end: `Ok(true)` when every file was imported.
fn drain(queue: &mut OlsImport) -> Result<bool, String> {
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        queue.pump();
        if let Some(ended) = queue.take_ended() {
            return ended.map(|()| true);
        }
        assert!(Instant::now() < deadline);
        std::thread::sleep(Duration::from_millis(1));
    }
}

#[test]
fn all_files_must_be_saved_for_success() {
    let mut queue = queue(jobs(["First.ols", "Second.ols"]), |job, _, _| Ok(job.path.with_extension("ltproj").into()));
    assert_eq!(drain(&mut queue), Ok(true));
    assert_eq!(queue.saved(), ["First.ltproj", "Second.ltproj"].map(PathBuf::from));
}

#[test]
fn imports_continue_after_a_failure_and_report_saved_projects_in_order() {
    let mut queue = queue(jobs(["First.ols", "Broken.ols", "Third.OLS"]), |job, _, phase| {
        phase("Checking versions and maps…");
        if job.name == "Broken.ols" {
            return Err("Invalid archive".into());
        }
        Ok(job.path.with_extension("ltproj").into())
    });
    let result = drain(&mut queue);
    assert_eq!(queue.saved(), ["First.ltproj", "Third.ltproj"].map(PathBuf::from));
    assert_eq!(result.unwrap_err(), "2 of 3 projects imported. Broken.ols — Invalid archive");
}

#[test]
fn five_workers_refill_free_slots_and_interruption_keeps_finished_files() {
    use std::sync::Mutex;
    let (started, seen) = channel();
    let paths = (0..8).map(|i| Job::in_root(format!("{i}.ols").into(), Path::new("projects"))).collect();
    let (finish, resume): (Vec<_>, Vec<_>) = (0..8)
        .map(|_| {
            let (tx, rx) = channel();
            (tx, Mutex::new(rx))
        })
        .unzip();
    let mut queue = queue(paths, move |job, stop, _| {
        let path = &job.path;
        let index = path.file_stem().unwrap().to_str().unwrap().parse::<usize>().unwrap();
        started.send(index).unwrap();
        resume[index].lock().unwrap().recv_timeout(Duration::from_secs(10)).unwrap();
        if stop.load(Ordering::Acquire) {
            return Err("Connection lost".into());
        }
        Ok(path.with_extension("ltproj").into())
    });
    let next = || seen.recv_timeout(Duration::from_secs(5)).unwrap();
    let mut first = [next(), next(), next(), next(), next()];
    first.sort();
    assert_eq!(first, [0, 1, 2, 3, 4]);
    assert!(seen.recv_timeout(Duration::from_millis(100)).is_err());
    // The fifth file finishes first. The sixth starts before files 0–3 are released.
    finish[4].send(()).unwrap();
    assert_eq!(next(), 5);
    queue.interrupt();
    for i in [0, 1, 2, 3, 5] {
        finish[i].send(()).unwrap();
    }
    let error = drain(&mut queue).unwrap_err();
    assert_eq!(queue.saved(), [PathBuf::from("4.ltproj")]);
    assert!(error.contains("1 of 8 projects imported"));
    assert!(error.contains("5.ols — Connection lost"));
    assert!(error.contains("Import interrupted"));
    assert!(error.contains("Not imported: 6.ols, 7.ols"));
    assert!(seen.try_recv().is_err());
}

#[test]
fn a_file_imported_without_some_images_says_which_were_left_out() {
    let mut queue = queue(jobs(["Car.ols"]), |job, _, _| {
        Ok(Imported { folder: job.path.with_extension("ltproj"), left_out: vec!["Small (4 bytes, the Original has 8)".into()] })
    });
    let text = drain(&mut queue).unwrap_err();
    assert_eq!(text, "1 of 1 projects imported. Car.ols — imported, left out: Small (4 bytes, the Original has 8)");
    assert_eq!(queue.saved(), [PathBuf::from("Car.ltproj")]);
}

#[test]
fn skipped_files_are_counted_apart_and_listed_with_their_reason() {
    let skipped = vec![("old/Car.ols".into(), "already imported as Car".into())];
    let mut queue = OlsImport::spawn(jobs(["New.ols"]), skipped, None, 2, Rights::for_test(), &egui::Context::default(), |job, _, _| {
        Ok(job.path.with_extension("ltproj").into())
    })
    .unwrap();
    assert_eq!(drain(&mut queue).unwrap_err(), "1 of 1 projects imported. 1 skipped. old/Car.ols — skipped: already imported as Car");
}

#[test]
fn disconnected_worker_reports_unfinished_files_and_completed_results() {
    let mut queue = queue(jobs(["Saved.ols", "Broken.ols", "Pending.ols"]), |_, _, _| Err("never used".into()));
    drain(&mut queue).unwrap_err();
    // Workers that go away without saying that they are done.
    let (tx, events) = channel();
    for file in &mut queue.files {
        file.result = None;
    }
    queue.finished.clear();
    queue.round = Some(Round { stop: Default::default(), events });
    tx.send(Event::Finished(1, Err("Invalid archive".into()))).unwrap();
    tx.send(Event::Finished(0, Ok(PathBuf::from("Saved.ltproj").into()))).unwrap();
    tx.send(Event::Stage(2, "Reading file…".into())).unwrap();
    drop(tx);
    let error = drain(&mut queue).unwrap_err();
    assert_eq!(queue.saved(), [PathBuf::from("Saved.ltproj")]);
    assert!(error.contains("1 of 3 projects imported"));
    assert!(error.contains("Broken.ols — Invalid archive"));
    assert!(error.contains("stopped unexpectedly"));
    assert!(error.contains("Not imported: Pending.ols"));
    assert!(!queue.running());
}

#[test]
fn only_progress_and_stop_are_shown_and_stop_ends_the_queue() {
    let (started, seen) = channel();
    let (finish, resume) = channel();
    let resume = std::sync::Mutex::new(resume);
    let job = queue(jobs(["One.ols", "Two.ols"]), move |file, _, stage| {
        stage(if file.name == "One.ols" { "Converting online…" } else { "Checking versions and maps…" });
        started.send(file.name.clone()).unwrap();
        resume.lock().unwrap().recv_timeout(Duration::from_secs(10)).unwrap();
        Err("Stopped".into())
    });
    for _ in 0..2 {
        seen.recv_timeout(Duration::from_secs(5)).unwrap();
    }
    let mut h = Harness::builder().with_size([760., 520.]).with_context_setup(crate::theme::apply).build_ui_state(
        |ui, job: &mut OlsImport| {
            job.pump();
            assert!(matches!(job.show(ui.ctx()), Wish::Nothing));
        },
        job,
    );
    h.run_steps(3);
    h.get_by_label("One.ols");
    h.get_by_label("Two.ols");
    h.get_by_label("Converting online…");
    h.get_by_label("Checking versions and maps…");
    for label in ["Scan", "Continue", "Create", "Close", "I have the right to use this WinOLS file"] {
        assert!(h.query_by_label(label).is_none());
    }
    assert!(h.query_by_label_contains("Retry").is_none());
    let pos = egui::pos2(8., 8.);
    h.event(egui::Event::PointerMoved(pos));
    for pressed in [true, false] {
        h.event(egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE });
        h.run_steps(1);
    }
    assert!(!h.state().stopping());
    h.key_press(egui::Key::Escape);
    h.run_steps(2);
    assert!(!h.state().stopping());
    assert_eq!(h.state().unfinished(), Some(2));
    h.get_by_label("Stop").click();
    h.run_steps(2);
    assert!(h.state().stopping());
    finish.send(()).unwrap();
    finish.send(()).unwrap();
    let error = drain(h.state_mut()).unwrap_err();
    assert!(h.state().saved().is_empty());
    assert!(error.contains("0 of 2 projects imported"));
    assert!(error.contains("One.ols — Stopped"));
    assert!(error.contains("Import cancelled."));
    assert!(error.contains("Two.ols — Stopped"));
    assert!(seen.try_recv().is_err());
    // An ended run is no longer something to ask about when the program closes.
    assert_eq!(h.state().unfinished(), None);
}

#[test]
fn the_saved_result_list_names_every_file_once_with_what_became_of_it() {
    let skipped = vec![("old/Dup.ols".into(), "same content as Car.ols".into())];
    let import = |job: &Job, stop: &Arc<AtomicBool>, _: &dyn Fn(&str)| match job.name.as_str() {
        "Car.ols" => Ok(Imported { folder: PathBuf::from("Car.ltproj"), left_out: vec!["Small (4 bytes)".into(), "=Odd".into()] }),
        // The service goes away at the second file: the third is never sent.
        _ => {
            stop.store(true, Ordering::Release);
            Err(OFFLINE.into())
        }
    };
    let mut queue = OlsImport::spawn(
        jobs(["Car.ols", "Bad \"x\".ols", "Late.ols"]),
        skipped,
        None,
        1,
        Rights::for_test(),
        &egui::Context::default(),
        import,
    )
    .unwrap();
    drain(&mut queue).unwrap_err();
    assert_eq!(
        queue.csv(),
        "\u{feff}\"File\",\"Result\",\"Project or reason\",\"Left out\"\r\n\
         \"Car.ols\",\"Imported\",\"Car.ltproj\",\"Small (4 bytes); =Odd\"\r\n\
         \"Bad \"\"x\"\".ols\",\"Failed\",\"Import interrupted because online services became unavailable.\",\"\"\r\n\
         \"Late.ols\",\"Not imported\",\"Import interrupted because online services became unavailable.\",\"\"\r\n\
         \"old/Dup.ols\",\"Skipped\",\"same content as Car.ols\",\"\"\r\n"
    );
    assert_eq!(queue.summary(), "1 imported, 1 skipped, 1 failed, 1 not imported");
    assert!(queue.text().ends_with("old/Dup.ols\tSkipped\tsame content as Car.ols\t\n"));
}

#[test]
fn a_retry_takes_only_the_files_that_failed() {
    use std::sync::Mutex;
    let asked = Arc::new(Mutex::new(Vec::new()));
    let import = |asked: Arc<Mutex<Vec<String>>>, first: bool| {
        move |job: &Job, stop: &Arc<AtomicBool>, _: &dyn Fn(&str)| {
            asked.lock().unwrap().push(job.name.clone());
            if first && job.name == "Bad.ols" {
                // The run stops here: `Late.ols` never has its turn.
                stop.store(true, Ordering::Release);
                return Err("Refused".into());
            }
            Ok(job.path.with_extension("ltproj").into())
        }
    };
    let skipped = vec![("Seen.ols".into(), "already imported as Seen".into())];
    let ctx = egui::Context::default();
    let mut queue = OlsImport::spawn(
        jobs(["Good.ols", "Bad.ols", "Late.ols"]),
        skipped,
        None,
        1,
        Rights::for_test(),
        &ctx,
        import(asked.clone(), true),
    )
    .unwrap();
    drain(&mut queue).unwrap_err();
    assert_eq!(*asked.lock().unwrap(), ["Good.ols", "Bad.ols"]);
    asked.lock().unwrap().clear();
    let again = queue.to_retry();
    assert_eq!(again, [1]);
    queue.begin(again, &ctx, import(asked.clone(), false)).unwrap();
    assert_eq!(queue.unfinished(), Some(1));
    let text = drain(&mut queue).unwrap_err();
    assert_eq!(text, "2 of 3 projects imported. 1 skipped. Seen.ols — skipped: already imported as Seen\nNot imported: Late.ols");
    // Not the imported file, not the skipped one, and not the one that was never sent.
    assert_eq!(*asked.lock().unwrap(), ["Bad.ols"]);
    assert_eq!(queue.saved(), ["Good.ltproj", "Bad.ltproj"].map(PathBuf::from));
    assert!(queue.to_retry().is_empty());
    assert_eq!(queue.summary(), "2 imported, 1 skipped, 1 not imported");
}
