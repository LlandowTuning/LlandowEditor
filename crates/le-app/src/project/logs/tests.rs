use super::*;
use egui_kittest::{Harness, kittest::Queryable};
use le_core::project::VersionProps;

fn recording(dir: &Path) -> PathBuf {
    let path = dir.join("rolling road.csv");
    std::fs::write(&path, b"Time (sec),Engine speed (rpm),Boost (kPa)\n0.0,750,101\n0.25,1400,114\n0.5,2600,148\n").unwrap();
    path
}

fn review(request: Request) -> Review {
    let Ready::Review(r) = request.prepare().unwrap() else { panic!("expected recording review") };
    r
}

#[test]
fn converted_recording_travels_without_source_and_never_links_a_different_draft() {
    let t = tempfile::tempdir().unwrap();
    let root = t.path().join("Dyno.ltproj");
    let mut p = Project::create(&root, "Dyno", vec![0; 32]).unwrap();
    let original = p.root_version_id().to_owned();
    let stage = p.import_version(&original, 0, vec![9; 32], VersionProps::named("Stage 1")).unwrap();
    let file = recording(t.path());
    let readings = le_analyser::read_default(&file, None).unwrap();
    let unassigned = review(Request::file(&root, None, None, file.clone()));
    assert!(unassigned.accept().is_err());
    let request = Request::file(&root, Some(&stage), None, file.clone());
    let mut w = review(request).accept().unwrap();
    assert!(p.attachments().unwrap().is_empty());
    let expected = w.sha.clone();
    w.sha = "0".repeat(64);
    assert!(w.save(&mut p).is_err());
    assert!(p.attachments().unwrap().is_empty());
    w.sha = expected;
    let a = w.save(&mut p).unwrap();
    assert_eq!(a.file_name, "rolling road.ltlog");
    assert_eq!(a.version_id.as_deref(), Some(stage.as_str()));
    assert_eq!(a.log.as_ref().unwrap().info.channels, 2);
    assert_eq!(a.log.as_ref().unwrap().info.duration_ms, 500);
    assert_eq!(w.save(&mut p).unwrap(), a);
    assert_eq!(le_analyser::read_default(&file, None).unwrap(), readings);
    std::fs::remove_file(file).unwrap();
    let Ready::Open(checked) = Request::existing(&root, &a, false).prepare().unwrap() else { panic!() };
    assert!(checked.label.contains("Stage 1"));
    assert!(!checked.matches_editor(&p, &[9; 32]), "original and stage have different version IDs");
    assert_eq!(le_telemetry::native::load_verified(&checked.path, checked.recording.sha256()).unwrap(), readings);
    let mut edit = review(Request::existing(&root, &a, true));
    edit.target.version = Some(original);
    edit.target.normalize();
    let corrected = edit.accept().unwrap().save(&mut p).unwrap();
    assert_eq!(a.sha256, corrected.sha256);
    assert_eq!(a.attachment_id, corrected.attachment_id);
    assert!(!checked.recording.registered(&p), "a stale verification cannot start the old link");
    assert!(Request::existing(&root, &a, false).prepare().is_err());
    let Ready::Open(checked) = Request::existing(&root, &corrected, false).prepare().unwrap() else { panic!() };
    assert!(checked.recording.registered(&p));
    assert!(checked.matches_editor(&p, &[0; 32]));
    assert!(!checked.matches_editor(&p, &[1; 32]));
    drop(p);
    assert_eq!(Project::open_read_only(&root).unwrap().attachments().unwrap(), [corrected]);
}

#[test]
fn log_retry_refreshes_choices_without_switching_to_a_new_match_or_overwritten_version() {
    let t = tempfile::tempdir().unwrap();
    let root = t.path().join("Retry.ltproj");
    let mut p = Project::create(&root, "Retry", vec![0; 4096]).unwrap();
    let base = p.root_version_id().to_owned();
    p.write(0, 0, &[8]).unwrap();
    let tested = p.save_version(VersionProps::named("Tested")).unwrap();
    let mut r = review(Request::file(&root, Some(&tested), None, recording(t.path())));
    let previous = r.target.confirmed().unwrap();
    let write = r.accept().unwrap();
    assert!(Arc::ptr_eq(&r.change, &write.change));
    let copy = p.import_version(&base, 0, p.working(0).unwrap().to_vec(), VersionProps::named("Also matches")).unwrap();
    let (_, refreshed) = Retry::refresh(&root, &r.project_id, previous.clone(), true).unwrap();
    assert_eq!(refreshed.confirmed().as_ref(), Some(&previous));
    assert!(refreshed.choices.iter().any(|v| v.id == copy));
    assert!(matches!(refreshed.check, Some(binary::Check::Found { count: 2, .. })));
    p.write(0, 0, &[4]).unwrap();
    p.overwrite_working_version().unwrap();
    assert!(write.save(&mut p).is_err());
    for matched in [false, true] {
        let (_, target) = Retry::refresh(&root, &r.project_id, previous.clone(), matched).unwrap();
        r.target = target;
        assert!(r.target.version.is_none() && r.target.element.is_none());
        assert!(r.accept().is_err(), "a changed binary requires a fresh choice");
    }
    assert!(matches!(r.target.check, Some(binary::Check::Found { count: 1, .. })));
    r.target.version = Some(tested);
    r.target.normalize();
    assert!(r.accept().is_err(), "the previous file match still constrains the selection");
    r.target.version = Some(copy.clone());
    r.target.normalize();
    let retry = r.accept().unwrap();
    assert!(Arc::ptr_eq(&retry.change, &write.change));
    assert_eq!(retry.save(&mut p).unwrap().version_id, Some(copy));
}

#[test]
fn log_retry_refuses_an_unavailable_project_until_refresh_succeeds() {
    let t = tempfile::tempdir().unwrap();
    let root = t.path().join("First.ltproj");
    let other = t.path().join("Other.ltproj");
    let _p = Project::create(&root, "First", vec![0; 32]).unwrap();
    let _other = Project::create(&other, "Other", vec![0; 32]).unwrap();
    let mut r = review(Request::file(&root, None, None, recording(t.path())));
    let selected = r.target.confirmed().unwrap();
    let Err(reason) = Retry::refresh(&other, &r.project_id, selected.clone(), false) else { panic!("accepted a different project") };
    r.retry = Retry::Unavailable(reason);
    assert!(r.accept().is_err());
    assert_eq!(r.target.confirmed().as_ref(), Some(&selected));
    let (_, target) = Retry::refresh(&root, &r.project_id, selected, false).unwrap();
    r.target = target;
    r.retry = Retry::Ready;
    assert!(r.accept().is_ok());
}

#[test]
fn assignment_requires_explicit_acceptance_and_supports_open_only() {
    let t = tempfile::tempdir().unwrap();
    let root = t.path().join("Test.ltproj");
    let p = Project::create(&root, "Test", vec![2; 32]).unwrap();
    let file = recording(t.path());
    let r = review(Request::file(&root, None, None, file));
    let mut h = Harness::builder().with_size([860., 670.]).with_context_setup(crate::theme::apply).build_ui_state(
        |ui, (r, choice): &mut (Review, Option<&'static str>)| {
            if let Some(answer) = r.draw(ui.ctx()) {
                *choice = Some(match answer {
                    ui::Decision::Save => "save",
                    ui::Decision::JustOpen => "open",
                    ui::Decision::Cancel => "cancel",
                });
            }
        },
        (r, None),
    );
    h.run();
    h.get_by_label("Which saved binary was tested?");
    h.get_by_label("Add to project");
    assert_eq!(h.state().1, None);
    h.get_by_label("Open only").click();
    h.run();
    assert_eq!(h.state().1, Some("open"));
    assert!(p.attachments().unwrap().is_empty());
    h.get_by_label("Add to project").click();
    h.run();
    assert_eq!(h.state().1, Some("save"));
    assert!(p.attachments().unwrap().is_empty());
}

#[test]
fn legacy_link_can_be_converted_once_and_preserves_its_source() {
    let t = tempfile::tempdir().unwrap();
    let root = t.path().join("Legacy.ltproj");
    let mut p = Project::create(&root, "Test", vec![1; 32]).unwrap();
    let file = recording(t.path());
    let v = p.root_version_id().to_string();
    let legacy = p.attach_file(Some(&v), &file).unwrap();
    let w = review(Request::existing(&root, &legacy, true)).accept().unwrap();
    let native = w.save(&mut p).unwrap();
    assert_eq!(p.attachments().unwrap(), [legacy.clone(), native.clone()]);
    assert_eq!(std::fs::read(p.attachment_path(&legacy).unwrap()).unwrap(), std::fs::read(file).unwrap());
    assert_eq!(le_telemetry::native::decode(&p.read_log(&native).unwrap()).unwrap().channels.len(), 2);
    let bad = t.path().join("bad.ltlog");
    std::fs::write(&bad, b"incomplete").unwrap();
    assert!(Request::file(&root, None, None, bad).prepare().is_err());
    assert_eq!(p.attachments().unwrap().len(), 2);
}
