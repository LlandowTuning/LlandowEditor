//! A definition file through a project: what it says about itself, and what an
//! importer reported, must survive import -> save -> reopen -> export.

use std::fs;
use std::path::PathBuf;

use le_core::DataMode;
use le_core::ltdef::{self, Fit};
use le_core::maps::{MapDef, Origin, Pack};
use le_core::project::Project;
use le_core::view::Show;

struct Temp(PathBuf);

impl Temp {
    fn new() -> Self {
        use std::time::{SystemTime, UNIX_EPOCH};
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let n = format!(
            "{}-{}",
            SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos(),
            NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        );
        let dir = std::env::temp_dir().join(format!("lt-ltdef-test-{}-{n}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        Temp(dir)
    }
}

impl Drop for Temp {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

const LEN: usize = 4096;

fn project(t: &Temp, name: &str) -> Project {
    let mut p = Project::create(&t.0.join(format!("{name}.ltproj")), name, le_core::synthetic_image(LEN, 0xAB)).unwrap();
    p.set_property("ecuMaker", "Bosch").unwrap();
    p.set_property("ecuHardware", "0281011111").unwrap();
    p
}

/// A definition as another project would export it, with everything the pack
/// has no field for: its description, author, licence, revision, source and memory.
fn their_file(source: &Project) -> String {
    let e = &source.manifest().elements[0].element_id;
    let mut pack = Pack::new("Theirs", Origin::User);
    pack.description = "Stage 1 maps".into();
    pack.author = "A. Tuner".into();
    pack.licence = "Private use".into();
    pack.revision = "4".into();
    pack.modified_at = Some("2026-12-11T09:00:00Z".into());
    pack.language = Some("de".into());
    pack.memory = Some(le_core::maps::Memory {
        regions: vec![le_core::maps::MemoryRegion { name: "Flash".into(), file_offset: 0, cpu_address: 0x8000_0000, length: LEN as u64 }],
        ram: vec![le_core::maps::RamRange { name: "RAM".into(), cpu_address: 0xD000_0000, length: 0x1000 }],
    });
    ltdef::record_source(&mut pack, "WinOLS KP 839", "theirs.kp", &[("Packed".into(), "bit fields".into())], &[("radix".into(), 2)]);
    pack.maps.push(MapDef::new("Torque", e, 0x100, 4, 2, DataMode::U16LoHi));
    ltdef::export(source.manifest(), None, &pack, None).unwrap()
}

fn import(p: &mut Project, text: &str) -> ltdef::Read {
    let here = ltdef::ElementInfo::of(p.manifest());
    let mut read = ltdef::read(text.as_bytes(), &here, p.original(0)).unwrap();
    let ids: std::collections::HashSet<String> = p.pack_list().flat_map(|(p, _)| p.maps.iter().map(|m| m.map_id.clone())).collect();
    let taken = |id: &str| p.pack(id).is_some();
    ltdef::renew_ids(&mut read.imported.pack, taken, |id| ids.contains(id));
    p.save_pack(read.imported.pack.clone()).unwrap();
    read
}

#[test]
fn initial_display_survives_ltdef_native_reopen_copy_and_reexport() {
    let t = Temp::new();
    let mut p = project(&t, "display");
    let mut pack = Pack::new("Display", Origin::User);
    let element = &p.manifest().elements[0].element_id;
    let modes = [Show::Current, Show::Original, Show::Difference, Show::Percent];
    for (i, show) in modes.iter().enumerate() {
        let mut m = MapDef::new(&format!("Map {i}"), element, i as u64 * 16, 4, 2, DataMode::U16LoHi);
        m.initial_show = *show;
        m.unit = "-".into();
        pack.maps.push(m);
    }
    let text = ltdef::export(p.manifest(), None, &pack, None).unwrap();
    let json: serde_json::Value = serde_json::from_str(&text).unwrap();
    assert!(json["maps"][0].get("initialShow").is_none());
    assert_eq!(json["maps"][3]["initialShow"], "percent");
    let read = import(&mut p, &text);
    assert!(read.imported.losses.is_empty() && read.imported.skipped.is_empty());
    let root = p.root().to_owned();
    p.close();
    let p = Project::open(&root).unwrap();
    let reopened = p.pack(&read.imported.pack.pack_id).unwrap();
    assert_eq!(reopened.maps.iter().map(|m| m.initial_show).collect::<Vec<_>>(), modes);
    assert_eq!(reopened.maps[3].next_copy().initial_show, Show::Percent);
    let out = ltdef::export(p.manifest(), None, reopened, None).unwrap();
    let again = ltdef::read(out.as_bytes(), &ltdef::ElementInfo::of(p.manifest()), p.original(0)).unwrap();
    assert_eq!(again.imported.pack.maps, reopened.maps);
}

#[test]
fn definition_metadata_and_the_stored_report_survive_import_save_reopen_export() {
    let t = Temp::new();
    // The same file in both projects: the same hash.
    let theirs = project(&t, "theirs");
    let text = their_file(&theirs);
    let mut mine = Project::create(&t.0.join("mine.ltproj"), "mine", theirs.original(0).unwrap().to_vec()).unwrap();
    let first = import(&mut mine, &text);
    assert_eq!(first.placement.fit, Fit::Same);
    let id = first.imported.pack.pack_id.clone();
    let root = mine.root().to_path_buf();
    mine.flush().unwrap();
    drop(mine);

    // Reopened: the pack on disk holds the metadata.
    let on_disk = fs::read_to_string(root.join(format!("packs/{id}.json"))).unwrap();
    assert!(on_disk.contains("\"author\": \"A. Tuner\"") && on_disk.contains("\"source\"") && on_disk.contains("\"memory\""), "{on_disk}");
    let mine = Project::open(&root).unwrap();
    let pack = mine.pack(&id).unwrap();
    assert_eq!(pack.origin, Origin::Imported);
    assert_eq!((pack.description.as_str(), pack.licence.as_str(), pack.revision.as_str()), ("Stage 1 maps", "Private use", "4"));
    let source = pack.source.as_ref().unwrap();
    assert_eq!(
        (source.format.as_str(), source.file_name.as_str(), source.losses.len(), source.skipped.len()),
        ("WinOLS KP 839", "theirs.kp", 1, 1)
    );

    // Exported again: all of it is in the new file, for this project's file.
    let out = ltdef::export(mine.manifest(), mine.identity().as_ref(), pack, None).unwrap();
    let file = ltdef::parse(out.as_bytes()).unwrap().file;
    let d = &file.definition;
    assert_eq!(
        (d.id.as_str(), d.name.as_str(), d.author.as_str(), d.licence.as_str(), d.revision.as_str()),
        (id.as_str(), "Theirs", "A. Tuner", "Private use", "4")
    );
    assert_eq!(
        (d.description.as_str(), d.modified_at.as_deref(), d.language.as_deref()),
        ("Stage 1 maps", Some("2026-12-11T09:00:00Z"), Some("de"))
    );
    assert_eq!(d.source.as_ref(), pack.source.as_ref());
    assert_eq!(file.memory, pack.memory, "the project has no address mapping of its own, so the pack's is written");
    assert_eq!(file.target.name, "Flash");
    assert!(file.target.ecu.is_empty(), "this project was given no ECU facts, and none are invented");
    assert!(file.written_by.is_some() && !file.exported_at.is_empty());
    assert_eq!(file.maps.len(), 1);
}

#[test]
fn a_projects_ecu_facts_go_into_the_target() {
    let t = Temp::new();
    let mine = project(&t, "facts");
    let e = &mine.manifest().elements[0];
    let mut pack = Pack::new("Mine", Origin::User);
    pack.maps.push(MapDef::new("Torque", &e.element_id, 0x100, 4, 2, DataMode::U16LoHi));
    let file = ltdef::parse(ltdef::export(mine.manifest(), mine.identity().as_ref(), &pack, None).unwrap().as_bytes()).unwrap().file;
    assert_eq!((file.target.length, file.target.sha256.as_str()), (e.length, e.sha256.as_str()));
    assert_eq!((file.target.ecu.maker.as_str(), file.target.hardware_number.as_str()), ("Bosch", "0281011111"));
    assert!(file.target.checks.is_empty() && file.memory.is_none());
}

#[test]
fn importing_twice_gives_the_second_pack_fresh_ids() {
    let t = Temp::new();
    let theirs = project(&t, "theirs");
    let text = their_file(&theirs);
    let mut mine = Project::create(&t.0.join("mine.ltproj"), "mine", theirs.original(0).unwrap().to_vec()).unwrap();
    let a = import(&mut mine, &text);
    let b = import(&mut mine, &text);
    assert_ne!(a.imported.pack.pack_id, b.imported.pack.pack_id);
    assert_ne!(a.imported.pack.maps[0].map_id, b.imported.pack.maps[0].map_id);
    assert_eq!(mine.pack_list().count(), 2);
    // The metadata is on both.
    assert!(mine.pack_list().all(|(p, _)| p.author == "A. Tuner" && p.source.is_some()));
}

#[test]
fn a_winols_csv_report_is_stored_and_travels() {
    let t = Temp::new();
    let mut mine = project(&t, "csv");
    let e = mine.manifest().elements[0].element_id.clone();
    let mut pack = Pack::new("list", Origin::Imported);
    pack.maps.push(MapDef::new("Curve", &e, 0x10, 4, 1, DataMode::U8));
    let mut got = ltdef::Imported {
        pack,
        skipped: vec![("Broken".into(), "unsupported storage".into())],
        losses: vec![("Curve — radix".into(), 1)],
        differing: Vec::new(),
    };
    assert_eq!(got.pack.maps.len(), 1);
    assert!(!got.skipped.is_empty());
    ltdef::record_source(&mut got.pack, "WinOLS CSV", "list.csv", &got.skipped, &got.losses);
    let id = got.pack.pack_id.clone();
    mine.save_pack(got.pack.clone()).unwrap();
    mine.flush().unwrap();
    let root = mine.root().to_path_buf();
    drop(mine);
    let mine = Project::open(&root).unwrap();
    let pack = mine.pack(&id).unwrap();
    let source = pack.source.as_ref().expect("the report is stored");
    assert_eq!(source.format, "WinOLS CSV");
    assert_eq!(source.skipped.len(), got.skipped.len());
    assert_eq!(source.skipped[0].name, "Broken");
    let out = ltdef::export(mine.manifest(), None, pack, None).unwrap();
    let again = ltdef::read(out.as_bytes(), &ltdef::ElementInfo::of(mine.manifest()), mine.original(0)).unwrap();
    assert_eq!(again.imported.pack.source.as_ref(), Some(source));
}
