//! FMT-1: `spec/ltproj/examples/` and `spec/ltdef/examples/` are the published
//! formats by example. These tests open them with the real readers, so the
//! specifications in `spec/` and the code cannot drift apart without one of
//! them failing.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use le_core::Image;
use le_core::ltdef::{self, Fit};
use le_core::maps::{AxisDir, AxisSource};
use le_core::project::{Project, ReadOnlyReason};

fn spec() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../spec")
}

fn example() -> PathBuf {
    spec().join("ltproj/examples/Example.ltproj")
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
        let dir = std::env::temp_dir().join(format!("lt-example-test-{}-{n}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        Temp(dir)
    }
}

impl Drop for Temp {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn copy_dir(from: &Path, to: &Path) {
    fs::create_dir_all(to).unwrap();
    for e in fs::read_dir(from).unwrap().flatten() {
        if e.file_type().unwrap().is_dir() {
            copy_dir(&e.path(), &to.join(e.file_name()));
        } else {
            fs::copy(e.path(), to.join(e.file_name())).unwrap();
        }
    }
}

fn files(root: &Path) -> BTreeMap<String, Vec<u8>> {
    fn walk(root: &Path, dir: &Path, out: &mut BTreeMap<String, Vec<u8>>) {
        for e in fs::read_dir(dir).unwrap().flatten() {
            if e.file_type().unwrap().is_dir() {
                walk(root, &e.path(), out);
            } else {
                let rel = e.path().strip_prefix(root).unwrap().to_string_lossy().replace('\\', "/");
                out.insert(rel, fs::read(e.path()).unwrap());
            }
        }
    }
    let mut out = BTreeMap::new();
    walk(root, root, &mut out);
    out
}

fn close(a: &[f64], b: &[f64]) -> bool {
    a.len() == b.len() && a.iter().zip(b).all(|(x, y)| (x - y).abs() < 1e-9)
}

#[test]
fn the_example_project_opens_and_reads_as_documented() {
    let before = files(&example());
    let p = Project::open_read_only(&example()).unwrap();
    assert_eq!(p.report().read_only, Some(ReadOnlyReason::Requested));
    assert_eq!(p.report().recovered_edits, 1, "the journal holds one unsaved edit");

    // project.json
    let m = p.manifest();
    assert_eq!((m.project_id.as_str(), m.name.as_str()), ("example-project", "Example"));
    assert_eq!(m.elements.len(), 1);
    assert_eq!((m.elements[0].element_id.as_str(), m.elements[0].length), ("flash", 1024));

    // versions.json and the .ltv delta
    let v = p.versions();
    assert_eq!(v.original_version_id, "original");
    assert_eq!(v.working_base_version_id, "stage1");
    assert_eq!(p.verify_versions().unwrap(), 2, "both versions rebuild to their recorded SHA-256");
    let original = p.version_bytes("original", 0).unwrap();
    let stage1 = p.rebuild_version("stage1", 0).unwrap();
    assert_eq!(le_core::project::changed_ranges(&original, &stage1), vec![0x120..0x122, 0x260..0x261]);

    // working/journal: one edit on top of Stage 1.
    let working = p.working(0).unwrap();
    assert_eq!(le_core::project::changed_ranges(&stage1, working), vec![0x122..0x124]);
    assert_eq!(u16::from_le_bytes([working[0x122], working[0x123]]), 1110);

    // bookmarks.json and view.json
    assert_eq!(p.bookmarks().len(), 1);
    assert_eq!((p.bookmarks()[0].slot, p.bookmarks()[0].offset), (1, 0x120));
    assert_eq!(p.view_settings().unwrap().data_mode, le_core::DataMode::U16LoHi);

    // packs: one pack, four maps, each kind of layout.
    let (pack, enabled) = p.pack_list().next().unwrap();
    assert!(enabled);
    assert_eq!(pack.pack_id, "example-maps");
    assert_eq!(pack.maps.len(), 6);
    let image = Image::with_baseline(original.to_vec(), working.to_vec()).unwrap();
    let map = |id: &str| pack.map(id).unwrap();
    for m in &pack.maps {
        m.validate(1024).unwrap();
    }

    let boost = map("boost-target");
    assert!(matches!(boost.x_axis.source, AxisSource::Memory { address: 0x100, .. }));
    assert!(close(&boost.axis_values(AxisDir::X, &image), &[1000.0, 1500.0, 2000.0, 2500.0, 3000.0, 3500.0, 4000.0, 4500.0]));
    assert!(close(&boost.axis_values(AxisDir::Y, &image), &[0.0, 25.0, 50.0, 100.0]));
    let value =
        |m: &le_core::maps::MapDef, r: usize, c: usize| m.storage.number(m.raw_at(&image, r, c).unwrap(), m.signed) * m.factor + m.offset;
    assert!((value(boost, 0, 0) - 1.100).abs() < 1e-9, "Stage 1 raised cell 0,0");
    assert!((value(boost, 0, 1) - 1.110).abs() < 1e-9, "the unsaved edit raised cell 0,1");
    assert!((value(boost, 3, 7) - 1.220).abs() < 1e-9);

    let injection = map("injection-limit");
    assert_eq!((injection.row_stride, injection.cell_stride), (1, 0));
    assert!(close(&injection.axis_values(AxisDir::Y, &image), &[2000.0, 3000.0, 4000.0]), "breakpoints stored before each row");
    assert_eq!(injection.axis_ranges(AxisDir::Y), vec![0x200..0x201, 0x207..0x208, 0x20E..0x20F]);
    assert!((value(injection, 2, 5) - 37.5).abs() < 1e-9);

    let idle = map("idle-speed");
    assert_eq!(idle.cell_stride, 2);
    assert_eq!(idle.cell_ranges(), vec![0x240..0x242, 0x244..0x246, 0x248..0x24A, 0x24C..0x24E, 0x250..0x252]);
    assert!((value(idle, 0, 4) - 800.0).abs() < 1e-9);

    let flags = map("feature-flags");
    let bits = flags.bits.unwrap();
    assert_eq!((bits.offset, bits.width), (4, 2));
    assert_eq!(flags.raw_at(&image, 0, 0), Some(3), "Stage 1 set bits 4-5 to 3");
    assert_eq!(flags.original_raw_at(&image, 0, 0), Some(2));

    // A formula, which a plain reader gets as the nearest straight line beside it.
    let temp = map("intake-temp");
    assert_eq!(temp.formula.as_ref().map(|f| f.to_shown()), Some("x * x / 650 - 40"));
    assert!(temp.locked().is_none(), "it rises steadily, so a typed value is found by search");
    assert!((temp.value_of(255) - (255.0 * 255.0 / 650.0 - 40.0)).abs() < 1e-9);
    assert!(temp.factor > 0.0 && temp.factor != 1.0, "the line beside the formula is written");
    // A value table: the pack's, given to the map that names it.
    assert_eq!(pack.value_tables.len(), 1);
    let gear = map("selected-gear");
    assert_eq!(gear.value_table.as_deref(), Some("gears"));
    assert_eq!(gear.text_of(0).as_deref(), Some("Neutral"));
    assert_eq!(gear.text_of(4).as_deref(), Some("Gear 4"));
    assert_eq!(gear.text_of(255).as_deref(), Some("Reverse"));
    assert_eq!(gear.text_of(9).as_deref(), Some("Not a gear (9)"));

    // Opening read-only changed nothing and created nothing.
    drop(p);
    assert_eq!(files(&example()), before);
}

#[test]
fn the_example_project_opens_as_the_writer() {
    let t = Temp::new();
    let root = t.0.join("Example.ltproj");
    copy_dir(&example(), &root);
    let before = files(&root);
    let p = Project::open(&root).unwrap();
    assert!(p.is_writable());
    assert_eq!(p.report().recovered_edits, 1);
    assert!(!p.report().dropped_torn_edit);
    drop(p);
    // Nothing of the example was rewritten (its summary is up to date).
    let after = files(&root);
    for (name, bytes) in &before {
        assert_eq!(after.get(name), Some(bytes), "{name} was rewritten");
    }
}

#[test]
fn the_example_definition_file_reads_back_as_the_project_pack() {
    let p = Project::open_read_only(&example()).unwrap();
    let bytes = fs::read(spec().join("ltdef/examples/example-maps.ltdef")).unwrap();
    assert!(ltdef::looks_like(&bytes));
    let here = ltdef::ElementInfo::of(p.manifest());
    let read = ltdef::read(&bytes, &here, p.original(0)).unwrap();
    assert!(read.notes.is_empty(), "{:?}", read.notes);
    assert!(read.imported.skipped.is_empty() && read.imported.losses.is_empty());
    assert_eq!(read.placement.fit, Fit::Same, "the hash is the example file's");
    assert_eq!(read.target.checks.len(), 1);
    // Its maps are the project's, map for map; what the file says about itself is kept.
    let theirs = p.pack("example-maps").unwrap();
    let mine = &read.imported.pack;
    assert_eq!(
        (&mine.maps, &mine.folders, &mine.pack_id, &mine.name, &mine.created_at),
        (&theirs.maps, &theirs.folders, &theirs.pack_id, &theirs.name, &theirs.created_at)
    );
    assert_eq!((mine.author.as_str(), mine.revision.as_str(), mine.language.as_deref()), ("LlandowEditor documentation", "1", Some("en")));
    assert!(mine.memory.as_ref().is_some_and(|m| m.regions.len() == 1 && m.ram.len() == 1));
    // And what this build writes reads back the same.
    let text = ltdef::export(p.manifest(), None, mine, None).unwrap();
    let again = ltdef::read(text.as_bytes(), &here, p.original(0)).unwrap();
    assert_eq!(again.imported.pack, read.imported.pack);
    assert_eq!(again.placement.fit, Fit::Same);
    // The file says it needs the four features it uses, and nothing else.
    let v: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
    let all = ["formula", "valueTables", "symbols", "faultTables"];
    assert_eq!(v["requires"], serde_json::json!(all));
    assert_eq!(ltdef::required_features(&ltdef::parse(&bytes).unwrap().file), all);
    assert_eq!(mine.value_tables, theirs.value_tables);
    // Symbols, a map's inputs and the fault table: the same in the file and the project's pack.
    assert_eq!((&mine.symbols, &mine.fault_tables), (&theirs.symbols, &theirs.fault_tables));
    assert_eq!(mine.ram_note(mine.symbol("nmot_w").unwrap()).as_deref(), Some("in RAM"), "the file's RAM range holds it");
    check_symbols_and_faults(theirs, &Image::with_baseline(p.original(0).unwrap().to_vec(), p.working(0).unwrap().to_vec()).unwrap());
}

/// What the example's symbols, input and fault table say, read against the example file.
fn check_symbols_and_faults(pack: &le_core::maps::Pack, image: &Image) {
    use le_core::faults::{CodeFormat, FaultRole};
    use le_core::symbols::SymbolKind;
    assert_eq!(pack.symbols.len(), 2);
    let ram = pack.symbol("nmot_w").unwrap();
    assert_eq!((ram.kind, ram.cpu_address, ram.element_id.as_str()), (SymbolKind::Ram, Some(0xD000_0400), ""));
    assert_eq!(pack.ram_note(ram), None, "the project's pack carries no memory description, so there is nothing to compare with");
    let file = pack.symbol("rpm_first").unwrap();
    assert_eq!((file.kind, file.address, file.element_id.as_str()), (SymbolKind::File, Some(0x100), "flash"));
    // The file symbol reads the first speed breakpoint of the Boost target axis (0x100..0x120).
    let first = u16::from_le_bytes([image.data()[0x100], image.data()[0x101]]) as f64;
    assert_eq!(pack.symbol_value(file, image).unwrap().raw as f64, first);
    // The Boost target map names the RAM symbol as its X input.
    let boost = pack.map("boost-target").unwrap();
    assert_eq!((boost.inputs.x.as_deref(), boost.inputs.y.as_deref(), boost.inputs.output.as_deref()), (Some("nmot_w"), None, None));
    assert_eq!(pack.symbols_used(Some(std::slice::from_ref(&boost.map_id))), ["nmot_w"]);
    assert!(pack.symbol_in_use("nmot_w") && !pack.symbol_in_use("rpm_first"));
    // One small fault table whose bytes are in the example file.
    let t = &pack.fault_tables[0];
    assert_eq!((t.id.as_str(), t.count, t.columns.len()), ("demo-faults", 4, 3));
    t.validate().unwrap();
    t.validate_in(image.len()).unwrap();
    assert_eq!((t.columns[0].role, t.columns[0].code_format), (FaultRole::Code, Some(CodeFormat::Obd)));
    let rows = t.read_rows(pack, image, 0..4);
    assert_eq!(rows.len(), 4);
    let code0 = u16::from_be_bytes([image.data()[0x40], image.data()[0x41]]);
    assert_eq!(rows[0][0].as_ref().unwrap().text, le_core::faults::obd_text(code0));
    assert_eq!(rows[0][0].as_ref().unwrap().raw, code0 as u32);
    let hits = t.find_code(pack, image, &le_core::faults::obd_text(code0));
    assert!(hits.iter().any(|h| (h.row, h.column) == (0, 0)), "{hits:?}");
}

#[test]
fn the_format_document_names_every_example_file() {
    let doc = fs::read_to_string(spec().join("ltproj/LTPROJ.md")).unwrap();
    assert!(doc.contains("examples/Example.ltproj"));
    // The definition file has its own specification and example.
    let ltdef_doc = fs::read_to_string(spec().join("ltdef/LTDEF.md")).unwrap();
    assert!(ltdef_doc.contains("examples/example-maps.ltdef"));
    assert!(doc.contains("../ltdef/LTDEF.md"), "LTPROJ.md points at the definition file's specification");
    for name in files(&example()).keys() {
        // Name the file kind, not the example's IDs: `versions/<versionId>/<elementId>.ltv`.
        let generic = match name.as_str() {
            "elements/flash.bin" => "elements/<elementId>.bin",
            "packs/example-maps.json" => "packs/<packId>.json",
            "versions/stage1/flash.ltv" => "<elementId>.ltv",
            other => other,
        };
        let short = generic.rsplit('/').next().unwrap();
        assert!(doc.contains(generic) || doc.contains(short), "LTPROJ.md does not describe {name}");
    }
}
