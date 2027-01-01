use super::*;
use crate::DataMode;
use crate::faults::{CodeFormat, FaultColumn, FaultRole};
use crate::languages::MapText;
use crate::maps::{Axis, AxisSource, BitField, Bounds, Formula, SourceLoss, SourceSkip, ValueEntry, ValueText};
use crate::patches::PatchEntry;
use crate::project::{CpuProfile, ProfileSource, Region};
use serde_json::json;

const LEN: u64 = 0x1000;

fn here() -> Vec<ElementInfo> {
    vec![ElementInfo { element_id: "elem1".into(), name: "Flash".into(), length: LEN, sha256: "ab".repeat(32) }]
}

fn bytes() -> Vec<u8> {
    (0..LEN).map(|i| (i % 251) as u8).collect()
}

/// Every field of every map, axis source, patch, definition, target and
/// memory entry set to something other than its default.
fn full_pack() -> Pack {
    let mut p = Pack::new("Stage 1", Origin::User);
    p.pack_id = "stage-1_id".into();
    // Fixed, so two packs built a moment apart are equal.
    p.created_at = "2026-12-09T09:00:00Z".into();
    p.language = Some("de".into());
    p.description = "Boost and fuel".into();
    p.author = "A. Tuner".into();
    p.licence = "Free for private use".into();
    p.revision = "3".into();
    p.modified_at = Some("2026-12-11T10:00:00Z".into());
    p.source = Some(PackSource {
        format: "WinOLS KP 839".into(),
        file_name: "stage1.kp".into(),
        title: "Stage 1 (KP)".into(),
        author: "KP author".into(),
        version: "7".into(),
        imported_at: "2026-12-10T08:00:00Z".into(),
        losses: vec![SourceLoss { what: "radix".into(), count: 4 }],
        skipped: vec![SourceSkip { name: "Packed".into(), reason: "bit fields".into() }],
        converter: None,
    });
    p.memory = Some(full_memory());
    p.folders = vec!["Boost".into(), "Boost/Targets".into(), "Empty".into()];

    // A table with a typed X axis and a Y axis stored inside its rows.
    let mut a = MapDef::new("Boost target", "elem1", 0x100, 4, 3, DataMode::U16HiLo);
    a.map_id = "boost-target".into();
    a.symbol = "LDRXN".into();
    a.description = "Target boost; \"max\"".into();
    a.translations.insert("en".into(), MapText { name: "Boost target".into(), description: "Target".into() });
    a.translations.insert("fr".into(), MapText { name: "Pression".into(), description: String::new() });
    a.text_language = Some("de".into());
    a.folder = "Boost/Targets".into();
    a.signed = true;
    a.cell_stride = 1;
    a.row_stride = 1;
    a.factor = 0.1;
    a.offset = -3.5;
    a.precision = Some(2);
    a.unit = "mbar".into();
    a.x_axis = Axis {
        name: "rpm".into(),
        unit: "1/min".into(),
        source: AxisSource::Fixed { values: vec![1000.0, 2000.0, 3000.0, 4000.0] },
        precision: Some(0),
        ..Axis::default()
    };
    a.y_axis = Axis {
        name: "load".into(),
        unit: "%".into(),
        source: AxisSource::EmbeddedInRow { storage: DataMode::U8, signed: true, factor: 0.5, offset: 2.0, formula: None },
        precision: Some(1),
        ..Axis::default()
    };
    a.comment = "line one\nline two".into();
    // Its breakpoints go through a formula, and its numbers are named by a shared table.
    a.y_axis.source = AxisSource::EmbeddedInRow {
        storage: DataMode::U8,
        signed: true,
        factor: 0.5,
        offset: 2.0,
        formula: Some(Formula::new("x * x * 0.001 + 2", None)),
    };
    a.value_table = Some("gear".into());
    a.value_texts.clear();

    // Stored column after column, shown turned and mirrored; one axis in
    // memory and one an index.
    let mut b = MapDef::new("Fuel", "elem1", 0x400, 3, 2, DataMode::U8);
    b.map_id = "fuel".into();
    b.folder = "Boost".into();
    b.column_major = true;
    b.initial_show = crate::view::Show::Difference;
    b.transpose = true;
    b.mirror_x = true;
    b.mirror_y = true;
    b.x_axis = Axis {
        name: "x".into(),
        unit: "ms".into(),
        source: AxisSource::Memory {
            address: 0x3F0,
            storage: DataMode::U16LoHi,
            signed: true,
            factor: 0.25,
            offset: -1.0,
            formula: Some(Formula::new("x * 0.25 - 1", Some("(y + 1) * 4".into()))),
        },
        precision: Some(3),
        ..Axis::default()
    };
    // A conversion that is neither a line nor a reciprocal, with a way back.
    b.formula = Some(Formula::new("x * x * 0.0001 - 40", Some("sqrt((y + 40) / 0.0001)".into())));
    b.y_axis = Axis { name: "y".into(), unit: "bar".into(), source: AxisSource::Index, precision: Some(2), ..Axis::default() };

    // A bit field with everything a single value can have.
    let mut c = MapDef::new("Flags", "elem1", 0x500, 1, 1, DataMode::U16LoHi);
    c.map_id = "flags".into();
    c.bits = Some(BitField { offset: 4, width: 2 });
    c.factor = 2.0;
    c.pre_offset = 1.5;
    c.reciprocal = true;
    c.bounds = Bounds { min: Some(-1.0), max: Some(9.0) };
    c.value_texts = vec![ValueText { stored: 0, text: "Off".into() }, ValueText { stored: 3, text: "On".into() }];
    c.read_only = true;
    c.step = Some(0.5);
    c.coarse_steps = Some(4);
    p.maps = vec![a, b, c];
    p.value_tables = vec![
        ValueTable {
            id: "gear".into(),
            name: "Gear".into(),
            entries: vec![ValueEntry::new(0, None, "Neutral"), ValueEntry::new(1, Some(6), "Gear {value}")],
            default: Some("Unknown".into()),
        },
        // No map names this one: it still goes with the whole pack.
        ValueTable { id: "spare".into(), name: String::new(), entries: vec![ValueEntry::new(-5, None, "Five down")], default: None },
    ];
    // Symbols: a RAM one, and file ones with a value table, a formula and a bit field.
    let mut nmot = Symbol::ram("nmot_w", "Engine speed", 0xD000_1234, DataMode::U16HiLo);
    nmot.description = "Crankshaft speed".into();
    nmot.factor = 0.25;
    nmot.unit = "1/min".into();
    nmot.precision = Some(0);
    let mut sel = Symbol::file("gear_sel", "Selected gear", "elem1", 0x700, DataMode::U8);
    sel.value_table = Some("gear".into());
    let mut temp = Symbol::file("temp", "Intake temperature", "elem1", 0x710, DataMode::U16LoHi);
    temp.formula = Some(Formula::new("x * 0.5 - 40", Some("(y + 40) * 2".into())));
    temp.unit = "C".into();
    temp.precision = Some(1);
    let mut flag = Symbol::file("flag", "Flag", "elem1", 0x720, DataMode::U8);
    flag.signed = true;
    flag.bits = Some(BitField { offset: 2, width: 3 });
    flag.offset = 1.0;
    p.symbols = vec![nmot, sel, temp, flag];
    p.maps[0].inputs = crate::symbols::Inputs { x: Some("nmot_w".into()), y: Some("gear_sel".into()), output: Some("temp".into()) };
    // A fault table with all the column keys: four codes a fault, a class, a masked bit field.
    p.fault_tables = vec![FaultTable::new(
        "dfes",
        "Fault codes",
        "elem1",
        4,
        vec![
            FaultColumn {
                per_fault: 4,
                code_format: Some(CodeFormat::Obd),
                ..FaultColumn::new("OBD code", FaultRole::Code, 0x800, DataMode::U16HiLo)
            },
            FaultColumn {
                signed: true,
                value_table: Some("gear".into()),
                ..FaultColumn::new("Class", FaultRole::Class, 0x840, DataMode::U8)
            },
            FaultColumn {
                stride: Some(4),
                bits: Some(BitField { offset: 1, width: 3 }),
                ..FaultColumn::new("Mask", FaultRole::Mask, 0x850, DataMode::U16LoHi)
            },
        ],
    )];
    // What a formula replaces is kept as the line nearest it.
    p.sync_linear_fits();

    let mut immo = PatchDef::new("Immo off", "elem1", vec![PatchEntry { address: 0x300, original: vec![1, 2], patched: vec![0, 0] }]);
    immo.patch_id = "immo".into();
    immo.description = "Disables the immobiliser".into();
    let mut far = PatchDef::new("Far", "elem1", vec![PatchEntry { address: 0x900, original: Vec::new(), patched: vec![0xFF] }]);
    far.patch_id = "far".into();
    p.patches = vec![immo, far];
    p
}

fn full_target() -> Target {
    Target {
        name: "Flash".into(),
        length: LEN,
        sha256: "ab".repeat(32),
        byte_order: "big".into(),
        ecu: Ecu { maker: "Bosch".into(), family: "EDC16".into(), model: "EDC16C3".into(), processor: "TC1766".into() },
        hardware_number: "0281011111".into(),
        software_number: "1037366000".into(),
        software_version: "1.2".into(),
        part_numbers: vec!["03G906016".into(), "03G906016A".into()],
        checks: vec![Check { address: 0x10, bytes: "0A0B".into() }],
    }
}

fn full_memory() -> Memory {
    Memory {
        regions: vec![MemoryRegion { name: "Flash".into(), file_offset: 0, cpu_address: 0x8000_0000, length: LEN }],
        ram: vec![RamRange { name: "RAM".into(), cpu_address: 0xD000_0000, length: 0x4000 }],
    }
}

fn exported() -> String {
    write(&full_pack(), None, full_target(), None)
}

fn mutated(f: impl FnOnce(&mut Value)) -> Vec<u8> {
    let mut v: Value = serde_json::from_str(&exported()).unwrap();
    f(&mut v);
    serde_json::to_vec(&v).unwrap()
}

/// The first check of the full target is not in the test image: read without the bytes it needs.
fn open(bytes: &[u8]) -> Result<Read, String> {
    read(bytes, &here(), None)
}

#[test]
fn index_axis_labels_round_trip_without_changing_numeric_values() {
    use crate::maps::{AxisDir, SourceMetadata};
    let mut pack = full_pack();
    let map = &mut pack.maps[1];
    map.y_axis.source_metadata = Some(Box::new(SourceMetadata { labels: vec!["Automatic".into(), String::new()], ..Default::default() }));
    let text = write(&pack, None, full_target(), None);
    let read = open(text.as_bytes()).unwrap();
    assert!(read.imported.skipped.is_empty());
    let mut map = read.imported.pack.maps[1].clone();
    assert_eq!(map.y_axis.source_metadata, pack.maps[1].y_axis.source_metadata);
    assert!(map.mirror_y);
    assert_eq!(map.axis_label(AxisDir::Y, 0), Some(""));
    assert_eq!(map.axis_label(AxisDir::Y, 1), Some("Automatic"));
    assert_eq!(map.axis_label(AxisDir::Y, 2), None);
    assert_eq!(map.axis_values_in(AxisDir::Y, &[]), [0., 1.]);
    map.mirror_y = false;
    assert_eq!(map.axis_label(AxisDir::Y, 0), Some("Automatic"));
    assert_eq!(map.axis_label(AxisDir::X, 0), None);
    assert_eq!(map.axis_label(AxisDir::Y, usize::MAX), None);
}

#[test]
fn index_axis_labels_reject_invalid_sources_counts_and_text() {
    use crate::maps::{AxisDir, SourceMetadata};
    let mut map = MapDef::new("Modes", "elem1", 0, 2, 1, DataMode::U8);
    for labels in [vec!["one".into()], vec!["two".into(), "a\nb".into()], vec![String::new(), "é".repeat(513)]] {
        map.x_axis.source_metadata = Some(Box::new(SourceMetadata { labels, ..Default::default() }));
        assert!(map.validate(2).is_err());
    }
    map.x_axis.source_metadata = Some(Box::new(SourceMetadata { labels: vec!["a".into(), "b".into()], ..Default::default() }));
    assert!(map.validate(2).is_ok());
    map.columns = 1;
    assert_eq!(map.axis_label(AxisDir::X, 0), None);
    map.columns = 2;
    map.x_axis.source = AxisSource::Fixed { values: vec![0., 1.] };
    assert_eq!(map.axis_label(AxisDir::X, 0), None);
    assert!(map.validate(2).is_err());
    map.source_metadata = map.x_axis.source_metadata.take();
    assert!(map.validate(2).is_err());
}

#[test]
fn every_field_round_trips() {
    let p = full_pack();
    let text = exported();
    assert!(looks_like(text.as_bytes()));
    let got = read(text.as_bytes(), &here(), Some(&bytes())).unwrap();
    let mut expect = p.clone();
    expect.origin = Origin::Imported;
    assert_eq!(got.imported.pack, expect);
    assert!(got.imported.skipped.is_empty() && got.imported.losses.is_empty() && got.imported.differing.is_empty());
    assert_eq!(got.target, full_target());
    // Through serde_json::Value too, so no field is missed by the comparison.
    assert_eq!(serde_json::to_value(&expect).unwrap(), serde_json::to_value(&got.imported.pack).unwrap());
    assert_eq!(got.placement.fit, Fit::Same, "the hash is the project's");
}

#[test]
fn the_test_sets_every_key_the_spec_lists() {
    let v: Value = serde_json::from_str(&exported()).unwrap();
    let all = |list: &[&str], items: Vec<&Value>| {
        for k in list {
            assert!(items.iter().any(|i| i.get(k).is_some()), "no item sets {k}");
        }
    };
    for k in [
        "format",
        "formatVersion",
        "requires",
        "writtenBy",
        "exportedAt",
        "definition",
        "target",
        "memory",
        "folders",
        "maps",
        "valueTables",
        "symbols",
        "faultTables",
        "patches",
    ] {
        assert!(v.get(k).is_some(), "{k}");
    }
    assert_eq!(v["requires"], json!(["formula", "valueTables", "symbols", "faultTables"]), "exactly the features the file uses");
    let tables: Vec<&Value> = v["valueTables"].as_array().unwrap().iter().collect();
    all(&["id", "name", "entries", "default"], tables.clone());
    all(&["from", "to", "text"], tables[0]["entries"].as_array().unwrap().iter().collect());
    assert!(tables[0]["entries"][0].get("to").is_none(), "`to` is left out for one number");
    all(
        &["id", "name", "description", "author", "licence", "revision", "createdAt", "modifiedAt", "language", "source"],
        vec![&v["definition"]],
    );
    all(&["format", "fileName", "title", "author", "version", "importedAt", "losses", "skipped"], vec![&v["definition"]["source"]]);
    all(&["what", "count"], vec![&v["definition"]["source"]["losses"][0]]);
    all(&["name", "reason"], vec![&v["definition"]["source"]["skipped"][0]]);
    all(
        &["name", "length", "sha256", "byteOrder", "ecu", "hardwareNumber", "softwareNumber", "softwareVersion", "partNumbers", "checks"],
        vec![&v["target"]],
    );
    all(&["maker", "family", "model", "processor"], vec![&v["target"]["ecu"]]);
    all(&["address", "bytes"], vec![&v["target"]["checks"][0]]);
    all(&["regions", "ram"], vec![&v["memory"]]);
    all(&["name", "fileOffset", "cpuAddress", "length"], vec![&v["memory"]["regions"][0]]);
    all(&["name", "cpuAddress", "length"], vec![&v["memory"]["ram"][0]]);
    let maps: Vec<&Value> = v["maps"].as_array().unwrap().iter().collect();
    all(
        &[
            "mapId",
            "name",
            "symbol",
            "description",
            "translations",
            "textLanguage",
            "folder",
            "address",
            "columns",
            "rows",
            "storage",
            "signed",
            "columnMajor",
            "cellStride",
            "rowStride",
            "bits",
            "factor",
            "offset",
            "preOffset",
            "reciprocal",
            "precision",
            "unit",
            "bounds",
            "valueTexts",
            "initialShow",
            "transpose",
            "mirrorX",
            "mirrorY",
            "xAxis",
            "yAxis",
            "comment",
            "readOnly",
            "step",
            "coarseSteps",
            "formula",
            "valueTable",
            "inputs",
        ],
        maps.clone(),
    );
    all(&["x", "y", "output"], maps.iter().map(|m| &m["inputs"]).collect());
    assert!(maps[1].get("inputs").is_none(), "a map without inputs has no key");
    // Symbols: every key of the spec, in the kinds that use it; no elementId.
    let symbols: Vec<&Value> = v["symbols"].as_array().unwrap().iter().collect();
    all(
        &[
            "id",
            "name",
            "description",
            "kind",
            "cpuAddress",
            "address",
            "storage",
            "signed",
            "bits",
            "factor",
            "offset",
            "unit",
            "precision",
            "formula",
            "valueTable",
        ],
        symbols.clone(),
    );
    assert!(symbols.iter().all(|s| s.get("elementId").is_none()));
    assert_eq!((symbols[0]["kind"].as_str(), symbols[1]["kind"].as_str()), (Some("ram"), Some("file")));
    assert!(symbols[0].get("address").is_none() && symbols[1].get("cpuAddress").is_none());
    // Fault tables: every table and column key; no elementId; the default perFault is not written.
    let tables: Vec<&Value> = v["faultTables"].as_array().unwrap().iter().collect();
    all(&["id", "name", "count", "columns"], tables.clone());
    assert!(tables[0].get("elementId").is_none());
    let columns: Vec<&Value> = tables[0]["columns"].as_array().unwrap().iter().collect();
    all(&["name", "role", "address", "storage", "signed", "bits", "stride", "perFault", "codeFormat", "valueTable"], columns.clone());
    assert!(columns[1].get("perFault").is_none());
    let formula = maps.iter().find_map(|m| m.get("formula")).unwrap();
    assert_eq!(formula, &json!({ "toShown": "x * x * 0.0001 - 40", "toStored": "sqrt((y + 40) / 0.0001)" }));
    assert_eq!(maps[0]["valueTable"], "gear");
    // The line nearest the formula is written beside it.
    let fuel = maps.iter().find(|m| m["name"] == "Fuel").unwrap();
    let (a, b) = (fuel["factor"].as_f64().unwrap(), fuel["offset"].as_f64().unwrap());
    assert!(a > 0.0 && a < 0.1 && b < -40.0, "{a} {b}");
    assert!(fuel["preOffset"].is_null() && fuel["reciprocal"].is_null(), "no leading offset or reciprocal beside a formula");
    for m in &maps {
        assert!(m.get("elementId").is_none() && m.get("potential").is_none(), "{m}");
    }
    // Every axis source kind, with its own keys.
    let sources: Vec<&Value> = maps.iter().flat_map(|m| [&m["xAxis"]["source"], &m["yAxis"]["source"]]).collect();
    let kinds: Vec<&str> = sources.iter().map(|s| s["kind"].as_str().unwrap()).collect();
    for k in ["index", "fixed", "memory", "embeddedInRow"] {
        assert!(kinds.contains(&k), "{k}");
    }
    all(&["values", "address", "storage", "signed", "factor", "offset", "formula"], sources.clone());
    // Both kinds of axis that read the image can carry a formula.
    assert!(sources.iter().filter(|s| s["kind"] == "memory").any(|s| s["formula"]["toStored"] == "(y + 1) * 4"));
    assert!(
        sources
            .iter()
            .filter(|s| s["kind"] == "embeddedInRow")
            .any(|s| s["formula"]["toShown"] == "x * x * 0.001 + 2" && s["formula"].get("toStored").is_none())
    );
    let patches: Vec<&Value> = v["patches"].as_array().unwrap().iter().collect();
    all(&["patchId", "name", "description", "entries"], patches.clone());
    assert!(patches.iter().all(|p| p.get("elementId").is_none()));
    all(&["address", "original", "patched"], patches.iter().map(|p| &p["entries"][0]).collect());
    assert_eq!(v["format"], "ltdef");
    assert_eq!(v["formatVersion"], json!({ "major": 1, "minor": 2 }));
    assert!(v["writtenBy"]["app"].is_string() && v["writtenBy"]["version"].is_string(), "writtenBy is present");
    assert!(v["exportedAt"].as_str().is_some_and(|t| t.ends_with('Z')));
}

/// The full pack without formulas, tables or references to them.
fn plain_pack() -> Pack {
    let mut p = full_pack();
    p.value_tables.clear();
    p.symbols.clear();
    p.fault_tables.clear();
    for m in &mut p.maps {
        m.formula = None;
        m.value_table = None;
        m.inputs = Default::default();
        for axis in [&mut m.x_axis, &mut m.y_axis] {
            if let AxisSource::Memory { formula, .. } | AxisSource::EmbeddedInRow { formula, .. } = &mut axis.source {
                *formula = None;
            }
        }
    }
    p
}

#[test]
fn reversed_rows_need_their_feature_only_for_the_selected_maps() {
    let mut p = plain_pack();
    p.maps[0].y_axis.source = AxisSource::Index;
    p.maps[0].rows_reversed = true;
    let text = write(&p, None, full_target(), None);
    let mut v: Value = serde_json::from_str(&text).unwrap();
    assert_eq!(v["formatVersion"], json!({"major":1, "minor":2}));
    assert_eq!(v["requires"], json!(["rowsReversed"]));
    assert_eq!(v["maps"][0]["rowsReversed"], true);
    let imported = read(text.as_bytes(), &here(), None).unwrap().imported.pack;
    assert!(imported.maps[0].rows_reversed);
    assert_eq!(imported.schema_version, crate::maps::PACK_SCHEMA_VERSION);

    // A converter that answers in version 1.0 cannot carry them.
    v["formatVersion"]["minor"] = json!(0);
    assert!(parse_converted(v.to_string().as_bytes()).err().unwrap().contains("1.1"));
    v["formatVersion"]["minor"] = json!(2);
    v["requires"] = json!([]);
    assert!(parse(v.to_string().as_bytes()).err().unwrap().contains("rowsReversed"));

    let text = write(&p, Some(&[p.maps[1].map_id.clone()]), full_target(), None);
    let v: Value = serde_json::from_str(&text).unwrap();
    assert_eq!(v["formatVersion"], json!({"major":1, "minor":2}));
    assert!(v.get("requires").is_none());
    assert!(v["maps"][0].get("rowsReversed").is_none());
    assert!(!parse(text.as_bytes()).unwrap().file.maps[0].rows_reversed);
}

#[test]
fn a_plain_file_needs_no_features() {
    let text = write(&plain_pack(), None, full_target(), None);
    let v: Value = serde_json::from_str(&text).unwrap();
    assert!(v.get("requires").is_none(), "a plain file has an empty `requires`, which is left out");
    assert!(v.get("valueTables").is_none());
    assert!(required_features(&parse(text.as_bytes()).unwrap().file).is_empty());
}

#[test]
fn requires_names_exactly_the_features_the_file_uses() {
    let requires = |p: &Pack| -> Vec<String> {
        let v: Value = serde_json::from_str(&write(p, None, full_target(), None)).unwrap();
        v.get("requires").map(|r| r.as_array().unwrap().iter().map(|s| s.as_str().unwrap().to_string()).collect()).unwrap_or_default()
    };
    assert!(requires(&plain_pack()).is_empty());
    let mut cumulative = plain_pack();
    cumulative.maps[1].x_axis.encoding = crate::maps::AxisEncoding::Add;
    assert_eq!(requires(&cumulative), ["cumulativeAxes"]);
    let mut file: Value = serde_json::from_str(&write(&cumulative, None, full_target(), None)).unwrap();
    file.as_object_mut().unwrap().remove("requires");
    assert!(parse(file.to_string().as_bytes()).err().is_some_and(|e| e.contains("cumulativeAxes")));
    // A formula on a map.
    let mut p = plain_pack();
    p.maps[1].formula = Some(Formula::new("x * 2.5 + sqrt(x)", None));
    assert_eq!(requires(&p), ["formula"]);
    // Only on an axis.
    let mut p = plain_pack();
    let AxisSource::Memory { formula, .. } = &mut p.maps[1].x_axis.source else { panic!() };
    *formula = Some(Formula::new("ln(x + 1)", None));
    assert_eq!(requires(&p), ["formula"]);
    // Only a table that no map uses: still listed, so a reader keeps the section.
    let mut p = plain_pack();
    p.value_tables.push(ValueTable::new("lonely", "Lonely"));
    assert_eq!(requires(&p), ["valueTables"]);
    // A table with a map using it, and a formula.
    let mut p = plain_pack();
    p.value_tables.push(ValueTable { entries: vec![ValueEntry::new(0, None, "Off")], ..ValueTable::new("onoff", "") });
    p.maps[2].value_texts.clear();
    p.maps[2].value_table = Some("onoff".into());
    p.maps[0].formula = Some(Formula::new("x/2", None));
    assert_eq!(requires(&p), ["formula", "valueTables"]);
    // Choosing maps that use neither: a plain file, though the pack has both.
    let full = full_pack();
    let only = vec![full.maps[2].map_id.clone()];
    let v: Value = serde_json::from_str(&write(&full, Some(&only), full_target(), None)).unwrap();
    assert!(v.get("requires").is_none() && v.get("valueTables").is_none(), "{v}");
}

#[test]
fn a_file_with_formulas_and_tables_reads_and_one_without_requires_does_too() {
    // The sections are read whether or not `requires` says so.
    let r = open(&mutated(|v| {
        v.as_object_mut().unwrap().remove("requires");
    }))
    .unwrap();
    assert_eq!(r.imported.pack.maps[1].formula, full_pack().maps[1].formula);
    assert_eq!(r.imported.pack.value_tables.len(), 2);
    // The line beside a formula is not trusted: it is made again from the formula.
    let r = open(&mutated(|v| {
        v["maps"][1]["factor"] = json!(123.0);
        v["maps"][1]["offset"] = json!(99.0);
        v["maps"][1]["reciprocal"] = json!(true);
    }))
    .unwrap();
    let got = r.imported.pack.map("fuel").unwrap();
    assert_eq!(got, full_pack().map("fuel").unwrap());
    assert!(!got.reciprocal && got.factor < 0.1);
    // The file said the feature is needed, and this build has it.
    assert!(open(&mutated(|v| v["requires"] = json!(["formula", "valueTables"]))).is_ok());
}

#[test]
fn a_formula_that_does_not_read_leaves_its_map_out_and_a_dangling_table_refuses_the_file() {
    let r = open(&mutated(|v| v["maps"][1]["formula"] = json!({ "toShown": "x +" }))).unwrap();
    assert!(r.imported.pack.map("fuel").is_none());
    let why = &r.imported.skipped.iter().find(|(n, _)| n == "Fuel").unwrap().1;
    assert!(why.contains("formula") && why.contains("ends too soon"), "{why}");
    let r = open(&mutated(|v| v["maps"][1]["formula"] = json!({ "toShown": "x", "toStored": "x" }))).unwrap();
    assert!(r.imported.skipped.iter().any(|(n, w)| n == "Fuel" && w.contains("written in y")), "{:?}", r.imported.skipped);
    let r = open(&mutated(|v| v["maps"][0]["xAxis"] = json!({ "source": { "kind": "memory", "address": 0x3F0, "storage": "u8", "signed": false, "factor": 1.0, "offset": 0.0, "formula": { "toShown": "pi * x" } } }))).unwrap();
    assert!(r.imported.skipped.iter().any(|(n, w)| n == "Boost target" && w.contains("axis")), "{:?}", r.imported.skipped);
    // A table the file does not have.
    let e = open(&mutated(|v| v["maps"][0]["valueTable"] = json!("nowhere"))).unwrap_err();
    assert!(e.contains("Boost target") && e.contains("nowhere"), "{e}");
    let e = open(&mutated(|v| v["valueTables"] = json!([]))).unwrap_err();
    assert!(e.contains("gear"), "{e}");
    // Two tables with one ID; a table with a bad ID or an upside-down range.
    let e = open(&mutated(|v| v["valueTables"][1]["id"] = json!("gear"))).unwrap_err();
    assert!(e.contains("share an ID"), "{e}");
    let e = open(&mutated(|v| v["valueTables"][1]["id"] = json!("../x"))).unwrap_err();
    assert!(e.contains("value table ID"), "{e}");
    let e = open(&mutated(|v| v["valueTables"][0]["entries"][1]["to"] = json!(0))).unwrap_err();
    assert!(e.contains("before it starts"), "{e}");
    // Texts of its own and a table, both: the map is left out (a table is not "in place of" texts that are still there).
    let r = open(&mutated(|v| v["maps"][0]["valueTexts"] = json!([{ "stored": 1, "text": "One" }]))).unwrap();
    assert!(r.imported.skipped.iter().any(|(n, w)| n == "Boost target" && w.contains("not both")), "{:?}", r.imported.skipped);
}

#[test]
fn a_chosen_set_of_maps_takes_only_the_tables_it_uses() {
    let p = full_pack();
    let ids =
        |names: &[&str]| -> Vec<String> { p.maps.iter().filter(|m| names.contains(&m.name.as_str())).map(|m| m.map_id.clone()).collect() };
    // The map that names "gear": its table goes, the spare one stays behind.
    let got = open(write(&p, Some(&ids(&["Boost target"])), full_target(), None).as_bytes()).unwrap().imported.pack;
    assert_eq!(got.value_tables.iter().map(|t| t.id.as_str()).collect::<Vec<_>>(), ["gear"]);
    assert_eq!(got.maps[0].value_table.as_deref(), Some("gear"));
    // Maps that name none: no tables at all.
    let got = open(write(&p, Some(&ids(&["Fuel", "Flags"])), full_target(), None).as_bytes()).unwrap().imported.pack;
    assert!(got.value_tables.is_empty());
    // The whole pack keeps both.
    assert_eq!(open(exported().as_bytes()).unwrap().imported.pack.value_tables.len(), 2);
}

#[test]
fn a_chosen_set_of_maps_takes_the_symbols_it_names_and_never_the_fault_tables() {
    let p = full_pack();
    let ids =
        |names: &[&str]| -> Vec<String> { p.maps.iter().filter(|m| names.contains(&m.name.as_str())).map(|m| m.map_id.clone()).collect() };
    let ids_of = |pack: &Pack| pack.symbols.iter().map(|s| s.id.clone()).collect::<Vec<_>>();
    // The map with inputs: the three symbols it names, not the fourth; no fault table.
    let text = write(&p, Some(&ids(&["Boost target"])), full_target(), None);
    let got = open(text.as_bytes()).unwrap().imported.pack;
    assert_eq!(ids_of(&got), ["nmot_w", "gear_sel", "temp"]);
    assert!(got.fault_tables.is_empty());
    assert_eq!(got.maps[0].inputs, p.maps[0].inputs);
    let v: Value = serde_json::from_str(&text).unwrap();
    assert_eq!(v["requires"], json!(["formula", "valueTables", "symbols"]));
    assert!(v.get("faultTables").is_none());
    // Maps that name none: no symbols, no feature.
    let text = write(&p, Some(&ids(&["Fuel", "Flags"])), full_target(), None);
    let v: Value = serde_json::from_str(&text).unwrap();
    assert!(v.get("symbols").is_none() && v.get("faultTables").is_none());
    assert!(!v["requires"].as_array().into_iter().flatten().any(|f| f == "symbols"));
    // The whole pack carries every symbol, the unreferenced one too, and the fault table.
    let got = open(exported().as_bytes()).unwrap().imported.pack;
    assert_eq!(ids_of(&got), ["nmot_w", "gear_sel", "temp", "flag"]);
    assert_eq!(got.fault_tables.len(), 1);
}

#[test]
fn requires_names_symbols_and_fault_tables_as_the_file_uses_them() {
    let requires = |p: &Pack| -> Vec<String> {
        let v: Value = serde_json::from_str(&write(p, None, full_target(), None)).unwrap();
        v.get("requires").map(|r| r.as_array().unwrap().iter().map(|s| s.as_str().unwrap().to_string()).collect()).unwrap_or_default()
    };
    assert_eq!(requires(&full_pack()), ["formula", "valueTables", "symbols", "faultTables"]);
    // One symbol that no map names.
    let mut p = plain_pack();
    p.symbols.push(Symbol::ram("r", "R", 0xD000_0000, DataMode::U8));
    assert_eq!(requires(&p), ["symbols"]);
    // One fault table alone.
    let mut p = plain_pack();
    p.fault_tables = full_pack().fault_tables;
    p.fault_tables[0].columns[1].value_table = None;
    assert_eq!(requires(&p), ["faultTables"]);
    // A map's inputs alone name the feature (the file is then refused as dangling, but the rule holds).
    let mut file = parse(exported().as_bytes()).unwrap().file;
    file.symbols.clear();
    file.fault_tables.clear();
    file.value_tables.clear();
    for m in &mut file.maps {
        m.formula = None;
        m.value_table = None;
        for axis in [&mut m.x_axis, &mut m.y_axis] {
            if let AxisSource::Memory { formula, .. } | AxisSource::EmbeddedInRow { formula, .. } = &mut axis.source {
                *formula = None;
            }
        }
    }
    assert_eq!(required_features(&file), ["symbols"]);
    file.maps[0].inputs = Default::default();
    assert!(required_features(&file).is_empty());
}

#[test]
fn a_file_using_all_four_features_reads_and_an_unknown_one_is_still_refused() {
    let text = exported();
    let r = open(text.as_bytes()).unwrap();
    assert!(r.imported.skipped.is_empty());
    assert_eq!((r.imported.pack.value_tables.len(), r.imported.pack.symbols.len(), r.imported.pack.fault_tables.len()), (2, 4, 1));
    assert!(r.imported.pack.symbols.iter().filter(|s| s.kind == crate::symbols::SymbolKind::File).all(|s| s.element_id == "elem1"));
    assert!(r.imported.pack.symbols[0].element_id.is_empty(), "a RAM symbol is in no file");
    assert_eq!(r.imported.pack.fault_tables[0].element_id, "elem1");
    // All four named, and one more that nobody knows: only that one is named in the refusal.
    let e = open(&mutated(|v| v["requires"] = json!(["formula", "valueTables", "symbols", "faultTables", "teleportation"]))).unwrap_err();
    assert!(
        e.contains("\"teleportation\"") && !e.contains("\"symbols\"") && !e.contains("\"faultTables\"") && e.contains("does not know"),
        "{e}"
    );
    // A file may carry an `elementId` on these: it is ignored (the file has one target).
    let r = open(&mutated(|v| {
        v["symbols"][1]["elementId"] = json!("elsewhere");
        v["symbols"][0]["elementId"] = json!("elsewhere");
        v["faultTables"][0]["elementId"] = json!("elsewhere");
    }))
    .unwrap();
    assert_eq!(r.imported.pack.symbols[1].element_id, "elem1");
    assert!(r.imported.pack.symbols[0].element_id.is_empty());
    assert_eq!(r.imported.pack.fault_tables[0].element_id, "elem1");
}

#[test]
fn symbols_and_fault_tables_outside_the_file_are_left_out_and_listed() {
    let r = open(&mutated(|v| {
        v["symbols"][1]["address"] = json!(LEN);
        v["faultTables"][0]["columns"][2]["address"] = json!(LEN - 4);
    }))
    .unwrap();
    let left: Vec<&str> = r.imported.skipped.iter().map(|(n, _)| n.as_str()).collect();
    assert_eq!(left, ["symbol Selected gear", "fault table Fault codes"], "{:?}", r.imported.skipped);
    assert!(
        r.imported.skipped[0].1.contains("past the end") && r.imported.skipped[0].1.contains("1 map named it"),
        "{:?}",
        r.imported.skipped
    );
    assert!(r.imported.skipped[1].1.contains("\"Mask\"") && r.imported.skipped[1].1.contains("past the end"), "{:?}", r.imported.skipped);
    let pack = r.imported.pack;
    assert_eq!(pack.symbols.iter().map(|s| s.id.as_str()).collect::<Vec<_>>(), ["nmot_w", "temp", "flag"]);
    assert!(pack.fault_tables.is_empty());
    // The map stays; only the input that named the symbol goes.
    assert_eq!(
        (pack.maps[0].inputs.x.as_deref(), pack.maps[0].inputs.y.as_deref(), pack.maps[0].inputs.output.as_deref()),
        (Some("nmot_w"), None, Some("temp"))
    );
    assert!(pack.validate().is_ok());
    // A RAM symbol is never judged against the file.
    let r = open(&mutated(|v| v["symbols"][0]["cpuAddress"] = json!(0xFFFF_FFFFu64))).unwrap();
    assert!(r.imported.skipped.is_empty());
}

#[test]
fn a_reference_to_something_the_file_does_not_have_refuses_the_file_naming_it() {
    let e = open(&mutated(|v| v["maps"][0]["inputs"]["x"] = json!("ghost"))).unwrap_err();
    assert!(e.contains("Boost target") && e.contains("ghost") && e.contains("x input"), "{e}");
    let e = open(&mutated(|v| v["symbols"][1]["valueTable"] = json!("ghost"))).unwrap_err();
    assert!(e.contains("Selected gear") && e.contains("ghost"), "{e}");
    let e = open(&mutated(|v| v["faultTables"][0]["columns"][1]["valueTable"] = json!("ghost"))).unwrap_err();
    assert!(e.contains("Fault codes") && e.contains("Class") && e.contains("ghost"), "{e}");
    let e = open(&mutated(|v| v["symbols"][2]["id"] = json!("nmot_w"))).unwrap_err();
    assert!(e.contains("two symbols share an ID"), "{e}");
    let e = open(&mutated(|v| v["symbols"][2]["id"] = json!("../x"))).unwrap_err();
    assert!(e.contains("symbol ID"), "{e}");
    let e = open(&mutated(|v| v["faultTables"][0]["id"] = json!("a b"))).unwrap_err();
    assert!(e.contains("fault table ID"), "{e}");
    let e = open(&mutated(|v| {
        let t = v["faultTables"][0].clone();
        v["faultTables"].as_array_mut().unwrap().push(t);
    }))
    .unwrap_err();
    assert!(e.contains("two fault tables share an ID"), "{e}");
    // A RAM symbol with a file address, or a file symbol without one.
    let e = open(&mutated(|v| v["symbols"][0]["address"] = json!(4))).unwrap_err();
    assert!(e.contains("cpuAddress"), "{e}");
    let e = open(&mutated(|v| {
        v["symbols"][1].as_object_mut().unwrap().remove("address");
    }))
    .unwrap_err();
    assert!(e.contains("needs an address"), "{e}");
    let e = open(&mutated(|v| v["faultTables"][0]["count"] = json!(0))).unwrap_err();
    assert!(e.contains("number of faults"), "{e}");
    let e = open(&mutated(|v| v["faultTables"][0]["columns"] = json!([]))).unwrap_err();
    assert!(e.contains("columns"), "{e}");
    let e = open(&mutated(|v| v["faultTables"][0]["columns"][1]["codeFormat"] = json!("obd"))).unwrap_err();
    assert!(e.contains("only for code"), "{e}");
}

#[test]
fn version_rules() {
    // Newer major: refused, saying which version it is and which this reads.
    let e = open(&mutated(|v| v["formatVersion"] = json!({ "major": 2, "minor": 0 }))).unwrap_err();
    assert!(e.contains("2.0") && e.contains("newer") && e.contains("1.x"), "{e}");
    // Newer minor: accepted, with a note, and what it adds is ignored.
    let r = open(&mutated(|v| v["formatVersion"] = json!({ "major": 1, "minor": 7 }))).unwrap();
    assert_eq!(r.notes.len(), 1);
    assert!(
        r.notes[0].contains("1.7") && r.notes[0].contains("1.2") && r.notes[0].contains(&WrittenBy::current().to_string()),
        "{:?}",
        r.notes
    );
    // The same minor: no note.
    assert!(open(exported().as_bytes()).unwrap().notes.is_empty());
    // Missing or zero versions.
    for bad in
        [json!(null), json!({}), json!({ "major": 0, "minor": 0 }), json!({ "minor": 1 }), json!(1), json!("1.0"), json!({ "major": -1 })]
    {
        let e = open(&mutated(|v| v["formatVersion"] = bad.clone())).unwrap_err();
        assert!(e.contains("no format version"), "{bad}: {e}");
    }
    let e = open(&mutated(|v| {
        v.as_object_mut().unwrap().remove("formatVersion");
    }))
    .unwrap_err();
    assert!(e.contains("no format version"), "{e}");
    // Wrong or missing `format`.
    for bad in [json!("lteditor.pack"), json!("LTDEF"), json!(1), json!(null)] {
        let e = open(&mutated(|v| v["format"] = bad.clone())).unwrap_err();
        assert!(e.contains("not an LlandowEditor definition"), "{e}");
    }
    assert!(open(b"[]").unwrap_err().contains("not an LlandowEditor definition"));
    assert!(open(b"{}").unwrap_err().contains("not an LlandowEditor definition"));
    assert!(open(b"not json").unwrap_err().contains("not valid JSON"));
    assert!(open(&[0xFF, 0xFE, 0x00]).unwrap_err().contains("UTF-8"));
}

#[test]
fn a_file_of_every_minor_version_from_the_oldest_is_read() {
    let maps = open(exported().as_bytes()).unwrap().imported.pack.maps;
    // A missing minor is 0.
    for old in [json!({ "major": 1, "minor": 0 }), json!({ "major": 1, "minor": 1 }), json!({ "major": 1 })] {
        let bytes = mutated(|v| v["formatVersion"] = old.clone());
        let read = open(&bytes).unwrap();
        assert_eq!(read.imported.pack.maps, maps);
        assert!(read.notes.is_empty(), "{:?}", read.notes);
        assert_eq!(read_converted(&bytes, &here(), None).unwrap().imported.pack.maps, maps);
        // The rule that OLDEST_MINOR_READ sets, with the current version as the oldest.
        let e = super::reading::parse_from(&bytes, FORMAT_MINOR).unwrap_err().to_string();
        assert!(e.contains("older LlandowEditor") && e.contains("the oldest this one reads is version 1.2"), "{e}");
    }
    let newer = mutated(|v| v["formatVersion"] = json!({ "major": 2, "minor": 0 }));
    assert!(parse_converted(&newer).is_err(), "a newer major is refused from everyone");
}

#[test]
fn a_feature_this_build_does_not_know_is_refused_by_name() {
    let e = open(&mutated(|v| v["requires"] = json!(["quantumMaps"]))).unwrap_err();
    assert!(e.contains("\"quantumMaps\"") && e.contains("does not know"), "{e}");
    // Several: all are named.
    let e = open(&mutated(|v| v["requires"] = json!(["quantumMaps", "holograms", "other"]))).unwrap_err();
    assert!(e.contains("\"quantumMaps\"") && e.contains("\"holograms\"") && e.contains("\"other\"") && !e.contains("\"formula\""), "{e}");
    // A feature this build has is not named when others are refused.
    let e = open(&mutated(|v| v["requires"] = json!(["formula", "telepathy"]))).unwrap_err();
    assert!(e.contains("\"telepathy\"") && !e.contains("\"formula\""), "{e}");
    // Every feature the spec names is built (stage 2b): none is planned any more, so
    // the refusal of a planned one ("does not read yet") has nothing to refuse.
    assert!(PLANNED_FEATURES.is_empty());
    assert_eq!(
        KNOWN_FEATURES,
        ["formula", "valueTables", "symbols", "faultTables", "rowsReversed", "axisLayout", "sourceMetadata", "cumulativeAxes"]
    );
    for f in PLANNED_FEATURES {
        assert!(!KNOWN_FEATURES.contains(f), "{f} is known now: its refusal test is out of date");
        let e = open(&mutated(|v| v["requires"] = json!([f]))).unwrap_err();
        assert!(e.contains(&format!("\"{f}\"")) && e.contains("does not read yet"), "{f}: {e}");
    }
    for f in KNOWN_FEATURES {
        assert!(open(&mutated(|v| v["requires"] = json!([f]))).is_ok(), "{f}");
    }
    assert!(open(&mutated(|v| v["requires"] = json!([42]))).is_err());
    assert!(open(&mutated(|v| v["requires"] = json!("formula"))).is_err());
    // An empty list, or null, is a plain file.
    assert!(open(&mutated(|v| v["requires"] = json!([]))).is_ok());
    assert!(open(&mutated(|v| v["requires"] = json!(null))).is_ok());
    // A newer major is reported before `requires` is looked at.
    let e = open(&mutated(|v| {
        v["formatVersion"] = json!({ "major": 3, "minor": 0 });
        v["requires"] = json!(["formula"]);
    }))
    .unwrap_err();
    assert!(e.contains("newer"), "{e}");
}

#[test]
fn unknown_keys_are_ignored() {
    let r = open(&mutated(|v| {
        v["future"] = json!({ "a": 1 });
        v["definition"]["mood"] = json!("good");
        v["definition"]["source"]["extra"] = json!(true);
        v["target"]["colour"] = json!("red");
        v["target"]["ecu"]["pins"] = json!(94);
        v["memory"]["banks"] = json!([]);
        v["memory"]["regions"][0]["note"] = json!("x");
        // Every section of the spec is read now: these are made-up keys.
        v["maps"][0]["futureField"] = json!({ "x": "nmot_w" });
        v["maps"][0]["xAxis"]["source"]["wild"] = json!(1);
        v["maps"][1]["formula"]["wild"] = json!(1);
        v["patches"][0]["author"] = json!("someone");
        v["futureSection"] = json!([{ "id": "dfes" }]);
    }))
    .unwrap();
    let mut expect = full_pack();
    expect.origin = Origin::Imported;
    assert_eq!(r.imported.pack, expect);
}

#[test]
fn a_byte_order_mark_is_accepted() {
    let mut b = vec![0xEF, 0xBB, 0xBF];
    b.extend_from_slice(exported().as_bytes());
    assert!(looks_like(&b));
    assert!(open(&b).is_ok());
    assert!(!exported().starts_with('\u{feff}'), "never written");
}

#[test]
fn bad_content_is_refused_plainly() {
    let bad_id = mutated(|v| v["definition"]["id"] = json!("../evil"));
    assert!(open(&bad_id).unwrap_err().contains("pack ID"));
    let twin = mutated(|v| v["maps"][1]["mapId"] = v["maps"][0]["mapId"].clone());
    assert!(open(&twin).unwrap_err().contains("share an ID"));
    let bad_map = mutated(|v| v["maps"][1]["mapId"] = json!("a b"));
    assert!(open(&bad_map).unwrap_err().contains("ID"));
    let twin_patch = mutated(|v| v["patches"][1]["patchId"] = json!("immo"));
    assert!(open(&twin_patch).unwrap_err().contains("patches share"));
    let no_name = mutated(|v| {
        v["definition"].as_object_mut().unwrap().remove("name");
    });
    assert!(open(&no_name).unwrap_err().contains("name"));
    let no_length = mutated(|v| {
        v["target"].as_object_mut().unwrap().remove("length");
    });
    assert!(open(&no_length).unwrap_err().contains("length"));
    let no_target = mutated(|v| {
        v.as_object_mut().unwrap().remove("target");
    });
    assert!(open(&no_target).unwrap_err().contains("target"));
    let bad_map_body = mutated(|v| v["maps"][2]["storage"] = json!("u128"));
    let e = open(&bad_map_body).unwrap_err();
    assert!(e.contains("map 3") && e.contains("Flags"), "{e}");
    let bad_language = mutated(|v| v["definition"]["language"] = json!("not a code!"));
    assert!(open(&bad_language).unwrap_err().contains("language"));
    let bad_check = mutated(|v| v["target"]["checks"][0]["bytes"] = json!("0G"));
    assert!(open(&bad_check).unwrap_err().contains("not hex"));
    let overlap = mutated(|v| {
        v["memory"]["regions"] = json!([
            { "name": "A", "fileOffset": 0, "cpuAddress": 0, "length": 100 },
            { "name": "B", "fileOffset": 50, "cpuAddress": 1000, "length": 100 }
        ])
    });
    assert!(open(&overlap).unwrap_err().contains("overlap"));
    let overflow = mutated(|v| v["memory"]["ram"] = json!([{ "name": "A", "cpuAddress": u64::MAX, "length": 2 }]));
    assert!(open(&overflow).is_err());
    assert!(read(exported().as_bytes(), &[], None).is_err());
}

#[test]
fn a_definition_without_an_id_gets_one() {
    let r = open(&mutated(|v| {
        v["definition"].as_object_mut().unwrap().remove("id");
    }))
    .unwrap();
    assert!(crate::project::is_safe_id(&r.imported.pack.pack_id));
}

#[test]
fn potential_maps_are_never_in_the_file_unless_chosen_and_are_then_ordinary() {
    let mut p = full_pack();
    let mut found = MapDef::new("Found", "elem1", 0x600, 2, 2, DataMode::U8);
    found.potential = true;
    p.maps.push(found.clone());
    // Not chosen: left out.
    let r = open(write(&p, None, full_target(), None).as_bytes()).unwrap();
    assert!(r.imported.pack.map(&found.map_id).is_none());
    assert_eq!(r.imported.pack.maps.len(), 3);
    // Chosen: written as an ordinary map.
    let only = vec![found.map_id.clone(), p.maps[0].map_id.clone()];
    let text = write(&p, Some(&only), full_target(), None);
    assert!(!text.contains("potential"));
    let r = open(text.as_bytes()).unwrap();
    assert_eq!(r.imported.pack.maps.len(), 2);
    assert!(r.imported.pack.map(&found.map_id).is_some_and(|m| !m.potential));
}

#[test]
fn owner_and_dismissed_never_leave_the_project() {
    let mut p = full_pack();
    p.owner = Some("plugin:pack".into());
    let mut gone = MapDef::new("Gone", "elem1", 0x700, 1, 1, DataMode::U8);
    gone.potential = true;
    p.dismissed.push(crate::maps::Dismissed { map: gone, dismissed_at: "2026-12-01T00:00:00Z".into() });
    let text = write(&p, None, full_target(), None);
    assert!(!text.contains("owner") && !text.contains("dismissed") && !text.contains("plugin:pack") && !text.contains("Gone"));
    let r = open(text.as_bytes()).unwrap();
    assert!(r.imported.pack.owner.is_none() && r.imported.pack.dismissed.is_empty());
}

#[test]
fn a_chosen_set_of_maps_takes_its_folders_with_it_and_leaves_the_patches() {
    let p = full_pack();
    let only = vec![p.maps[0].map_id.clone()];
    let got = open(write(&p, Some(&only), full_target(), None).as_bytes()).unwrap().imported.pack;
    assert_eq!(got.maps.len(), 1);
    assert_eq!(got.folders, ["Boost", "Boost/Targets"]);
    assert!(got.patches.is_empty(), "patches go only when the whole pack is exported");
    // The whole pack keeps every folder, empty ones included, and its patches.
    let all = open(exported().as_bytes()).unwrap().imported.pack;
    assert_eq!(all.folders, ["Boost", "Boost/Targets", "Empty"]);
    assert_eq!(all.patches.len(), 2);
}

#[test]
fn the_target_is_compared_with_the_file() {
    let b = bytes();
    let mut t = full_target();
    // Same file: the hash matches, whatever else says.
    let same = ElementInfo { element_id: "e".into(), name: "Flash".into(), length: LEN + 5, sha256: "AB".repeat(32) };
    assert_eq!(classify(&t, &same, Some(&b)), Fit::Same);
    // Fits: the length matches and the check is present.
    t.checks = vec![Check { address: 0x10, bytes: hex(&b[0x10..0x12]) }];
    let other = ElementInfo { element_id: "e".into(), name: "Flash".into(), length: LEN, sha256: "cd".repeat(32) };
    assert_eq!(classify(&t, &other, Some(&b)), Fit::Fits);
    // No hash in the definition: the length and checks decide.
    t.sha256.clear();
    assert_eq!(
        classify(&t, &same, Some(&b)),
        Fit::Different(vec![format!("the definition is for a file of {LEN} bytes; this one has {}", LEN + 5)])
    );
    assert_eq!(classify(&t, &other, Some(&b)), Fit::Fits);
    // Different: the length differs.
    let longer = ElementInfo { length: LEN * 2, ..other.clone() };
    let Fit::Different(why) = classify(&full_target(), &longer, Some(&b)) else { panic!() };
    assert_eq!(why.len(), 2, "the length, and the check that is not in this image: {why:?}");
    assert!(why[0].contains("4096") && why[0].contains("8192"), "{why:?}");
    // Different: a check fails; both reasons are listed.
    t.checks.push(Check { address: 0x20, bytes: "FFFF".into() });
    t.checks.push(Check { address: 0x2000, bytes: "00".into() });
    let Fit::Different(why) = classify(&t, &other, Some(&b)) else { panic!() };
    assert_eq!(why.len(), 2, "{why:?}");
    assert!(why[0].contains("0x20") && why[0].contains("FFFF"), "{why:?}");
    assert!(why[1].contains("0x2000") && why[1].contains("past the end"), "{why:?}");
    let Fit::Different(why) = classify(&t, &longer, Some(&b)) else { panic!() };
    assert_eq!(why.len(), 3);
    // Checks that cannot be checked are not passed.
    assert!(matches!(classify(&t, &other, None), Fit::Different(_)));
    assert_eq!(classify(&Target { checks: Vec::new(), ..t.clone() }, &other, None), Fit::Fits);
}

#[test]
fn reading_classifies_against_the_projects_file_and_leaves_out_maps_outside_it() {
    let b = bytes();
    let mut target = full_target();
    target.checks = vec![Check { address: 0x10, bytes: hex(&b[0x10..0x12]) }];
    let text = write(&full_pack(), None, target.clone(), None);
    // Another file of the same length: fits.
    let other = vec![ElementInfo { element_id: "other".into(), name: "Flash".into(), length: LEN, sha256: "cd".repeat(32) }];
    let r = read(text.as_bytes(), &other, Some(&b)).unwrap();
    assert_eq!(r.placement, Placement { element_id: "other".into(), element_name: "Flash".into(), fit: Fit::Fits });
    assert!(r.imported.pack.maps.iter().all(|m| m.element_id == "other"));
    assert!(r.imported.pack.patches.iter().all(|p| p.element_id == "other"));
    // A different check: different file, with what differs.
    let mut flipped = b.clone();
    flipped[0x10] ^= 0xFF;
    let r = read(text.as_bytes(), &other, Some(&flipped)).unwrap();
    let Fit::Different(why) = &r.placement.fit else { panic!("{:?}", r.placement) };
    assert!(why[0].contains("0x10"), "{why:?}");
    // A smaller file (the only one of the project): different, and the maps that fall outside it are left out and listed.
    let small = vec![ElementInfo { element_id: "small".into(), name: String::new(), length: 0x480, sha256: String::new() }];
    let r = read(text.as_bytes(), &small, Some(&b[..0x480])).unwrap();
    let Fit::Different(why) = &r.placement.fit else { panic!() };
    assert!(why.iter().any(|w| w.contains("4096") && w.contains("1152")), "{why:?}");
    let names: Vec<&str> = r.imported.pack.maps.iter().map(|m| m.name.as_str()).collect();
    assert_eq!(names, ["Boost target", "Fuel"], "Flags at 0x500 is outside");
    let left: Vec<&str> = r.imported.skipped.iter().map(|(n, _)| n.as_str()).collect();
    // (Stage 2b: the full pack also has file symbols and a fault table out there; the RAM symbol stays.)
    assert_eq!(
        left,
        ["Flags", "symbol Selected gear", "symbol Intake temperature", "symbol Flag", "fault table Fault codes", "patch Far"],
        "{:?}",
        r.imported.skipped
    );
    assert!(r.imported.skipped[0].1.contains("past the end"), "{:?}", r.imported.skipped);
    assert_eq!(r.imported.pack.symbols.iter().map(|s| s.id.as_str()).collect::<Vec<_>>(), ["nmot_w"]);
    assert_eq!(r.imported.pack.patches.len(), 1);
    // Several files, none the right one: refused, naming them.
    let two = vec![
        ElementInfo { element_id: "a".into(), name: "EEPROM".into(), length: 0x800, sha256: String::new() },
        ElementInfo { element_id: "b".into(), name: "Boot".into(), length: 0x900, sha256: String::new() },
    ];
    let e = read(text.as_bytes(), &two, None).unwrap_err();
    assert!(e.contains("4096") && e.contains("EEPROM") && e.contains("Boot"), "{e}");
    // Several files: the one with the same hash, else the same length.
    let three = vec![
        two[0].clone(),
        ElementInfo { element_id: "len".into(), name: "Same length".into(), length: LEN, sha256: "11".repeat(32) },
        ElementInfo { element_id: "hash".into(), name: "Same hash".into(), length: 0x777, sha256: "ab".repeat(32) },
    ];
    let r = read(text.as_bytes(), &three, None).unwrap();
    assert_eq!((r.placement.element_id.as_str(), &r.placement.fit), ("hash", &Fit::Same));
    let r = read(text.as_bytes(), &three[..2], None).unwrap();
    assert_eq!(r.placement.element_id, "len");
    // Checks can only be confirmed on the main file, which is the first.
    let r = read(text.as_bytes(), &[two[0].clone(), ElementInfo { length: LEN, ..two[1].clone() }], Some(&b)).unwrap();
    assert!(matches!(r.placement.fit, Fit::Different(_)), "the second file's bytes are not known");
}

#[test]
fn ids_are_renewed_only_where_taken() {
    let mut p = full_pack();
    let (pid, m0, m1) = (p.pack_id.clone(), p.maps[0].map_id.clone(), p.maps[1].map_id.clone());
    renew_ids(&mut p, |id| id == pid, |id| id == m0);
    assert_ne!(p.pack_id, pid);
    assert_ne!(p.maps[0].map_id, m0);
    assert_eq!(p.maps[1].map_id, m1);
    assert!(crate::project::is_safe_id(&p.pack_id) && crate::project::is_safe_id(&p.maps[0].map_id));
}

fn manifest() -> Manifest {
    let by = WrittenBy::new("test", "1");
    Manifest {
        schema_version: 1,
        project_id: "p".into(),
        name: "P".into(),
        created_at: "2026-01-01T00:00:00Z".into(),
        created_by: by.clone(),
        written_by: by,
        elements: vec![Element {
            element_id: "elem1".into(),
            name: "Flash".into(),
            length: LEN,
            sha256: "ab".repeat(32),
            regions: vec![Region {
                region_id: "r".into(),
                kind: RegionKind::Flash,
                start: 0,
                length: LEN,
                backing: Backing::image(0),
                extra: Default::default(),
            }],
            extra: Default::default(),
        }],
        cpu_profile: None,
        properties: Default::default(),
        settings: Default::default(),
        extra: Default::default(),
    }
}

#[test]
fn the_target_is_filled_from_what_the_project_knows_and_nothing_else() {
    let m = manifest();
    let t = target_of(&m, "elem1", None).unwrap();
    assert_eq!(t, Target { name: "Flash".into(), length: LEN, sha256: "ab".repeat(32), ..Target::default() });
    assert!(target_of(&m, "nope", None).is_none());
    // Properties, the CPU profile and the saved identification.
    let mut m = manifest();
    m.cpu_profile = Some(CpuProfile {
        extra: Default::default(),
        name: "TC1766".into(),
        pointer_width: 32,
        byte_order: crate::project::ByteOrder::Little,
        source: ProfileSource::Identification,
    });
    for (k, v) in [
        ("ecuMaker", "Bosch"),
        ("ecuModel", "EDC16C3"),
        ("ecuHardware", " 0281011111 "),
        ("ecuSoftware", "1037366000"),
        ("ecuSoftwareVersion", "1.2"),
        ("ecuVehicleNumber", "03G906016"),
        ("licencePlate", "AB12 CDE"),
    ] {
        m.properties.insert(k.into(), v.into());
    }
    let identity = json!({ "status": "matched", "identity": {
        "maker": "Not used", "family": "EDC16", "model": "other", "hardware": "other", "software": "other", "vehicleNumber": "other", "processor": "TC1796" } });
    let t = target_of(&m, "elem1", Some(&identity)).unwrap();
    assert_eq!(t.byte_order, "little");
    assert_eq!(t.ecu, Ecu { maker: "Bosch".into(), family: "EDC16".into(), model: "EDC16C3".into(), processor: "TC1796".into() });
    assert_eq!((t.hardware_number.as_str(), t.software_number.as_str(), t.software_version.as_str()), ("0281011111", "1037366000", "1.2"));
    assert_eq!(t.part_numbers, ["03G906016"]);
    assert!(t.checks.is_empty());
    // Identification fills what the user left empty; an ambiguous answer says nothing.
    m.properties.clear();
    let t = target_of(&m, "elem1", Some(&identity)).unwrap();
    assert_eq!(
        (t.ecu.maker.as_str(), t.ecu.model.as_str(), t.hardware_number.as_str(), t.software_number.as_str()),
        ("Not used", "other", "other", "other")
    );
    assert_eq!(t.part_numbers, ["other"]);
    let t = target_of(&m, "elem1", Some(&json!({ "status": "ambiguous", "candidates": [{ "maker": "X" }] }))).unwrap();
    assert!(t.ecu.maker.is_empty());
    assert_eq!(t.ecu.processor, "TC1766", "the CPU profile's name when nothing else names a processor");
}

#[test]
fn memory_is_written_from_the_projects_regions_when_it_has_any() {
    let mut m = manifest();
    // Addresses that are the file's offsets say nothing.
    assert!(memory_of(&m.elements[0]).is_empty());
    let e = &mut m.elements[0];
    e.regions = vec![
        Region {
            region_id: "a".into(),
            kind: RegionKind::Flash,
            start: 0x8000_0000,
            length: LEN,
            backing: Backing::image(0),
            extra: Default::default(),
        },
        Region {
            region_id: "b".into(),
            kind: RegionKind::Ram,
            start: 0xD000_0000,
            length: 0x4000,
            backing: Backing::none(),
            extra: Default::default(),
        },
        Region {
            region_id: "c".into(),
            kind: RegionKind::CalRam,
            start: 0xC000_0000,
            length: 0x100,
            backing: Backing::none(),
            extra: Default::default(),
        },
        Region {
            region_id: "d".into(),
            kind: RegionKind::Io,
            start: 0xF000_0000,
            length: 0x100,
            backing: Backing::none(),
            extra: Default::default(),
        },
    ];
    let mem = memory_of(e);
    assert_eq!(mem.regions, [MemoryRegion { name: "Flash".into(), file_offset: 0, cpu_address: 0x8000_0000, length: LEN }]);
    assert_eq!(
        mem.ram,
        [
            RamRange { name: "RAM".into(), cpu_address: 0xD000_0000, length: 0x4000 },
            RamRange { name: "Calibration RAM".into(), cpu_address: 0xC000_0000, length: 0x100 }
        ]
    );
    mem.validate().unwrap();
    // With the project saying nothing, what the pack holds (from the file it came from) is kept.
    let p = full_pack();
    let text = write(&p, None, full_target(), Some(Memory::default()));
    assert_eq!(open(text.as_bytes()).unwrap().imported.pack.memory, p.memory);
    // And the project's own wins where it has some.
    let text = write(&p, None, full_target(), Some(mem.clone()));
    let got = open(text.as_bytes()).unwrap().imported.pack.memory.unwrap();
    assert_eq!(got.regions, mem.regions);
    assert_eq!(got.ram, mem.ram);
    // No memory anywhere: no section.
    let mut bare = full_pack();
    bare.memory = None;
    let v: Value = serde_json::from_str(&write(&bare, None, full_target(), None)).unwrap();
    assert!(v.get("memory").is_none());
}

#[test]
fn export_is_for_one_file() {
    let mut m = manifest();
    let mut p = full_pack();
    let text = export(&m, None, &p, None).unwrap();
    let r = read(text.as_bytes(), &ElementInfo::of(&m), None).unwrap();
    assert_eq!(r.target.name, "Flash");
    assert_eq!(r.placement.fit, Fit::Same);
    // Maps on two files: refused, naming both.
    m.elements.push(Element {
        element_id: "elem2".into(),
        name: "EEPROM".into(),
        length: 0x800,
        sha256: "ef".repeat(32),
        regions: Vec::new(),
        extra: Default::default(),
    });
    p.maps[1].element_id = "elem2".into();
    let e = export(&m, None, &p, None).unwrap_err();
    assert!(e.contains("Stage 1") && e.contains("\"Flash\"") && e.contains("\"EEPROM\"") && e.contains("one file"), "{e}");
    // A chosen set of maps on one file is exported.
    let only = vec![p.maps[1].map_id.clone()];
    let r = read(export(&m, None, &p, Some(&only)).unwrap().as_bytes(), &ElementInfo::of(&m)[1..], None).unwrap();
    assert_eq!(r.target.name, "EEPROM");
    assert_eq!(r.imported.pack.maps.len(), 1);
    // A map on a file the project does not have.
    p.maps[1].element_id = "nowhere".into();
    let e = export(&m, None, &p, Some(&only)).unwrap_err();
    assert!(e.contains("does not have"), "{e}");
    // An empty pack is for the project's first file.
    let empty = Pack::new("Empty", Origin::User);
    assert_eq!(read(export(&m, None, &empty, None).unwrap().as_bytes(), &ElementInfo::of(&m), None).unwrap().target.name, "Flash");
}

#[test]
fn an_importers_report_is_kept_with_the_pack() {
    let mut p = Pack::new("List", Origin::Imported);
    record_source(&mut p, "WinOLS CSV", "list.csv", &[("Packed".into(), "bit fields".into())], &[("radix".into(), 3)]);
    let s = p.source.clone().unwrap();
    assert_eq!((s.format.as_str(), s.file_name.as_str()), ("WinOLS CSV", "list.csv"));
    assert!(s.imported_at.ends_with('Z'));
    assert_eq!(s.losses, [SourceLoss { what: "radix".into(), count: 3 }]);
    assert_eq!(s.skipped, [SourceSkip { name: "Packed".into(), reason: "bit fields".into() }]);
    // And it goes out in a definition and comes back.
    let text = write(&p, None, Target { length: LEN, ..Target::default() }, None);
    assert_eq!(open(text.as_bytes()).unwrap().imported.pack.source, Some(s));
}

#[test]
fn file_names_are_safe() {
    assert_eq!(file_name("Stage 1 / big: boost"), "Stage 1 _ big_ boost.ltdef");
    assert_eq!(file_name("  "), "definition.ltdef");
}

/// The JSON Schemas under `spec/` name exactly the keys the writer can emit
/// (the full pack above sets every one), so a key added to the code and not
/// to the specification, or the other way round, fails here.
#[test]
fn the_schema_names_exactly_the_keys_the_writer_emits() {
    use std::collections::BTreeSet;
    let spec = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../spec");
    let load = |p: &str| -> Value { serde_json::from_slice(&std::fs::read(spec.join(p)).unwrap()).unwrap() };
    let ltdef_schema = load("ltdef/schema/ltdef-1.schema.json");
    let model = load("schema/map-model-1.schema.json");
    let props = |schema: &Value| -> BTreeSet<String> { schema["properties"].as_object().unwrap().keys().cloned().collect() };
    let def = |name: &str| props(&model["$defs"][name]);
    let keys_of = |items: &[&Value]| -> BTreeSet<String> { items.iter().flat_map(|i| i.as_object().unwrap().keys().cloned()).collect() };
    // Every object found by following `path` from `root` ("maps/*/xAxis" and so on).
    fn collect<'a>(root: &'a Value, path: &str) -> Vec<&'a Value> {
        let mut now = vec![root];
        for part in path.split('/').filter(|p| !p.is_empty()) {
            let mut next = Vec::new();
            for v in now {
                match (part, v) {
                    ("*", Value::Array(a)) => next.extend(a.iter()),
                    ("*", Value::Object(o)) => next.extend(o.values()),
                    (key, Value::Object(o)) => next.extend(o.get(key)),
                    _ => {}
                }
            }
            now = next;
        }
        now
    }
    let mut p = full_pack();
    p.maps[1].rows_reversed = true;
    p.maps[1].x_axis.stride = 1;
    p.maps[1].x_axis.backwards = true;
    p.maps[1].x_axis.encoding = crate::maps::AxisEncoding::Add;
    p.maps[1].scales.push(crate::maps::NamedScale {
        name: "Alternate".into(),
        unit: "bar".into(),
        formula: Formula::new("x / 10", Some("y * 10".into())),
        precision: Some(2),
        bounds: Bounds { min: None, max: Some(5.) },
        read_only: true,
    });
    let source = crate::maps::SourceMetadata {
        source: "Fixture".into(),
        channel_id: "P08".into(),
        scales: vec![crate::maps::SourceScale { name: "Ratio".into(), ..Default::default() }],
        ..Default::default()
    };
    p.maps[1].x_axis.source_metadata = Some(Box::new(source.clone()));
    p.maps[1].y_axis.source_metadata =
        Some(Box::new(crate::maps::SourceMetadata { labels: vec!["A".into(), "B".into()], ..Default::default() }));
    p.maps[1].source_metadata = Some(Box::new(source));
    (p.value_tables[0].entries[0].colour, p.value_tables[0].entries[0].tooltip) = (Some("#00AA00".into()), Some("Safe to start".into()));
    let v: Value = serde_json::from_str(&write(&p, None, full_target(), None)).unwrap();
    let mut checks: Vec<(&str, &str, BTreeSet<String>)> = vec![
        ("", "the file", props(&ltdef_schema)),
        ("definition", "definition", props(&ltdef_schema["properties"]["definition"])),
        // `converter` is the project's own key (a file cannot say who converted it); the pack check below has it.
        ("definition/source", "source", def("source").into_iter().filter(|k| k != "converter").collect()),
        ("definition/source/losses/*", "loss", props(&model["$defs"]["source"]["properties"]["losses"]["items"])),
        ("definition/source/skipped/*", "skipped map", props(&model["$defs"]["source"]["properties"]["skipped"]["items"])),
        ("target", "target", props(&ltdef_schema["properties"]["target"])),
        ("target/ecu", "ecu", props(&ltdef_schema["properties"]["target"]["properties"]["ecu"])),
        ("target/checks/*", "check", props(&ltdef_schema["properties"]["target"]["properties"]["checks"]["items"])),
        ("memory", "memory", def("memory")),
        ("memory/regions/*", "memory region", def("memoryRegion")),
        ("memory/ram/*", "ram range", def("ramRange")),
        ("maps/*", "map", def("map")),
        ("maps/*/translations/*", "map text", def("mapText")),
        ("maps/*/bits", "bit field", def("bitField")),
        ("maps/*/bounds", "bounds", def("bounds")),
        ("maps/*/formula", "formula", def("formula")),
        ("maps/*/inputs", "inputs", def("inputs")),
        ("maps/*/sourceMetadata|maps/*/xAxis/sourceMetadata|maps/*/yAxis/sourceMetadata", "source metadata", def("sourceMetadata")),
        ("maps/*/sourceMetadata/scales/*", "source scale", props(&model["$defs"]["sourceMetadata"]["properties"]["scales"]["items"])),
        ("maps/*/valueTexts/*", "value text", def("valueText")),
        ("maps/*/xAxis|maps/*/yAxis", "axis", def("axis")),
        ("maps/*/xAxis/source|maps/*/yAxis/source", "axis source", def("axisSource")),
        ("valueTables/*", "value table", def("valueTable")),
        ("valueTables/*/entries/*", "value table entry", def("valueEntry")),
        ("symbols/*", "symbol", def("symbol")),
        ("symbols/*/bits", "bit field", def("bitField")),
        ("symbols/*/formula", "formula", def("formula")),
        ("faultTables/*", "fault table", def("faultTable")),
        ("faultTables/*/columns/*", "fault column", def("faultColumn")),
        ("patches/*", "patch", def("patch")),
        ("patches/*/entries/*", "patch run", def("patchEntry")),
    ];
    for (path, what, schema_keys) in checks.drain(..) {
        let found: Vec<&Value> = path.split('|').flat_map(|p| collect(&v, p)).collect();
        assert!(!found.is_empty(), "the full file has no {what} ({path})");
        let written = keys_of(&found);
        assert_eq!(written, schema_keys, "{what} ({path}): written keys (left) against the schema's (right)");
    }
    // The project's pack file is the same model with the project's own keys beside it.
    p.owner = Some("plugin:key".into());
    p.maps[0].potential = true;
    p.maps[0].evidence = Some(crate::maps::DetectionEvidence { detector: "test".into(), ..Default::default() });
    p.dismissed = vec![crate::maps::Dismissed { map: p.maps[1].clone(), dismissed_at: "2026-12-12T09:00:00Z".into() }];
    let pack_schema = load("ltproj/schema/pack-model-1.schema.json");
    p.source.as_mut().expect("the full pack has a source").converter = Some(crate::provenance::ProviderRecord {
        id: "p/s".into(),
        name: "n".into(),
        version: "1".into(),
        source: "plugin".into(),
        plugin_hash: Some("h".into()),
        contract: 1,
    });
    let pack_value = serde_json::to_value(&p).unwrap();
    assert_eq!(keys_of(&collect(&pack_value, "source")), def("source"), "source in a pack file");
    let record_keys: BTreeSet<String> =
        model["$defs"]["source"]["properties"]["converter"]["properties"].as_object().unwrap().keys().cloned().collect();
    assert_eq!(keys_of(&collect(&pack_value, "source/converter")), record_keys, "converter in a pack file");
    assert_eq!(keys_of(&[&pack_value]), props(&pack_schema), "pack file");
    let maps = collect(&pack_value, "maps/*");
    let mut map_keys = def("map");
    map_keys.extend(props(&pack_schema["properties"]["maps"]["items"]["allOf"][1]));
    assert_eq!(keys_of(&maps), map_keys, "a map in a pack file");
}

#[test]
fn colours_and_tooltips_of_a_value_table_are_written_only_when_used() {
    let mut p = full_pack();
    let plain: Value = serde_json::from_str(&write(&p, None, full_target(), None)).unwrap();
    assert_eq!(plain["formatVersion"], json!({ "major": 1, "minor": 2 }));
    assert_eq!(plain["valueTables"][0]["entries"][0], json!({ "from": 0, "text": "Neutral" }), "no new keys without them");
    let entry = &mut p.value_tables[0].entries[0];
    (entry.colour, entry.tooltip) = (Some("#00AA00".into()), Some("Safe to start".into()));
    let text = write(&p, None, full_target(), None);
    let mut v: Value = serde_json::from_str(&text).unwrap();
    assert_eq!(v["formatVersion"], json!({ "major": 1, "minor": 2 }));
    assert_eq!(v["requires"], plain["requires"], "a reader may ignore them");
    let read = parse(text.as_bytes()).unwrap();
    assert!(read.notes.is_empty(), "{:?}", read.notes);
    assert_eq!(read.file.value_tables, p.value_tables);
    // A null is the same as no key; a bad colour is not a valid table.
    v["valueTables"][0]["entries"][0]["colour"] = json!(null);
    assert_eq!(parse(v.to_string().as_bytes()).unwrap().file.value_tables[0].entries[0].colour, None);
    v["valueTables"][0]["entries"][0]["colour"] = json!("green");
    assert!(parse(v.to_string().as_bytes()).unwrap().file.value_tables[0].validate().is_err());
}
