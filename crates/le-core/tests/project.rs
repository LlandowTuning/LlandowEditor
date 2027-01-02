//! Acceptance: create and reopen; kill mid-write and
//! reopen with no corruption and the last acknowledged edit recovered; delete
//! `.lteditor/` and lose nothing. Plus the single-writer lock, external-change
//! detection, schema checks and refusals.

use std::collections::BTreeMap;
use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use le_core::project::{self, Error, Project, ReadOnlyReason};

/// A fresh folder for one test, removed when dropped.
struct Temp(PathBuf);

impl Temp {
    fn new() -> Self {
        let dir = std::env::temp_dir().join(format!("lt-project-test-{}", uuid_like()));
        fs::create_dir_all(&dir).unwrap();
        Temp(dir)
    }
    fn project(&self) -> PathBuf {
        self.0.join("Golf.ltproj")
    }
}

impl Drop for Temp {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn uuid_like() -> String {
    use std::time::{SystemTime, UNIX_EPOCH};
    // Tests run on several threads at once: the clock alone can repeat.
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let n = format!(
        "{}-{}",
        SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos(),
        NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    );
    format!("{}-{n}", std::process::id())
}

fn sample(len: usize) -> Vec<u8> {
    le_core::synthetic_image(len, 0x5EED)
}

#[test]
fn create_writes_the_section_4_layout_and_reopens() {
    let t = Temp::new();
    let image = sample(64 * 1024);
    let p = Project::create(&t.project(), "Golf 2.0 TDI", image.clone()).unwrap();
    assert!(p.is_writable());
    let element_id = p.manifest().elements[0].element_id.clone();
    let root = t.project();
    for file in
        ["project.json", "summary.json", "comments.json", "versions/versions.json", "packs/packs.json", "working/journal", ".lteditor/lock"]
    {
        assert!(root.join(file).is_file(), "{file} missing");
    }
    let bin = root.join("elements").join(format!("{element_id}.bin"));
    assert_eq!(fs::read(&bin).unwrap(), image, "the first import is stored byte for byte");
    assert!(fs::metadata(&bin).unwrap().permissions().readonly(), "the first import is marked read-only on disk");

    let manifest: serde_json::Value = serde_json::from_slice(&fs::read(root.join("project.json")).unwrap()).unwrap();
    assert_eq!(manifest["schemaVersion"], 1);
    assert_eq!(manifest["elements"][0]["regions"][0]["backing"]["type"], "image");
    let versions: serde_json::Value = serde_json::from_slice(&fs::read(root.join("versions/versions.json")).unwrap()).unwrap();
    assert_eq!(versions["originalVersionId"], versions["versions"][0]["versionId"], "the original marker starts on the first import");
    assert_eq!(versions["versions"][0]["parentId"], serde_json::Value::Null);
    let summary: serde_json::Value = serde_json::from_slice(&fs::read(root.join("summary.json")).unwrap()).unwrap();
    assert_eq!(summary["name"], "Golf 2.0 TDI");
    assert_eq!(summary["elements"][0]["length"], 64 * 1024);
    drop(p);

    let p = Project::open(&root).unwrap();
    assert!(p.is_writable());
    assert_eq!(p.report(), &project::OpenReport::default());
    assert_eq!(p.original(0).unwrap(), &image[..]);
    assert_eq!(p.working(0).unwrap(), &image[..]);
    assert_eq!(p.manifest().name, "Golf 2.0 TDI");
    assert!(!p.has_unsaved_edits());
}

#[test]
fn edits_survive_reopen_and_never_touch_the_first_import() {
    let t = Temp::new();
    let image = sample(4096);
    let mut p = Project::create(&t.project(), "x", image.clone()).unwrap();
    p.write(0, 0x10, &[0xDE, 0xAD]).unwrap();
    p.write(0, 0x11, &[0xBE]).unwrap();
    p.write(0, 0xFFF, &[0x01]).unwrap();
    assert_eq!(&p.working(0).unwrap()[0x10..0x12], &[0xDE, 0xBE]);
    drop(p);

    let mut p = Project::open(&t.project()).unwrap();
    assert_eq!(p.report().recovered_edits, 3);
    assert!(p.has_unsaved_edits());
    assert_eq!(&p.working(0).unwrap()[0x10..0x12], &[0xDE, 0xBE]);
    assert_eq!(p.working(0).unwrap()[0xFFF], 0x01);
    assert_eq!(p.original(0).unwrap(), &image[..], "edits never reach the first import");
    assert_eq!(p.working(0).unwrap().len(), image.len(), "the length never changes");
    // Appending continues after a reopen.
    p.write(0, 0x20, &[0x42]).unwrap();
    drop(p);
    let p = Project::open(&t.project()).unwrap();
    assert_eq!(p.report().recovered_edits, 4);
    assert_eq!(p.working(0).unwrap()[0x20], 0x42);
}

#[test]
fn batch_preflights_every_range_and_replays_as_v1_lines() {
    use le_core::edit::Patch;
    let t = Temp::new();
    let mut p = Project::create(&t.project(), "batch", vec![0; 4]).unwrap();
    let first = Patch { offset: 0, before: vec![0, 0], after: vec![1, 2] };
    let last = Patch { offset: 3, before: vec![0], after: vec![3] };
    for bad in [
        Patch { offset: usize::MAX, ..last.clone() },
        Patch { offset: 1, ..last.clone() },
        Patch { before: vec![5], ..last.clone() },
        Patch { after: vec![3, 4], ..last.clone() },
    ] {
        assert!(p.write_batch(0, &[first.clone(), bad]).is_err());
        assert_eq!(p.working(0).unwrap(), &[0; 4]);
        assert_eq!(p.submitted(), 0);
    }
    let mut reader = Project::open_read_only(&t.project()).unwrap();
    assert!(matches!(reader.write_batch(0, &[first.clone(), last.clone()]), Err(Error::ReadOnly(_))));
    assert_eq!(reader.working(0).unwrap(), &[0; 4]);
    drop(reader);
    let same = Patch { offset: 2, before: vec![0], after: vec![0] };
    assert_eq!(p.write_batch(0, &[last, same, first]).unwrap(), 2);
    assert_eq!(p.working(0).unwrap(), &[1, 2, 0, 3]);
    p.flush().unwrap();
    assert_eq!(p.acknowledged(), 2);
    drop(p);
    let p = Project::open(&t.project()).unwrap();
    assert_eq!(p.report().recovered_edits, 2);
    assert_eq!(p.working(0).unwrap(), &[1, 2, 0, 3]);
}

#[test]
fn writing_the_same_bytes_records_nothing_and_bad_ranges_are_refused() {
    let t = Temp::new();
    let image = sample(256);
    let mut p = Project::create(&t.project(), "x", image.clone()).unwrap();
    let journal_len = fs::metadata(t.project().join("working/journal")).unwrap().len();
    p.write(0, 3, &[image[3]]).unwrap();
    assert_eq!(fs::metadata(t.project().join("working/journal")).unwrap().len(), journal_len);
    assert!(matches!(p.write(0, 255, &[1, 2]), Err(Error::OutOfRange { .. })));
    assert!(matches!(p.write(0, u64::MAX, &[1]), Err(Error::OutOfRange { .. })));
    assert!(matches!(p.write(1, 0, &[1]), Err(Error::UnknownElement(1))));
}

#[test]
fn a_second_instance_opens_read_only_and_the_lock_frees_when_the_writer_closes() {
    let t = Temp::new();
    let mut writer = Project::create(&t.project(), "x", sample(1024)).unwrap();
    writer.write(0, 1, &[9]).unwrap();
    writer.flush().unwrap();

    let mut reader = Project::open(&t.project()).unwrap();
    assert!(!reader.is_writable());
    assert!(matches!(reader.report().read_only, Some(ReadOnlyReason::OtherWriter { .. })));
    assert_eq!(reader.working(0).unwrap()[1], 9, "a reader sees the writer's acknowledged edits");
    assert!(matches!(reader.write(0, 2, &[7]), Err(Error::ReadOnly(_))));
    assert!(matches!(reader.set_name("y"), Err(Error::ReadOnly(_))));

    drop(writer);
    drop(reader);
    let p = Project::open(&t.project()).unwrap();
    assert!(p.is_writable(), "no stale lock once the writer has gone");
}

#[test]
fn editor_close_allows_immediate_handoff_to_exactly_one_new_writer() {
    let t = Temp::new();
    let mut writer = Project::create(&t.project(), "handoff", vec![0; 4]).unwrap();
    for n in 1..=8 {
        writer.write(0, 0, &[n]).unwrap();
        writer.flush().unwrap();
        writer.close();
        writer = Project::open(&t.project()).unwrap();
        assert!(writer.is_writable());
        assert_eq!(writer.working(0).unwrap()[0], n);
        assert!(!Project::open(&t.project()).unwrap().is_writable());
    }
}

#[test]
fn deleting_the_cache_folder_loses_nothing() {
    let t = Temp::new();
    let mut p = Project::create(&t.project(), "x", sample(2048)).unwrap();
    p.write(0, 100, &[1, 2, 3]).unwrap();
    p.set_property("licencePlate", "CU12 ABC").unwrap();
    let expected = p.working(0).unwrap().to_vec();
    drop(p);

    fs::remove_dir_all(t.project().join(".lteditor")).unwrap();
    let p = Project::open(&t.project()).unwrap();
    assert!(p.is_writable());
    assert_eq!(p.working(0).unwrap(), &expected[..]);
    assert_eq!(p.manifest().properties["licencePlate"], "CU12 ABC");
    assert!(t.project().join(".lteditor").is_dir(), "the cache folder is recreated");
}

#[test]
fn properties_update_the_manifest_and_the_summary_together() {
    let t = Temp::new();
    let mut p = Project::create(&t.project(), "x", sample(512)).unwrap();
    p.set_name("Golf GTD").unwrap();
    p.set_property("engineCode", "CUNA").unwrap();
    let summary: serde_json::Value = serde_json::from_slice(&fs::read(t.project().join("summary.json")).unwrap()).unwrap();
    assert_eq!(summary["name"], "Golf GTD");
    assert_eq!(summary["properties"]["engineCode"], "CUNA");
    p.set_property("engineCode", "").unwrap();
    drop(p);
    let p = Project::open(&t.project()).unwrap();
    assert_eq!(p.manifest().name, "Golf GTD");
    assert!(p.manifest().properties.is_empty());
}

#[test]
fn an_external_change_is_reported_and_never_overwritten() {
    let t = Temp::new();
    let mut p = Project::create(&t.project(), "x", sample(512)).unwrap();
    assert!(p.external_changes().is_empty());

    let manifest_path = t.project().join("project.json");
    let edited = fs::read_to_string(&manifest_path).unwrap().replace("\"name\": \"x\"", "\"name\": \"edited elsewhere\"");
    fs::write(&manifest_path, &edited).unwrap();
    assert_eq!(p.external_changes(), vec![manifest_path.clone()]);
    assert!(matches!(p.set_name("mine"), Err(Error::ExternalChange(path)) if path == manifest_path));
    assert_eq!(fs::read_to_string(&manifest_path).unwrap(), edited, "the other change is kept");

    // Something else appending to the journal is caught before our next
    // edit reaches it; the writer then stops and the project turns read-only.
    let journal = t.project().join("working/journal");
    fs::OpenOptions::new().append(true).open(&journal).unwrap().write_all(b"junk\n").unwrap();
    assert!(p.external_changes().contains(&journal));
    p.write(0, 0, &[0x55]).unwrap();
    assert!(matches!(p.flush(), Err(Error::ExternalChange(ref path)) if *path == journal));
    assert!(!p.is_writable());
    assert!(p.journal_failure().is_some());
    assert!(matches!(p.write(0, 1, &[0x55]), Err(Error::ExternalChange(_))));
    assert!(fs::read_to_string(&journal).unwrap().ends_with("junk\n"), "the other change is kept");
}

#[test]
fn a_damaged_journal_opens_read_only_with_the_edits_before_the_damage() {
    let t = Temp::new();
    let mut p = Project::create(&t.project(), "x", sample(512)).unwrap();
    for i in 0..3u8 {
        p.write(0, i as u64, &[0xA0 + i]).unwrap();
    }
    drop(p);
    let journal = t.project().join("working/journal");
    let text = fs::read_to_string(&journal).unwrap();
    let mut lines: Vec<&str> = text.lines().collect();
    let broken = lines[2].replace("\"offset\":1", "\"offset\":5");
    lines[2] = &broken;
    fs::write(&journal, lines.join("\n") + "\n").unwrap();

    let mut p = Project::open(&t.project()).unwrap();
    assert_eq!(p.report().read_only, Some(ReadOnlyReason::JournalDamaged { line: 3 }));
    assert_eq!(p.report().recovered_edits, 1);
    assert_eq!(p.working(0).unwrap()[0], 0xA0);
    assert!(matches!(p.write(0, 9, &[1]), Err(Error::ReadOnly(_))));
    assert_eq!(fs::read(&journal).unwrap(), (lines.join("\n") + "\n").into_bytes(), "the damaged journal is left as found");
}

#[test]
fn interrupted_creation_and_leftover_temp_files() {
    let t = Temp::new();
    // A creation that died before publishing the manifest.
    let half = t.0.join("Half.ltproj");
    fs::create_dir_all(half.join("elements")).unwrap();
    assert!(matches!(Project::open(&half), Err(Error::Incomplete(_))));
    assert!(matches!(Project::open(&t.0.join("Nothing.ltproj")), Err(Error::NotAProject(_))));

    // A crash during a later atomic write leaves a temp file and the old file intact.
    let p = Project::create(&t.project(), "x", sample(512)).unwrap();
    drop(p);
    let stray = t.project().join(".project.json.tmp-0123");
    fs::write(&stray, b"{ half a manifest").unwrap();
    let p = Project::open(&t.project()).unwrap();
    assert_eq!(p.manifest().name, "x");
    assert!(!stray.exists(), "the writer clears leftover temp files");
}

#[test]
fn create_refuses_bad_input() {
    let t = Temp::new();
    assert!(matches!(Project::create(&t.0.join("NoSuffix"), "x", sample(16)), Err(Error::BadFolderName(_))));
    assert!(matches!(Project::create(&t.project(), "x", Vec::new()), Err(Error::EmptyImage)));
    assert!(matches!(Project::create(&t.project(), "x", vec![0; project::MAX_ELEMENT_BYTES + 1]), Err(Error::TooLarge { .. })));
    fs::create_dir_all(t.project()).unwrap();
    fs::write(t.project().join("something"), b"x").unwrap();
    assert!(matches!(Project::create(&t.project(), "x", sample(16)), Err(Error::AlreadyExists(_))));
    // An empty existing folder is fine; exactly 64 MiB is allowed.
    let empty = t.0.join("Big.ltproj");
    fs::create_dir_all(&empty).unwrap();
    assert!(Project::create(&empty, "x", vec![0xFF; project::MAX_ELEMENT_BYTES]).is_ok());
}

#[test]
fn a_newer_schema_is_refused_and_left_untouched() {
    let t = Temp::new();
    drop(Project::create(&t.project(), "x", sample(64)).unwrap());
    let path = t.project().join("packs/packs.json");
    let newer = fs::read_to_string(&path).unwrap().replace("\"schemaVersion\": 1", "\"schemaVersion\": 2");
    fs::write(&path, &newer).unwrap();
    assert!(matches!(Project::open(&t.project()), Err(Error::NewerSchema { found: 2, supported: 1, .. })));
    assert_eq!(fs::read_to_string(&path).unwrap(), newer);
}

#[test]
fn a_changed_first_import_is_detected() {
    let t = Temp::new();
    let p = Project::create(&t.project(), "x", sample(64)).unwrap();
    let bin = t.project().join("elements").join(format!("{}.bin", p.manifest().elements[0].element_id));
    drop(p);
    let mut perms = fs::metadata(&bin).unwrap().permissions();
    #[allow(clippy::permissions_set_readonly_false)]
    perms.set_readonly(false);
    fs::set_permissions(&bin, perms).unwrap();
    let mut bytes = fs::read(&bin).unwrap();
    bytes[0] ^= 1;
    fs::write(&bin, bytes).unwrap();
    assert!(matches!(Project::open(&t.project()), Err(Error::Invalid { .. })));
}

// ---------------------------------------------------------------------------
// Kill mid-write. The child is this test binary run with an environment
// variable set: it opens the project and edits as fast as it can, printing
// "ack N" after each edit returns. The parent kills it without warning, then
// checks every acknowledged edit is there and nothing else is wrong.

const CHILD_ENV: &str = "LT_CORE_CRASH_CHILD_PROJECT";
const CRASH_LEN: usize = 256 * 1024;

fn crash_offset(i: u64) -> u64 {
    // Distinct offsets, spread over the element, so each edit is visible on its own.
    (i * 7919) % CRASH_LEN as u64
}

fn crash_value(i: u64) -> u8 {
    (i as u8) ^ 0xA5
}

#[test]
fn crash_child_writer() {
    let Ok(root) = std::env::var(CHILD_ENV) else { return };
    let mut p = Project::open(Path::new(&root)).unwrap();
    assert!(p.is_writable());
    let out = std::io::stdout();
    let mut pending = Vec::new();
    let mut reported = 0;
    for i in 0..=u64::MAX {
        let original = p.original(0).unwrap()[crash_offset(i) as usize];
        let value = if crash_value(i) == original { !original } else { crash_value(i) };
        let seq = p.write(0, crash_offset(i), &[value]).unwrap();
        pending.push((seq, i, value));
        // Report edits as the background writer acknowledges them, so the
        // parent sees exactly what the project has promised is on disk.
        let acked = p.acknowledged();
        let mut o = out.lock();
        while reported < pending.len() && pending[reported].0 <= acked {
            writeln!(o, "ack {} {}", pending[reported].1, pending[reported].2).unwrap();
            reported += 1;
        }
        o.flush().unwrap();
    }
}

#[test]
fn killed_mid_write_reopens_with_every_acknowledged_edit() {
    let t = Temp::new();
    let image = sample(CRASH_LEN);
    drop(Project::create(&t.project(), "crash", image.clone()).unwrap());

    for round in 0..3 {
        let mut child = Command::new(std::env::current_exe().unwrap())
            .args(["crash_child_writer", "--exact", "--nocapture", "--test-threads=1"])
            .env(CHILD_ENV, t.project())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        let mut acked = Vec::new();
        let target = 150 + round * 97;
        for line in BufReader::new(child.stdout.take().unwrap()).lines() {
            let line = line.unwrap();
            if let Some(rest) = line.strip_prefix("ack ") {
                let mut it = rest.split(' ');
                let i: u64 = it.next().unwrap().parse().unwrap();
                let v: u8 = it.next().unwrap().parse().unwrap();
                acked.push((i, v));
                if acked.len() >= target {
                    break;
                }
            }
        }
        child.kill().unwrap();
        child.wait().unwrap();

        let p = Project::open(&t.project()).unwrap();
        assert!(p.is_writable(), "round {round}: the killed writer left no lock behind");
        assert_eq!(p.original(0).unwrap(), &image[..], "round {round}: the first import is untouched");
        let working = p.working(0).unwrap();
        for &(i, v) in &acked {
            assert_eq!(working[crash_offset(i) as usize], v, "round {round}: acknowledged edit {i} lost");
        }
        // The child kept going after we stopped reading, so later edits may
        // have landed too, but only as an unbroken run in the order made,
        // each with its own value: nothing torn, nothing out of order.
        let last = acked.last().unwrap().0;
        let landed: Vec<bool> = (last + 1..last + 5000)
            .map(|i| {
                let at = crash_offset(i) as usize;
                let expected = if crash_value(i) == image[at] { !image[at] } else { crash_value(i) };
                assert!(working[at] == image[at] || working[at] == expected, "round {round}: edit {i} has a value nobody wrote");
                working[at] == expected
            })
            .collect();
        let run = landed.iter().take_while(|&&l| l).count();
        assert!(landed[run..].iter().all(|&l| !l), "round {round}: edits landed out of order");
        drop(p);
    }
}

/// Not a pass/fail check (disks differ): prints what one journalled edit
/// costs, since every keystroke in the hex view pays it.
#[test]
#[ignore]
fn edit_latency() {
    let t = Temp::new();
    let mut p = Project::create(&t.project(), "x", sample(8 << 20)).unwrap();
    let mut times: Vec<f64> = (0..500u64)
        .map(|i| {
            let start = std::time::Instant::now();
            p.write(0, i * 131, &[(i as u8) ^ 0x3C]).unwrap();
            start.elapsed().as_secs_f64() * 1e3
        })
        .collect();
    times.sort_by(f64::total_cmp);
    println!("edit (UI thread): median {:.3} ms, p95 {:.3} ms, max {:.3} ms", times[250], times[475], times[499]);
    // One edit at a time, waiting for the disk: the time to acknowledgement.
    let mut acks: Vec<f64> = (0..100u64)
        .map(|i| {
            let start = std::time::Instant::now();
            p.write(0, 7 + i * 131, &[(i as u8) ^ 0x77]).unwrap();
            p.flush().unwrap();
            start.elapsed().as_secs_f64() * 1e3
        })
        .collect();
    acks.sort_by(f64::total_cmp);
    println!("edit to acknowledgement: median {:.1} ms, p95 {:.1} ms", acks[50], acks[95]);
    drop(p);
    let start = std::time::Instant::now();
    let p = Project::open(&t.project()).unwrap();
    println!("open 8 MiB with {} journalled edits: {:.1} ms", p.report().recovered_edits, start.elapsed().as_secs_f64() * 1e3);
}

#[test]
fn new_projects_are_named_from_their_details_and_never_overwrite() {
    use le_core::project::{folder_name, unique_project_dir};
    let props: BTreeMap<String, String> = [("make", "Volvo"), ("model", "V70"), ("engineCode", "B5244T"), ("ecuSoftware", "1037359305")]
        .iter()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect();
    assert_eq!(folder_name(&props, "x"), "Volvo V70 B5244T 1037359305");
    assert_eq!(folder_name(&BTreeMap::new(), "a:b*c?. "), "a_b_c_");
    assert_eq!(folder_name(&BTreeMap::new(), "CON"), "Project CON");
    let dir_temp = Temp::new();
    let dir = dir_temp.0.clone();
    let first = unique_project_dir(&dir, "Golf");
    Project::create(&first, "Golf", vec![1; 64]).unwrap();
    assert_eq!(unique_project_dir(&dir, "Golf"), dir.join("Golf (2).ltproj"));
}

#[test]
fn details_and_identity_are_kept_with_the_project() {
    let dir_temp = Temp::new();
    let dir = dir_temp.0.clone();
    let props: BTreeMap<String, String> = [("make".to_string(), " Volvo ".to_string()), ("vin".to_string(), "  ".to_string())].into();
    let mut p = Project::create_with(&dir.join("V.ltproj"), "V", vec![7; 256], props).unwrap();
    assert_eq!(p.manifest().properties.len(), 1, "blank values are not stored");
    assert_eq!(p.manifest().properties["make"], "Volvo");
    assert!(p.identity().is_none());
    p.set_identity(serde_json::json!({ "status": "matched", "identity": { "maker": "Bosch" } })).unwrap();
    drop(p);
    let p = Project::open(&dir.join("V.ltproj")).unwrap();
    assert_eq!(p.identity().unwrap()["identity"]["maker"], "Bosch");
}

#[test]
fn import_copies_into_the_projects_folder_and_leaves_the_source_alone() {
    use le_core::project::import_project;
    let elsewhere_temp = Temp::new();
    let elsewhere = elsewhere_temp.0.clone();
    let projects_temp = Temp::new();
    let projects = projects_temp.0.clone();
    let src = elsewhere.join("Golf.ltproj");
    let mut p = Project::create(&src, "Golf", vec![3; 128]).unwrap();
    p.write(0, 4, &[9]).unwrap();
    p.flush().unwrap();
    drop(p);

    let copy = import_project(&src, &projects).unwrap();
    assert_eq!(copy, projects.join("Golf.ltproj"));
    let again = import_project(&src, &projects).unwrap();
    assert_eq!(again, projects.join("Golf (2).ltproj"), "a second import does not overwrite the first");
    let opened = Project::open(&copy).unwrap();
    assert_eq!(opened.working(0).unwrap()[4], 9, "edits come with it");
    drop(opened);
    assert!(Project::open(&src).is_ok(), "the source still opens");
    // Already in the folder: nothing is copied.
    assert_eq!(import_project(&copy, &projects).unwrap(), copy);
    // Not a project: refused, nothing left behind.
    assert!(import_project(&elsewhere, &projects).is_err());
    assert_eq!(std::fs::read_dir(&projects).unwrap().count(), 2);
}

#[test]
fn bookmarks_are_kept_with_the_project() {
    use le_core::project::Bookmark;
    let dir_temp = Temp::new();
    let root = dir_temp.0.join("B.ltproj");
    let mut p = Project::create(&root, "B", vec![1; 4096]).unwrap();
    assert!(p.bookmarks().is_empty());
    let element = p.manifest().elements[0].element_id.clone();
    assert!(p.set_bookmarks(vec![Bookmark::in_file(1, &element, 4096)]).is_err(), "past the end is refused");
    assert!(p.set_bookmarks(vec![Bookmark::in_file(10, &element, 0)]).is_err(), "only slots 0-9");
    p.set_bookmarks(vec![Bookmark::in_file(7, &element, 0x800), Bookmark::in_file(0, &element, 0x10)]).unwrap();
    drop(p);

    let p = Project::open(&root).unwrap();
    let kept: Vec<(u8, u64)> = p.bookmarks().iter().map(|b| (b.slot, b.offset)).collect();
    assert_eq!(kept, vec![(0, 0x10), (7, 0x800)]);
    let text = fs::read_to_string(root.join("bookmarks.json")).unwrap();
    assert!(text.contains("\"space\": \"file\"") && text.contains(&element), "each bookmark names its element and space");
    drop(p);

    // Something else changing the file is noticed, not overwritten.
    let mut p = Project::open(&root).unwrap();
    fs::write(root.join("bookmarks.json"), "{\"schemaVersion\":1,\"bookmarks\":[]}").unwrap();
    assert!(matches!(p.set_bookmarks(Vec::new()), Err(Error::ExternalChange(_))));
}

#[test]
fn packs_are_saved_switched_and_deleted() {
    use le_core::maps::{MapDef, Origin, Pack};
    let dir_temp = Temp::new();
    let root = dir_temp.0.join("P.ltproj");
    let mut p = Project::create(&root, "P", vec![0; 4096]).unwrap();
    let element = p.manifest().elements[0].element_id.clone();
    let mut pack = Pack::new("My maps", Origin::User);
    pack.maps.push(MapDef::new("Too long", &element, 0xFF0, 16, 1, le_core::DataMode::U16HiLo));
    assert!(p.save_pack(pack.clone()).is_err(), "a map past the end of the file is refused");
    assert_eq!(p.pack_list().count(), 0);
    pack.maps[0] = MapDef::new("Torque limit", &element, 0x800, 8, 4, le_core::DataMode::U16HiLo);
    p.save_pack(pack.clone()).unwrap();
    let mut second = Pack::new("Imported", Origin::Imported);
    second.maps.push(MapDef::new("Lambda", &element, 0x100, 1, 1, le_core::DataMode::U8));
    p.save_pack(second.clone()).unwrap();
    p.set_pack_enabled(&second.pack_id, false).unwrap();
    // Changing a map rewrites only that pack.
    pack.maps[0].factor = 0.1;
    p.save_pack(pack.clone()).unwrap();
    drop(p);

    let mut p = Project::open(&root).unwrap();
    let list: Vec<(String, bool, usize)> = p.pack_list().map(|(k, on)| (k.name.clone(), on, k.maps.len())).collect();
    assert_eq!(list, vec![("My maps".into(), true, 1), ("Imported".into(), false, 1)]);
    assert_eq!(p.pack(&pack.pack_id).unwrap().maps[0].factor, 0.1);
    assert!(root.join(format!("packs/{}.json", second.pack_id)).exists());

    // Moving a pack changes the order, and the order is kept.
    p.move_pack(&second.pack_id, 0).unwrap();
    drop(p);
    let mut p = Project::open(&root).unwrap();
    let list: Vec<(String, bool)> = p.pack_list().map(|(k, on)| (k.name.clone(), on)).collect();
    assert_eq!(list, vec![("Imported".into(), false), ("My maps".into(), true)], "its switch moves with it");
    p.move_pack(&second.pack_id, 99).unwrap();
    assert_eq!(p.pack_list().last().unwrap().0.name, "Imported");

    p.delete_pack(&second.pack_id).unwrap();
    assert!(!root.join(format!("packs/{}.json", second.pack_id)).exists());
    drop(p);
    let mut p = Project::open(&root).unwrap();
    assert_eq!(p.pack_list().count(), 1);

    // A pack file changed by something else is not overwritten.
    let file = root.join(format!("packs/{}.json", pack.pack_id));
    let text = fs::read_to_string(&file).unwrap().replace("Torque limit", "Edited elsewhere");
    fs::write(&file, text).unwrap();
    assert!(matches!(p.save_pack(pack), Err(Error::ExternalChange(_))));
}

#[test]
fn the_view_is_kept_with_the_project() {
    use le_core::project::ViewSettings;
    let t = Temp::new();
    let root = t.0.join("V.ltproj");
    let mut p = Project::create(&root, "V", vec![0; 4096]).unwrap();
    assert!(p.view_settings().is_none(), "a new project has no saved view");
    let v = ViewSettings {
        data_mode: le_core::DataMode::U8,
        hi_lo: false,
        columns: 32,
        base: "dec".into(),
        right_pane: "bars".into(),
        ..Default::default()
    };
    p.set_view_settings(v.clone()).unwrap();
    drop(p);
    let mut p = Project::open(&root).unwrap();
    assert_eq!(p.view_settings(), Some(&v));
    // Saving the same view again writes nothing; a change is written.
    p.set_view_settings(v.clone()).unwrap();
    let w = ViewSettings { data_mode: le_core::DataMode::U16LoHi, ..v.clone() };
    p.set_view_settings(w.clone()).unwrap();
    drop(p);
    assert_eq!(Project::open(&root).unwrap().view_settings(), Some(&w));
    // A damaged view file does not stop the project opening.
    std::fs::write(root.join("view.json"), b"{ not json").unwrap();
    let mut p = Project::open(&root).unwrap();
    assert!(p.view_settings().is_none());
    p.set_view_settings(v.clone()).unwrap();
    // Missing fields take their defaults.
    drop(p);
    std::fs::write(root.join("view.json"), br#"{ "schemaVersion": 1, "dataMode": "u16LoHi" }"#).unwrap();
    let p = Project::open(&root).unwrap();
    assert_eq!(p.view_settings().unwrap().data_mode, le_core::DataMode::U16LoHi);
    assert_eq!(p.view_settings().unwrap().columns, 16);
}

#[test]
fn import_waits_for_a_closed_source_and_never_creates_a_source_cache() {
    use le_core::project::{CACHE_DIR, LOCK, import_project};
    let source = Temp::new();
    let projects = Temp::new();
    let path = source.project();
    let mut writer = Project::create(&path, "Source", vec![0; 128]).unwrap();
    writer.write(0, 41, &[7]).unwrap();
    assert!(matches!(import_project(&path, &projects.0), Err(Error::ReadOnly(ReadOnlyReason::OtherWriter { .. }))));
    assert_eq!(fs::read_dir(&projects.0).unwrap().count(), 0);
    writer.flush().unwrap();
    drop(writer);
    let lock = fs::read(path.join(LOCK)).unwrap();
    let copy = import_project(&path, &projects.0).unwrap();
    assert_eq!(fs::read(path.join(LOCK)).unwrap(), lock);
    assert_eq!(Project::open(&copy).unwrap().working(0).unwrap()[41], 7);
    fs::remove_dir_all(path.join(CACHE_DIR)).unwrap();
    assert!(import_project(&path, &path.join("nested")).is_err());
    assert!(!path.join("nested").exists());
    assert!(import_project(&path, &projects.0).is_ok());
    assert!(!path.join(CACHE_DIR).exists());
}

#[test]
fn review_renaming_preserves_unknown_keys_on_an_unchanged_element() {
    let temp = Temp::new();
    let root = temp.project();
    drop(Project::create(&root, "One", vec![1; 64]).unwrap());
    let path = root.join(project::MANIFEST);
    let read = || serde_json::from_slice::<serde_json::Value>(&fs::read(&path).unwrap()).unwrap();
    let mut manifest = read();
    manifest["vendorRoot"] = serde_json::json!({"active": true});
    manifest["createdBy"]["vendorBuild"] = serde_json::json!("test");
    manifest["cpuProfile"] = serde_json::json!({"name":"Test","pointerWidth":32,"byteOrder":"big","source":"user","vendorCpu":4});
    manifest["elements"][0]["regions"][0]["backing"]["vendorBacking"] = serde_json::json!(true);
    manifest["elements"][0]["vendorExtra"] = serde_json::json!(17);
    manifest["elements"][0]["regions"][0]["vendorRegion"] = serde_json::json!([2, 3]);
    fs::write(&path, serde_json::to_vec_pretty(&manifest).unwrap()).unwrap();
    let mut p = Project::open(&root).unwrap();
    p.set_name("Two").unwrap();
    let saved = read();
    assert_eq!(saved["vendorRoot"], manifest["vendorRoot"]);
    assert_eq!(saved["createdBy"], manifest["createdBy"]);
    assert_eq!(saved["cpuProfile"], manifest["cpuProfile"]);
    assert_eq!(saved["elements"][0]["regions"][0]["backing"], manifest["elements"][0]["regions"][0]["backing"]);
    assert_eq!(saved["elements"][0]["vendorExtra"], 17);
    assert_eq!(saved["elements"][0]["regions"][0]["vendorRegion"], serde_json::json!([2, 3]));
}

#[test]
fn version_and_note_writes_preserve_unknown_keys_on_the_correct_records() {
    use le_core::notes::{NoteKind, Notes};
    let temp = Temp::new();
    let root = temp.project();
    let mut p = Project::create(&root, "Metadata", vec![1; 64]).unwrap();
    let element = p.manifest().elements[0].element_id.clone();
    let mut notes = Notes::default();
    let id = notes.add(&element, 8..9, "original", NoteKind::Note);
    notes.save(&mut p).unwrap();
    drop(p);

    let read = |name: &str| serde_json::from_slice::<serde_json::Value>(&fs::read(root.join(name)).unwrap()).unwrap();
    let mut versions = read(project::VERSIONS);
    versions["otherWriter"] = serde_json::json!("kept");
    versions["versions"][0]["vendorData"] = serde_json::json!(4);
    versions["versions"][0]["elements"][&element]["tag"] = serde_json::json!(9);
    versions["originalHistory"][0]["source"] = serde_json::json!("tester");
    fs::write(root.join(project::VERSIONS), serde_json::to_vec(&versions).unwrap()).unwrap();
    let mut comments = read(project::COMMENTS);
    comments["otherWriter"] = serde_json::json!("kept");
    comments["comments"][0]["vendorData"] = serde_json::json!([1, 2]);
    fs::write(root.join(project::COMMENTS), serde_json::to_vec(&comments).unwrap()).unwrap();

    let mut p = Project::open(&root).unwrap();
    let new = p.save_version(Default::default()).unwrap();
    p.set_original(&new).unwrap();
    let mut notes = Notes::load(&mut p).unwrap();
    notes.add(&element, 1..2, "sorted before original", NoteKind::Note);
    notes.save(&mut p).unwrap();
    let saved = read(project::VERSIONS);
    assert_eq!(saved["otherWriter"], "kept");
    assert_eq!(saved["versions"][0], versions["versions"][0]);
    assert_eq!(saved["originalHistory"][0], versions["originalHistory"][0]);
    assert!(saved["versions"][1].get("vendorData").is_none());
    let saved = read(project::COMMENTS);
    assert_eq!(saved["otherWriter"], "kept");
    assert_eq!(saved["comments"][1]["noteId"], id);
    assert_eq!(saved["comments"][1]["vendorData"], serde_json::json!([1, 2]));
    assert!(saved["comments"][0].get("vendorData").is_none());
}

#[test]
fn opening_rebuilds_a_broken_summary_but_protects_a_newer_one() {
    let t = Temp::new();
    drop(Project::create(&t.project(), "Golf", sample(64)).unwrap());
    let path = t.project().join(project::SUMMARY);
    fs::write(&path, b"{").unwrap();
    drop(Project::open_read_only(&t.project()).unwrap());
    assert_eq!(fs::read(&path).unwrap(), b"{");
    drop(Project::open(&t.project()).unwrap());
    let summary: project::Summary = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    assert_eq!(summary.name, "Golf");
    let newer = br#"{"schemaVersion":999}"#;
    fs::write(&path, newer).unwrap();
    assert!(matches!(Project::open(&t.project()), Err(Error::NewerSchema { found: 999, .. })));
    assert_eq!(fs::read(&path).unwrap(), newer);
}

#[test]
fn summary_refresh_repairs_element_metadata_but_leaves_just_a_timestamp_alone() {
    let temp = Temp::new();
    let root = temp.project();
    drop(Project::create(&root, "Elements", vec![1; 64]).unwrap());
    let path = root.join(project::SUMMARY);
    let read = || serde_json::from_slice::<serde_json::Value>(&fs::read(&path).unwrap()).unwrap();
    let mut summary = read();
    summary["elements"][0]["length"] = serde_json::json!(123);
    fs::write(&path, serde_json::to_vec(&summary).unwrap()).unwrap();
    drop(Project::open(&root).unwrap());
    let mut summary = read();
    assert_eq!(summary["elements"][0]["length"], 64);
    summary["modifiedAt"] = serde_json::json!("2000-01-01T00:00:00Z");
    let bytes = serde_json::to_vec_pretty(&summary).unwrap();
    fs::write(&path, &bytes).unwrap();
    drop(Project::open(&root).unwrap());
    assert_eq!(fs::read(path).unwrap(), bytes);
}

#[test]
fn review_reopen_repairs_a_summary_with_the_old_original_marker() {
    let temp = Temp::new();
    let root = temp.project();
    let mut p = Project::create(&root, "Summary", vec![1; 64]).unwrap();
    p.write(0, 0, &[5]).unwrap();
    let v = p.save_version(Default::default()).unwrap();
    let file = root.join(project::SUMMARY);
    let old = fs::read(&file).unwrap();
    p.set_original(&v).unwrap();
    drop(p);
    // Simulate an interruption between versions.json and summary.json.
    fs::write(&file, old).unwrap();
    let p = Project::open(&root).unwrap();
    assert!(p.is_writable());
    let summary: serde_json::Value = serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
    assert_eq!(summary["originalVersionId"], v);
}

#[test]
fn review_large_marker_save_must_leave_a_readable_project() {
    let temp = Temp::new();
    let root = temp.project();
    let mut p = Project::create(&root, "Markers", vec![42; 10_000]).unwrap();
    let id = p.manifest().elements[0].element_id.clone();
    let file = root.join("comments.json");
    let before = fs::read(&file).unwrap();
    let mut notes = le_core::notes::Notes::default();
    notes.add_markers(&id, (0..10_000).map(|i| i..i + 1), &"A".repeat(7000));
    let saved = notes.save(&mut p);
    drop(p);
    let mut reopened = Project::open(&root).expect("the writer must respect the reader's size limit");
    if saved.is_err() {
        assert!(fs::read(file).unwrap() == before, "refused save changed the project");
    } else {
        let after = le_core::notes::Notes::load(&mut reopened).unwrap();
        assert_eq!(after.of_element(&id).count(), 10_000);
    }
}
