//! Symbols, map inputs and fault tables through a project: saved and reopened,
//! kept valid when the file is resized, and edited through the same history and
//! journal as any other change.

use std::fs;
use std::path::PathBuf;

use le_core::edit::History;
use le_core::faults::{CodeFormat, FaultColumn, FaultRole, FaultTable};
use le_core::maps::{MapDef, Origin, Pack};
use le_core::project::{Project, Resize};
use le_core::symbols::{Inputs, Symbol};
use le_core::{DataMode, Image};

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
        let dir = std::env::temp_dir().join(format!("lt-symfault-test-{}-{n}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        Temp(dir)
    }
}

impl Drop for Temp {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

const LEN: usize = 64 * 1024;

fn project(t: &Temp) -> Project {
    // Zero bytes make the fault tables easy to read; the codes are written below.
    Project::create(&t.0.join("p.ltproj"), "p", vec![0u8; LEN]).unwrap()
}

/// A pack with symbols (RAM, file), a map naming them, and a Bosch-style fault table.
fn pack(e: &str) -> Pack {
    let mut p = Pack::new("Sym", Origin::User);
    let ram = Symbol::ram("nmot_w", "Engine speed", 0xD000_1234, DataMode::U16HiLo);
    let mut temp = Symbol::file("temp", "Temp", e, 0x1000, DataMode::U8);
    temp.factor = 0.5;
    temp.offset = -40.0;
    let far = Symbol::file("far", "Far", e, 0x100, DataMode::U8);
    p.symbols = vec![ram, temp, far];
    let mut m = MapDef::new("Ignition", e, 0x2000, 4, 4, DataMode::U8);
    m.inputs = Inputs { x: Some("nmot_w".into()), y: Some("far".into()), output: Some("temp".into()) };
    let mut other = MapDef::new("Other", e, 0x3000, 2, 2, DataMode::U8);
    other.inputs = Inputs { x: Some("temp".into()), ..Inputs::default() };
    p.maps = vec![m, other];
    p.fault_tables = vec![FaultTable::new(
        "dfes",
        "DFES",
        e,
        3,
        vec![
            FaultColumn { code_format: Some(CodeFormat::Obd), ..FaultColumn::new("DTCO", FaultRole::Code, 0x4000, DataMode::U16HiLo) },
            FaultColumn::new("Cls", FaultRole::Class, 0x4010, DataMode::U8),
        ],
    )];
    p
}

#[test]
fn symbols_inputs_and_fault_tables_are_saved_in_the_pack_file_and_come_back() {
    let t = Temp::new();
    let mut p = project(&t);
    let e = p.manifest().elements[0].element_id.clone();
    let pack = pack(&e);
    let id = pack.pack_id.clone();
    p.save_pack(pack.clone()).unwrap();
    let root = p.root().to_path_buf();
    drop(p);
    let text = fs::read_to_string(root.join(format!("packs/{id}.json"))).unwrap();
    let v: serde_json::Value = serde_json::from_str(&text).unwrap();
    assert_eq!(v["symbols"].as_array().unwrap().len(), 3);
    assert_eq!(v["symbols"][0].get("elementId"), None, "a RAM symbol is in no file");
    assert_eq!(v["symbols"][1]["elementId"], e.as_str());
    assert_eq!(v["faultTables"][0]["elementId"], e.as_str());
    assert_eq!(v["maps"][0]["inputs"]["output"], "temp");
    let p = Project::open_read_only(&root).unwrap();
    assert_eq!(p.pack(&id).unwrap().symbols, pack.symbols);
    assert_eq!(p.pack(&id).unwrap().fault_tables, pack.fault_tables);
    assert_eq!(p.pack(&id).unwrap().maps[0].inputs, pack.maps[0].inputs);
    // A pack without any of it writes none of the keys.
    let mut plain = Pack::new("Plain", Origin::User);
    plain.maps.push(MapDef::new("M", &e, 0, 1, 1, DataMode::U8));
    assert!(!serde_json::to_string(&plain).unwrap().contains("symbols"));
    assert!(!serde_json::to_string(&plain).unwrap().contains("faultTables"));
    assert!(!serde_json::to_string(&plain).unwrap().contains("inputs"));
}

#[test]
fn a_pack_with_a_symbol_or_fault_table_that_does_not_fit_the_project_is_not_saved() {
    let t = Temp::new();
    let mut p = project(&t);
    let e = p.manifest().elements[0].element_id.clone();
    let mut bad = pack(&e);
    bad.symbols[1].address = Some(LEN as u64);
    assert!(p.save_pack(bad).unwrap_err().to_string().contains("past the end"));
    let mut bad = pack(&e);
    bad.fault_tables[0].columns[1].address = LEN as u64 - 2;
    assert!(p.save_pack(bad).unwrap_err().to_string().contains("Cls"));
    let mut bad = pack(&e);
    bad.symbols[1].element_id = "nope".into();
    assert!(p.save_pack(bad).unwrap_err().to_string().contains("does not have"));
    let mut bad = pack(&e);
    bad.maps[0].inputs.x = Some("ghost".into());
    assert!(p.save_pack(bad).unwrap_err().to_string().contains("ghost"));
    assert!(p.pack_list().next().is_none(), "nothing was saved");
}

#[test]
fn resize_shifts_file_symbols_and_fault_tables_drops_cut_ones_and_leaves_ram_symbols() {
    let t = Temp::new();
    let mut p = project(&t);
    let e = p.manifest().elements[0].element_id.clone();
    let pack = pack(&e);
    let id = pack.pack_id.clone();
    p.save_pack(pack).unwrap();
    // Cut 0x200 at the front: "far" (0x100) goes, the map naming it keeps its other inputs.
    let report = p.resize_element(0, Resize { front: -0x200, back: 0, fill: 0 }).unwrap();
    assert_eq!(report.symbols_removed, ["Far"]);
    assert_eq!(report.symbols_moved, 1, "temp; the RAM symbol is not in the file");
    assert_eq!((report.fault_tables_moved, report.fault_tables_removed.len()), (1, 0));
    for p in [&p, &Project::open_read_only(p.root()).unwrap()] {
        let pack = p.pack(&id).unwrap();
        pack.validate().unwrap();
        let ids: Vec<&str> = pack.symbols.iter().map(|s| s.id.as_str()).collect();
        assert_eq!(ids, ["nmot_w", "temp"]);
        assert_eq!(pack.symbol("temp").unwrap().address, Some(0xE00));
        assert_eq!(pack.symbol("nmot_w").unwrap().cpu_address, Some(0xD000_1234), "RAM is left alone");
        assert_eq!(pack.maps[0].inputs, Inputs { x: Some("nmot_w".into()), y: None, output: Some("temp".into()) });
        assert_eq!(pack.fault_tables[0].columns[0].address, 0x3E00);
        assert_eq!(pack.fault_tables[0].columns[1].address, 0x3E10);
    }
    // Growing at the front moves them the other way and drops nothing.
    let report = p.resize_element(0, Resize { front: 0x100, back: 0x10, fill: 0 }).unwrap();
    assert_eq!((report.symbols_moved, report.symbols_removed.len(), report.fault_tables_moved), (1, 0, 1));
    assert_eq!(p.pack(&id).unwrap().symbol("temp").unwrap().address, Some(0xF00));
    assert_eq!(p.pack(&id).unwrap().fault_tables[0].columns[1].address, 0x3F10);
}

#[test]
fn a_fault_table_that_loses_a_column_to_a_cut_goes_whole_and_nothing_else_does() {
    let t = Temp::new();
    let mut p = project(&t);
    let e = p.manifest().elements[0].element_id.clone();
    let mut pack = pack(&e);
    // The class column is at the very end of the file: cutting the end loses it, not the codes.
    pack.fault_tables[0].columns[1].address = LEN as u64 - 3;
    let id = pack.pack_id.clone();
    p.save_pack(pack).unwrap();
    let report = p.resize_element(0, Resize { front: 0, back: -2, fill: 0 }).unwrap();
    assert_eq!(report.fault_tables_removed, ["DFES"]);
    assert_eq!(report.fault_tables_moved, 0);
    let pack = p.pack(&id).unwrap();
    assert!(pack.fault_tables.is_empty(), "no table is kept with a column missing");
    assert_eq!(pack.symbols.len(), 3, "symbols in the kept part stay");
    assert_eq!(pack.maps.len(), 2);
    pack.validate().unwrap();
}

#[test]
fn a_fault_table_edit_goes_through_history_and_the_journal_and_undoes() {
    let t = Temp::new();
    let mut p = project(&t);
    let e = p.manifest().elements[0].element_id.clone();
    let pack = pack(&e);
    let table = pack.fault_tables[0].clone();
    // The codes, written the way any edit is.
    for (i, code) in [0x0401u16, 0xC100, 0x0123].iter().enumerate() {
        p.write(0, 0x4000 + 2 * i as u64, &code.to_be_bytes()).unwrap();
    }
    p.write(0, 0x4010, &[3, 5, 7]).unwrap();
    p.save_pack(pack.clone()).unwrap();
    let image = |p: &Project| Image::with_baseline(p.original(0).unwrap().to_vec(), p.working(0).unwrap().to_vec()).unwrap();
    let mut img = image(&p);
    assert_eq!(table.cell(&pack, &img, 0, 1, 0).unwrap().text, "U0100");
    assert!(table.cell(&pack, &img, 0, 1, 0).unwrap().changed, "differs from the original version");

    // An edit: a proposal, applied to the image by the history (the same step a map cell takes), then written to the journal.
    let mut history = History::default();
    let proposal = table.propose_cell(&pack, &img, 0, 0, 0, "P0402").unwrap();
    let writes = history.apply(&mut img, proposal);
    assert_eq!(writes.len(), 1);
    for (offset, bytes) in &writes {
        p.write(0, *offset as u64, bytes).unwrap();
    }
    assert_eq!(&p.working(0).unwrap()[0x4000..0x4002], &[0x04, 0x02]);
    // "Switch off" is a proposal too: its cells are listed first, then it is applied in one step.
    let off = table.switch_off(&pack, &img, &[0, 1]).unwrap();
    assert_eq!(off.changes.len(), 2);
    let writes = history.apply(&mut img, off.proposal);
    for (offset, bytes) in &writes {
        p.write(0, *offset as u64, bytes).unwrap();
    }
    assert_eq!(&p.working(0).unwrap()[0x4010..0x4013], &[0, 0, 7]);
    assert_eq!(history.len(), 2);
    // Both survive a reopen (they are in the journal).
    p.flush().unwrap();
    let root = p.root().to_path_buf();
    drop(p);
    let mut p = Project::open(&root).unwrap();
    assert_eq!(&p.working(0).unwrap()[0x4000..0x4002], &[0x04, 0x02]);
    assert_eq!(&p.working(0).unwrap()[0x4010..0x4013], &[0, 0, 7]);
    // Undo walks both back.
    for _ in 0..2 {
        let (_, writes) = history.undo(&mut img).unwrap();
        for (offset, bytes) in &writes {
            p.write(0, *offset as u64, bytes).unwrap();
        }
    }
    assert_eq!(&p.working(0).unwrap()[0x4000..0x4002], &[0x04, 0x01]);
    assert_eq!(&p.working(0).unwrap()[0x4010..0x4013], &[3, 5, 7]);
    drop(p);
    // A project opened read-only refuses the write: there is no way around the journal.
    let mut ro = Project::open_read_only(&root).unwrap();
    let proposal = table.propose_cell(&pack, &img, 0, 0, 0, "P0402").unwrap();
    let mut scratch = Image::with_baseline(img.baseline().to_vec(), img.data().to_vec()).unwrap();
    let writes = History::default().apply(&mut scratch, proposal);
    assert!(ro.write(0, writes[0].0 as u64, &writes[0].1).is_err());
}

#[test]
fn the_values_of_a_file_symbol_follow_the_open_version() {
    let t = Temp::new();
    let mut p = project(&t);
    let e = p.manifest().elements[0].element_id.clone();
    let pack = pack(&e);
    p.write(0, 0x1000, &[100]).unwrap();
    let img = Image::with_baseline(p.original(0).unwrap().to_vec(), p.working(0).unwrap().to_vec()).unwrap();
    let v = pack.symbol_value(pack.symbol("temp").unwrap(), &img).unwrap();
    assert_eq!((v.raw, v.number, v.text.as_str(), v.changed), (100, 10.0, "10.0", true));
}

#[test]
fn random_and_mutated_definitions_never_panic() {
    use le_core::faults;
    let mut state = 0x9E37_79B9_7F4A_7C15u64;
    let mut next = move || {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        state
    };
    let base = serde_json::to_string(&pack("flash").fault_tables[0]).unwrap();
    let symbol = serde_json::to_string(&pack("flash").symbols[1]).unwrap();
    for round in 0..3000 {
        // A definition: the valid one with a few bytes changed, or bytes outright.
        let mut def: Vec<u8> = if round % 3 == 0 {
            (0..(next() % 200) as usize).map(|_| next() as u8).collect()
        } else if round % 3 == 1 {
            base.clone().into_bytes()
        } else {
            symbol.clone().into_bytes()
        };
        for _ in 0..next() % 4 {
            if def.is_empty() {
                break;
            }
            let at = (next() % def.len() as u64) as usize;
            def[at] = next() as u8;
        }
        let image = Image::new((0..(next() % 300) as usize).map(|_| next() as u8).collect());
        let mut p = Pack::new("fuzz", Origin::User);
        if let Ok(t) = faults::table_from_json(&def) {
            let valid = t.validate().is_ok() && t.validate_in(image.len()).is_ok();
            let _ = t.cell(&p, &image, 0, 0, 0);
            if valid {
                let _ = t.read_rows(&p, &image, 0..t.count.min(32));
                let _ = t.find_code(&p, &image, "P0401");
                let _ = t.switch_off(&p, &image, &[0]);
                let _ = t.propose_cell(&p, &image, 0, 0, 0, "P0123");
            }
            p.fault_tables.push(t);
            let _ = p.validate();
            let _ = p.validate_placement(|_| Some(image.len()));
        }
        if let Ok(s) = le_core::symbols::symbol_from_json(&def) {
            let _ = s.validate();
            let _ = p.symbol_value(&s, &image);
            let id = s.id.clone();
            p.symbols.push(s);
            let _ = p.propose_symbol_value(&id, &image, "2.5");
        }
    }
    for v in (0..=u16::MAX).step_by(3) {
        assert_eq!(faults::parse_obd(&faults::obd_text(v)), Some(v));
    }
}
