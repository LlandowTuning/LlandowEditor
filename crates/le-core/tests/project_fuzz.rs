//! SPEC3 SEC-6: malformed project, pack and exchange files fail in a bounded
//! way. In the style of `formats_fuzz.rs`: good files are made by the real
//! writers, then mutated (bytes, and JSON values swapped for awkward ones) and
//! fed to every reader. Nothing may panic. Whatever a reader accepts must be
//! safe to use: every map it lets through is walked cell by cell and axis by
//! axis against the bytes it names.
//!
//! The normal run takes a few seconds; `long_fuzz_run` (ignored) runs many
//! more cases with other seeds: `cargo test --release --test project_fuzz -- --ignored`.

use std::fs;
use std::path::{Path, PathBuf};

use le_core::maps::{self, Axis, AxisDir, AxisSource, BitField, MapDef, Origin, Pack};
use le_core::project::fsio::sha256_hex;
use le_core::project::{self, Bookmark, Manifest, PacksFile, Project, VersionProps, VersionsFile, ViewSettings};
use le_core::selection::SavedSelection;
use le_core::view::Show;
use le_core::{DataMode, Image, ltdef, pack_io};
use serde_json::Value;

struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        // xorshift64*
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }
    fn below(&mut self, n: u64) -> u64 {
        if n == 0 { 0 } else { self.next() % n }
    }
    fn bool(&mut self) -> bool {
        self.next() & 1 == 1
    }
    fn pick<'a, T>(&mut self, items: &'a [T]) -> &'a T {
        &items[self.below(items.len() as u64) as usize]
    }
}

// --- mutation ---------------------------------------------------------------

/// Values that sit on the edges readers must check.
fn awkward(rng: &mut Rng) -> Value {
    let pick = rng.below(24);
    match pick {
        0 => Value::Null,
        1 => Value::Bool(rng.bool()),
        2 => 0.into(),
        3 => (-1).into(),
        4 => u64::MAX.into(),
        5 => i64::MIN.into(),
        6 => u32::MAX.into(),
        7 => (u32::MAX as u64 + 1).into(),
        8 => 65_536.into(),
        9 => 65_535.into(),
        10 => serde_json::json!(1e308),
        11 => serde_json::json!(-0.5),
        12 => "".into(),
        13 => "../x".into(),
        14 => "x".repeat(70).into(),
        15 => serde_json::json!([]),
        16 => serde_json::json!({}),
        17 => (rng.below(40) as i64 - 4).into(),
        18 => (rng.next() >> rng.below(64)).into(),
        19 => rng
            .pick(&["u8", "u16HiLo", "u32LoHi", "f32HiLo", "memory", "fixed", "index", "embeddedInRow", "image", "none", "delta", "full"])
            .to_string()
            .into(),
        20 => serde_json::json!({ "offset": rng.below(40), "width": rng.below(40) }),
        21 => {
            serde_json::json!({ "kind": "memory", "address": rng.next() >> rng.below(64), "storage": "u32HiLo", "signed": true, "factor": 1.0, "offset": 0.0 })
        }
        22 => serde_json::json!({ "kind": "embeddedInRow", "storage": "u16LoHi", "signed": false, "factor": 1.0, "offset": 0.0 }),
        _ => serde_json::json!({ "kind": "fixed", "values": [1.0, 2.0] }),
    }
}

const KEYS: &[&str] = &[
    "schemaVersion",
    "address",
    "columns",
    "rows",
    "storage",
    "bits",
    "cellStride",
    "rowStride",
    "columnMajor",
    "factor",
    "offset",
    "length",
    "start",
    "elementId",
    "versionId",
    "parentId",
    "baseVersionId",
    "kind",
    "ranges",
    "xAxis",
    "yAxis",
    "source",
    "values",
    "backing",
    "regions",
    "elements",
    "maps",
    "packs",
    "seq",
    "before",
    "after",
    "slot",
    "space",
    "cellWidth",
];

fn mutate_value(rng: &mut Rng, v: &mut Value, depth: usize) {
    let len = match v {
        Value::Object(m) => m.len(),
        Value::Array(a) => a.len(),
        _ => 0,
    };
    if len > 0 && depth < 16 && rng.below(5) != 0 {
        let i = rng.below(len as u64) as usize;
        match v {
            Value::Object(m) => {
                let key = m.keys().nth(i).cloned().unwrap();
                mutate_value(rng, m.get_mut(&key).unwrap(), depth + 1);
            }
            Value::Array(a) => mutate_value(rng, &mut a[i], depth + 1),
            _ => unreachable!(),
        }
        return;
    }
    match rng.below(6) {
        0 | 1 => *v = awkward(rng),
        2 => match v {
            Value::Object(m) if !m.is_empty() => {
                let key = m.keys().nth(rng.below(m.len() as u64) as usize).cloned().unwrap();
                m.remove(&key);
            }
            Value::Array(a) if !a.is_empty() => {
                a.remove(rng.below(a.len() as u64) as usize);
            }
            _ => *v = awkward(rng),
        },
        3 => match v {
            Value::Object(m) => {
                m.insert(rng.pick(KEYS).to_string(), awkward(rng));
            }
            Value::Array(a) => {
                let extra = if !a.is_empty() && rng.bool() { a[rng.below(a.len() as u64) as usize].clone() } else { awkward(rng) };
                a.insert(rng.below(a.len() as u64 + 1) as usize, extra);
            }
            _ => *v = awkward(rng),
        },
        _ => match v {
            Value::Number(n) => {
                let x = n.as_f64().unwrap_or(0.0);
                *v = match rng.below(5) {
                    0 => serde_json::json!(x + 1.0),
                    1 => serde_json::json!(x - 1.0),
                    2 => serde_json::json!(x * 2.0),
                    3 => serde_json::json!(-x),
                    _ => n.as_u64().map_or(Value::from(0), |u| Value::from(u ^ (1 << rng.below(64)))),
                };
            }
            Value::String(s) => {
                if rng.bool() {
                    s.clear();
                } else {
                    s.push(*rng.pick(&['x', '/', '\\', '.', '\u{0}', 'é', ' ']));
                }
            }
            _ => *v = awkward(rng),
        },
    }
}

fn mutate_bytes(rng: &mut Rng, file: &mut Vec<u8>) {
    for _ in 0..1 + rng.below(3) {
        if file.is_empty() {
            file.push(rng.next() as u8);
            continue;
        }
        let i = rng.below(file.len() as u64) as usize;
        match rng.below(6) {
            0 => file[i] ^= 1 << rng.below(8),
            1 => {
                let alphabet = b"{}[]\":,0123456789-+.eE truefalsnul\n\r\\";
                file[i] = *rng.pick(alphabet);
            }
            2 => {
                file.remove(i);
            }
            3 => file.insert(i, rng.next() as u8),
            4 => file.truncate(i),
            _ => {
                let j = (i + rng.below(80) as usize).min(file.len());
                let piece = file[i..j].to_vec();
                let k = rng.below(file.len() as u64) as usize;
                file.splice(k..k, piece);
            }
        }
    }
}

/// Mostly value-level mutations, which get past the JSON parser to the checks
/// behind it; sometimes raw byte damage.
fn mutate_json(rng: &mut Rng, bytes: &[u8]) -> Vec<u8> {
    let mut out = match serde_json::from_slice::<Value>(bytes) {
        Ok(mut v) if rng.below(5) != 0 => {
            for _ in 0..1 + rng.below(3) {
                mutate_value(rng, &mut v, 0);
            }
            if rng.bool() { serde_json::to_vec_pretty(&v).unwrap() } else { serde_json::to_vec(&v).unwrap() }
        }
        _ => {
            let mut b = bytes.to_vec();
            mutate_bytes(rng, &mut b);
            b
        }
    };
    if rng.below(20) == 0 {
        mutate_bytes(rng, &mut out);
    }
    out
}

/// A journal line is `<json> <first 16 hex of its SHA-256>`. Mutate one line's
/// JSON and usually give it a correct check, so replay sees it.
fn mutate_journal(rng: &mut Rng, bytes: &[u8]) -> Vec<u8> {
    if rng.below(4) == 0 {
        let mut b = bytes.to_vec();
        mutate_bytes(rng, &mut b);
        return b;
    }
    let text = String::from_utf8_lossy(bytes).into_owned();
    let mut lines: Vec<String> = text.lines().map(str::to_owned).collect();
    if lines.is_empty() {
        return bytes.to_vec();
    }
    let i = rng.below(lines.len() as u64) as usize;
    let json = lines[i].rsplit_once(' ').map_or(lines[i].clone(), |(j, _)| j.to_string());
    let json = String::from_utf8_lossy(&mutate_json(rng, json.as_bytes())).replace('\n', " ");
    let check = if rng.below(5) == 0 { "0123456789abcdef".to_string() } else { sha256_hex(json.as_bytes())[..16].to_string() };
    match rng.below(5) {
        0 => lines.insert(i, format!("{json} {check}")),
        1 if lines.len() > 1 => {
            lines.remove(i);
        }
        _ => lines[i] = format!("{json} {check}"),
    }
    let mut out = lines.join("\n");
    if rng.below(4) != 0 {
        out.push('\n');
    }
    out.into_bytes()
}

/// A `.ltv` file: `LTVBLOB1`, a u32 header length, the JSON header, the body
/// (for a delta: u64 offset, u32 length, before bytes, after bytes per range).
fn mutate_blob(rng: &mut Rng, bytes: &[u8]) -> Vec<u8> {
    let stated = bytes.get(8..12).map(|b| u32::from_le_bytes(b.try_into().unwrap()) as usize);
    let Some(len) = stated.filter(|&len| 12 + len <= bytes.len() && rng.below(3) != 0) else {
        let mut b = bytes.to_vec();
        mutate_bytes(rng, &mut b);
        return b;
    };
    let header = &bytes[12..12 + len];
    let mut body = bytes[12 + len..].to_vec();
    let header = if rng.bool() { mutate_json(rng, header) } else { header.to_vec() };
    if body.len() >= 12 && rng.bool() {
        // A range's offset or length.
        match rng.below(3) {
            0 => body[..8].copy_from_slice(&(rng.next() >> rng.below(64)).to_le_bytes()),
            1 => body[8..12].copy_from_slice(&((rng.next() >> rng.below(64)) as u32).to_le_bytes()),
            _ => mutate_bytes(rng, &mut body),
        }
    }
    let stated = if rng.below(8) == 0 { rng.next() as u32 } else { header.len() as u32 };
    let mut out = b"LTVBLOB1".to_vec();
    out.extend_from_slice(&stated.to_le_bytes());
    out.extend_from_slice(&header);
    out.extend_from_slice(&body);
    out
}

// --- using what was read --------------------------------------------------

/// Walk everything a map names. Must not panic for any map that passed
/// `validate` against an image of this length.
fn exercise_map(m: &MapDef, image: &Image) {
    let _ = (m.shape(), m.size_text(), m.cells(), m.extent(), m.cell_ranges(), m.occupied());
    let corners = [(0, 0), (m.rows as usize - 1, m.columns as usize - 1), (m.rows as usize / 2, m.columns as usize / 2)];
    for (r, c) in corners {
        let _ = m.raw_at(image, r, c);
        let _ = m.original_raw_at(image, r, c);
    }
    for dir in [AxisDir::X, AxisDir::Y] {
        let _ = m.axis_values(dir, image);
        let _ = m.axis_extent(dir);
        let _ = m.axis_ranges(dir);
        let _ = m.axis(dir).digits();
        let _ = m.axis(dir).view();
    }
    for v in [0.0, 1.0, -1.0, 1e12, f64::NAN] {
        let _ = m.raw_for(v);
    }
    let _ = m.view(Show::Current).digits();
    let _ = maps::overlap(m, m);
    if let Some(b) = m.bits {
        let _ = (b.label(), b.mask(), b.int_range(m.signed));
    }
}

/// A pack's maps that fit an image of `len` bytes, walked; returns how many.
fn exercise_pack(pack: &Pack, image: &Image) -> usize {
    let mut ok = 0;
    for m in &pack.maps {
        if m.validate(image.len()).is_ok() {
            exercise_map(m, image);
            ok += 1;
        }
    }
    let fit: Vec<String> = pack.maps.iter().filter(|m| m.validate(image.len()).is_ok()).map(|m| m.map_id.clone()).collect();
    let _ = pack_io::export_csv(pack, Some(&fit), Some(image));
    ok
}

fn image(len: usize) -> Image {
    let base = le_core::synthetic_image(len, 0xF00D);
    let mut data = base.clone();
    for i in (0..len).step_by(97) {
        data[i] ^= 0x5A;
    }
    Image::with_baseline(base, data).unwrap()
}

// --- a good project, made by the real writer -----------------------------

const LEN: usize = 2048;

/// Maps of every layout: plain, memory and fixed axes, strides, a Y axis inside
/// the rows, column-major, bit fields.
fn sample_pack(element: &str) -> Pack {
    let mut pack = Pack::new("Fuzz", Origin::User);
    let mut a = MapDef::new("Table", element, 0x100, 8, 4, DataMode::U16LoHi);
    a.x_axis = Axis {
        source: AxisSource::Memory { address: 0xE0, storage: DataMode::U16LoHi, signed: false, factor: 1.0, offset: 0.0, formula: None },
        ..Axis::default()
    };
    a.y_axis = Axis { source: AxisSource::Fixed { values: vec![0.0, 1.0, 2.0, 3.0] }, ..Axis::default() };
    a.factor = 0.01;
    let mut b = MapDef::new("Rows", element, 0x201, 6, 3, DataMode::U8);
    b.row_stride = 1;
    b.y_axis = Axis {
        source: AxisSource::EmbeddedInRow { storage: DataMode::U8, signed: false, factor: 10.0, offset: 0.0, formula: None },
        ..Axis::default()
    };
    let mut c = MapDef::new("Strided", element, 0x300, 5, 2, DataMode::U32HiLo);
    c.cell_stride = 2;
    c.row_stride = 3;
    c.column_major = true;
    c.signed = true;
    let mut d = MapDef::new("Flags", element, 0x400, 4, 1, DataMode::U16HiLo);
    d.bits = Some(BitField { offset: 3, width: 5 });
    d.signed = true;
    let mut e = MapDef::new("Float", element, 0x500, 3, 3, DataMode::F32LoHi);
    e.x_axis = Axis {
        source: AxisSource::Memory { address: 0x4F0, storage: DataMode::F32LoHi, signed: false, factor: 1.0, offset: 0.0, formula: None },
        ..Axis::default()
    };
    pack.maps = vec![a, b, c, d, e];
    for m in &pack.maps {
        m.validate(LEN).unwrap();
    }
    pack
}

/// The files of a project with a delta version, a full-copy version, a pack,
/// unsaved edits, bookmarks and a view: relative name and bytes.
fn sample_project(dir: &Path) -> Vec<(String, Vec<u8>)> {
    let root = dir.join("sample.ltproj");
    let mut p = Project::create(&root, "Fuzz", le_core::synthetic_image(LEN, 0xF00D)).unwrap();
    let e = p.manifest().elements[0].element_id.clone();
    p.write(0, 0x100, &[9, 9, 9]).unwrap();
    p.save_version(VersionProps::named("Delta")).unwrap();
    p.write(0, 0, &vec![0xC3; LEN / 2]).unwrap();
    p.save_version(VersionProps::named("Full")).unwrap();
    p.write(0, 0x201, &[1, 2]).unwrap();
    p.write(0, 0x7FF, &[3]).unwrap();
    p.save_pack(sample_pack(&e)).unwrap();
    // A linked file, so the attachment list is mutated and its paths are checked too.
    let note = dir.join("note.txt");
    fs::write(&note, b"a note").unwrap();
    p.attach_file(None, &note).unwrap();
    p.set_bookmarks(vec![Bookmark::in_file(0, &e, 1), Bookmark::in_file(9, &e, LEN as u64 - 1)]).unwrap();
    p.set_view_settings(ViewSettings { columns: 24, ..ViewSettings::default() }).unwrap();
    p.flush().unwrap();
    drop(p);
    let mut out = Vec::new();
    collect(&root, &root, &mut out);
    out
}

fn collect(root: &Path, dir: &Path, out: &mut Vec<(String, Vec<u8>)>) {
    for e in fs::read_dir(dir).unwrap().flatten() {
        let rel = e.path().strip_prefix(root).unwrap().to_string_lossy().replace('\\', "/");
        if rel == ".lteditor" {
            continue;
        }
        if e.file_type().unwrap().is_dir() {
            collect(root, &e.path(), out);
        } else {
            out.push((rel, fs::read(e.path()).unwrap()));
        }
    }
    out.sort();
}

struct Temp(PathBuf);

impl Temp {
    fn new() -> Self {
        use std::time::{SystemTime, UNIX_EPOCH};
        // Tests run on several threads at once: the clock alone can repeat.
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let n = format!(
            "{}-{}",
            SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos(),
            NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        );
        let dir = std::env::temp_dir().join(format!("lt-project-fuzz-{}-{n}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        Temp(dir)
    }
}

impl Drop for Temp {
    fn drop(&mut self) {
        remove(&self.0);
    }
}

/// Remove a folder, read-only files included.
fn remove(p: &Path) {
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
    unlock(p);
    let _ = fs::remove_dir_all(p);
}

/// Open a project made of `files` and use everything it read. Returns whether it opened.
/// A project folder reused from case to case: only files that differ from
/// what is on disk are written, which keeps a case to a few milliseconds.
struct CaseDir {
    dir: PathBuf,
    on_disk: Vec<(String, Vec<u8>)>,
}

impl CaseDir {
    fn new(dir: PathBuf) -> Self {
        fs::create_dir_all(&dir).unwrap();
        CaseDir { dir, on_disk: Vec::new() }
    }

    /// Make the folder hold exactly `files`.
    fn set(&mut self, files: &[(String, Vec<u8>)]) {
        for (name, _) in &self.on_disk {
            if !files.iter().any(|(n, _)| n == name) {
                let _ = fs::remove_file(self.dir.join(name));
            }
        }
        for (name, bytes) in files {
            if self.on_disk.iter().any(|(n, b)| n == name && b == bytes) {
                continue;
            }
            let path = self.dir.join(name);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(&path, bytes).unwrap();
        }
        self.on_disk = files.to_vec();
    }

    /// After a writer has been in: drop its cache and lock, and read back
    /// what it changed.
    fn reread(&mut self) {
        remove(&self.dir.join(".lteditor"));
        let mut out = Vec::new();
        collect(&self.dir, &self.dir, &mut out);
        self.on_disk = out;
    }

    /// Set the files, open, use what opened. Returns whether it opened.
    fn open_and_use(&mut self, files: &[(String, Vec<u8>)], writer: bool) -> bool {
        self.set(files);
        let opened = open_and_use(&self.dir, writer);
        if writer {
            self.reread();
        }
        opened
    }
}

fn open_and_use(dir: &Path, writer: bool) -> bool {
    let opened = if writer { Project::open(dir) } else { Project::open_read_only(dir) };
    let Ok(p) = opened else {
        // A refusal must say why.
        let e = opened.err().unwrap();
        assert!(!e.to_string().is_empty());
        return false;
    };
    let _ = p.verify_versions();
    let _ = p.summary();
    for v in p.versions().versions.clone() {
        for i in 0..p.element_count() {
            let _ = p.version_bytes(&v.version_id, i);
            let _ = p.version_sum8(&v.version_id, i);
        }
    }
    for i in 0..p.element_count() {
        let base = p.original(i).unwrap().to_vec();
        let working = p.working(i).unwrap().to_vec();
        assert_eq!(base.len(), working.len(), "VER-3: every version of an element has one length");
        let id = &p.manifest().elements[i].element_id;
        let img = Image::with_baseline(base, working).unwrap();
        for (pack, _) in p.pack_list() {
            for m in pack.maps.iter().filter(|m| &m.element_id == id) {
                // Open accepts a map only if it fits its element.
                m.validate(img.len()).unwrap_or_else(|e| panic!("open accepted map {:?} that does not fit: {e}", m.name));
                exercise_map(m, &img);
            }
        }
    }
    for b in p.bookmarks() {
        assert!(b.is_valid(p.manifest()));
    }
    // Whatever list the project accepted gives only paths inside its own attachments folder.
    if let Ok(list) = p.attachments() {
        for a in &list {
            match p.attachment_path(a) {
                Ok(path) => {
                    assert!(path.starts_with(dir.join("attachments")), "an attachment path left the folder: {}", path.display());
                    assert!(a.relative_path().is_ok());
                }
                Err(e) => assert!(!e.to_string().is_empty()),
            }
        }
    } else {
        assert!(!p.report().refused_files.is_empty() || p.attachments().is_err());
    }
    // The file name made from a pack's name, whatever the pack is called.
    for (pack, _) in p.pack_list() {
        let name = ltdef::file_name(&pack.name);
        assert!(project::check_file_name(&name).is_ok(), "{name:?}");
    }
    let _ = p.external_changes();
    true
}

fn fuzz_project_files(seed: u64, cases: usize) {
    let t = Temp::new();
    let good = sample_project(&t.0);
    let names: Vec<String> = good.iter().map(|(n, _)| n.clone()).filter(|n| !n.starts_with("elements/")).collect();
    assert!(names.iter().filter(|n| n.ends_with(".ltv")).count() == 2, "{names:?}");
    // The unchanged project opens and is used without trouble.
    let mut case_dir = CaseDir::new(t.0.join("case.ltproj"));
    assert!(case_dir.open_and_use(&good, true));
    assert!(case_dir.open_and_use(&good, false));

    let mut rng = Rng(seed);
    let mut opened = 0;
    for _ in 0..cases {
        let mut files = good.clone();
        for _ in 0..1 + rng.below(2) {
            let name = rng.pick(&names).clone();
            let (_, bytes) = files.iter_mut().find(|(n, _)| *n == name).unwrap();
            *bytes = if name.ends_with(".ltv") {
                mutate_blob(&mut rng, bytes)
            } else if name == project::JOURNAL {
                mutate_journal(&mut rng, bytes)
            } else {
                mutate_json(&mut rng, bytes)
            };
        }
        if rng.below(30) == 0 {
            // A missing file.
            let i = rng.below(files.len() as u64) as usize;
            files.remove(i);
        }
        if case_dir.open_and_use(&files, rng.below(4) == 0) {
            opened += 1;
        }
    }
    assert!(opened > cases / 20, "only {opened} of {cases} mutated projects opened: the mutations are too blunt");
}

// --- reader by reader --------------------------------------------------------

fn fuzz_json_readers(seed: u64, cases: usize) {
    let t = Temp::new();
    let good = sample_project(&t.0);
    let get = |name: &str| good.iter().find(|(n, _)| n == name).unwrap().1.clone();
    let manifest_bytes = get(project::MANIFEST);
    let versions_bytes = get(project::VERSIONS);
    let packs_bytes = get(project::PACKS);
    let pack_name = good.iter().map(|(n, _)| n.clone()).find(|n| n.starts_with("packs/") && n != project::PACKS).unwrap();
    let pack_bytes = get(&pack_name);
    let manifest: Manifest = serde_json::from_slice(&manifest_bytes).unwrap();
    let img = image(LEN);
    let mut rng = Rng(seed);
    for _ in 0..cases {
        // project.json
        if let Ok(m) = serde_json::from_slice::<Manifest>(&mutate_json(&mut rng, &manifest_bytes)) {
            let _ = m.validate();
        }
        // versions/versions.json
        if let Ok(v) = serde_json::from_slice::<VersionsFile>(&mutate_json(&mut rng, &versions_bytes)) {
            let _ = v.validate(&manifest);
        }
        // packs/packs.json
        let _ = serde_json::from_slice::<PacksFile>(&mutate_json(&mut rng, &packs_bytes));
        // packs/<packId>.json, and every map in it against the image.
        if let Ok(p) = serde_json::from_slice::<Pack>(&mutate_json(&mut rng, &pack_bytes)) {
            let _ = p.validate();
            exercise_pack(&p, &img);
        }
    }
}

fn fuzz_journal(seed: u64, cases: usize) {
    let t = Temp::new();
    let good = sample_project(&t.0);
    let journal = good.iter().find(|(n, _)| n == project::JOURNAL).unwrap().1.clone();
    assert!(project::journal::read(&t.0.join("sample.ltproj").join(project::JOURNAL)).unwrap().records.len() == 2);
    let path = t.0.join("journal");
    let mut rng = Rng(seed);
    for _ in 0..cases {
        let bytes = mutate_journal(&mut rng, &journal);
        fs::write(&path, &bytes).unwrap();
        match project::journal::read(&path) {
            Ok(c) => assert!(c.good_len <= bytes.len() as u64),
            Err(e) => assert!(!e.to_string().is_empty()),
        }
    }
}

fn fuzz_pack_files(seed: u64, cases: usize) {
    let t = Temp::new();
    let good = sample_project(&t.0);
    let manifest: Manifest = serde_json::from_slice(&good.iter().find(|(n, _)| n == project::MANIFEST).unwrap().1).unwrap();
    let here = ltdef::ElementInfo::of(&manifest);
    let pack = sample_pack(&manifest.elements[0].element_id);
    let file = ltdef::export(&manifest, None, &pack, None).unwrap().into_bytes();
    let elsewhere = vec![ltdef::ElementInfo { element_id: "other".into(), name: "Other".into(), length: 1024, sha256: String::new() }];
    let img = image(LEN);
    let small = image(1024);
    let mut rng = Rng(seed);
    for _ in 0..cases {
        let bytes = mutate_json(&mut rng, &file);
        let _ = ltdef::looks_like(&bytes);
        let to = if rng.below(4) == 0 { &elsewhere } else { &here };
        match ltdef::read(&bytes, to, Some(img.baseline())) {
            Ok(read) => {
                // Every map that comes through fits the element it landed on.
                let len = if std::ptr::eq(to, &elsewhere) { 1024 } else { LEN };
                for m in &read.imported.pack.maps {
                    m.validate(len).unwrap_or_else(|e| panic!("ltdef let through {:?}: {e}", m.name));
                    exercise_map(m, if len == LEN { &img } else { &small });
                }
                for p in &read.imported.pack.patches {
                    p.validate(len).unwrap_or_else(|e| panic!("ltdef let through patch {:?}: {e}", p.name));
                }
            }
            Err(e) => assert!(!e.is_empty()),
        }
    }
}

fn fuzz_selection(seed: u64, cases: usize) {
    let good = r#"{ "schemaVersion": 1, "elementId": "e", "cellWidth": 2, "ranges": [[0, 4], [8, 16], [100, 200]] }"#;
    let mut rng = Rng(seed);
    for _ in 0..cases {
        let bytes = mutate_json(&mut rng, good.as_bytes());
        let text = String::from_utf8_lossy(&bytes);
        let len = rng.below(400) as usize;
        if let Ok(ranges) = SavedSelection::parse(&text, len) {
            for r in &ranges {
                assert!(r.start < r.end && r.end <= len, "{r:?} for {len} bytes");
            }
            assert!(ranges.windows(2).all(|w| w[0].end < w[1].start), "sorted, apart: {ranges:?}");
        }
    }
}

fn fuzz_version_blobs(seed: u64, cases: usize) {
    // Version files reached through the project's own reader (the parser is
    // private): mutate one `.ltv`, then rebuild every version from storage.
    let t = Temp::new();
    let good = sample_project(&t.0);
    let blobs: Vec<String> = good.iter().map(|(n, _)| n.clone()).filter(|n| n.ends_with(".ltv")).collect();
    let dir = t.0.join("blobs.ltproj");
    for (name, bytes) in &good {
        let path = dir.join(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, bytes).unwrap();
    }
    let p = Project::open_read_only(&dir).unwrap();
    let ids: Vec<String> = p.versions().versions.iter().map(|v| v.version_id.clone()).collect();
    let mut rng = Rng(seed);
    for _ in 0..cases {
        let name = rng.pick(&blobs);
        let good_bytes = &good.iter().find(|(n, _)| n == name).unwrap().1;
        fs::write(dir.join(name), mutate_blob(&mut rng, good_bytes)).unwrap();
        for id in &ids {
            match p.rebuild_version(id, 0) {
                Ok(bytes) => assert_eq!(bytes.len(), LEN),
                Err(e) => assert!(!e.to_string().is_empty()),
            }
        }
        fs::write(dir.join(name), good_bytes).unwrap();
    }
}

// --- the tests ---------------------------------------------------------------

#[test]
fn mutated_project_folders_open_or_fail_without_panicking() {
    fuzz_project_files(0x1357_9BDF_2468_ACE0, 400);
}

#[test]
fn mutated_project_json_files_never_panic() {
    fuzz_json_readers(0x0BAD_F00D_DEAD_BEEF, 3000);
}

#[test]
fn mutated_journals_never_panic() {
    fuzz_journal(0x7777_1234_5678_9999, 1000);
}

#[test]
fn mutated_version_files_never_panic() {
    fuzz_version_blobs(0x0123_4567_89AB_CDEF, 300);
}

#[test]
fn mutated_native_pack_files_never_panic() {
    fuzz_pack_files(0xC0FF_EE00_1234_5678, 3000);
}

#[test]
fn mutated_selection_files_never_panic() {
    fuzz_selection(0x2468_1357_9BDF_ACE0, 5000);
}

#[test]
fn random_bytes_never_panic_any_reader() {
    let t = Temp::new();
    let path = t.0.join("random");
    let img = image(LEN);
    let here = vec![ltdef::ElementInfo { element_id: "e".into(), name: "E".into(), length: LEN as u64, sha256: String::new() }];
    let mut rng = Rng(0x5EED_5EED_5EED_5EED);
    for _ in 0..3000 {
        let len = rng.below(300) as usize;
        let bytes: Vec<u8> = (0..len).map(|_| rng.next() as u8).collect();
        let text = String::from_utf8_lossy(&bytes);
        let _ = serde_json::from_slice::<Manifest>(&bytes).map(|m| m.validate());
        let _ = serde_json::from_slice::<Pack>(&bytes).map(|p| exercise_pack(&p, &img));
        let _ = ltdef::read(&bytes, &here, None);
        let _ = SavedSelection::parse(&text, LEN);
        fs::write(&path, &bytes).unwrap();
        let _ = project::journal::read(&path);
    }
}

/// Many more cases with other seeds. Run with `--release -- --ignored`.
#[test]
#[ignore]
fn long_fuzz_run() {
    for round in 0..10u64 {
        let seed = 0x9E37_79B9_7F4A_7C15u64.wrapping_mul(round + 1);
        fuzz_project_files(seed, 4000);
        fuzz_json_readers(seed ^ 1, 30_000);
        fuzz_journal(seed ^ 2, 10_000);
        fuzz_version_blobs(seed ^ 3, 3000);
        fuzz_pack_files(seed ^ 4, 30_000);
        fuzz_selection(seed ^ 6, 50_000);
    }
}

// --- panics found by these tests, kept as regressions -------------------------

#[test]
fn found_bit_field_of_no_bits() {
    // A bit field 0 bits wide at bit 0 underflowed while its error message was made.
    let mut m = MapDef::new("Flags", "e", 0x10, 1, 1, DataMode::U8);
    m.bits = Some(BitField { offset: 0, width: 0 });
    let why = m.validate(LEN).unwrap_err();
    assert!(why.contains("bit"), "{why}");
    let _ = BitField { offset: 0, width: 0 }.label();
}

#[test]
fn found_journal_edit_number_at_the_top() {
    // An edit numbered u64::MAX overflowed when open worked out the next number.
    let t = Temp::new();
    let good = sample_project(&t.0);
    let mut files = good.clone();
    let (_, bytes) = files.iter_mut().find(|(n, _)| n == project::JOURNAL).unwrap();
    let text = String::from_utf8(bytes.clone()).unwrap();
    let mut lines: Vec<String> = text.lines().map(str::to_owned).collect();
    // Edits must now be numbered one after another, so a number that is out of
    // step at the end is a torn line (dropped). To reach the overflow the number
    // is on the only edit: the header and that one line.
    lines.truncate(2);
    let last = lines.last_mut().unwrap();
    let mut record: Value = serde_json::from_str(last.rsplit_once(' ').unwrap().0).unwrap();
    record["seq"] = u64::MAX.into();
    let json = serde_json::to_string(&record).unwrap();
    *last = format!("{json} {}", &sha256_hex(json.as_bytes())[..16]);
    *bytes = (lines.join("\n") + "\n").into_bytes();
    let mut dir = CaseDir::new(t.0.join("seq.ltproj"));
    dir.set(&files);
    for writer in [false, true] {
        let opened = if writer { Project::open(&dir.dir) } else { Project::open_read_only(&dir.dir) };
        match opened {
            Err(project::Error::Invalid { reason, .. }) => assert!(reason.contains("too large"), "{reason}"),
            Err(e) => panic!("{e}"),
            Ok(_) => panic!("opened with an edit number that cannot be followed"),
        }
    }
}

#[test]
fn found_project_pack_map_outside_its_element() {
    // Open accepted a pack whose map lies outside its element; walking the
    // map then overflowed. Open now checks maps as saving a pack does.
    let t = Temp::new();
    let good = sample_project(&t.0);
    let pack_name = good.iter().map(|(n, _)| n.clone()).find(|n| n.starts_with("packs/") && n != project::PACKS).unwrap();
    let cases = [("address", Value::from(u64::MAX - 3)), ("address", Value::from(LEN as u64)), ("elementId", Value::from("nowhere"))];
    for (k, (field, value)) in cases.into_iter().enumerate() {
        let mut files = good.clone();
        let (_, bytes) = files.iter_mut().find(|(n, _)| *n == pack_name).unwrap();
        let mut pack: Value = serde_json::from_slice(bytes).unwrap();
        pack["maps"][0][field] = value.clone();
        *bytes = serde_json::to_vec_pretty(&pack).unwrap();
        let dir = t.0.join(format!("case{k}.ltproj"));
        for (name, bytes) in &files {
            let path = dir.join(name);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(&path, bytes).unwrap();
        }
        match Project::open_read_only(&dir) {
            Err(project::Error::Invalid { path, reason }) => {
                assert!(path.ends_with(&pack_name), "{}", path.display());
                assert!(reason.contains("map \"Table\""), "{reason}");
            }
            Err(e) => panic!("{field} = {value}: {e}"),
            Ok(p) => {
                let m = &p.pack_list().next().unwrap().0.maps[0];
                let _ = m.occupied();
                panic!("{field} = {value}: opened with a map outside its element");
            }
        }
    }
}
