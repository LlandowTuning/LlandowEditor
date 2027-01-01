//! Every test works in a folder of its own under the temp folder.
use super::super::runner::{self, tests::finished_text};
use super::jobs::{Job, Listed, Progress, Row, Updating, What, plan};
use crate::services::extensions::tests::TempDir;
use eframe::egui;
use egui_kittest::{Harness, kittest::Queryable};
use le_core::index::keys;
use le_core::project::{Project, SUMMARY, VERSIONS};
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

const VIN: &str = "TEST0000000000001";

/// A project of one car, with a version list as an older build saved it.
fn older(dir: &TempDir, name: &str, make: Option<&str>) -> PathBuf {
    let root = dir.0.join(format!("{name}.ltproj"));
    let mut p = Project::create(&root, name, vec![7; 64]).unwrap();
    p.set_property(keys::VIN, VIN).unwrap();
    if let Some(make) = make {
        p.set_property(keys::MAKE, make).unwrap();
    }
    drop(p);
    let path = root.join(VERSIONS);
    let mut raw: serde_json::Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    raw["schemaVersion"] = 1.into();
    fs::write(&path, serde_json::to_vec_pretty(&raw).unwrap()).unwrap();
    root
}

fn listed(roots: &[&Path]) -> Vec<Listed> {
    roots.iter().map(|root| Listed { path: root.to_path_buf(), name: root.file_stem().unwrap().to_string_lossy().into_owned() }).collect()
}

/// Every folder and file under `dir`, the files with their bytes.
fn on_disk(dir: &Path) -> BTreeMap<PathBuf, Option<Vec<u8>>> {
    let mut found = BTreeMap::new();
    let mut folders = vec![dir.to_path_buf()];
    while let Some(folder) = folders.pop() {
        for entry in fs::read_dir(&folder).unwrap().flatten() {
            let path = entry.path();
            if path.is_dir() {
                found.insert(path.clone(), None);
                folders.push(path);
            } else {
                found.insert(path.clone(), Some(fs::read(&path).unwrap()));
            }
        }
    }
    found
}

/// The format number of the version list.
fn number(root: &Path) -> u64 {
    serde_json::from_slice::<serde_json::Value>(&fs::read(root.join(VERSIONS)).unwrap()).unwrap()["schemaVersion"].as_u64().unwrap()
}

fn make(root: &Path) -> Option<String> {
    Project::open_read_only(root).unwrap().manifest().properties.get(keys::MAKE).cloned()
}

/// What the preview says a job will do to the project of `row`, or why it is skipped.
fn said(row: &Row, job: Job) -> Vec<&What> {
    row.lines.iter().filter(|line| line.job == job).map(|line| &line.what).collect()
}

/// Run the reviewed rows as Start does, and give the result text.
fn run(rows: Vec<Row>) -> String {
    let ctx = egui::Context::default();
    runner::start(&ctx, "Update projects", rows.into_iter().filter_map(Row::into_item).collect(), Updating).unwrap();
    finished_text(&ctx)
}

#[test]
fn the_preview_changes_nothing_and_start_does_what_it_showed() {
    let dir = TempDir::new("update-window");
    let (a, b) = (older(&dir, "a", Some("Audi")), older(&dir, "b", None));
    fs::remove_file(b.join(SUMMARY)).unwrap();
    let mut h = Harness::builder().with_size([900., 900.]).with_context_setup(crate::theme::apply).build_ui(|ui| {
        super::show(ui.ctx());
        runner::show(ui.ctx());
    });
    super::open(&h.ctx, "2 projects from the list".into(), listed(&[&a, &b]));
    h.run_steps(3);
    // The jobs that change a project's own data are for the user to tick.
    h.get_by_label("Move to the current format").click();
    h.get_by_label("Tidy vehicle fields").click();
    h.run_steps(3);
    let before = on_disk(&dir.0);
    h.get_by_label("Preview").click();
    // The projects are read in the background: draw until the preview is shown.
    let asked = Instant::now();
    while h.query_by_label_contains("with work to do").is_none() {
        assert!(asked.elapsed() < Duration::from_secs(600), "the preview did not come");
        std::thread::sleep(Duration::from_millis(5));
        h.run_steps(2);
    }
    assert_eq!(on_disk(&dir.0), before);
    h.get_by_label("2 of 2 projects with work to do · 0 with a job skipped · 0 with a problem");
    h.get_by_label("List details · There is no readable summary: it will be written.");
    h.get_by_label("Fields · Make: empty → \"Audi\", as in a");
    assert_eq!(h.query_all_by_label_contains("Format · Will be written again: the version list (format 1 to 2).").count(), 2);
    h.get_by_label("Start").click();
    h.run_steps(3);
    let text = finished_text(&h.ctx);
    h.run_steps(3);
    assert!(h.query_by_label("Preview").is_none(), "the window stays open");
    let lines: Vec<&str> = text.lines().collect();
    assert_eq!(lines[0], "Update projects: 2 done, 0 skipped, 0 failed, 0 not done", "{text}");
    assert!(lines[1].starts_with("a · Check: nothing wrong found · Format: moved, the old files are in backups/format-"), "{text}");
    assert!(
        lines[2].starts_with("b · Check: nothing wrong found · List details: refreshed · Format: moved, the old files are in "),
        "{text}"
    );
    assert!(lines[2].ends_with(" · Fields: 1 field tidied"), "{text}");
    assert_eq!(make(&b).as_deref(), Some("Audi"));
    assert!(b.join(SUMMARY).is_file());
    for root in [&a, &b] {
        assert_eq!(number(root), 2);
        // The version list as it was is the one file in the backup folder.
        let backups: Vec<PathBuf> = fs::read_dir(root.join("backups")).unwrap().flatten().map(|entry| entry.path()).collect();
        assert_eq!(backups.len(), 1, "{backups:?}");
        assert_eq!(fs::read(backups[0].join("files").join(VERSIONS)).unwrap(), before[&root.join(VERSIONS)].clone().unwrap());
        assert_eq!(Project::open_read_only(root).unwrap().check_stored(), Vec::<String>::new());
    }
}

#[test]
fn a_project_that_changed_after_the_preview_is_skipped_and_not_updated() {
    let dir = TempDir::new("update-changed");
    let (a, b) = (older(&dir, "a", Some("Audi")), older(&dir, "b", None));
    let rows = plan(listed(&[&a, &b]), Job::ALL, &Progress::default()).unwrap();
    assert!(matches!(said(&rows[0], Job::Format)[..], [What::Will(_)]));
    // Someone edits the first project between the preview and Start.
    Project::open(&a).unwrap().set_property(keys::MAKE, "Seat").unwrap();
    // Skipped without being opened for writing: nothing in its folder changes, a stray temp file included.
    fs::write(a.join("versions").join("left.tmp"), b"x").unwrap();
    let edited = on_disk(&a);
    let text = run(rows);
    assert_eq!(on_disk(&a), edited);
    let lines: Vec<&str> = text.lines().collect();
    assert_eq!(lines[0], "Update projects: 1 done, 1 skipped, 0 failed, 0 not done", "{text}");
    assert_eq!(lines[1], "a · Skipped · The project changed after the job was planned.");
    assert_eq!((number(&a), a.join("backups").exists()), (1, false));
    assert!(lines[2].starts_with("b · Check: nothing wrong found · Format: moved, "), "{text}");
    // The make that the preview would have copied is no longer the make of the other project.
    assert!(
        lines[2].ends_with(" · Fields: 0 fields tidied, 1 left as found because the project the value came from has changed"),
        "{text}"
    );
    assert_eq!(make(&b), None);
}

#[test]
fn a_project_that_is_open_is_left_as_it_is() {
    let dir = TempDir::new("update-open");
    let (a, b) = (older(&dir, "a", None), older(&dir, "b", None));
    // Open at the preview: the jobs that only read still run, the format move is not planned.
    let _held = Project::open(&a).unwrap();
    let rows = plan(listed(&[&a, &b]), Job::ALL, &Progress::default()).unwrap();
    assert_eq!(said(&rows[0], Job::Format), [&What::Skip("The project is open, in this editor or another one.".into())]);
    assert!(matches!(said(&rows[1], Job::Format)[..], [What::Will(_)]));
    // Opened after the preview: skipped when its turn comes.
    let _also = Project::open(&b).unwrap();
    assert_eq!(
        run(rows),
        "Update projects: 1 done, 1 skipped, 0 failed, 0 not done\n\
         a · Check: nothing wrong found · Format: not done. The project is open, in this editor or another one.\n\
         b · Skipped · The project is open, in this editor or another one.\n"
    );
    // With no other job ticked, both are listed as skipped, and neither is opened.
    let format_only = plan(listed(&[&a, &b]), &[Job::Format], &Progress::default()).unwrap();
    assert_eq!(
        run(format_only),
        "Update projects: 0 done, 2 skipped, 0 failed, 0 not done\n\
         a · Skipped · The project is open, in this editor or another one.\n\
         b · Skipped · The project is open, in this editor or another one.\n"
    );
    for root in [&a, &b] {
        assert_eq!((number(root), root.join("backups").exists()), (1, false));
    }
}
