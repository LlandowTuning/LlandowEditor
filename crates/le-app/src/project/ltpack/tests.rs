use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use eframe::egui;
use le_core::project::Project;
use le_core::project::versions::VersionProps;

use super::*;
use crate::project::zip_open::archive::tests::{entry, zip_bytes};
use crate::services::extensions::tests::TempDir;

fn app(dir: &TempDir) -> EditorWindow {
    let mut a = crate::tests::app(&egui::Context::default());
    a.settings.projects_root = Some(dir.0.join("projects"));
    std::fs::create_dir_all(dir.0.join("projects")).unwrap();
    a
}

/// Every file under `root` but the cache, by its path with `/`.
fn files(root: &Path) -> BTreeMap<String, Vec<u8>> {
    fn walk(from: &Path, at: &str, out: &mut BTreeMap<String, Vec<u8>>) {
        for found in std::fs::read_dir(from).unwrap().flatten() {
            let name = format!("{at}{}", found.file_name().to_string_lossy());
            if found.path().is_dir() {
                if name != ".lteditor" {
                    walk(&found.path(), &format!("{name}/"), out);
                }
            } else {
                out.insert(name, std::fs::read(found.path()).unwrap());
            }
        }
    }
    let mut out = BTreeMap::new();
    walk(root, "", &mut out);
    out
}

/// A project outside the projects folder: the first import, two saved
/// versions, edits not saved as a version, and a linked file.
fn project(dir: &TempDir) -> PathBuf {
    let root = dir.0.join("elsewhere").join("Golf TDI.ltproj");
    std::fs::create_dir_all(root.parent().unwrap()).unwrap();
    let mut p = Project::create(&root, "Golf TDI", vec![5; 4096]).unwrap();
    p.write(0, 16, &[1, 2, 3]).unwrap();
    p.save_version(VersionProps::named("Stage 1")).unwrap();
    p.write(0, 64, &[9; 8]).unwrap();
    p.save_version(VersionProps::named("Stage 2")).unwrap();
    p.write(0, 128, &[7; 4]).unwrap();
    p.flush().unwrap();
    let sheet = dir.0.join("dyno sheet.txt");
    std::fs::write(&sheet, b"211 hp").unwrap();
    p.attach_file(None, &sheet).unwrap();
    p.close();
    root
}

/// Draw the window until the work away from the screen has answered.
fn wait(a: &mut EditorWindow) {
    let ctx = egui::Context::default();
    let until = Instant::now() + Duration::from_secs(60);
    let busy = |a: &EditorWindow| {
        matches!(a.pack.save.as_ref().map(|s| &s.state), Some(SaveState::Reading(_) | SaveState::Writing { .. }))
            || matches!(a.pack.open.as_ref().map(|o| &o.state), Some(OpenState::Working { .. }))
    };
    while busy(a) {
        assert!(Instant::now() < until, "the work did not end");
        ctx.run_ui(egui::RawInput::default(), |ui| a.show_pack(ui.ctx())).textures_delta.clear();
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// Save the project at `source` as `to`, with the form as `choose` leaves it.
fn save(a: &mut EditorWindow, source: &Path, to: &Path, choose: impl FnOnce(&mut Form)) {
    a.save_as_one_file(source.to_owned());
    wait(a);
    let mut save = a.pack.save.take().expect("the form");
    let SaveState::Form(form) = &mut save.state else { panic!("no form: {:?}", a.project_problem) };
    choose(form);
    a.start_pack(save, to.to_owned());
    wait(a);
    match a.pack.save.take().map(|s| s.state) {
        Some(SaveState::Done(written)) => assert_eq!(written.bytes, std::fs::metadata(to).unwrap().len()),
        Some(SaveState::Form(form)) => panic!("not written: {:?}", form.problem),
        _ => panic!("not written"),
    }
}

/// Open `pack` and expect it refused with `why`, nothing imported.
fn refused(a: &mut EditorWindow, dir: &TempDir, pack: PathBuf, why: &str) {
    a.project_problem = None;
    a.drop_file(pack);
    wait(a);
    assert!(a.project.is_none());
    assert!(a.project_problem.as_deref().is_some_and(|p| p.contains(why)), "{:?}", a.project_problem);
    assert_eq!(std::fs::read_dir(dir.0.join("projects")).unwrap().count(), 0, "nothing is left in the projects folder");
}

#[test]
fn a_saved_pack_opens_as_the_same_project_byte_for_byte() {
    let dir = TempDir::new("pack-round-trip");
    let mut a = app(&dir);
    let source = project(&dir);
    let before = files(&source);
    let out = dir.0.join("out");
    std::fs::create_dir_all(&out).unwrap();
    let pack = out.join("Golf TDI.ltpack");
    save(&mut a, &source, &pack, |_| {});
    assert_eq!(files(&source), before, "saving changes nothing in the project");
    assert_eq!(files(&out).keys().collect::<Vec<_>>(), ["Golf TDI.ltpack"], "no temporary file is left beside the pack");
    // What the pack holds is the project folder, byte for byte, behind the manifest.
    let unpacked = dir.0.join("unpacked");
    std::fs::create_dir_all(&unpacked).unwrap();
    let names = archive::unpack(&pack, &unpacked, &AtomicBool::new(false)).unwrap();
    assert_eq!(names[0], "ltpack.json");
    assert_eq!(files(&unpacked.join("Golf TDI.ltproj")), before);
    // The way a pack named on the command line takes.
    a.load_project(ProjectTarget::Pack(pack));
    wait(&mut a);
    let opened = a.project.as_ref().unwrap_or_else(|| panic!("not open: {:?}", a.project_problem)).root().to_owned();
    assert_eq!(opened, dir.0.join("projects").join("Golf TDI.ltproj"));
    assert_eq!(a.grid.image.data()[128..132], [7; 4], "the edits not saved as a version came too");
    a.close_project();
    assert_eq!(files(&opened), before);
}

#[test]
fn a_pack_with_one_changed_byte_is_refused_and_nothing_is_imported() {
    let dir = TempDir::new("pack-changed");
    let mut a = app(&dir);
    let source = project(&dir);
    let pack = dir.0.join("Golf TDI.ltpack");
    save(&mut a, &source, &pack, |_| {});
    // One byte of a file changed, in a ZIP that is itself sound: the manifest's SHA-256 catches it.
    let unpacked = dir.0.join("unpacked");
    std::fs::create_dir_all(&unpacked).unwrap();
    let names = archive::unpack(&pack, &unpacked, &AtomicBool::new(false)).unwrap();
    let entries: Vec<_> = names
        .iter()
        .map(|name| {
            let mut data = std::fs::read(name.split('/').fold(unpacked.clone(), |path, part| path.join(part))).unwrap();
            if name.contains("/elements/") && name.ends_with(".bin") {
                data[0] ^= 1;
            }
            entry(name, &data)
        })
        .collect();
    let changed = dir.0.join("changed.ltpack");
    std::fs::write(&changed, zip_bytes(&entries)).unwrap();
    refused(&mut a, &dir, changed, "does not have the SHA-256 the manifest gives");
    assert!(a.project_problem.as_deref().unwrap().contains("elements/"), "the file is named: {:?}", a.project_problem);
    // One byte of the pack itself changed, in the packed manifest: the ZIP's own check catches that first.
    let mut raw = std::fs::read(&pack).unwrap();
    raw[60] ^= 0x10;
    let damaged = dir.0.join("damaged.ltpack");
    std::fs::write(&damaged, raw).unwrap();
    refused(&mut a, &dir, damaged, "damaged");
}

#[test]
fn a_project_open_for_writing_elsewhere_is_refused_before_the_form() {
    let dir = TempDir::new("pack-open-elsewhere");
    let mut a = app(&dir);
    let source = project(&dir);
    // Its newest edits may be in that writer's memory: a pack without them would not say so.
    let elsewhere = Project::open(&source).unwrap();
    a.save_as_one_file(source.clone());
    wait(&mut a);
    assert!(a.pack.save.is_none());
    assert!(a.project_problem.as_deref().is_some_and(|p| p.contains("open in another window")), "{:?}", a.project_problem);
    elsewhere.close();
    // Open in this window, it is saved from here, with the edits just made.
    assert!(a.load_project(ProjectTarget::Open(source.clone())));
    a.project.as_mut().unwrap().write(0, 200, &[3; 2]).unwrap();
    let pack = dir.0.join("Golf TDI.ltpack");
    save(&mut a, &source, &pack, |_| {});
    let unpacked = dir.0.join("unpacked");
    std::fs::create_dir_all(&unpacked).unwrap();
    archive::unpack(&pack, &unpacked, &AtomicBool::new(false)).unwrap();
    let copy = Project::open_read_only(&unpacked.join("Golf TDI.ltproj")).unwrap();
    assert_eq!(copy.working(0).unwrap()[200..202], [3; 2]);
}

#[test]
fn a_pack_of_a_newer_format_is_refused_with_the_reason() {
    let dir = TempDir::new("pack-newer");
    let mut a = app(&dir);
    let manifest = br#"{"format":"ltpack","formatVersion":2,"contents":{"somethingNew":true}}"#;
    let pack = dir.0.join("from the future.ltpack");
    std::fs::write(&pack, zip_bytes(&[entry("ltpack.json", manifest), entry("Car.ltproj/project.json", b"{}")])).unwrap();
    refused(&mut a, &dir, pack, "saved by a newer LlandowEditor (pack format 2; this version reads up to 1)");
}

#[test]
fn what_the_form_leaves_out_is_not_in_the_pack_and_the_project_still_opens() {
    let dir = TempDir::new("pack-left-out");
    let mut a = app(&dir);
    let source = project(&dir);
    let before = files(&source);
    let pack = dir.0.join("Golf TDI.ltpack");
    save(&mut a, &source, &pack, |form| {
        form.linked_files = false;
        // Every box unticked: only what may be left out is.
        form.ticked.fill(false);
    });
    assert_eq!(files(&source), before, "the project itself keeps everything");
    a.drop_file(pack);
    wait(&mut a);
    let Some(OpenState::Imported { project: imported, note }) = a.pack.open.take().map(|o| o.state) else {
        panic!("{:?}", a.project_problem)
    };
    assert_eq!(note, "The sender left out 1 linked file and 1 saved version.");
    assert!(!files(&imported).keys().any(|name| name.ends_with("dyno sheet.txt")));
    a.open_imported(imported);
    let p = a.project.as_ref().unwrap_or_else(|| panic!("not open: {:?}", a.project_problem));
    assert!(p.attachments().unwrap().is_empty());
    let versions: Vec<&str> = p.versions().versions.iter().map(|v| v.name.as_str()).collect();
    assert_eq!(versions.len(), 2, "{versions:?}");
    assert!(versions.contains(&"Stage 2") && !versions.contains(&"Stage 1"), "{versions:?}");
    assert_eq!(p.verify_versions().unwrap(), 2);
    let working = p.working(0).unwrap();
    assert_eq!((&working[16..19], &working[64..72], &working[128..132]), (&[1, 2, 3][..], &[9; 8][..], &[7; 4][..]));
}
