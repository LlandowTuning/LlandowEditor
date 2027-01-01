use super::*;

#[test]
fn part_numbers_read_from_the_file_are_used_even_when_unmatched() {
    // As the development service answered for a Volvo ME7.0 file on 2026-12-10.
    let raw = json!({ "status": "unknown", "evidence": [
            { "kind": "BoschSoftware", "value": "1037359462", "offset": 98332, "length": 10 },
            { "kind": "BoschHardware", "value": "0261204559", "offset": 98322, "length": 10 } ] });
    let o = Outcome::Unknown { raw };
    assert_eq!(
        fields(&o),
        vec![(keys::ECU_MAKER, "Bosch".into()), (keys::ECU_SOFTWARE, "1037359462".into()), (keys::ECU_HARDWARE, "0261204559".into())]
    );
    assert_eq!(describe(&o), "ECU not matched to a known type; read from the file: Bosch · 1037359462 · 0261204559");
    assert!(fields(&Outcome::Unknown { raw: json!({ "status": "unknown" }) }).is_empty());
}

#[test]
fn version_identity_json_is_checked_and_a_newer_one_is_not_written_over() {
    let (dir, mut p) = temp_project(vec![0x33; 128]);
    let root = p.root_version_id().to_string();
    let v = p.import_version(&root, 0, vec![0x44; 128], le_core::project::VersionProps::named("v2")).unwrap();
    let file = p.root().join(VERSION_IDENTITY);
    let o = matched("0281011111", None);
    // A file this build wrote has the version and reads back.
    apply_version(&mut p, &v, &o).unwrap();
    assert_eq!(serde_json::from_slice::<Value>(&std::fs::read(&file).unwrap()).unwrap()["schemaVersion"], SCHEMA_VERSION);
    assert!(version_identity(&p, &v).is_some());
    // From a newer build: not read, not written over.
    let newer = br#"{"schemaVersion": 99, "versions": {"x": {}}}"#;
    std::fs::write(&file, newer).unwrap();
    assert!(version_identity(&p, &v).is_none());
    let e = apply_version(&mut p, &v, &o).unwrap_err();
    assert!(e.contains("version-identity.json") && e.contains("newer LlandowEditor (schema 99;"), "{e}");
    assert_eq!(std::fs::read(&file).unwrap(), newer);
    // Missing or zero version, or no `versions` object: invalid, and not replaced either.
    for text in [r#"{"versions": {}}"#, r#"{"schemaVersion": 0, "versions": {}}"#, r#"{"schemaVersion": 1}"#, "not json"] {
        std::fs::write(&file, text).unwrap();
        assert!(version_identity(&p, &v).is_none(), "{text}");
        assert!(apply_version(&mut p, &v, &o).is_err(), "{text}");
        assert_eq!(std::fs::read(&file).unwrap(), text.as_bytes(), "{text}");
    }
    // A missing file starts empty.
    std::fs::remove_file(&file).unwrap();
    apply_version(&mut p, &v, &o).unwrap();
    drop(p);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn evidence_is_checked_at_the_same_place_in_another_file() {
    let raw = json!({ "evidence": [
            { "kind": "BoschSoftware", "value": "1037359462", "offset": 4, "length": 10 },
            { "kind": "BoschHardware", "value": "0261204559", "offset": 20, "length": 10 },
            { "kind": "BoschHardware", "value": "0261204559", "offset": 60, "length": 10 },
            { "kind": "NoOffset", "value": "x" } ] });
    let mut file = vec![0u8; 40];
    file[4..14].copy_from_slice(b"1037359462");
    file[20..30].copy_from_slice(b"0261209999");
    let lines = evidence_in(&raw, &file);
    assert_eq!(lines.len(), 3);
    assert_eq!(lines[0], ("Bosch software 1037359462 at 0x4: the same in this file".to_string(), true));
    assert_eq!(lines[1], ("Bosch hardware 0261204559 at 0x14: this file has \"0261209999\"".to_string(), false));
    assert!(!lines[2].1 && lines[2].0.ends_with("outside this file"));
    assert!(evidence_in(&json!({}), &file).is_empty());
}

fn temp_project(bytes: Vec<u8>) -> (std::path::PathBuf, Project) {
    let n = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
    let dir = std::env::temp_dir().join(format!("lt-ident-test-{}-{n}", std::process::id()));
    let p = Project::create(&dir.join("P.ltproj"), "P", bytes).unwrap();
    (dir, p)
}

fn matched(hardware: &str, processor: Option<&str>) -> Outcome {
    let raw =
        json!({ "status": "matched", "identity": { "maker": "Bosch", "family": "EDC16", "hardware": hardware, "processor": processor } });
    Outcome::from_saved(&raw).unwrap()
}

#[test]
fn a_processor_fills_the_cpu_profile_but_never_over_the_users() {
    let (dir, mut p) = temp_project(vec![0; 64]);
    apply(&mut p, &matched("0281011234", Some("TC1796"))).unwrap();
    let cpu = p.manifest().cpu_profile.clone().expect("profile filled");
    assert_eq!(
        (cpu.name.as_str(), cpu.byte_order, cpu.pointer_width, cpu.source),
        ("TC1796", ByteOrder::Little, 32, ProfileSource::Identification)
    );
    assert_eq!(p.manifest().properties[keys::PROCESSOR], "TC1796", "shown in the project properties");
    assert!(describe_cpu(&cpu).contains("TriCore") && describe_cpu(&cpu).contains("Intel"));

    // A name this build does not know: shown, but no byte order assumed.
    assert!(!fill_cpu_profile(&mut p, &matched("0281011234", Some("Z80"))).unwrap());
    assert_eq!(p.manifest().cpu_profile.as_ref().map(|c| c.name.as_str()), Some("TC1796"));

    let user = CpuProfile {
        extra: Default::default(),
        name: "MPC5554".into(),
        pointer_width: 32,
        byte_order: ByteOrder::Big,
        source: ProfileSource::User,
    };
    p.set_cpu_profile(Some(user.clone())).unwrap();
    assert!(!fill_cpu_profile(&mut p, &matched("0281011234", Some("TC1796"))).unwrap());
    assert_eq!(p.manifest().cpu_profile, Some(user));
    drop(p);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn the_profile_sets_the_default_byte_order_until_the_user_picks_one() {
    let (dir, mut p) = temp_project(vec![0; 64]);
    let mut d = ByteOrderDefault::default();
    let mut view = DataView::default();
    assert!(!d.opened(&p, &mut view), "no profile, no change");
    assert!(view.hilo());
    fill_cpu_profile(&mut p, &matched("x", Some("TC1766"))).unwrap();
    assert!(d.profile_changed(&p, &mut view));
    assert!(!view.hilo(), "TriCore is Intel order");

    // Opened again with no saved view: the profile applies at once.
    let mut fresh = DataView { mode: le_core::DataMode::U16HiLo, ..DataView::default() };
    let mut d = ByteOrderDefault::default();
    assert!(d.opened(&p, &mut fresh));
    assert_eq!(fresh.mode, le_core::DataMode::U16LoHi);

    // The user swaps the order: identification no longer touches it.
    fresh.mode = le_core::DataMode::U16HiLo;
    d.observe(&fresh);
    assert!(!d.profile_changed(&p, &mut fresh));
    assert_eq!(fresh.mode, le_core::DataMode::U16HiLo);

    // A saved view is the user's choice.
    p.set_view_settings(le_core::project::ViewSettings::default()).unwrap();
    let mut d = ByteOrderDefault::default();
    let mut v = DataView::default();
    assert!(!d.opened(&p, &mut v));
    assert!(v.hilo());
    drop(p);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn an_imported_version_is_queued_and_its_answer_kept_with_it() {
    let mut bytes = vec![0x11; 256];
    let (dir, mut p) = temp_project(bytes.clone());
    let mut q = Queue::in_memory();
    assert_eq!(queue_project(&mut q, &p), Added::New);
    assert_eq!(queue_project(&mut q, &p), Added::Duplicate);
    assert_eq!(Status::of(&p, &q, false), Status::Pending);
    assert_eq!(Status::of(&p, &q, true), Status::Pending, "not tried yet");
    assert_eq!(Status::of(&p, &q, false).label(), "ECU identification pending");

    // The queue reads the bytes back from the project folder.
    match load(&q.entries()[0]) {
        Load::Bytes(b) => assert_eq!(b, bytes),
        _ => panic!("expected the first import's bytes"),
    }

    apply(&mut p, &matched("0281011111", Some("TC1796"))).unwrap();
    assert_eq!(Status::of(&p, &Queue::in_memory(), true), Status::Matched);
    assert_eq!(queue_project(&mut Queue::in_memory(), &p), Added::Refused, "identified projects are not queued");

    bytes[10] = 0x22;
    let root = p.root_version_id().to_string();
    let v = p.import_version(&root, 0, bytes.clone(), le_core::project::VersionProps::named("other ecu")).unwrap();
    assert_eq!(queue_version(&mut q, &p, &v), Added::New);
    let entry = q.entries().iter().find(|e| e.targets.contains(&Target::Version { version_id: v.clone() })).unwrap();
    match load(entry) {
        Load::Bytes(b) => assert_eq!(b, bytes),
        _ => panic!("expected the version's bytes"),
    }

    let mismatch = apply_version(&mut p, &v, &matched("0281099999", Some("TC1796"))).unwrap();
    assert!(
        mismatch.as_deref().is_some_and(|m| m.starts_with("this version looks like a different ECU") && m.contains("0281099999")),
        "{mismatch:?}"
    );
    let saved = version_identity(&p, &v).unwrap();
    assert_eq!(saved.different_ecu, mismatch);
    assert!(matches!(saved.outcome, Outcome::Matched { .. }));

    // The same ECU with a more specific model is not a mismatch.
    let same = Outcome::from_saved(
        &json!({ "status": "matched", "identity": { "maker": "Bosch", "model": "EDC16C39", "hardware": "0281011111" } }),
    )
    .unwrap();
    assert_eq!(different_ecu(&matched("0281011111", None), &same), None);
    drop(p);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn deliver_saves_to_the_open_project_and_reports_a_different_ecu() {
    let (dir, mut p) = temp_project(vec![0x33; 128]);
    apply(&mut p, &matched("0281011111", None)).unwrap();
    let root = p.root_version_id().to_string();
    let v = p.import_version(&root, 0, vec![0x44; 128], le_core::project::VersionProps::named("v2")).unwrap();
    let mut q = Queue::in_memory();
    queue_version(&mut q, &p, &v);
    let finished = Finished { entry: q.entries()[0].clone(), result: Ok(matched("0281022222", Some("SH7058"))) };
    let d = deliver(Some(&mut p), &finished);
    assert!(d.note.as_deref().is_some_and(|n| n.contains("different ECU")), "{:?}", d.note);
    assert!(!d.cpu_changed, "a version's processor does not change the project's profile");
    assert!(version_identity(&p, &v).unwrap().different_ecu.is_some());
    drop(p);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn workspace_delivers_once_and_refreshes_both_parked_version_windows() {
    use crate::workspace::OpenEditor;
    let (dir, mut p) = temp_project(vec![0; 4096]);
    let folder = p.root().to_owned();
    let root = p.root_version_id().to_owned();
    let tune = p.import_version(&root, 0, vec![2; 4096], le_core::project::VersionProps::named("Tune")).unwrap();
    p.activate_draft(&tune).unwrap();
    p.write(0, 12, &[3]).unwrap();
    p.flush().unwrap();

    let ctx = egui::Context::default();
    let mut workspace = crate::tests::app(&ctx);
    let application = workspace.application.clone();
    let mut first = crate::tests::app(&ctx);
    let mut second = crate::tests::app(&ctx);
    first.session.document = Some(OpenEditor { id: 1, root: folder.clone(), version_id: root, writable: true, ..Default::default() });
    second.session.document =
        Some(OpenEditor { id: 2, root: folder.clone(), version_id: tune.clone(), writable: true, ..Default::default() });
    let fake = le_services::testing::FakeServices::new();
    fake.identifications.lock().unwrap().push(matched("0281022222", Some("TC1766")));
    let (fake, services) = fake.shared();
    let r = runner(services, &ctx);
    let finished = {
        let mut queue = application.queue_mut();
        assert_eq!(queue_project(&mut queue, &p), Added::New);
        queue.pump(true, Some(&r));
        queue.wait_for_running(std::time::Duration::from_secs(60)).pop().unwrap()
    };
    let mut projects = std::collections::HashMap::from([(folder.clone(), p)]);
    application.deliver_identification(&mut [&mut workspace, &mut first, &mut second], &mut projects, finished);
    assert_eq!(fake.count("identify"), 1);
    assert!(application.queue().entries().is_empty());
    assert!(workspace.identity.note.is_none());
    assert!(first.identity.note.is_some());
    assert_eq!(first.identity.note, second.identity.note);
    assert!(!first.grid.view.hilo() && !second.grid.view.hilo());
    let p = &projects[&folder];
    assert_eq!(Status::of(p, &application.queue(), true), Status::Matched);
    assert_eq!(p.versions().working_base_version_id, tune);
    assert_eq!(p.working(0).unwrap()[12], 3);
    drop(projects);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn queued_version_retries_after_a_locked_writer_releases_without_resending() {
    let (dir, mut p) = temp_project(vec![0x11; 256]);
    let folder = p.root().to_owned();
    let v = p.import_version(&p.root_version_id().to_owned(), 0, vec![0x22; 256], le_core::project::VersionProps::named("v2")).unwrap();
    let path = dir.join("pending.json");
    let mut q = Queue::load(Some(path.clone()));
    let (fake, services) = le_services::testing::FakeServices::new().shared();
    let r = runner(services, &egui::Context::default());
    assert_eq!(queue_version(&mut q, &p, &v), Added::New);
    q.pump(true, Some(&r));
    let finished = q.wait_for_running(std::time::Duration::from_secs(60)).pop().unwrap();
    let deferred = deliver(None, &finished);
    assert!(deferred.retry.is_some());
    deferred.acknowledge(&mut q, finished);
    assert_eq!(Queue::load(Some(path.clone())).entries().len(), 1);
    assert!(version_identity(&p, &v).is_none());
    drop(p);
    q.retry_now();
    let retry = q.pump(false, None).pop().unwrap();
    let delivered = deliver(None, &retry);
    assert!(delivered.retry.is_none(), "{delivered:?}");
    delivered.acknowledge(&mut q, retry);
    assert_eq!(fake.count("identify "), 1);
    assert!(Queue::load(Some(path)).entries().is_empty());
    let p = Project::open(&folder).unwrap();
    assert!(version_identity(&p, &v).is_some());
    drop(p);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn a_stale_answer_does_not_change_a_replacement_project_at_the_same_path() {
    let (dir, p) = temp_project(vec![0x11; 64]);
    let mut q = Queue::in_memory();
    assert_eq!(queue_project(&mut q, &p), Added::New);
    let mut entry = q.entries()[0].clone();
    let (replacement_dir, replacement) = temp_project(vec![0x11; 64]);
    entry.project_root = replacement.root().to_owned();
    let folder = entry.project_root.clone();
    drop(replacement);
    let finished = Finished { entry, result: Ok(matched("0281022222", Some("SH7058"))) };
    let delivered = deliver(None, &finished);
    assert!(delivered.retry.is_none(), "another project is a permanent mismatch");
    let replacement = Project::open(&folder).unwrap();
    assert!(replacement.identity().is_none());
    assert!(replacement.manifest().cpu_profile.is_none());
    drop(replacement);
    drop(p);
    let _ = std::fs::remove_dir_all(dir);
    let _ = std::fs::remove_dir_all(replacement_dir);
}

#[test]
fn delivery_checks_target_element_hash_and_length_and_uses_first_import() {
    let (dir, mut p) = temp_project(vec![0x11; 64]);
    let v = p.import_version(&p.root_version_id().to_owned(), 0, vec![0x22; 64], le_core::project::VersionProps::named("v2")).unwrap();
    let mut q = Queue::in_memory();
    queue_project(&mut q, &p);
    queue_version(&mut q, &p, &v);
    let mut stale = q.entries()[1].clone();
    stale.element_id = "other".to_owned();
    let mut wrong_size = q.entries()[0].clone();
    wrong_size.length += 1;
    let mut wrong_hash = q.entries()[1].clone();
    wrong_hash.sha256 = q.entries()[0].sha256.clone();
    let mut wrong_version = q.entries()[1].clone();
    wrong_version.targets = vec![Target::Version { version_id: "removed-version".into() }];
    for entry in [stale, wrong_size, wrong_hash, wrong_version] {
        let finished = Finished { entry, result: Ok(matched("0281022222", None)) };
        let dropped = deliver(Some(&mut p), &finished);
        assert!(dropped.retry.is_none());
        assert!(dropped.note.unwrap().contains("changed"));
        assert!(version_identity(&p, &v).is_none());
        assert!(p.identity().is_none());
    }
    p.set_original(&v).unwrap();
    let finished = Finished { entry: q.entries()[0].clone(), result: Ok(matched("0281022222", None)) };
    deliver(Some(&mut p), &finished);
    assert!(p.identity().is_some());
    drop(p);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn adopted_answer_lives_beyond_the_dialog_and_writer_and_is_saved_once() {
    let (dir, p) = temp_project(vec![0x11; 64]);
    let folder = p.root().to_owned();
    let mut q = Queue::load(Some(dir.join("pending.json")));
    let (running, tx) = Running::pending();
    assert_eq!(adopt(&mut q, &p, running), Added::New);
    assert_eq!(Status::waiting(&p, &q, true), Some(Status::Sending));
    drop(p);
    tx.send(matched("0281022222", Some("SH7058"))).unwrap();
    let finished = q.pump(false, None).pop().unwrap();
    let delivered = deliver(None, &finished);
    assert!(delivered.retry.is_none(), "{delivered:?}");
    delivered.acknowledge(&mut q, finished);
    assert!(q.entries().is_empty());
    let p = Project::open(&folder).unwrap();
    assert!(p.identity().is_some());
    assert_eq!(Status::waiting(&p, &q, true), None);
    drop(p);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn version_details_compare_against_a_later_project_answer_and_ignore_other_elements() {
    let (dir, mut p) = temp_project(vec![0x11; 64]);
    let v = p.import_version(&p.root_version_id().to_owned(), 0, vec![0x22; 64], le_core::project::VersionProps::named("v2")).unwrap();
    apply_version(&mut p, &v, &matched("0281022222", None)).unwrap();
    assert!(version_identity(&p, &v).unwrap().different_ecu.is_none());
    apply(&mut p, &matched("0281011111", None)).unwrap();
    assert!(version_identities(&p).unwrap()[&v].different_ecu.is_some());
    let mut file = read_version_file(p.root()).unwrap();
    file["versions"][&v]["elementId"] = json!("other");
    std::fs::write(p.root().join(VERSION_IDENTITY), serde_json::to_vec(&file).unwrap()).unwrap();
    assert!(version_identities(&p).unwrap().is_empty());
    drop(p);
    let _ = std::fs::remove_dir_all(dir);
}

/// The same loop through a fake service, in every build: nothing is sent
/// while the session is closed; on opening, the answer fills the CPU profile.
#[test]
fn queued_identification_fills_the_cpu_profile_after_unlock_through_a_fake_service() {
    use std::time::{Duration, Instant};

    let (dir, mut p) = temp_project(vec![0x5A; 4096]);
    let fake = le_services::testing::FakeServices::new();
    fake.identifications.lock().unwrap().push(matched("0281022222", Some("TC1766")));
    let (fake, services) = fake.shared();
    let ctx = egui::Context::default();
    let r = runner(services, &ctx);
    let mut q = Queue::in_memory();
    queue_project(&mut q, &p);
    for _ in 0..10 {
        assert!(q.pump(false, Some(&r)).is_empty());
    }
    assert_eq!(Status::of(&p, &q, false), Status::Pending);
    assert_eq!(fake.count("identify"), 0, "nothing is sent while the session is closed");

    let start = Instant::now();
    let finished = loop {
        let mut done = q.pump(true, Some(&r));
        if let Some(f) = done.pop() {
            break f;
        }
        assert!(start.elapsed() < crate::tests::PATIENCE);
        std::thread::sleep(Duration::from_millis(20));
    };
    assert_eq!(fake.count("identify"), 1);
    let d = deliver(Some(&mut p), &finished);
    assert!(d.cpu_changed);
    d.acknowledge(&mut q, finished);
    assert_eq!(p.manifest().cpu_profile.as_ref().map(|c| (c.name.as_str(), c.byte_order)), Some(("TC1766", ByteOrder::Little)));
    assert_eq!(Status::of(&p, &q, true), Status::Matched);
    drop(p);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn cancelling_a_retaining_lookup_signals_the_worker_and_drops_late_results() {
    let (running, sender) = Running::pending();
    let cancel = Arc::new(AtomicBool::new(false));
    let request = MapLookup { running, cancel: cancel.clone() };
    drop(request);
    assert!(cancel.load(Ordering::Acquire));
    assert!(sender.send(Outcome::Unknown { raw: json!({}) }).is_err());
}
