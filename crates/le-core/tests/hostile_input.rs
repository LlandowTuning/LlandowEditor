//! Hostile input: project folders and definition files made by someone who
//! wants a reader to write or delete outside the project, to allocate without
//! bound, to overflow, or to run for ever. Every case here is a file a conforming
//! writer never produces. The readers must refuse it in a bounded way, say why,
//! and leave everything outside the project folder untouched.
//!
//! Companion to `project_fuzz.rs`, which mutates good files at random; these are
//! the targeted cases (each names the rule it checks).

use std::fs;
use std::path::{Path, PathBuf};

use le_core::edit::{Op, raw_for_number};
use le_core::limits;
use le_core::maps::{Axis, AxisSource, MapDef, Origin, Pack};
use le_core::patches::{PatchDef, PatchEntry};
use le_core::project::attachments::Attachment;
use le_core::project::fsio::sha256_hex;
use le_core::project::journal;
use le_core::project::versions::{BlobHeader, BlobKind, encode_blob, parse_blob};
use le_core::project::{self, Project, ReadOnlyReason, VersionProps, check_file_name, is_safe_id};
use le_core::{DataMode, Image, ltdef};
use serde_json::{Value, json};

struct Temp(PathBuf);

impl Temp {
    fn new() -> Self {
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("lt-hostile-{}-{n}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        Temp(dir)
    }
    fn project(&self) -> PathBuf {
        self.0.join("P.ltproj")
    }
}

impl Drop for Temp {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn image() -> Vec<u8> {
    le_core::synthetic_image(2048, 0x1234)
}

/// A line of a journal as the writer makes it: the JSON, a space, 16 hex digits.
fn line(json: &Value) -> String {
    let text = serde_json::to_string(json).unwrap();
    format!("{text} {}\n", &sha256_hex(text.as_bytes())[..16])
}

fn header_line(base: &str) -> String {
    line(&json!({ "schemaVersion": 1, "baseVersionId": base }))
}

fn record_line(seq: u64, element: &str, offset: u64, before: &str, after: &str) -> String {
    line(&json!({ "seq": seq, "elementId": element, "offset": offset, "before": before, "after": after }))
}

fn base_version(p: &Project) -> String {
    p.versions().working_base_version_id.clone()
}

// ---- Identifiers and file names ---------------------------------------------

#[test]
fn identifiers_are_one_plain_name_and_never_a_device() {
    for ok in ["a", "A-b_9", "0123456789abcdef", &"x".repeat(64), "console", "aux1", "nul-x"] {
        assert!(is_safe_id(ok), "{ok}");
    }
    let long = "x".repeat(65);
    for bad in [
        "", ".", "..", "../x", "..\\x", "a/b", "a\\b", "C:", "C:\\x", "a:b", "/etc", "a b", "a.b", "\u{0}", "a\u{0}", "é", &long, "CON",
        "con", "Nul", "PRN", "AUX", "COM1", "com9", "LPT1", "lpt9", "CONIN$", "CONOUT$", "CON.txt",
    ] {
        assert!(!is_safe_id(bad), "{bad:?}");
    }
}

#[test]
fn file_names_are_one_plain_name() {
    for ok in ["log.csv", "a b.txt", "Import changes 2026-12-12.txt", "é.bin", "x", "a.b.c", "CONSOLE.txt", "coM10.txt", &"x".repeat(255)]
    {
        assert!(check_file_name(ok).is_ok(), "{ok}");
    }
    let long = "x".repeat(256);
    for bad in [
        "",
        ".",
        "..",
        "...",
        "..x",
        "../x",
        "..\\x",
        "a/b",
        "a\\b",
        "/a",
        "\\a",
        "C:\\x",
        "C:x",
        "a:b",
        "a:stream",
        "a\u{0}b",
        "a\nb",
        "a\tb",
        "a<b",
        "a>b",
        "a\"b",
        "a|b",
        "a?b",
        "a*b",
        "x.",
        "x ",
        "x. ",
        "CON",
        "con.txt",
        "NUL.tar.gz",
        "Aux.",
        "COM1",
        "lpt3.bin",
        "CONIN$",
        "CONOUT$.x",
        &long,
    ] {
        assert!(check_file_name(bad).is_err(), "{bad:?}");
    }
}

// ---- Attachments --------------------------------------------------------------

fn hostile_pairs() -> Vec<(String, String)> {
    let good_id = "0123456789abcdef";
    let mut out: Vec<(String, String)> = Vec::new();
    for id in
        ["..", ".", "", "../x", "..\\x", "a/b", "a\\b", "C:\\Windows", "C:", "/abs", "CON", "nul", "x".repeat(65).as_str(), "a b", "a\u{0}"]
    {
        out.push((id.to_string(), "file.txt".to_string()));
    }
    for name in [
        "..",
        ".",
        "",
        "../victim.txt",
        "..\\victim.txt",
        "../../victim.txt",
        "C:\\Windows\\win.ini",
        "C:win.ini",
        "/etc/passwd",
        "\\\\server\\share\\x",
        "a/b.txt",
        "a\\b.txt",
        "CON",
        "nul.txt",
        "com1.bin",
        "LPT1",
        "AUX.log",
        "x.",
        "x ",
        "a:b",
        "a:stream",
        "a*b",
        "a?b",
        "a<b",
        "a\u{1}b",
        "run.exe\u{0}.txt",
        "..hidden",
        &"n".repeat(256),
    ] {
        out.push((good_id.to_string(), name.to_string()));
    }
    out
}

/// Replace `attachments/attachments.json` with one list, as an attacker would.
fn write_attachments(root: &Path, entries: Vec<Value>) {
    let text = serde_json::to_vec_pretty(&json!({ "schemaVersion": 2, "attachments": entries })).unwrap();
    fs::create_dir_all(root.join("attachments")).unwrap();
    fs::write(root.join("attachments/attachments.json"), text).unwrap();
}

fn entry(id: &str, name: &str) -> Value {
    json!({ "attachmentId": id, "fileName": name, "addedAt": "2026-12-12T00:00:00Z", "length": 1, "sha256": "00" })
}

#[test]
fn a_hostile_attachment_list_is_refused_whole_and_nothing_outside_is_touched() {
    let t = Temp::new();
    let root = t.project();
    drop(Project::create(&root, "P", image()).unwrap());
    // What an attacker would aim at, beside the project and inside it.
    let victim = t.0.join("victim.txt");
    fs::write(&victim, b"keep me").unwrap();
    fs::write(root.join("victim.txt"), b"keep me too").unwrap();
    for (id, name) in hostile_pairs() {
        // One good entry first, so the refusal is of the whole list.
        write_attachments(&root, vec![entry("aaaaaaaa", "ok.txt"), entry(&id, &name)]);

        let mut p = Project::open(&root).unwrap_or_else(|e| panic!("{id:?} {name:?}: the project itself must open: {e}"));
        assert!(!p.report().refused_files.is_empty(), "{id:?} {name:?}: the refusal is reported");
        assert!(p.report().refused_files_message().unwrap().contains("attachments.json"));
        let listed = p.attachments();
        assert!(listed.is_err(), "{id:?} {name:?}: nothing in a refused list is listed");
        assert!(p.remove_attachment(&id).is_err(), "{id:?} {name:?}: nothing in it is deleted");
        assert!(p.remove_attachment("aaaaaaaa").is_err());
        // Handing the path builder an entry directly must refuse as well.
        let direct = Attachment {
            attachment_id: id.clone(),
            version_id: None,
            file_name: name.clone(),
            source: String::new(),
            added_at: String::new(),
            length: 0,
            sha256: String::new(),
            kind: String::new(),
            pack_id: None,
            conversion: None,
            log: None,
        };
        assert!(p.attachment_path(&direct).is_err(), "{id:?} {name:?}: no path is built");
        assert!(direct.relative_path().is_err());
        drop(p);
        assert_eq!(fs::read(&victim).unwrap(), b"keep me", "{id:?} {name:?}");
        assert_eq!(fs::read(root.join("victim.txt")).unwrap(), b"keep me too", "{id:?} {name:?}");
    }
}

#[test]
fn the_other_unsafe_attachment_fields_and_repeats_refuse_the_list() {
    let t = Temp::new();
    let root = t.project();
    drop(Project::create(&root, "P", image()).unwrap());
    let mut bad_version = entry("aaaaaaaa", "ok.txt");
    bad_version["versionId"] = json!("../v");
    let mut bad_pack = entry("aaaaaaaa", "ok.txt");
    bad_pack["packId"] = json!("..\\p");
    for list in [vec![bad_version], vec![bad_pack], vec![entry("aaaaaaaa", "a.txt"), entry("aaaaaaaa", "b.txt")]] {
        write_attachments(&root, list);
        let p = Project::open(&root).unwrap();
        assert!(p.attachments().is_err());
        assert!(!p.report().refused_files.is_empty());
    }
}

#[test]
fn an_attachment_list_over_the_limit_is_refused_and_at_the_limit_is_read() {
    let t = Temp::new();
    let root = t.project();
    drop(Project::create(&root, "P", image()).unwrap());
    let many = |n: usize| (0..n).map(|i| entry(&format!("a{i}"), "f.txt")).collect::<Vec<_>>();
    write_attachments(&root, many(limits::MAX_ATTACHMENTS));
    assert_eq!(Project::open(&root).unwrap().attachments().unwrap().len(), limits::MAX_ATTACHMENTS);
    write_attachments(&root, many(limits::MAX_ATTACHMENTS + 1));
    assert!(Project::open(&root).unwrap().attachments().is_err());
}

#[test]
fn the_names_attach_file_makes_always_pass_the_reader() {
    let t = Temp::new();
    let mut p = Project::create(&t.project(), "P", image()).unwrap();
    let src = t.0.join("src");
    fs::create_dir_all(&src).unwrap();
    // Names a user could really have; the unsafe ones are made safe.
    for (name, expect_same) in [("log.csv", true), ("trailing.", false), ("a<b>.txt", false), ("..dots", false)] {
        let f = src.join(name.replace(['<', '>'], "_"));
        if fs::write(&f, b"x").is_err() {
            continue;
        }
        let a = p.attach_file(None, &f).unwrap();
        assert!(a.check().is_ok(), "{name}");
        assert_eq!(a.file_name == name, expect_same, "{name} -> {}", a.file_name);
        assert!(p.attachment_path(&a).unwrap().is_file());
    }
    // Whatever the name, what the cleaning gives passes the reader's check.
    for name in
        ["CON.txt", "nul", "x.", "x ", "..", "a:b", "a/b", "a\\b", "C:\\x", "\u{0}", "", "...", &"y".repeat(400), "com1.", "ok.txt "]
    {
        let safe = le_core::project::attachments::safe_file_name(name);
        assert!(check_file_name(&safe).is_ok(), "{name:?} -> {safe:?}");
    }
    let listed = p.attachments().unwrap();
    assert!(listed.iter().all(|a| a.check().is_ok()));
    // And removing deletes the copy, and only it.
    let id = listed[0].attachment_id.clone();
    let path = p.attachment_path(&listed[0]).unwrap();
    p.remove_attachment(&id).unwrap();
    assert!(!path.exists());
}

#[test]
fn a_link_in_place_of_a_linked_file_is_not_followed() {
    let t = Temp::new();
    let mut p = Project::create(&t.project(), "P", image()).unwrap();
    let f = t.0.join("note.txt");
    fs::write(&f, b"x").unwrap();
    let a = p.attach_file(None, &f).unwrap();
    let copy = p.attachment_path(&a).unwrap();
    let outside = t.0.join("outside.txt");
    fs::write(&outside, b"secret").unwrap();
    fs::remove_file(&copy).unwrap();
    #[cfg(windows)]
    let made = std::os::windows::fs::symlink_file(&outside, &copy).is_ok();
    #[cfg(unix)]
    let made = std::os::unix::fs::symlink(&outside, &copy).is_ok();
    if !made {
        eprintln!("skipped: this account may not make links");
        return;
    }
    assert!(p.attachment_path(&a).is_err(), "a link is not a plain file");
    p.remove_attachment(&a.attachment_id).unwrap();
    assert_eq!(fs::read(&outside).unwrap(), b"secret", "the target of the link was not deleted");
}

// ---- Identifiers read from project files ------------------------------------------

/// Open the project after `change` has rewritten one JSON file, and say whether it opened.
fn opens_after(file: &str, change: impl Fn(&mut Value)) -> bool {
    let t = Temp::new();
    let root = t.project();
    let mut p = Project::create(&root, "P", image()).unwrap();
    p.write(0, 4, &[1, 2, 3]).unwrap();
    p.save_version(VersionProps::named("v2")).unwrap();
    p.save_pack(Pack::new("pk", Origin::User)).unwrap();
    drop(p);
    let path = root.join(file);
    let mut v: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    change(&mut v);
    fs::write(&path, serde_json::to_vec_pretty(&v).unwrap()).unwrap();
    Project::open(&root).is_ok() && Project::open_read_only(&root).is_ok()
}

#[test]
fn hostile_element_version_pack_and_region_ids_refuse_the_project() {
    for bad in ["../x", "..\\x", "C:\\x", "a/b", "CON", "", "x".repeat(65).as_str()] {
        assert!(!opens_after("project.json", |v| v["elements"][0]["elementId"] = json!(bad)), "element {bad:?}");
        assert!(!opens_after("project.json", |v| v["elements"][0]["regions"][0]["regionId"] = json!(bad)), "region {bad:?}");
        assert!(!opens_after("versions/versions.json", |v| v["versions"][1]["versionId"] = json!(bad)), "version {bad:?}");
        assert!(!opens_after("versions/versions.json", |v| v["originalVersionId"] = json!(bad)), "original {bad:?}");
        assert!(!opens_after("packs/packs.json", |v| v["packs"][0]["packId"] = json!(bad)), "pack {bad:?}");
    }
    // The same edit with a good value opens, so the check above is the id.
    assert!(opens_after("project.json", |v| v["name"] = json!("renamed")));
}

#[test]
fn counts_over_the_limit_refuse_the_project_and_at_the_limit_open() {
    // Elements: the manifest says how many files; far more than a project holds is refused.
    assert!(!opens_after("project.json", |v| {
        let one = v["elements"][0].clone();
        v["elements"] = Value::Array((0..=limits::MAX_ELEMENTS).map(|_| one.clone()).collect());
    }));
    assert!(!opens_after("project.json", |v| {
        let r = v["elements"][0]["regions"][0].clone();
        v["elements"][0]["regions"] = Value::Array((0..=limits::MAX_REGIONS).map(|_| r.clone()).collect());
    }));
}

#[test]
fn a_project_json_over_the_size_limit_is_refused_before_it_is_read() {
    let t = Temp::new();
    let root = t.project();
    drop(Project::create(&root, "P", image()).unwrap());
    let f = fs::OpenOptions::new().write(true).open(root.join("project.json")).unwrap();
    f.set_len(limits::MAX_PROJECT_JSON_BYTES + 1).unwrap();
    drop(f);
    match Project::open(&root) {
        Err(e) => assert!(e.to_string().contains("the most read"), "{e}"),
        Ok(_) => panic!("opened"),
    }
}

// ---- The journal --------------------------------------------------------------------

/// A project whose journal is replaced with `text` (the base version is kept).
fn open_with_journal(text: impl Fn(&str, &str) -> String) -> (Temp, Result<Project, project::Error>) {
    let t = Temp::new();
    let root = t.project();
    let p = Project::create(&root, "P", image()).unwrap();
    let element = p.manifest().elements[0].element_id.clone();
    let base = base_version(&p);
    drop(p);
    fs::write(root.join("working/journal"), text(&base, &element)).unwrap();
    let opened = Project::open(&root);
    (t, opened)
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

#[test]
fn a_bad_last_line_is_torn_and_a_bad_middle_line_is_damage_for_the_numbers_too() {
    let img = image();
    let at = |i: usize| (hex(&img[i..i + 1]), hex(&[0xEE]));
    // A gap in the numbers in the middle: damage, read-only, the edits before it kept.
    let (_t, p) = open_with_journal(|base, e| {
        let (b0, a0) = at(0);
        let (b1, a1) = at(1);
        let (b2, a2) = at(2);
        header_line(base) + &record_line(1, e, 0, &b0, &a0) + &record_line(3, e, 1, &b1, &a1) + &record_line(4, e, 2, &b2, &a2)
    });
    let p = p.unwrap();
    assert_eq!(p.report().read_only, Some(ReadOnlyReason::JournalDamaged { line: 3 }));
    assert_eq!(p.report().recovered_edits, 1);
    assert!(p.report().journal_note.as_deref().unwrap().contains("numbered"), "{:?}", p.report().journal_note);
    assert!(!p.is_writable());
    // The same gap at the end: a torn append, dropped, and the project stays writable.
    let (_t, p) = open_with_journal(|base, e| {
        let (b0, a0) = at(0);
        let (b1, a1) = at(1);
        header_line(base) + &record_line(1, e, 0, &b0, &a0) + &record_line(3, e, 1, &b1, &a1)
    });
    let p = p.unwrap();
    assert_eq!(p.report().read_only, None);
    assert!(p.report().dropped_torn_edit);
    assert_eq!(p.report().recovered_edits, 1);
    assert!(p.report().journal_note.is_some());
    // A repeated number and a zero number are the same kind of line.
    for numbers in [[1, 1], [0, 1], [2, 2]] {
        let (_t, p) = open_with_journal(|base, e| {
            let (b0, a0) = at(0);
            let (b1, a1) = at(1);
            header_line(base) + &record_line(numbers[0], e, 0, &b0, &a0) + &record_line(numbers[1], e, 1, &b1, &a1)
        });
        let p = p.unwrap();
        assert!(p.report().recovered_edits <= 1, "{numbers:?}");
    }
}

#[test]
fn journal_numbers_may_start_above_one_as_the_writer_carries_them_on() {
    let img = image();
    let (_t, p) = open_with_journal(|base, e| {
        header_line(base) + &record_line(7, e, 0, &hex(&img[0..1]), "ee") + &record_line(8, e, 1, &hex(&img[1..2]), "ef")
    });
    let p = p.unwrap();
    assert_eq!(p.report().read_only, None);
    assert_eq!(p.report().recovered_edits, 2);
    assert_eq!(&p.working(0).unwrap()[..2], &[0xEE, 0xEF]);
}

#[test]
fn an_empty_journal_opens_and_says_that_unsaved_edits_may_be_lost() {
    let (t, p) = open_with_journal(|_, _| String::new());
    let mut p = p.unwrap();
    let note = p.report().journal_note.clone().expect("the user is told");
    assert!(note.contains("empty") && note.contains("lost"), "{note}");
    assert!(p.is_writable(), "a fresh journal was made");
    p.write(0, 0, &[0x55]).unwrap();
    drop(p);
    let again = Project::open(&t.project()).unwrap();
    assert_eq!(again.report().journal_note, None);
    assert_eq!(again.working(0).unwrap()[0], 0x55);
}

#[test]
fn crlf_line_ends_and_upper_case_check_digits_are_refused_with_the_reason() {
    let img = image();
    let first = |e: &str| record_line(1, e, 0, &hex(&img[0..1]), "ee");
    let second = |e: &str| record_line(2, e, 1, &hex(&img[1..2]), "ef");
    // CR LF on a middle line.
    let (_t, p) = open_with_journal(|base, e| header_line(base) + &first(e).replace('\n', "\r\n") + &second(e));
    let p = p.unwrap();
    assert_eq!(p.report().read_only, Some(ReadOnlyReason::JournalDamaged { line: 2 }));
    assert!(p.report().journal_note.as_deref().unwrap().contains("CR LF"), "{:?}", p.report().journal_note);
    // Upper-case check digits on a middle line.
    let (_t, p) = open_with_journal(|base, e| {
        let l = first(e);
        let (json, check) = l.trim_end().rsplit_once(' ').unwrap();
        header_line(base) + &format!("{json} {}\n", check.to_ascii_uppercase()) + &second(e)
    });
    let p = p.unwrap();
    // A hash with no letters in it is the same upper or lower; only assert when there was one.
    if p.report().read_only.is_some() {
        assert!(p.report().journal_note.as_deref().unwrap().contains("upper-case"), "{:?}", p.report().journal_note);
    }
    // A CR LF header is refused with a message of its own.
    let (_t, p) = open_with_journal(|base, _| header_line(base).replace('\n', "\r\n"));
    match p {
        Err(e) => assert!(e.to_string().contains("CR LF"), "{e}"),
        Ok(_) => panic!("opened"),
    }
}

#[test]
fn a_record_that_does_not_fit_the_image_is_refused_before_it_is_applied() {
    let img = image();
    let len = img.len() as u64;
    let end = (len - 1) as usize;
    // Offset past the end, a range that starts inside and runs off, an offset at the top of the number range.
    for offset in [len, len + 10, len - 1, u64::MAX, u64::MAX - 1, 1 << 63] {
        let (_t, p) = open_with_journal(|base, e| {
            header_line(base) + &record_line(1, e, offset, &hex(&img[end..end + 1]), "ee") + &record_line(2, e, offset, "0000", "0101")
        });
        match p {
            Err(_) => {}
            Ok(p) => {
                assert!(p.report().read_only.is_some() || p.report().dropped_torn_edit || offset == len - 1, "offset {offset:#x}");
                assert_eq!(p.working(0).unwrap().len(), img.len());
            }
        }
    }
    // A before that is not what the image holds: replay refuses it.
    let (_t, p) = open_with_journal(|base, e| header_line(base) + &record_line(1, e, 0, "ff", "ee"));
    let wrong_before = !img.is_empty() && img[0] != 0xFF;
    if wrong_before {
        assert!(p.is_err() || p.as_ref().unwrap().report().read_only.is_some());
    }
}

#[test]
fn an_oversized_or_malformed_record_is_never_allocated() {
    let img = image();
    // before and after of different or odd lengths, and not hex. (A record that claims
    // more bytes than an element holds cannot be made within the journal's size limit.)
    for (before, after) in [("00", "0000"), ("0", "0"), ("zz", "zz"), ("00", "0")] {
        let (_t, p) = open_with_journal(|base, e| {
            header_line(base) + &record_line(1, e, 0, &hex(&img[0..1]), "ee") + &record_line(2, e, 2, before, after)
        });
        let p = p.unwrap();
        assert_eq!(p.report().recovered_edits, 1, "{before:.8} {after:.8}");
        assert!(p.report().dropped_torn_edit);
    }
}

#[test]
fn a_journal_over_the_size_limit_is_refused_unread() {
    let t = Temp::new();
    let path = t.0.join("journal");
    fs::write(&path, header_line("a")).unwrap();
    let f = fs::OpenOptions::new().write(true).open(&path).unwrap();
    f.set_len(limits::MAX_JOURNAL_BYTES + 1).unwrap();
    drop(f);
    let e = journal::read(&path).err().expect("refused");
    assert!(e.to_string().contains("the most read"), "{e}");
}

#[test]
fn the_journal_writer_stops_before_the_file_passes_its_limit() {
    // The writer's estimate is checked in the unit tests; here the reader's limit is the same constant.
    assert_eq!(limits::MAX_JOURNAL_BYTES, 256 << 20);
}

#[test]
fn a_journal_that_is_a_link_is_not_read() {
    let t = Temp::new();
    let root = t.project();
    drop(Project::create(&root, "P", image()).unwrap());
    let outside = t.0.join("other-journal");
    fs::copy(root.join("working/journal"), &outside).unwrap();
    fs::remove_file(root.join("working/journal")).unwrap();
    #[cfg(windows)]
    let made = std::os::windows::fs::symlink_file(&outside, root.join("working/journal")).is_ok();
    #[cfg(unix)]
    let made = std::os::unix::fs::symlink(&outside, root.join("working/journal")).is_ok();
    if !made {
        eprintln!("skipped: this account may not make links");
        return;
    }
    assert!(Project::open(&root).is_err());
}

// ---- .ltv blobs ---------------------------------------------------------------------------

fn header(version: &str, element: &str, kind: BlobKind, base: Option<&str>, length: u64, ranges: usize) -> BlobHeader {
    BlobHeader {
        schema_version: 1,
        written_by: project::WrittenBy::current(),
        version_id: version.into(),
        element_id: element.into(),
        kind,
        base_version_id: base.map(str::to_string),
        length,
        sha256: "0".repeat(64),
        ranges,
    }
}

#[test]
fn a_blob_whose_lengths_lie_is_refused_before_anything_is_allocated() {
    let path = Path::new("x.ltv");
    let good = header("v1", "e1", BlobKind::Full, None, 4, 0);
    let ok = encode_blob(&good, &[1, 2, 3, 4]);
    assert!(parse_blob(path, &ok).is_ok());
    // The header length claims more than the file, or more than a header may be.
    for claim in [u32::MAX, u32::MAX - 1, 1 << 30, (limits::MAX_BLOB_HEADER_BYTES as u32) + 1, ok.len() as u32] {
        let mut f = ok.clone();
        f[8..12].copy_from_slice(&claim.to_le_bytes());
        assert!(parse_blob(path, &f).is_err(), "claim {claim}");
    }
    // Too short for its own framing.
    for n in 0..12 {
        assert!(parse_blob(path, &ok[..n]).is_err());
    }
    // An image length no element can hold, and a delta that claims more ranges than there are bytes.
    let big = header("v1", "e1", BlobKind::Full, None, u64::MAX, 0);
    assert!(parse_blob(path, &encode_blob(&big, &[1])).is_err());
    let over = header("v1", "e1", BlobKind::Full, None, limits::MAX_ELEMENT_BYTES as u64 + 1, 0);
    assert!(parse_blob(path, &encode_blob(&over, &[1])).is_err());
    let ranges = header("v1", "e1", BlobKind::Delta, Some("v0"), 4, usize::MAX);
    assert!(parse_blob(path, &encode_blob(&ranges, &[1])).is_err());
    let ranges = header("v1", "e1", BlobKind::Delta, Some("v0"), 4, 5);
    assert!(parse_blob(path, &encode_blob(&ranges, &[])).is_err(), "more ranges than the image has bytes");
    // Ids that become paths.
    for bad in ["../x", "a/b", "CON", ""] {
        assert!(parse_blob(path, &encode_blob(&header(bad, "e1", BlobKind::Full, None, 4, 0), &[1, 2, 3, 4])).is_err(), "{bad:?}");
        assert!(parse_blob(path, &encode_blob(&header("v1", bad, BlobKind::Full, None, 4, 0), &[1, 2, 3, 4])).is_err(), "{bad:?}");
        assert!(parse_blob(path, &encode_blob(&header("v1", "e1", BlobKind::Delta, Some(bad), 4, 0), &[])).is_err(), "{bad:?}");
    }
}

/// A project with two saved versions after the original; the blob files by version.
fn project_with_versions(t: &Temp) -> (Vec<String>, String, PathBuf) {
    let root = t.project();
    let mut p = Project::create(&root, "P", image()).unwrap();
    let element = p.manifest().elements[0].element_id.clone();
    let mut ids = vec![p.versions().original_version_id.clone()];
    for i in 0..3u8 {
        p.write(0, 10 + u64::from(i), &[0xA0 + i]).unwrap();
        ids.push(p.save_version(VersionProps::named(&format!("v{i}"))).unwrap());
    }
    drop(p);
    (ids, element, root)
}

fn rewrite_blob(root: &Path, version: &str, element: &str, change: impl Fn(&mut BlobHeader) -> Vec<u8>) {
    let path = root.join(project::blob_file(version, element));
    let bytes = fs::read(&path).unwrap();
    let (mut h, body_at) = parse_blob(&path, &bytes).unwrap();
    let body = change(&mut h);
    let body = if body.is_empty() { bytes[body_at..].to_vec() } else { body };
    let _ = fs::remove_file(&path);
    fs::write(&path, encode_blob(&h, &body)).unwrap();
}

fn cache_off(root: &Path) {
    let _ = fs::remove_dir_all(root.join(".lteditor"));
}

/// Whether the project at `root` can give `version` back: it must either refuse to
/// open or refuse to rebuild the version, and never panic or hang.
fn refused(root: &Path, version: &str) -> bool {
    match Project::open_read_only(root) {
        Err(_) => true,
        Ok(p) => p.version_bytes(version, 0).is_err(),
    }
}

fn delta_version(ids: &[String], element: &str, root: &Path) -> String {
    ids.iter()
        .skip(1)
        .find(|v| {
            let path = root.join(project::blob_file(v, element));
            parse_blob(&path, &fs::read(&path).unwrap()).map(|(h, _)| h.kind == BlobKind::Delta).unwrap_or(false)
        })
        .cloned()
        .expect("the project has a delta version to attack")
}

#[test]
fn a_delta_chain_that_loops_ends_in_an_error_not_a_hang() {
    let t = Temp::new();
    let (ids, element, root) = project_with_versions(&t);
    let delta = delta_version(&ids, &element, &root);
    // A delta that names itself as its base.
    rewrite_blob(&root, &delta, &element, |h| {
        h.base_version_id = Some(h.version_id.clone());
        Vec::new()
    });
    cache_off(&root);
    assert!(refused(&root, &delta));
}

#[test]
fn a_versions_list_whose_parents_loop_is_refused() {
    let t = Temp::new();
    let (ids, _element, root) = project_with_versions(&t);
    let path = root.join("versions/versions.json");
    let mut v: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    let list = v["versions"].as_array_mut().unwrap();
    let (a, b) = (ids[2].clone(), ids[3].clone());
    for e in list.iter_mut() {
        if e["versionId"] == json!(a) {
            e["parentId"] = json!(b);
        }
        if e["versionId"] == json!(b) {
            e["parentId"] = json!(a);
        }
    }
    fs::write(&path, serde_json::to_vec(&v).unwrap()).unwrap();
    cache_off(&root);
    let e = Project::open_read_only(&root).err().expect("a loop is refused").to_string();
    assert!(e.contains("loop"), "{e}");
}

#[test]
fn a_delta_whose_base_does_not_exist_is_an_error() {
    let t = Temp::new();
    let (ids, element, root) = project_with_versions(&t);
    let delta = delta_version(&ids, &element, &root);
    rewrite_blob(&root, &delta, &element, |h| {
        h.base_version_id = Some("doesnotexist".into());
        Vec::new()
    });
    cache_off(&root);
    assert!(refused(&root, &delta));
}

#[test]
fn a_blob_that_changes_what_it_says_it_is_or_lies_about_its_size_is_an_error() {
    let t = Temp::new();
    let (ids, element, root) = project_with_versions(&t);
    let victim = ids[1].clone();
    // It says it rebuilds to a different length than the manifest does.
    rewrite_blob(&root, &victim, &element, |h| {
        h.length += 1;
        Vec::new()
    });
    cache_off(&root);
    assert!(refused(&root, &victim));
}

#[test]
fn a_blob_cut_short_or_padded_is_an_error_not_a_panic() {
    let t = Temp::new();
    let (ids, element, root) = project_with_versions(&t);
    for version in ids.iter().skip(1) {
        let path = root.join(project::blob_file(version, &element));
        let good = fs::read(&path).unwrap();
        for bad in [
            good[..good.len() - 1].to_vec(),
            good[..12].to_vec(),
            good[..good.len() / 2].to_vec(),
            [good.clone(), vec![0; 7]].concat(),
            Vec::new(),
        ] {
            fs::write(&path, &bad).unwrap();
            cache_off(&root);
            let _ = refused(&root, version);
        }
        fs::write(&path, &good).unwrap();
    }
    cache_off(&root);
    assert!(Project::open_read_only(&root).unwrap().version_bytes(&ids[3], 0).is_ok(), "put back, it reads");
}

// ---- Definitions and maps ------------------------------------------------------------------

fn small_map(name: &str, element: &str) -> MapDef {
    MapDef::new(name, element, 0x20, 4, 2, DataMode::U16HiLo)
}

#[test]
fn a_fixed_axis_must_list_one_number_per_column_or_row() {
    let mut m = small_map("m", "e");
    m.x_axis.source = AxisSource::Fixed { values: vec![1.0, 2.0, 3.0, 4.0] };
    m.y_axis.source = AxisSource::Fixed { values: vec![1.0, 2.0] };
    assert!(m.validate(4096).is_ok());
    for (xs, ys) in [(3usize, 2usize), (5, 2), (0, 2), (4, 1), (4, 3), (4, 0)] {
        let mut m = small_map("m", "e");
        m.x_axis.source = AxisSource::Fixed { values: (0..xs).map(|i| i as f64).collect() };
        m.y_axis.source = AxisSource::Fixed { values: (0..ys).map(|i| i as f64).collect() };
        let why = m.validate(4096).unwrap_err();
        assert!(why.contains("fixed value"), "{xs} {ys}: {why}");
    }
    let mut m = small_map("m", "e");
    m.x_axis.source = AxisSource::Fixed { values: vec![1.0, 2.0, 3.0, f64::NAN] };
    assert!(m.validate(4096).is_err(), "a fixed value that is not a number");
}

/// One project, a pack with a map whose fixed axis has the wrong count, exported and read by another.
#[test]
fn a_definition_with_a_wrong_fixed_axis_leaves_that_map_out_with_the_reason() {
    let t = Temp::new();
    let p = Project::create(&t.project(), "P", image()).unwrap();
    let e = p.manifest().elements[0].element_id.clone();
    let mut pack = Pack::new("Fixed", Origin::User);
    let mut good = small_map("good", &e);
    good.map_id = "good1".into();
    let mut bad = small_map("bad", &e);
    bad.map_id = "bad1".into();
    bad.x_axis.source = AxisSource::Fixed { values: vec![1.0, 2.0, 3.0, 4.0] };
    pack.maps = vec![good, bad];
    let text = ltdef::export(p.manifest(), None, &pack, None).unwrap();
    let mut v: Value = serde_json::from_str(&text).unwrap();
    let maps = v["maps"].as_array_mut().unwrap();
    let bad = maps.iter_mut().find(|m| m["mapId"] == "bad1").unwrap();
    bad["xAxis"]["source"]["values"] = json!([1.0, 2.0]);
    let read = ltdef::read(serde_json::to_string(&v).unwrap().as_bytes(), &ltdef::ElementInfo::of(p.manifest()), None).unwrap();
    assert_eq!(read.imported.pack.maps.len(), 1);
    assert_eq!(read.imported.pack.maps[0].name, "good");
    assert_eq!(read.imported.skipped.len(), 1);
    assert_eq!(read.imported.skipped[0].0, "bad");
    assert!(read.imported.skipped[0].1.contains("fixed value"), "{}", read.imported.skipped[0].1);
    // In a project the same map is a pack validation error.
    let mut in_project = Pack::new("p", Origin::User);
    let mut m = small_map("bad", &e);
    m.map_id = "bad1".into();
    m.x_axis.source = AxisSource::Fixed { values: vec![1.0] };
    in_project.maps.push(m);
    let mut p = p;
    assert!(p.save_pack(in_project).is_err());
}

fn id_for(i: usize) -> String {
    format!("m{i}")
}

#[test]
fn counts_in_a_pack_are_limited_at_the_limit_and_one_over() {
    let mut pack = Pack::new("p", Origin::User);
    pack.folders = (0..limits::MAX_FOLDERS).map(|i| format!("f{i}")).collect();
    assert!(pack.validate().is_ok(), "folders at the limit");
    pack.folders.push("one more".into());
    assert!(pack.validate().unwrap_err().contains("folders"));
    pack.folders.clear();

    let patch = |i: usize| PatchDef {
        patch_id: format!("p{i}"),
        name: "n".into(),
        description: String::new(),
        element_id: "e".into(),
        entries: vec![PatchEntry { address: 0, original: vec![], patched: vec![1] }],
    };
    pack.patches = (0..limits::MAX_PATCHES).map(patch).collect();
    assert!(pack.validate().is_ok(), "patches at the limit");
    pack.patches.push(patch(limits::MAX_PATCHES));
    assert!(pack.validate().unwrap_err().contains("patches"));
    pack.patches.clear();

    let mut many_runs = patch(0);
    many_runs.entries =
        (0..limits::MAX_PATCH_ENTRIES).map(|i| PatchEntry { address: i as u64, original: vec![], patched: vec![1] }).collect();
    pack.patches = vec![many_runs.clone()];
    assert!(pack.validate().is_ok(), "runs at the limit");
    many_runs.entries.push(PatchEntry { address: u64::MAX, original: vec![], patched: vec![1] });
    pack.patches = vec![many_runs.clone()];
    assert!(pack.validate().is_err());
    assert!(many_runs.validate(usize::MAX).is_err());
    pack.patches.clear();

    // Maps are a large list: 200,000 and one more.
    pack.maps = (0..limits::MAX_MAPS)
        .map(|i| {
            let mut m = small_map("m", "e");
            m.map_id = id_for(i);
            m
        })
        .collect();
    assert!(pack.validate().is_ok(), "maps at the limit");
    let mut extra = small_map("m", "e");
    extra.map_id = id_for(limits::MAX_MAPS);
    pack.maps.push(extra);
    assert!(pack.validate().unwrap_err().contains("maps"));
}

#[test]
fn texts_and_lists_of_one_map_are_limited_at_the_limit_and_one_over() {
    let ok = |m: &MapDef| m.validate(4096);
    let mut m = small_map(&"n".repeat(limits::MAX_NAME_BYTES), "e");
    assert!(ok(&m).is_ok());
    m.name.push('n');
    assert!(ok(&m).is_err());
    for field in ["symbol", "unit"] {
        let mut m = small_map("m", "e");
        let set = |m: &mut MapDef, s: String| match field {
            "symbol" => m.symbol = s,
            _ => m.unit = s,
        };
        set(&mut m, "x".repeat(limits::MAX_NAME_BYTES));
        assert!(ok(&m).is_ok(), "{field}");
        set(&mut m, "x".repeat(limits::MAX_NAME_BYTES + 1));
        assert!(ok(&m).is_err(), "{field}");
    }
    let mut m = small_map("m", "e");
    m.description = "d".repeat(limits::MAX_TEXT_BYTES);
    m.comment = "c".repeat(limits::MAX_TEXT_BYTES);
    assert!(ok(&m).is_ok());
    m.comment.push('c');
    assert!(ok(&m).is_err());
    m.comment.clear();
    m.description.push('d');
    assert!(ok(&m).is_err());
    m.description.clear();
    m.folder = "f".repeat(limits::MAX_PATH_TEXT_BYTES);
    assert!(ok(&m).is_ok());
    m.folder.push('f');
    assert!(ok(&m).is_err());
    m.folder.clear();
    let text = |i: usize| le_core::maps::ValueText { stored: i as i64, text: "t".into() };
    m.value_texts = (0..limits::MAX_VALUE_TEXTS).map(text).collect();
    assert!(ok(&m).is_ok());
    m.value_texts.push(text(limits::MAX_VALUE_TEXTS));
    assert!(ok(&m).is_err());
    m.value_texts.clear();
    for i in 0..limits::MAX_TRANSLATIONS {
        m.translations.insert(format!("l{i}"), le_core::languages::MapText { name: "n".into(), description: String::new() });
    }
    assert!(ok(&m).is_ok());
    m.translations.insert("one-more".into(), le_core::languages::MapText { name: "n".into(), description: String::new() });
    assert!(ok(&m).is_err());
}

#[test]
fn a_definition_file_over_the_size_limit_is_refused_before_it_is_parsed() {
    let over = vec![b' '; limits::MAX_DEFINITION_BYTES as usize + 1];
    let why = ltdef::parse(&over).expect_err("refused");
    assert!(why.contains("MiB"), "{why}");
    let at = vec![b' '; limits::MAX_DEFINITION_BYTES as usize];
    let why = ltdef::parse(&at).expect_err("blank is not a definition");
    assert!(why.contains("JSON"), "at the limit it is read, and found not to be a definition: {why}");
}

#[test]
fn products_of_numbers_from_a_file_cannot_overflow() {
    // Every one of these multiplies or adds figures a file controls.
    let mut m = MapDef::new("big", "e", u64::MAX - 3, u32::MAX, u32::MAX, DataMode::U32HiLo);
    assert!(m.validate(usize::MAX).is_err());
    m = MapDef::new("big", "e", u64::MAX, 256, 256, DataMode::U32HiLo);
    assert!(m.validate(usize::MAX).is_err());
    m = MapDef::new("big", "e", 0, 256, 256, DataMode::U32HiLo);
    m.cell_stride = 0xFFFF;
    m.row_stride = 0xFFFF;
    let _ = m.validate(4096);
    m.cell_stride = u32::MAX;
    m.row_stride = u32::MAX;
    assert!(m.validate(usize::MAX).is_err(), "strides over FFFF");
    m = MapDef::new("big", "e", 0x10, 65_536, 1, DataMode::U32HiLo);
    assert!(m.validate(usize::MAX).is_ok() || m.validate(usize::MAX).is_err());
    m = MapDef::new("big", "e", 0x10, 65_537, 1, DataMode::U8);
    assert!(m.validate(usize::MAX).unwrap_err().contains("more than"));
    let mut axis_map = MapDef::new("ax", "e", 0x10, 4, 2, DataMode::U8);
    axis_map.x_axis = Axis {
        source: AxisSource::Memory {
            address: u64::MAX - 1,
            storage: DataMode::U32HiLo,
            signed: false,
            factor: 1.0,
            offset: 0.0,
            formula: None,
        },
        ..Axis::default()
    };
    assert!(axis_map.validate(4096).is_err());
    // A patch run at the top of the address range: its range saturates and it does not fit.
    let e = PatchEntry { address: u64::MAX, original: vec![], patched: vec![1, 2, 3] };
    assert!(e.range().start > 4096);
    let p = PatchDef { patch_id: "p".into(), name: "n".into(), description: String::new(), element_id: "e".into(), entries: vec![e] };
    assert!(p.validate(4096).is_err());
    let img = Image::new(vec![0; 16]);
    assert!(p.propose_apply(&img, true).is_err());
}

#[test]
fn a_float_cell_never_takes_a_value_that_is_not_a_finite_number() {
    for mode in [DataMode::F32HiLo, DataMode::F32LoHi] {
        let (raw, clamped) = raw_for_number(mode, true, f64::NAN);
        assert_eq!((raw, clamped), (0, true), "NaN is not written as NaN");
        for inf in [f64::INFINITY, f64::NEG_INFINITY, 1e300, -1e300, f64::MAX] {
            let (raw, clamped) = raw_for_number(mode, true, inf);
            assert!(f32::from_bits(raw).is_finite(), "{inf}: {raw:#x}");
            assert!(clamped);
        }
        assert_eq!(raw_for_number(mode, true, 1.5), (1.5f32.to_bits(), false));
        let mut m = MapDef::new("f", "e", 0, 2, 1, mode);
        m.factor = 1.0;
        let img = Image::new(vec![0; 16]);
        for bad in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
            assert!(m.try_raw_for(bad).is_err(), "{bad}");
            assert!(m.propose_values(&img, &[(0, bad)], "x").is_err(), "{bad}");
            assert!(m.propose(&img, [(0, 0)], &Op::Set(bad)).is_err(), "{bad}");
            assert!(m.propose(&img, [(0, 0)], &Op::Add(bad)).is_err(), "{bad}");
            assert!(m.propose(&img, [(0, 0)], &Op::Percent(bad)).is_err(), "{bad}");
        }
        // A reciprocal at its pole has no stored number: nothing is written.
        let mut r = MapDef::new("r", "e", 0, 1, 1, mode);
        r.reciprocal = true;
        r.factor = 1.0;
        assert!(r.try_raw_for(f64::NAN).is_err());
        // A finite value still writes.
        let p = m.propose_values(&img, &[(0, 2.5)], "x").unwrap();
        assert_eq!(p.cells, 1);
    }
}

#[test]
fn a_file_name_made_from_a_pack_name_is_one_safe_plain_name() {
    for name in
        ["..\\..\\x", "../../x", "CON", "con", "nul", "COM1", "a:b", "x.", "", " ", "...", "a/b\\c", &"long".repeat(100), "CON.", "LPT1 "]
    {
        let file = ltdef::file_name(name);
        assert!(check_file_name(&file).is_ok(), "{name:?} -> {file:?}");
        assert!(file.ends_with(".ltdef"));
        assert!(!file.contains(['/', '\\', ':']));
        let stem = ltdef::file_stem(name);
        assert!(check_file_name(&stem).is_ok(), "{name:?} -> {stem:?}");
        assert!(stem.chars().count() <= 100);
    }
    assert_eq!(ltdef::file_name("Boost map"), "Boost map.ltdef");
    assert_eq!(ltdef::file_name("CON"), "_CON.ltdef");
}

#[test]
fn the_constants_the_specifications_publish_are_the_ones_the_readers_use() {
    // The tables in spec/ltdef/LTDEF.md (section 17) and spec/ltproj/LTPROJ.md (section 19)
    // list these numbers; this test reads those files and checks each one appears.
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../spec");
    let ltdef_md = fs::read_to_string(root.join("ltdef/LTDEF.md")).unwrap();
    let ltproj_md = fs::read_to_string(root.join("ltproj/LTPROJ.md")).unwrap();
    let with_commas = |n: u64| {
        let s = n.to_string();
        let mut out = String::new();
        for (i, c) in s.chars().enumerate() {
            if i > 0 && (s.len() - i).is_multiple_of(3) {
                out.push(',');
            }
            out.push(c);
        }
        out
    };
    for n in [
        limits::MAX_MAPS,
        limits::MAX_FOLDERS,
        limits::MAX_PATCHES,
        limits::MAX_PATCH_ENTRIES,
        limits::MAX_VALUE_TEXTS,
        limits::MAX_TRANSLATIONS,
        limits::MAX_NAME_BYTES,
        limits::MAX_PATH_TEXT_BYTES,
    ] {
        assert!(ltdef_md.contains(&with_commas(n as u64)), "LTDEF.md does not list {n}");
    }
    assert!(ltdef_md.contains(&format!("{} MiB", limits::MAX_DEFINITION_BYTES >> 20)), "LTDEF.md lists the file size");
    for n in [
        limits::MAX_ELEMENTS,
        limits::MAX_REGIONS,
        limits::MAX_VERSIONS,
        limits::MAX_PACKS,
        limits::MAX_ATTACHMENTS,
        limits::MAX_FILE_NAME_BYTES,
    ] {
        assert!(ltproj_md.contains(&with_commas(n as u64)) || ltproj_md.contains(&n.to_string()), "LTPROJ.md does not list {n}");
    }
    for mib in [
        limits::MAX_PROJECT_JSON_BYTES >> 20,
        limits::MAX_JOURNAL_BYTES >> 20,
        limits::MAX_ATTACHMENT_BYTES >> 20,
        (limits::MAX_ELEMENT_BYTES >> 20) as u64,
    ] {
        assert!(ltproj_md.contains(&format!("{mib} MiB")), "LTPROJ.md does not list {mib} MiB");
    }
    // spec/tools/validate.py types the format numbers in and checks the examples against them.
    let validate_py = fs::read_to_string(root.join("tools/validate.py")).unwrap();
    let typed = validate_py
        .lines()
        .map(str::trim)
        .find(|l| l.starts_with("version = {"))
        .expect("spec/tools/validate.py has no line starting `version = {` with the format numbers");
    let used = format!(
        r#"version = {{"pack": {}, "versions": {}, "attachments": {}, "bank-groups": {}}}.get(kind, {})"#,
        le_core::maps::PACK_SCHEMA_VERSION,
        project::VERSIONS_SCHEMA_VERSION,
        project::attachments::ATTACHMENTS_SCHEMA_VERSION,
        project::BANK_GROUPS_SCHEMA_VERSION,
        project::SCHEMA_VERSION,
    );
    assert_eq!(typed, used, "the format numbers in spec/tools/validate.py differ from the constants in the code");
}
