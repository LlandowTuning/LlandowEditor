//! Reading a folder writes nothing, a run only reads the chosen folder, and a
//! project that cannot be finished is removed again.
use super::super::runner::{Refusal, tests::finished_text};
use super::*;
use egui_kittest::{Harness, kittest::Queryable};
use le_core::index::keys;
use le_core::project::Project;
use std::fs;
use std::path::Path;
use std::time::{Duration, Instant, SystemTime};

/// An image of `len` bytes that depends on `seed`, with `changed` bytes altered.
fn image(seed: u8, len: usize, changed: usize) -> Vec<u8> {
    let mut bytes: Vec<u8> = (0..len).map(|i| (i as u8).wrapping_mul(31).wrapping_add(seed).rotate_left((i / 251) as u32 % 8)).collect();
    for byte in bytes.iter_mut().skip(len / 3).take(changed) {
        *byte = !*byte;
    }
    bytes
}

fn write(folder: &Path, name: &str, bytes: &[u8]) {
    let path = folder.join(name);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, bytes).unwrap();
}

/// Everything under `folder`: each path with its bytes and when it was last changed.
fn snapshot(folder: &Path) -> Vec<(PathBuf, Vec<u8>, SystemTime)> {
    let mut found = Vec::new();
    let mut folders = vec![folder.to_path_buf()];
    while let Some(dir) = folders.pop() {
        for entry in fs::read_dir(&dir).unwrap() {
            let path = entry.unwrap().path();
            let meta = fs::metadata(&path).unwrap();
            let bytes = if meta.is_dir() { Vec::new() } else { fs::read(&path).unwrap() };
            if meta.is_dir() {
                folders.push(path.clone());
            }
            found.push((path, bytes, meta.modified().unwrap()));
        }
    }
    found.sort();
    found
}

/// Read and sort `source` as the window does, and plan the projects.
fn planned(source: &Path) -> (Arc<Folder>, Vec<create::Planned>) {
    let (stop, progress) = (AtomicBool::new(false), scan::Progress::default());
    let folder = Arc::new(scan::read(source, &stop, &progress).unwrap());
    let proposal = scan::sort(&folder, true, &stop, &progress).unwrap();
    let plan = create::plan(&folder, &proposal, true);
    (folder, plan)
}

#[test]
fn nothing_is_written_before_start_and_a_run_only_reads_the_chosen_folder() {
    let dir = tempfile::tempdir().unwrap();
    let (source, root) = (dir.path().join("Customer files"), dir.path().join("Projects"));
    fs::create_dir(&root).unwrap();
    write(&source, "AB12CDE/read.bin", &image(1, 8192, 0));
    write(&source, "AB12CDE/stage1.bin", &image(1, 8192, 40));
    write(&source, "golf.ori", &image(2, 8192, 0));
    write(&source, "golf_stage1.bin", &image(2, 8192, 300));
    write(&source, "golf copy.bin", &image(2, 8192, 0));
    write(&source, "notes.txt", b"Stage 1, DPF off");
    write(&source, "old.ols", b"a WinOLS project");
    write(&source, "empty.bin", b"");
    // Not looked into: a hidden folder, and a project.
    write(&source, ".cache/hidden.bin", &image(3, 8192, 0));
    write(&source, "kept.ltproj/elements/image.bin", &image(4, 8192, 0));
    let before = snapshot(&source);

    let (folder, plan) = planned(&source);
    let names: Vec<&str> = folder.files.iter().map(|file| file.name.as_str()).collect();
    assert_eq!(names, ["AB12CDE/read.bin", "AB12CDE/stage1.bin", "golf copy.bin", "golf.ori", "golf_stage1.bin"]);
    assert_eq!(folder.ols, 1);
    assert_eq!(folder.left_out[0], ("empty.bin".to_owned(), "the file is empty".to_owned()));
    assert_eq!(folder.left_out[1].0, "notes.txt");
    assert_eq!(plan.iter().map(create::Planned::label).collect::<Vec<_>>(), ["AB12CDE/read", "golf"]);
    assert_eq!(plan[1].original.as_ref().unwrap().name, "golf.ori");
    assert_eq!(create::destination(&root, &source), root.join("Customer files"));
    // The whole preview is made, and the projects folder is as it was.
    assert_eq!(fs::read_dir(&root).unwrap().count(), 0);
    assert_eq!(snapshot(&source), before);

    // A folder of that name is there already: the run gets one of its own.
    write(&root, "Customer files/mine.txt", b"kept");
    let ctx = egui::Context::default();
    let running = create::start(&ctx, &root, &source, plan.clone()).unwrap();
    let text = finished_text(&ctx);
    assert!(text.contains("AB12CDE/read · Created with 1 version\n"), "{text}");
    assert!(text.contains("golf · Created with 1 version · 1 identical copy left out\n"), "{text}");
    let waiting = Instant::now();
    while !running.made.ended.load(Ordering::Acquire) {
        assert!(waiting.elapsed() < Duration::from_secs(60), "the run did not end");
        std::thread::sleep(Duration::from_millis(2));
    }
    assert_eq!(running.run, root.join("Customer files (2)"));
    assert_eq!(fs::read(root.join("Customer files/mine.txt")).unwrap(), b"kept");
    let made = running.made.projects.lock().unwrap().clone();
    assert_eq!(made, [running.run.join("AB12CDE").join("read.ltproj"), running.run.join("golf.ltproj")]);

    let golf = Project::open(&made[1]).unwrap();
    let versions = golf.versions();
    assert_eq!(versions.versions.iter().map(|v| v.name.as_str()).collect::<Vec<_>>(), ["Original", "golf_stage1"]);
    assert_eq!(*golf.version_bytes(&versions.original_version_id, 0).unwrap(), image(2, 8192, 0));
    assert_eq!(*golf.version_bytes(&versions.versions[1].version_id, 0).unwrap(), image(2, 8192, 300));
    assert!(golf.manifest().properties[keys::IMPORT_SOURCE].ends_with("golf.ori"));
    let read = Project::open(&made[0]).unwrap();
    assert_eq!(read.manifest().properties.get(keys::LICENCE_PLATE).map(String::as_str), Some("AB12CDE"));
    drop((golf, read));

    // The same name again never goes into the project that is there.
    let first = snapshot(&made[1]);
    let (again, _) = create::create(&running.run, &plan[1]).unwrap();
    assert_eq!(again, running.run.join("golf (2).ltproj"));
    assert_eq!(snapshot(&made[1]), first);
    // The chosen folder is as it was: nothing moved, changed or deleted.
    assert_eq!(snapshot(&source), before);
}

#[test]
fn a_project_that_cannot_be_finished_leaves_no_folder() {
    let dir = tempfile::tempdir().unwrap();
    let (source, run) = (dir.path().join("in"), dir.path().join("run"));
    fs::create_dir(&run).unwrap();
    write(&source, "car.bin", &image(5, 8192, 0));
    write(&source, "car_stage1.bin", &image(5, 8192, 50));
    write(&source, "car_stage2.bin", &image(5, 8192, 90));
    let (_, plan) = planned(&source);
    let [project] = plan.as_slice() else { panic!("one project: {plan:?}") };
    assert_eq!(project.versions.iter().map(|v| v.name.as_str()).collect::<Vec<_>>(), ["car_stage1.bin", "car_stage2.bin"]);

    // The last file changes after the preview: by then the project holds two images.
    write(&source, "car_stage2.bin", &image(5, 8192, 91));
    let refused = create::create(&run, project).unwrap_err();
    assert_eq!(refused, Refusal::Failed("car_stage2.bin changed after the folder was read.".into()));
    assert_eq!(fs::read_dir(&run).unwrap().count(), 0, "a half-made project was left behind");
    // Nor do the folders that were made to hold it stay; one that was there before does.
    fs::create_dir(run.join("kept")).unwrap();
    let nested = create::Planned { folders: vec!["kept".into(), "vw".into(), "golf".into()], ..project.clone() };
    assert!(matches!(create::create(&run, &nested).unwrap_err(), Refusal::Failed(_)));
    assert_eq!(fs::read_dir(run.join("kept")).unwrap().count(), 0, "empty folders were left behind");
    fs::remove_dir(run.join("kept")).unwrap();

    // A project whose paths Windows programs could not open is skipped before anything is made.
    let deep = create::Planned { folders: vec!["f".repeat(120), "g".repeat(120)], ..project.clone() };
    let skipped = create::create(&run, &deep).unwrap_err();
    assert!(cfg!(not(windows)) || matches!(&skipped, Refusal::Skipped(why) if why.contains("Windows allows 259")), "{skipped:?}");

    // A project whose Original nobody chose is left alone, with a reason.
    let open = create::Planned { original: None, ..project.clone() };
    assert_eq!(create::create(&run, &open).unwrap_err(), Refusal::Skipped("No Original was chosen.".into()));
    assert_eq!(fs::read_dir(&run).unwrap().count(), 0);
}

#[test]
fn the_plan_is_shown_and_a_file_can_be_left_out_and_put_back() {
    let dir = tempfile::tempdir().unwrap();
    let (source, root) = (dir.path().join("in"), dir.path().join("Projects"));
    write(&source, "AB12CDE/read.bin", &image(1, 8192, 0));
    write(&source, "AB12CDE/stage1.bin", &image(1, 8192, 40));
    write(&source, "golf.ori", &image(2, 8192, 0));
    write(&source, "golf_stage1.bin", &image(2, 8192, 300));
    write(&source, "notes.txt", b"Stage 1, DPF off");
    write(&source, "old.ols", b"a WinOLS project");
    let mut h = Harness::builder().with_size([900., 640.]).with_context_setup(crate::theme::apply).build_ui_state(
        |ui, window: &mut Option<Window>| {
            if let Some(window) = window {
                window.poll();
                window.contents(ui, 360.);
            }
        },
        None,
    );
    *h.state_mut() = Some(Window::open(&h.ctx, root.clone(), source));
    let waiting = Instant::now();
    while !matches!(h.state().as_ref().unwrap().stage, Stage::Ready(_)) {
        assert!(waiting.elapsed() < Duration::from_secs(120), "the folder was not read");
        std::thread::sleep(Duration::from_millis(5));
        h.step();
    }
    h.run_steps(3);
    h.get_by_label("2 projects from 4 files");
    h.get_by_label_contains("1 WinOLS file is ignored here.");
    h.get_by_label("Not taken for binaries (1)");
    h.get_by_label_contains("golf.ori   its name says original");
    h.get_by_label("Start: create 2 projects");

    // The fourth file in the list is golf_stage1.bin.
    h.get_all_by_label("Change").nth(3).unwrap().click();
    h.run_steps(3);
    h.get_by_label("Leave out").click();
    h.run_steps(3);
    h.get_by_label("Left out by you (1)");
    h.get_by_label("2 projects from 3 files");
    h.get_by_label("Put back").click();
    h.run_steps(3);
    assert!(h.query_by_label("Left out by you (1)").is_none());
    h.get_by_label("Start: create 3 projects");
    // All of this was a preview: the projects folder was not even made.
    assert!(!root.exists());
}
