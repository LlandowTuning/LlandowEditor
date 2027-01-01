//! Change project size: every version of an element grows or shrinks at the
//! start or the end, and everything that points into it moves with the data.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use le_core::DataMode;
use le_core::maps::{AxisSource, MapDef, Origin, Pack};
use le_core::notes::{NoteKind, Notes};
use le_core::project::backup::{BACKUP_RECORD, BACKUPS};
use le_core::project::fsio::sha256_hex;
use le_core::project::{Bookmark, Error, MAX_ELEMENT_BYTES, Project, Resize, ResizeReport, VersionProps, sum8};

/// A fresh folder for one test, removed when dropped.
struct Temp(PathBuf);

impl Temp {
    fn new() -> Self {
        let dir = std::env::temp_dir().join(format!("lt-resize-test-{}", uuid_like()));
        fs::create_dir_all(&dir).unwrap();
        Temp(dir)
    }

    fn project(&self, name: &str) -> PathBuf {
        self.0.join(format!("{name}.ltproj"))
    }
}

impl Drop for Temp {
    fn drop(&mut self) {
        unlock(&self.0);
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

/// Clear read-only flags so the folder can be removed.
fn unlock(p: &Path) {
    for e in fs::read_dir(p).into_iter().flatten().flatten() {
        if e.file_type().unwrap().is_dir() {
            unlock(&e.path());
        } else {
            let mut perms = fs::metadata(e.path()).unwrap().permissions();
            #[allow(clippy::permissions_set_readonly_false)]
            perms.set_readonly(false);
            let _ = fs::set_permissions(e.path(), perms);
        }
    }
}

fn copy_dir(from: &Path, to: &Path) {
    fs::create_dir_all(to).unwrap();
    for e in fs::read_dir(from).unwrap().flatten() {
        let name = e.file_name();
        if name == ".lteditor" {
            continue;
        }
        if e.file_type().unwrap().is_dir() {
            copy_dir(&e.path(), &to.join(&name));
        } else {
            fs::copy(e.path(), to.join(&name)).unwrap();
        }
    }
}

type Snapshot = BTreeMap<String, Vec<u8>>;

/// Every file of a project except the cache and the backups.
fn snapshot(root: &Path) -> Snapshot {
    fn walk(root: &Path, dir: &Path, out: &mut Snapshot) {
        for e in fs::read_dir(dir).unwrap().flatten() {
            let rel = e.path().strip_prefix(root).unwrap().to_string_lossy().replace('\\', "/");
            if rel == ".lteditor" || rel == BACKUPS {
                continue;
            }
            if e.file_type().unwrap().is_dir() {
                walk(root, &e.path(), out);
            } else {
                out.insert(rel, fs::read(e.path()).unwrap());
            }
        }
    }
    let mut out = BTreeMap::new();
    walk(root, root, &mut out);
    out
}

/// A snapshot with `summary.json`'s rewrite time taken out, to compare two runs.
fn comparable(mut s: Snapshot) -> Snapshot {
    if let Some(bytes) = s.get_mut("summary.json") {
        let mut v: serde_json::Value = serde_json::from_slice(bytes).unwrap();
        v.as_object_mut().unwrap().remove("modifiedAt");
        *bytes = serde_json::to_vec(&v).unwrap();
    }
    s
}

fn json(bytes: &[u8]) -> serde_json::Value {
    serde_json::from_slice(bytes).unwrap()
}

const LEN: usize = 64 * 1024;

fn sample() -> Vec<u8> {
    le_core::synthetic_image(LEN, 0x5EED)
}

/// The change a resize makes, written out plainly.
fn resized(old: &[u8], r: Resize) -> Vec<u8> {
    let mut out = Vec::new();
    let start = if r.front < 0 { (-r.front) as usize } else { 0 };
    let end = if r.back < 0 { old.len() - (-r.back) as usize } else { old.len() };
    out.extend(std::iter::repeat_n(r.fill, r.front.max(0) as usize));
    out.extend_from_slice(&old[start..end]);
    out.extend(std::iter::repeat_n(r.fill, r.back.max(0) as usize));
    out
}

/// Every version's bytes, by ID.
fn all_bytes(p: &Project) -> BTreeMap<String, Vec<u8>> {
    p.versions().versions.iter().map(|v| (v.version_id.clone(), p.rebuild_version(&v.version_id, 0).unwrap())).collect()
}

/// A project with a version tree:
///
/// ```text
/// Original (first import)
/// ├── A ── B (marked Original)
/// │   └── D (a full copy: most bytes changed)
/// └── C (the working copy's base: edits saved as a version)
/// ```
fn tree(root: &Path) -> Project {
    let mut p = Project::create(root, "Resize", sample()).unwrap();
    let first = p.root_version_id().to_string();
    p.write(0, 0x100, &[1, 2, 3, 4]).unwrap();
    p.write(0, LEN as u64 - 2, &[9, 9]).unwrap();
    let a = p.save_version(VersionProps::named("A")).unwrap();
    p.write(0, 0x2000, &[0xAB; 32]).unwrap();
    let b = p.save_version(VersionProps::named("B")).unwrap();
    let mut d = p.version_bytes(&a, 0).unwrap().to_vec();
    for x in d.iter_mut().step_by(2) {
        *x = x.wrapping_add(1);
    }
    p.import_version(&a, 0, d, VersionProps::named("D")).unwrap();
    p.switch_working_copy(&first).unwrap();
    p.write(0, 0x8000, &[0x55; 8]).unwrap();
    p.write(0, 3, &[0x77]).unwrap();
    p.save_version(VersionProps::named("C")).unwrap();
    p.set_original(&b).unwrap();
    assert!(!p.has_unsaved_edits());
    p
}

fn by_name(p: &Project, name: &str) -> String {
    p.versions().versions.iter().find(|v| v.name == name).unwrap().version_id.clone()
}

/// The header of a stored version file.
fn blob_header(root: &Path, version_id: &str, element_id: &str) -> serde_json::Value {
    let file = fs::read(root.join(le_core::project::blob_file(version_id, element_id))).unwrap();
    let len = u32::from_le_bytes(file[8..12].try_into().unwrap()) as usize;
    json(&file[12..12 + len])
}

/// Resize, then check every version both in this instance and after opening
/// again: the bytes are the old bytes with the change applied, each rebuilds
/// to its recorded hash, and the sums, lengths and first import follow.
fn resize_and_check(root: &Path, mut p: Project, r: Resize) -> ResizeReport {
    let old = all_bytes(&p);
    let old_len = p.manifest().elements[0].length;
    let kinds: BTreeMap<String, serde_json::Value> = {
        let e = p.manifest().elements[0].element_id.clone();
        let first = p.root_version_id().to_string();
        old.keys().filter(|v| **v != first).map(|v| (v.clone(), blob_header(root, v, &e)["kind"].clone())).collect()
    };
    let report = p.resize_element(0, r).unwrap();
    let want: BTreeMap<String, Vec<u8>> = old.iter().map(|(id, b)| (id.clone(), resized(b, r))).collect();
    let new_len = want.values().next().unwrap().len() as u64;
    assert_eq!(report.old_length, old_len);
    assert_eq!(report.new_length, new_len);
    assert_eq!(report.versions, old.len());
    let check = |p: &Project| {
        assert_eq!(p.manifest().elements[0].length, new_len);
        assert_eq!(p.verify_versions().unwrap(), want.len(), "every version rebuilds to its recorded hash");
        for (id, bytes) in &want {
            assert_eq!(p.version_bytes(id, 0).unwrap().as_slice(), bytes.as_slice(), "version {id}");
            assert_eq!(p.rebuild_version(id, 0).unwrap(), *bytes, "version {id}, from storage");
            let h = &p.version(id).unwrap().elements[&p.manifest().elements[0].element_id];
            assert_eq!((h.length, h.sha256.clone()), (new_len, sha256_hex(bytes)));
            let s = p.version_sum8(id, 0).unwrap();
            assert_eq!(s.sum, sum8(bytes), "the 8-bit sum follows the new bytes");
        }
        let base = p.versions().working_base_version_id.clone();
        assert_eq!(p.working(0).unwrap(), want[&base].as_slice(), "the working copy follows");
        assert_eq!(p.working_base(0).unwrap(), want[&base].as_slice());
        let original = p.versions().original_version_id.clone();
        assert_eq!(p.original(0).unwrap(), want[&original].as_slice());
        assert!(!p.has_unsaved_edits() && !p.has_working_changes());
        let e = &p.manifest().elements[0];
        let first = fs::read(p.root().join("elements").join(format!("{}.bin", e.element_id))).unwrap();
        assert_eq!(first, want[p.root_version_id()]);
        assert_eq!(e.sha256, sha256_hex(&first));
        assert_eq!(e.regions[0].length, new_len, "the region over the whole element still covers it");
        assert!(fs::metadata(p.root().join("elements").join(format!("{}.bin", e.element_id))).unwrap().permissions().readonly());
        let summary = json(&fs::read(p.root().join("summary.json")).unwrap());
        assert_eq!(summary["elements"][0]["length"], new_len);
    };
    check(&p);
    drop(p);
    let p = Project::open(root).unwrap();
    assert!(p.is_writable());
    check(&p);
    // Full copies stay full copies and deltas stay deltas.
    let e = p.manifest().elements[0].element_id.clone();
    for (v, kind) in &kinds {
        assert_eq!(blob_header(root, v, &e)["kind"], *kind, "version {v}");
    }
    report
}

#[test]
fn grows_at_the_front_with_a_fill() {
    let t = Temp::new();
    let root = t.project("p");
    let p = Project::create(&root, "p", sample()).unwrap();
    let r = resize_and_check(&root, p, Resize { front: 0x100, back: 0, fill: 0xFF });
    assert_eq!(r.new_length, LEN as u64 + 0x100);
    let p = Project::open(&root).unwrap();
    assert!(p.working(0).unwrap()[..0x100].iter().all(|&b| b == 0xFF));
    assert_eq!(&p.working(0).unwrap()[0x100..], &sample()[..]);
}

#[test]
fn grows_at_the_end_with_a_fill() {
    let t = Temp::new();
    let root = t.project("p");
    let r = resize_and_check(&root, tree(&root), Resize { front: 0, back: 0x1234, fill: 0xAA });
    assert_eq!(r.new_length, LEN as u64 + 0x1234);
    assert_eq!(r.maps_moved, 0);
}

#[test]
fn cuts_at_the_front() {
    let t = Temp::new();
    let root = t.project("p");
    let r = resize_and_check(&root, tree(&root), Resize { front: -0x100, back: 0, fill: 0 });
    assert_eq!(r.new_length, LEN as u64 - 0x100);
}

#[test]
fn cuts_at_the_end() {
    let t = Temp::new();
    let root = t.project("p");
    resize_and_check(&root, tree(&root), Resize { front: 0, back: -0x1000, fill: 0 });
}

#[test]
fn every_version_of_a_tree_is_changed_the_same_way() {
    let t = Temp::new();
    let root = t.project("p");
    let p = tree(&root);
    assert_eq!(p.versions().versions.len(), 5);
    let e = p.manifest().elements[0].element_id.clone();
    assert_eq!(blob_header(&root, &by_name(&p, "D"), &e)["kind"], "full");
    assert_eq!(blob_header(&root, &by_name(&p, "B"), &e)["kind"], "delta");
    // Cut at the start and grow at the end in one go.
    resize_and_check(&root, p, Resize { front: -0x10, back: 0x30, fill: 0x5A });
    // And back the other way.
    let p = Project::open(&root).unwrap();
    resize_and_check(&root, p, Resize { front: 0x10, back: -0x30, fill: 0 });
}

fn map(name: &str, element: &str, address: u64) -> MapDef {
    MapDef::new(name, element, address, 4, 4, DataMode::U16LoHi)
}

fn memory_axis(address: u64) -> AxisSource {
    AxisSource::Memory { address, storage: DataMode::U16LoHi, signed: false, factor: 1.0, offset: 0.0, formula: None }
}

#[test]
fn maps_and_axes_move_and_a_map_in_a_cut_part_is_removed() {
    let t = Temp::new();
    let root = t.project("p");
    let mut p = Project::create(&root, "p", sample()).unwrap();
    let e = p.manifest().elements[0].element_id.clone();
    let mut pack = Pack::new("Maps", Origin::User);
    let mut kept = map("Kept", &e, 0x400);
    kept.x_axis.source = memory_axis(0x3F0);
    kept.y_axis.source = memory_axis(0x500);
    pack.maps.push(kept);
    pack.maps.push(map("At the start", &e, 0x10));
    let mut axis_cut = map("Axis cut", &e, 0x200);
    axis_cut.x_axis.source = memory_axis(0xF8);
    pack.maps.push(axis_cut);
    pack.maps.push(map("At the end", &e, LEN as u64 - 32));
    let pack_id = pack.pack_id.clone();
    p.save_pack(pack).unwrap();
    let mut other = Pack::new("Other", Origin::User);
    other.maps.push(map("Elsewhere", &e, 0x800));
    p.save_pack(other).unwrap();

    let r = Resize { front: -0x100, back: 0, fill: 0 };
    let preview = p.resize_preview(0, r).unwrap();
    let report = p.resize_element(0, r).unwrap();
    assert_eq!(report.maps_removed, vec!["At the start".to_string(), "Axis cut".to_string()]);
    assert_eq!(report.maps_moved, 3);
    assert_eq!((preview.maps_moved, &preview.maps_removed), (report.maps_moved, &report.maps_removed));

    for p in [&p, &Project::open_read_only(&root).unwrap()] {
        let pack = p.pack(&pack_id).unwrap();
        let names: Vec<&str> = pack.maps.iter().map(|m| m.name.as_str()).collect();
        assert_eq!(names, ["Kept", "At the end"]);
        let k = &pack.maps[0];
        assert_eq!(k.address, 0x300);
        assert_eq!(k.x_axis.source, memory_axis(0x2F0));
        assert_eq!(k.y_axis.source, memory_axis(0x400));
        assert_eq!(pack.maps[1].address, LEN as u64 - 32 - 0x100);
        let other = p.pack_list().find(|(x, _)| x.name == "Other").unwrap().0;
        assert_eq!(other.maps[0].address, 0x700);
    }
    // The pack still passes the checks a save makes.
    let pack = p.pack(&pack_id).unwrap().clone();
    p.save_pack(pack).unwrap();

    // Cut at the end: the last map goes, nothing moves.
    let report = p.resize_element(0, Resize { front: 0, back: -0x100, fill: 0 }).unwrap();
    assert_eq!(report.maps_removed, vec!["At the end".to_string()]);
    assert_eq!(report.maps_moved, 0);
    let p = Project::open(&root).unwrap();
    assert_eq!(p.pack(&pack_id).unwrap().maps.len(), 1);
}

#[test]
fn value_tables_and_formulas_stay_valid_when_maps_move_or_go() {
    use le_core::maps::{Formula, ValueEntry, ValueTable};
    let t = Temp::new();
    let root = t.project("p");
    let mut p = Project::create(&root, "p", sample()).unwrap();
    let e = p.manifest().elements[0].element_id.clone();
    let mut pack = Pack::new("Tables", Origin::User);
    let mut kept = map("Kept", &e, 0x400);
    kept.value_table = Some("gear".into());
    let mut cut = map("Cut", &e, 0x10);
    cut.value_table = Some("gear".into());
    let mut curve = map("Curve", &e, 0x600);
    curve.set_formula(Some(Formula::new("x * x / 10", None)));
    curve.x_axis.source = AxisSource::Memory {
        address: 0x5F0,
        storage: DataMode::U16LoHi,
        signed: false,
        factor: 1.0,
        offset: 0.0,
        formula: Some(Formula::new("x * 2", None)),
    };
    pack.maps.push(kept);
    pack.maps.push(cut);
    pack.maps.push(curve);
    pack.value_tables.push(ValueTable { entries: vec![ValueEntry::new(0, Some(9), "Low {value}")], ..ValueTable::new("gear", "Gear") });
    // A table the maps that stay do not use, and the one the cut map names: both stay in the pack.
    pack.value_tables.push(ValueTable::new("spare", ""));
    let pack_id = pack.pack_id.clone();
    p.save_pack(pack).unwrap();

    let report = p.resize_element(0, Resize { front: -0x100, back: 0, fill: 0 }).unwrap();
    assert_eq!(report.maps_removed, vec!["Cut".to_string()]);
    for p in [&p, &Project::open_read_only(&root).unwrap()] {
        let pack = p.pack(&pack_id).unwrap();
        pack.validate().unwrap();
        assert_eq!(pack.value_tables.iter().map(|t| t.id.as_str()).collect::<Vec<_>>(), ["gear", "spare"]);
        let kept = pack.maps.iter().find(|m| m.name == "Kept").unwrap();
        assert_eq!((kept.address, kept.value_table.as_deref()), (0x300, Some("gear")));
        assert_eq!(kept.text_of(4).as_deref(), Some("Low 4"), "a map of an open project shows its table");
        let curve = pack.maps.iter().find(|m| m.name == "Curve").unwrap();
        assert_eq!(curve.address, 0x500);
        assert_eq!(curve.formula.as_ref().unwrap().to_shown(), "x * x / 10");
        let AxisSource::Memory { address, formula, .. } = &curve.x_axis.source else { panic!() };
        assert_eq!((*address, formula.as_ref().unwrap().to_shown()), (0x4F0, "x * 2"));
    }
}

#[test]
fn notes_and_bookmarks_move_or_are_dropped() {
    let t = Temp::new();
    let root = t.project("p");
    let mut p = Project::create(&root, "p", sample()).unwrap();
    let e = p.manifest().elements[0].element_id.clone();
    let mut notes = Notes::load(&mut p).unwrap();
    notes.add(&e, 0x10..0x14, "in the cut part", NoteKind::Note);
    notes.add(&e, 0xF0..0x110, "half cut", NoteKind::Note);
    notes.add(&e, 0x500..0x504, "moves", NoteKind::Marker);
    notes.save(&mut p).unwrap();
    // An entry this build does not understand is kept as it is.
    let mut entries = p.note_entries().unwrap();
    entries.push(serde_json::json!({ "something": "else", "offset": 5 }));
    p.set_note_entries(entries).unwrap();
    p.set_bookmarks(vec![Bookmark::in_file(1, &e, 0x20), Bookmark::in_file(2, &e, 0x600)]).unwrap();

    let report = p.resize_element(0, Resize { front: -0x100, back: 0, fill: 0 }).unwrap();
    assert_eq!(report.notes_removed, 2, "one note and one bookmark");
    assert_eq!(report.notes_moved, 3, "two notes and one bookmark");
    assert_eq!(p.bookmarks(), &[Bookmark::in_file(2, &e, 0x500)]);
    drop(p);

    let mut p = Project::open(&root).unwrap();
    assert_eq!(p.bookmarks(), &[Bookmark::in_file(2, &e, 0x500)]);
    let notes = Notes::load(&mut p).unwrap();
    let got: Vec<(&str, std::ops::Range<usize>)> = notes.all().iter().map(|n| (n.text.as_str(), n.range())).collect();
    assert_eq!(got, [("half cut", 0..0x10), ("moves", 0x400..0x404)]);
    assert_eq!(notes.others(), 1);

    // Growing at the front moves them the other way; nothing is dropped.
    let report = p.resize_element(0, Resize { front: 0x40, back: 0x40, fill: 0 }).unwrap();
    assert_eq!((report.notes_moved, report.notes_removed), (3, 0));
    assert_eq!(p.bookmarks(), &[Bookmark::in_file(2, &e, 0x540)]);
}

#[test]
fn checksum_blocks_and_identity_evidence_move() {
    use le_core::checksum::{Algorithm, Block, Order, Storage};
    let t = Temp::new();
    let root = t.project("p");
    let p = Project::create(&root, "p", sample()).unwrap();
    let e = p.manifest().elements[0].element_id.clone();
    let mut file = le_core::checksum::ChecksumsFile::new();
    file.blocks.push(Block::new(
        "kept",
        Algorithm::MULTIPOINT,
        vec![0x1000..0x2000],
        Storage { offset: 0x2000, order: Order::Little, with_complement: false },
    ));
    file.blocks.push(Block::new(
        "cut",
        Algorithm::MULTIPOINT,
        vec![0..0x1000],
        Storage { offset: 0x2000, order: Order::Little, with_complement: false },
    ));
    le_core::project::checksums::save(&root, &file).unwrap();
    let identity = serde_json::json!({
        "schemaVersion": 1, "elementId": e,
        "result": { "evidence": [
            { "kind": "BoschSoftware", "value": "1037", "offset": 0x3000 },
            { "kind": "BoschHardware", "value": "0281", "offset": 0x20 },
            { "kind": "Note", "value": "no place" }
        ] }
    });
    fs::write(root.join("identity.json"), serde_json::to_vec(&identity).unwrap()).unwrap();
    let versions = serde_json::json!({ "schemaVersion": 1, "versions": { "v1": identity.clone() } });
    fs::write(root.join("version-identity.json"), serde_json::to_vec(&versions).unwrap()).unwrap();
    drop(p);
    let mut p = Project::open(&root).unwrap();
    p.resize_element(0, Resize { front: -0x100, back: 0, fill: 0 }).unwrap();

    let file = le_core::project::checksums::load(&root).unwrap();
    assert_eq!(file.blocks.len(), 1);
    assert_eq!(file.blocks[0].name, "kept");
    assert_eq!((file.blocks[0].ranges[0].start, file.blocks[0].ranges[0].end), (0xF00, 0x1F00));
    assert_eq!(file.blocks[0].storage.offset, 0x1F00);
    let check = |ev: &serde_json::Value| {
        assert_eq!(ev[0]["offset"], 0x2F00);
        assert!(ev[1].get("offset").is_none(), "the bytes were cut, so it has no place any more");
        assert_eq!(ev[1]["value"], "0281");
        assert_eq!(ev[2], serde_json::json!({ "kind": "Note", "value": "no place" }));
    };
    check(&json(&fs::read(root.join("identity.json")).unwrap())["result"]["evidence"]);
    check(&json(&fs::read(root.join("version-identity.json")).unwrap())["versions"]["v1"]["result"]["evidence"]);
}

fn refused_without_change(root: &Path, p: &mut Project, r: Resize) -> Error {
    let before = snapshot(root);
    let e = p.resize_element(0, r).unwrap_err();
    assert_eq!(snapshot(root), before, "{e}: nothing changed");
    assert!(!root.join(BACKUPS).exists(), "{e}: no backup was started");
    e
}

#[test]
fn refusals_change_nothing() {
    let t = Temp::new();
    let root = t.project("p");
    let mut p = Project::create(&root, "p", sample()).unwrap();
    let grow = Resize { front: 0, back: 16, fill: 0 };

    // Unsaved edits.
    p.write(0, 0x10, &[1, 2]).unwrap();
    p.flush().unwrap();
    let e = refused_without_change(&root, &mut p, grow);
    assert!(matches!(e, Error::UnsavedEdits), "{e}");
    assert!(e.to_string().contains("unsaved edits"));
    // Undone by hand, the journal still holds the edits: still refused.
    p.write(0, 0x10, &sample()[0x10..0x12]).unwrap();
    // The undo belongs in both snapshots, even when the journal writer is busy.
    p.flush().unwrap();
    assert!(matches!(refused_without_change(&root, &mut p, grow), Error::UnsavedEdits));
    p.discard_unsaved_edits().unwrap();

    // Empty or too large.
    let e = refused_without_change(&root, &mut p, Resize { front: -(LEN as i64), back: 0, fill: 0 });
    assert!(matches!(e, Error::VersionRefused(_)), "{e}");
    let e = refused_without_change(&root, &mut p, Resize { front: -1, back: -(LEN as i64), fill: 0 });
    assert!(matches!(e, Error::VersionRefused(_)), "{e}");
    let e = refused_without_change(&root, &mut p, Resize { front: 0, back: MAX_ELEMENT_BYTES as i64, fill: 0 });
    assert!(matches!(e, Error::TooLarge { .. }), "{e}");
    let e = refused_without_change(&root, &mut p, Resize { front: 0, back: 0, fill: 0 });
    assert!(matches!(e, Error::VersionRefused(_)), "{e}");
    assert!(matches!(p.resize_element(1, grow), Err(Error::UnknownElement(1))));

    // Read-only.
    drop(p);
    let mut ro = Project::open_read_only(&root).unwrap();
    assert!(matches!(refused_without_change(&root, &mut ro, grow), Error::ReadOnly(_)));
    drop(ro);
    let _writer = Project::open(&root).unwrap();
    let mut second = Project::open(&root).unwrap();
    assert!(!second.is_writable(), "another instance is the writer");
    assert!(matches!(refused_without_change(&root, &mut second, grow), Error::ReadOnly(_)));
}

#[test]
fn preview_changes_nothing_and_matches_the_resize() {
    let t = Temp::new();
    let root = t.project("p");
    let mut p = tree(&root);
    let e = p.manifest().elements[0].element_id.clone();
    let mut pack = Pack::new("Maps", Origin::User);
    pack.maps.push(map("Kept", &e, 0x400));
    pack.maps.push(map("Gone", &e, 0x10));
    p.save_pack(pack).unwrap();
    let mut notes = Notes::load(&mut p).unwrap();
    notes.add(&e, 0x500..0x504, "moves", NoteKind::Note);
    notes.save(&mut p).unwrap();
    // Unsaved edits do not stop a preview.
    p.write(0, 0x9000, &[1]).unwrap();
    p.flush().unwrap();

    let r = Resize { front: -0x20, back: 0x20, fill: 0 };
    let before = snapshot(&root);
    let preview = p.resize_preview(0, r).unwrap();
    assert_eq!(snapshot(&root), before, "a preview writes nothing");
    assert!(!root.join(BACKUPS).exists());
    assert!(preview.backup.starts_with(root.join(BACKUPS)));
    assert_eq!((preview.old_length, preview.new_length, preview.versions), (LEN as u64, LEN as u64, 5));
    assert!(p.resize_preview(0, Resize { front: 0, back: 0, fill: 0 }).is_err());

    p.discard_unsaved_edits().unwrap();
    let report = p.resize_element(0, r).unwrap();
    assert_eq!(ResizeReport { backup: report.backup.clone(), ..preview }, report);
    assert_eq!(report.maps_removed, ["Gone"]);
    assert_eq!((report.maps_moved, report.notes_moved, report.notes_removed), (1, 1, 0));
}

#[test]
fn the_backup_holds_the_old_files() {
    let t = Temp::new();
    let root = t.project("p");
    let mut p = tree(&root);
    let e = p.manifest().elements[0].element_id.clone();
    p.set_bookmarks(vec![Bookmark::in_file(1, &e, 0x600)]).unwrap();
    let before = snapshot(&root);
    let report = p.resize_element(0, Resize { front: 8, back: 0, fill: 0 }).unwrap();
    let after = snapshot(&root);

    let name = report.backup.file_name().unwrap().to_string_lossy().into_owned();
    assert!(name.starts_with("resize-") && name.ends_with('Z'), "{name}");
    assert_eq!(report.backup.parent().unwrap(), root.join(BACKUPS));
    let record = json(&fs::read(report.backup.join(BACKUP_RECORD)).unwrap());
    assert_eq!(record["kind"], "resize");
    assert_eq!(record["state"], "done");
    assert_eq!(record["resize"]["front"], 8);
    assert_eq!(record["resize"]["oldLength"], LEN);
    let listed: Vec<String> = record["files"].as_array().unwrap().iter().map(|f| f["file"].as_str().unwrap().to_string()).collect();
    // Every file that changed is listed and copied as it was; nothing else.
    let changed: Vec<String> = after.keys().filter(|k| before.get(*k) != after.get(*k)).cloned().collect();
    let mut sorted = listed.clone();
    sorted.sort();
    assert_eq!(sorted, changed);
    for f in record["files"].as_array().unwrap() {
        let file = f["file"].as_str().unwrap();
        let copy = fs::read(report.backup.join("files").join(file)).unwrap();
        assert_eq!(copy, before[file], "{file}");
        assert_eq!(f["sha256"], sha256_hex(&before[file]));
        assert_eq!(f["newSha256"], sha256_hex(&after[file]));
    }
    for f in ["project.json", "versions/versions.json", "summary.json", "bookmarks.json", &format!("elements/{e}.bin")] {
        assert!(listed.iter().any(|l| l == f), "{f} is backed up");
    }
    assert_eq!(listed.last().unwrap(), "project.json", "the manifest is written last");
    assert_eq!(record["files"].as_array().unwrap().iter().find(|f| f["file"] == format!("elements/{e}.bin")).unwrap()["readOnly"], true);
}

#[test]
fn a_backup_can_be_put_back_while_nothing_changed_since() {
    let t = Temp::new();
    let root = t.project("p");
    let mut p = tree(&root);
    let before = snapshot(&root);
    let old = all_bytes(&p);
    let report = p.resize_element(0, Resize { front: -4, back: 100, fill: 1 }).unwrap();
    p.restore_resize_backup(&report.backup).unwrap();
    assert_eq!(snapshot(&root), before, "every file is as it was");
    assert!(p.is_writable());
    assert_eq!(all_bytes(&p), old);
    assert_eq!(p.manifest().elements[0].length, LEN as u64);
    let e = p.manifest().elements[0].element_id.clone();
    assert!(fs::metadata(root.join("elements").join(format!("{e}.bin"))).unwrap().permissions().readonly());
    let record = json(&fs::read(report.backup.join(BACKUP_RECORD)).unwrap());
    assert_eq!(record["state"], "restored");
    assert!(p.restore_resize_backup(&report.backup).is_err(), "only once");

    // After anything else is saved, it is refused and nothing changes.
    let report = p.resize_element(0, Resize { front: 0, back: 16, fill: 0 }).unwrap();
    p.set_name("Renamed").unwrap();
    let before = snapshot(&root);
    let e = p.restore_resize_backup(&report.backup).unwrap_err();
    assert!(e.to_string().contains("has changed since the resize"), "{e}");
    assert_eq!(snapshot(&root), before);
    // A folder that is not one of this project's backups is refused.
    assert!(p.restore_resize_backup(&t.0).is_err());
}

/// A project to interrupt, made once and copied for each stop.
fn template(t: &Temp) -> PathBuf {
    let root = t.project("template");
    let mut p = tree(&root);
    let e = p.manifest().elements[0].element_id.clone();
    let mut pack = Pack::new("Maps", Origin::User);
    pack.maps.push(map("Kept", &e, 0x400));
    pack.maps.push(map("Gone", &e, 0x10));
    p.save_pack(pack).unwrap();
    let mut notes = Notes::load(&mut p).unwrap();
    notes.add(&e, 0x500..0x504, "moves", NoteKind::Note);
    notes.save(&mut p).unwrap();
    p.set_bookmarks(vec![Bookmark::in_file(1, &e, 0x600)]).unwrap();
    root
}

const STOP_AT: Resize = Resize { front: -0x20, back: 0x40, fill: 0xC3 };

/// Stop a resize of a copy of `template` after `k` file writes, as a crash
/// would, and check what follows: a read-only open is refused once project
/// files changed, the next writer open puts the project back as it was, and
/// a resize then gives the clean result. False when the run made fewer than
/// `k` writes.
fn stop_and_recover(t: &Temp, template: &Path, k: usize, clean: &Snapshot) -> bool {
    let root = t.project(&format!("stop-{k}"));
    copy_dir(template, &root);
    let original = snapshot(&root);
    let mut p = Project::open(&root).unwrap();
    let stopped = p.resize_element_stopping_after(0, STOP_AT, k);
    drop(p);
    if stopped.is_ok() {
        return false;
    }
    let touched = snapshot(&root) != original;
    let record_written = fs::read_dir(root.join(BACKUPS)).into_iter().flatten().flatten().any(|d| d.path().join(BACKUP_RECORD).exists());
    if record_written {
        assert!(Project::open_read_only(&root).is_err(), "stop after {k}: a half-resized project does not open read-only");
    } else {
        assert!(!touched, "stop after {k}: no project file changes before the backup is complete");
    }
    let mut p = Project::open(&root).unwrap();
    assert_eq!(p.report().resize_recovered.is_some(), record_written, "stop after {k}");
    assert_eq!(snapshot(&root), original, "stop after {k}: the project is as it was before");
    p.verify_versions().unwrap();
    if record_written {
        let dir = root.join(p.report().resize_recovered.clone().unwrap());
        assert_eq!(json(&fs::read(dir.join(BACKUP_RECORD)).unwrap())["state"], "rolledBack");
    }
    p.resize_element(0, STOP_AT).unwrap();
    assert_eq!(comparable(snapshot(&root)), *clean, "stop after {k}: a resize afterwards gives the clean result");
    true
}

#[test]
fn an_interrupted_resize_is_put_back_on_the_next_open() {
    let t = Temp::new();
    let template = template(&t);
    let clean_root = t.project("clean");
    copy_dir(&template, &clean_root);
    let report = Project::open(&clean_root).unwrap().resize_element(0, STOP_AT).unwrap();
    let clean = comparable(snapshot(&clean_root));
    let n = json(&fs::read(report.backup.join(BACKUP_RECORD)).unwrap())["files"].as_array().unwrap().len();
    assert!(n >= 8, "{n} files change");
    // The writes are: n backup copies, the record, n project files, the record
    // again. Stop at each boundary and in the middle of each run of writes.
    let stops = [0, n / 2, n, n + 1, n + 2, n + 1 + n / 2, 2 * n, 2 * n + 1];
    std::thread::scope(|s| {
        for k in stops {
            let (t, template, clean) = (&t, &template, &clean);
            s.spawn(move || assert!(stop_and_recover(t, template, k, clean), "the run makes more than {k} writes"));
        }
    });
    assert!(!stop_and_recover(&t, &template, 2 * n + 2, &clean), "a run makes 2n + 2 writes");
}

/// Every stop point, one after another. Slow: each write is flushed to disk.
#[test]
#[ignore]
fn an_interrupted_resize_recovers_from_every_stop_point() {
    let t = Temp::new();
    let template = template(&t);
    let clean_root = t.project("clean");
    copy_dir(&template, &clean_root);
    Project::open(&clean_root).unwrap().resize_element(0, STOP_AT).unwrap();
    let clean = comparable(snapshot(&clean_root));
    let mut k = 0;
    while stop_and_recover(&t, &template, k, &clean) {
        k += 1;
    }
    assert!(k > 10, "the run made {k} writes");
}

#[test]
fn an_interrupted_restore_is_finished_on_the_next_open() {
    let t = Temp::new();
    let root = t.project("p");
    let mut p = tree(&root);
    let before = snapshot(&root);
    let report = p.resize_element(0, Resize { front: 0, back: 64, fill: 0 }).unwrap();
    drop(p);
    // As if a restore had been started and the process died at once.
    let record_path = report.backup.join(BACKUP_RECORD);
    let mut record = json(&fs::read(&record_path).unwrap());
    record["state"] = "restoring".into();
    fs::write(&record_path, serde_json::to_vec_pretty(&record).unwrap()).unwrap();
    assert!(Project::open_read_only(&root).is_err());
    let p = Project::open(&root).unwrap();
    assert!(p.report().resize_recovered.is_some());
    assert_eq!(snapshot(&root), before);
    assert_eq!(json(&fs::read(&record_path).unwrap())["state"], "restored");
}

/// A copy of `template` whose resize stopped half way, and its backup folder.
fn interrupted(t: &Temp, name: &str) -> (PathBuf, PathBuf) {
    let root = t.project(name);
    let mut p = Project::open(&template(t)).unwrap();
    copy_dir(p.root(), &root);
    let n = json(&fs::read(p.resize_element(0, STOP_AT).unwrap().backup.join(BACKUP_RECORD)).unwrap())["files"].as_array().unwrap().len();
    drop(p);
    let mut p = Project::open(&root).unwrap();
    assert!(p.resize_element_stopping_after(0, STOP_AT, n + 1 + n / 2).is_err());
    drop(p);
    let dir = fs::read_dir(root.join(BACKUPS)).unwrap().next().unwrap().unwrap().path();
    (root, dir)
}

#[test]
fn a_damaged_backup_is_not_restored() {
    let t = Temp::new();
    let (root, dir) = interrupted(&t, "damaged");
    let copy = dir.join("files").join("versions/versions.json");
    let mut bytes = fs::read(&copy).unwrap();
    let last = bytes.len() - 1;
    bytes[last] ^= 0x20;
    fs::write(&copy, bytes).unwrap();
    let (before, record) = (snapshot(&root), fs::read(dir.join(BACKUP_RECORD)).unwrap());
    let e = Project::open(&root).err().expect("refused").to_string();
    assert!(e.contains("damaged") && e.contains("Nothing was changed"), "{e}");
    assert_eq!(snapshot(&root), before, "no file is put back from a backup with a damaged copy");
    assert_eq!(fs::read(dir.join(BACKUP_RECORD)).unwrap(), record);
}

#[test]
fn a_project_open_elsewhere_is_not_put_back() {
    let t = Temp::new();
    let root = t.project("p");
    let mut writer = tree(&root);
    let report = writer.resize_element(0, Resize { front: 0, back: 64, fill: 0 }).unwrap();
    let record_path = report.backup.join(BACKUP_RECORD);
    let mut record = json(&fs::read(&record_path).unwrap());
    record["state"] = "applying".into();
    fs::write(&record_path, serde_json::to_vec_pretty(&record).unwrap()).unwrap();
    let (before, record) = (snapshot(&root), fs::read(&record_path).unwrap());
    let e = Project::open(&root).err().expect("refused").to_string();
    assert!(e.contains("open in another LlandowEditor"), "{e}");
    assert_eq!((snapshot(&root), fs::read(&record_path).unwrap()), (before, record), "the writer's files are left alone");
}

/// A real file of your own, read only, in a temp project; with tuned files of
/// the same length beside it as versions when they are named. The files come
/// from `LLANDOWEDITOR_TEST_EDC17_ORIGINAL` (one file) and
/// `LLANDOWEDITOR_TEST_EDC17_TUNED` (a path list); without the first, the test
/// skips.
#[test]
fn a_real_edc17_file_grows_by_64_kib_at_the_end() {
    let Some(original) = std::env::var_os("LLANDOWEDITOR_TEST_EDC17_ORIGINAL").map(PathBuf::from).filter(|p| p.exists()) else {
        eprintln!("skipped: set LLANDOWEDITOR_TEST_EDC17_ORIGINAL to run it");
        return;
    };
    let tuned: Vec<PathBuf> =
        std::env::var_os("LLANDOWEDITOR_TEST_EDC17_TUNED").map(|v| std::env::split_paths(&v).collect()).unwrap_or_default();
    let t = Temp::new();
    let root = t.project("edc17");
    let mut p = Project::create_from_file(&root, "edc17", &original).unwrap();
    let first = p.root_version_id().to_string();
    for (i, path) in tuned.iter().enumerate() {
        if let Ok(bytes) = fs::read(path)
            && bytes.len() as u64 == p.manifest().elements[0].length
        {
            p.import_version(&first, 0, bytes, VersionProps::named(&format!("Tuned {}", i + 1))).unwrap();
        }
    }
    p.write(0, 0x1000, &[0x12, 0x34]).unwrap();
    p.save_version(VersionProps::named("Edited")).unwrap();
    let len = p.manifest().elements[0].length;
    let versions = p.versions().versions.len();
    let report = resize_and_check_len(&root, p, Resize { front: 0, back: 0x10000, fill: 0xFF }, len);
    eprintln!("{} versions of {len:#x} bytes grown to {:#x}; all rebuild", versions, report.new_length);
}

/// [`resize_and_check`] for an element of any length.
fn resize_and_check_len(root: &Path, mut p: Project, r: Resize, len: u64) -> ResizeReport {
    let old = all_bytes(&p);
    let report = p.resize_element(0, r).unwrap();
    assert_eq!((report.old_length, report.new_length), (len, len + 0x10000));
    drop(p);
    let p = Project::open(root).unwrap();
    assert_eq!(p.verify_versions().unwrap(), old.len());
    for (id, bytes) in &old {
        assert_eq!(p.rebuild_version(id, 0).unwrap(), resized(bytes, r), "version {id}");
    }
    report
}
