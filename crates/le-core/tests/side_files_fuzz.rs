//! A project copied from another PC with a damaged side file: a map pack, or
//! one of the files kept beside the project's own. Opening it and reading or
//! adding to that file may refuse; nothing may panic or ask for memory out of
//! proportion to the file.
//!
//! `project_fuzz.rs` and the `project_open` fuzz target cover the other files.
//! The cases are the same on every run: a failure prints the seed, the file and
//! the case number.

use std::fs;
use std::path::{Path, PathBuf};

use le_core::DataMode;
use le_core::checksum::{self, Algorithm, Block, ChecksumsFile, Order, Original, Registry, Storage};
use le_core::maps::{Axis, AxisSource, MapDef, Origin, Pack};
use le_core::project::diagnostics;
use le_core::project::dyno::{self, RunRef};
use le_core::project::fsio::sha256_hex;
use le_core::project::receipts::{ExportDone, RECEIPTS};
use le_core::project::versions::{VERSION_DETAILS, VersionExtras};
use le_core::project::{self, Project, VersionProps, checksums};
use serde_json::{Value, json};

const SEED: u64 = 0x51DE_F11E_5EED_0001;
const LEN: usize = 4096;

struct Rng(u64);

impl Rng {
    /// xorshift64
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
    fn below(&mut self, n: usize) -> usize {
        (self.next() % n.max(1) as u64) as usize
    }
}

/// Values on the edges a reader has to check, chosen for what `was` there: the
/// counts, lengths and offsets for a number, awkward names for a string.
fn extremes(was: &Value) -> Vec<Value> {
    let len = LEN as u64;
    match was {
        Value::Number(_) => {
            let mut v = [0, 1, len - 1, len, len + 1, u32::MAX as u64, i64::MAX as u64, u64::MAX - 1, u64::MAX].map(Value::from).to_vec();
            v.extend([json!(-1), json!(1e308), json!(0.5), json!("1"), json!(null)]);
            v
        }
        Value::String(_) => vec![json!(""), json!("../x"), json!("x".repeat(300)), json!("\u{0}é"), json!(0), json!(null)],
        _ => vec![json!(null), json!(1), json!("x"), json!([]), json!({})],
    }
}

/// Every place in the document, as JSON pointers.
fn pointers(v: &Value, at: String, out: &mut Vec<String>) {
    match v {
        Value::Object(m) => m.iter().for_each(|(k, v)| pointers(v, format!("{at}/{}", k.replace('~', "~0").replace('/', "~1")), out)),
        Value::Array(a) => a.iter().enumerate().for_each(|(i, v)| pointers(v, format!("{at}/{i}"), out)),
        _ => {}
    }
    out.push(at);
}

/// The damaged copies of one file. First the systematic ones: the file cut
/// short at every byte, then each value replaced by each extreme. Then random
/// damage up to `random` cases.
fn damaged(good: &[u8], other: &[u8], rng: &mut Rng, random: usize) -> Vec<Vec<u8>> {
    let mut out: Vec<Vec<u8>> = (0..good.len()).step_by(1 + good.len() / 40).map(|n| good[..n].to_vec()).collect();
    let doc: Value = serde_json::from_slice(good).unwrap();
    let mut places = Vec::new();
    pointers(&doc, String::new(), &mut places);
    for place in &places {
        for value in extremes(doc.pointer(place).unwrap()) {
            let mut d = doc.clone();
            *d.pointer_mut(place).unwrap() = value;
            out.push(serde_json::to_vec(&d).unwrap());
        }
    }
    for _ in 0..random {
        if rng.below(3) == 0 {
            // Two places at once, or a list made longer by repeating an entry.
            let mut d = doc.clone();
            for _ in 0..2 {
                if let Some(at) = d.pointer_mut(&places[rng.below(places.len())]) {
                    match at {
                        Value::Array(a) if !a.is_empty() && rng.below(2) == 0 => {
                            let copy = a[rng.below(a.len())].clone();
                            a.extend(std::iter::repeat_n(copy, 1 + rng.below(50)));
                        }
                        _ => {
                            let values = extremes(at);
                            *at = values[rng.below(values.len())].clone();
                        }
                    }
                }
            }
            out.push(serde_json::to_vec(&d).unwrap());
            continue;
        }
        let mut bytes = good.to_vec();
        let at = rng.below(bytes.len());
        let end = (at + 1 + rng.below(64)).min(bytes.len());
        match rng.below(5) {
            0 => bytes[at] ^= 1 << rng.below(8),
            1 => bytes[at..end].fill(0),
            2 => bytes[at..end].fill(0xFF),
            3 => {
                let slice = bytes[at..end].to_vec();
                bytes.splice(at..at, slice.repeat(1 + rng.below(20)));
            }
            _ => {
                bytes.truncate(at);
                bytes.extend_from_slice(&other[rng.below(other.len())..]);
            }
        }
        out.push(bytes);
    }
    out
}

/// Says which case was running when a reader panicked.
struct Case<'a>(&'a str, usize);

impl Drop for Case<'_> {
    fn drop(&mut self) {
        if std::thread::panicking() {
            eprintln!("side_files_fuzz: seed {SEED:#x}, file {}, case {}", self.0, self.1);
        }
    }
}

/// A project that has every side file, each written by the editor's own code
/// except `version-identity.json`, which the desktop app writes.
struct Fixture {
    base: PathBuf,
    root: PathBuf,
    element: String,
    original: String,
    image: Vec<u8>,
    tables: Value,
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.base);
    }
}

fn run_ref() -> RunRef {
    RunRef {
        id: "6f9619ff-8b86-4d01-b42d-00cf4fc964ff".into(),
        name: "Pull A".into(),
        started_utc_ms: 1_730_123_456_000,
        fingerprint: sha256_hex(b"run"),
    }
}

fn fixture(tag: &str) -> Fixture {
    let base = std::env::temp_dir().join(format!("lt-side-{tag}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&base);
    fs::create_dir_all(&base).unwrap();
    let root = base.join("P.ltproj");
    let image = le_core::synthetic_image(LEN, 7);
    let mut p = Project::create(&root, "Side files", image.clone()).unwrap();
    let element = p.manifest().elements[0].element_id.clone();
    let original = p.versions().original_version_id.clone();

    let mut pack = Pack::new("Side", Origin::User);
    let mut map = MapDef::new("Table", &element, 0x100, 8, 4, DataMode::U16LoHi);
    map.x_axis = Axis {
        source: AxisSource::Memory { address: 0xE0, storage: DataMode::U16LoHi, signed: false, factor: 1.0, offset: 0.0, formula: None },
        ..Axis::default()
    };
    map.y_axis = Axis { source: AxisSource::Fixed { values: vec![0.0, 1.0, 2.0, 3.0] }, ..Axis::default() };
    pack.maps.push(map);
    p.save_pack(pack).unwrap();

    checksums::save(
        &root,
        &ChecksumsFile {
            blocks: vec![Block::new(
                "Block",
                Algorithm::MULTIPOINT,
                vec![0..256, 512..768],
                Storage { offset: 1024, order: Order::Little, with_complement: true },
            )],
            ..ChecksumsFile::new()
        },
    )
    .unwrap();

    let tables = json!({
        "state": "ready",
        "maps": [{"address": 16, "end": 48, "columns": 4, "rows": 4, "name": "M", "storage": "u16", "source": "s", "code": "c"}],
        "dtcs": [{"code": "P0100", "state": "on", "address": 64, "length": 2, "row": 1, "maskAddress": 70}],
    });
    p.save_diagnostic_table(&image, &tables).unwrap();
    p.set_identity(json!({"ecu": "Example", "software": "1234"})).unwrap();

    let export = base.join("out.bin");
    fs::write(&export, &image).unwrap();
    p.record_export(export_of(&export, &image)).unwrap();

    p.write(0, 8, &[1, 2, 3]).unwrap();
    let tuned = p.save_version(VersionProps::named("Tuned")).unwrap();
    let extras = VersionExtras { output_ps: "150".into(), output_kw: "110".into(), torque_nm: "320".into() };
    p.set_version_extras(&tuned, extras).unwrap();
    p.add_comment(Some(&tuned), "me", "a comment").unwrap();
    p.move_to_version_folder(&tuned, "Folder").unwrap();
    p.link_dyno_run(run_ref(), &original, &element, &sha256_hex(&image)).unwrap();
    drop(p);
    let answers = json!({"schemaVersion": 1, "versions": {tuned: {"result": {"ecu": "Example"}}}});
    fs::write(root.join(project::VERSION_IDENTITY), serde_json::to_vec_pretty(&answers).unwrap()).unwrap();
    Fixture { base, root, element, original, image, tables }
}

fn export_of<'a>(file: &'a Path, image: &'a [u8]) -> ExportDone<'a> {
    ExportDone { file, format: "Binary", base_address: 0, element: 0, image, confirmed: true, user: "me", checksum_methods: &[] }
}

/// The readers of one side file, as the editor uses them on an open project.
fn read_file(f: &Fixture, p: &Project, name: &str) {
    match name {
        project::IDENTITY => drop(p.identity()),
        diagnostics::FILE => {
            let _ = p.diagnostic_source();
            let _ = p.diagnostic_table(&f.image);
        }
        RECEIPTS => drop(p.receipts()),
        VERSION_DETAILS => {
            let _ = p.comments();
            for v in &p.versions().versions {
                let _ = p.version_extras(&v.version_id).text();
            }
        }
        dyno::FILE => {
            if let Ok(links) = p.dyno_links() {
                links.iter().for_each(|l| drop(p.verify_dyno_target(l)));
            }
            let _ = dyno::read_links(&f.root);
        }
        checksums::FILE => {
            if let Ok(file) = checksums::load(&f.root) {
                let registry = Registry::default();
                let _ = checksum::verify(&file.blocks, &f.image, Original::default(), &registry);
                let _ = checksum::uncovered(&file.blocks, LEN);
                let _ = checksum::Reach::of(&file.blocks, LEN, &registry);
            }
        }
        _ => {}
    }
}

const SIDE_FILES: [&str; 6] = [project::IDENTITY, diagnostics::FILE, checksums::FILE, RECEIPTS, VERSION_DETAILS, dyno::FILE];

/// What the editor adds to those files.
fn add_to_everything(f: &Fixture, p: &mut Project) {
    let export = f.base.join("out.bin");
    let _ = p.record_export(export_of(&export, &f.image));
    let _ = p.add_comment(None, "me", "another");
    let _ = p.save_diagnostic_table(&f.image, &f.tables);
    let _ = p.set_identity(json!({"ecu": "Other"}));
    let _ = p.link_dyno_run(run_ref(), &f.original, &f.element, &sha256_hex(&f.image));
}

/// Open the project both ways with a file damaged: read it, then add to it.
fn open_and_use(f: &Fixture, name: &str) {
    if let Ok(p) = Project::open_read_only(&f.root) {
        read_file(f, &p, name);
    }
    if let Ok(mut p) = Project::open(&f.root) {
        read_file(f, &p, name);
        add_to_everything(f, &mut p);
    }
}

/// The files that are read each time they are asked for: one open project
/// serves all the cases, and now and then the project is opened afresh.
#[test]
fn damaged_side_files_never_panic() {
    let f = fixture("lists");
    let good: Vec<Vec<u8>> = SIDE_FILES.iter().map(|n| fs::read(f.root.join(n)).unwrap()).collect();
    let restore = || SIDE_FILES.iter().zip(&good).for_each(|(n, b)| fs::write(f.root.join(n), b).unwrap());
    let open = Project::open_read_only(&f.root).unwrap();
    let mut rng = Rng(SEED);
    for (i, name) in SIDE_FILES.iter().enumerate() {
        for (case, bytes) in damaged(&good[i], &good[(i + 1) % good.len()], &mut rng, 400).iter().enumerate() {
            let _case = Case(name, case);
            fs::write(f.root.join(name), bytes).unwrap();
            read_file(&f, &open, name);
            if case % 150 == 0 {
                open_and_use(&f, name);
                // The additions wrote to other side files too.
                restore();
            }
        }
        restore();
    }
}

/// A pack is read when the project opens, so each case is an open.
#[test]
fn damaged_map_packs_never_panic() {
    let f = fixture("pack");
    let p = Project::open_read_only(&f.root).unwrap();
    let name = project::pack_file(&p.packs().packs[0].pack_id);
    drop(p);
    let good = fs::read(f.root.join(&name)).unwrap();
    let index = fs::read(f.root.join(project::PACKS)).unwrap();
    let mut rng = Rng(SEED);
    for (case, bytes) in damaged(&good, &index, &mut rng, 1200).iter().enumerate() {
        let _case = Case(&name, case);
        fs::write(f.root.join(&name), bytes).unwrap();
        if let Ok(p) = Project::open_read_only(&f.root) {
            for (pack, _) in p.pack_list() {
                for m in &pack.maps {
                    m.validate(LEN).expect("an opened pack holds only maps that fit");
                    let _ = m.occupied();
                }
            }
        }
    }
}

/// The per-version identification is read when a version is overwritten.
#[test]
fn a_damaged_version_identity_file_never_panics() {
    let f = fixture("identity");
    let path = f.root.join(project::VERSION_IDENTITY);
    let good = fs::read(&path).unwrap();
    let other = fs::read(f.root.join(project::IDENTITY)).unwrap();
    let mut p = Project::open(&f.root).unwrap();
    let mut rng = Rng(SEED);
    let mut overwritten = 0;
    let cases = damaged(&good, &other, &mut rng, 200);
    // Each overwrite that goes through rewrites the project on disk, so only a
    // share of the cases is run.
    for (case, bytes) in cases.iter().enumerate().step_by(3) {
        let _case = Case(project::VERSION_IDENTITY, case);
        fs::write(&path, bytes).unwrap();
        p.write(0, 16, &[case as u8, (case >> 8) as u8]).unwrap();
        overwritten += usize::from(p.overwrite_working_version().is_ok());
    }
    assert!(overwritten > 0, "no case got as far as the overwrite");
}
