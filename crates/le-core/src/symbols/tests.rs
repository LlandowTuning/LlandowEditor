use super::*;
use crate::maps::{Origin, RamRange};
use crate::valuetable::{ValueEntry, ValueTable};

fn ram() -> Symbol {
    Symbol { unit: "1/min".into(), factor: 0.25, ..Symbol::ram("nmot_w", "Engine speed", 0xD000_1234, DataMode::U16HiLo) }
}

#[test]
fn a_ram_symbol_and_a_file_symbol_are_checked_for_their_own_address() {
    assert!(ram().validate().is_ok());
    assert!(Symbol::file("t", "T", "flash", 0x10, DataMode::U8).validate().is_ok());
    let mut s = ram();
    s.cpu_address = None;
    assert!(s.validate().unwrap_err().contains("cpuAddress"));
    let mut s = ram();
    s.address = Some(4);
    assert!(s.validate().unwrap_err().contains("not a file address"));
    let mut s = ram();
    s.element_id = "flash".into();
    assert!(s.validate().is_err());
    let mut s = Symbol::file("t", "T", "flash", 0x10, DataMode::U8);
    s.address = None;
    assert!(s.validate().unwrap_err().contains("needs an address"));
    let mut s = Symbol::file("t", "T", "flash", 0x10, DataMode::U8);
    s.cpu_address = Some(1);
    assert!(s.validate().unwrap_err().contains("not a cpuAddress"));
    let mut s = ram();
    s.cpu_address = Some(u64::MAX);
    assert!(s.validate().unwrap_err().contains("address space"));
    for bad in ["", "a b", "../x", &"x".repeat(65)] {
        let mut s = ram();
        s.id = bad.into();
        assert!(s.validate().unwrap_err().contains("symbol ID"), "{bad:?}");
    }
    let mut s = ram();
    s.name = "  ".into();
    assert!(s.validate().unwrap_err().contains("needs a name"));
    let mut s = ram();
    s.factor = 0.0;
    assert!(s.validate().is_err());
    let mut s = ram();
    s.formula = Some(Formula::new("x +", None));
    assert!(s.validate().is_err());
    let mut s = ram();
    s.bits = Some(BitField { offset: 15, width: 2 });
    assert!(s.validate().unwrap_err().contains("do not fit"));
    let mut s = ram();
    s.storage = DataMode::F32HiLo;
    s.bits = Some(BitField { offset: 0, width: 2 });
    assert!(s.validate().unwrap_err().contains("whole-number"));
    let mut s = ram();
    s.value_table = Some("a b".into());
    assert!(s.validate().unwrap_err().contains("value table ID"));
}

#[test]
fn a_file_symbol_must_lie_inside_the_file_and_a_ram_symbol_is_never_checked_against_it() {
    let s = Symbol::file("t", "T", "flash", 0xFE, DataMode::U16HiLo);
    assert!(s.validate_in(0x100).is_ok());
    assert!(s.validate_in(0xFF).unwrap_err().contains("past the end"));
    assert!(Symbol::file("t", "T", "flash", u64::MAX - 1, DataMode::U16HiLo).validate_in(usize::MAX).is_err());
    assert!(ram().validate_in(0).is_ok());
    assert_eq!(s.extent(), Some(0xFE..0x100));
    assert_eq!(ram().extent(), None);
}

#[test]
fn the_address_is_shown_in_hex() {
    assert_eq!(ram().address_text(), "0xD0001234");
    assert_eq!(Symbol::file("t", "T", "f", 0x1A2B, DataMode::U8).address_text(), "0x1A2B");
}

fn pack() -> Pack {
    let mut p = Pack::new("P", Origin::User);
    let mut gear = Symbol::file("gear", "Gear", "flash", 4, DataMode::U8);
    gear.value_table = Some("gears".into());
    let mut temp = Symbol::file("temp", "Coolant", "flash", 8, DataMode::U16HiLo);
    temp.factor = 0.1;
    temp.offset = -40.0;
    temp.unit = "C".into();
    let mut curve = Symbol::file("curve", "Curve", "flash", 12, DataMode::U8);
    curve.formula = Some(Formula::new("x * x / 100", None));
    let mut flag = Symbol::file("flag", "Flag", "flash", 16, DataMode::U8);
    flag.bits = Some(BitField { offset: 2, width: 2 });
    p.symbols = vec![ram(), gear, temp, curve, flag];
    p.value_tables.push(ValueTable {
        entries: vec![ValueEntry::new(0, None, "Neutral"), ValueEntry::new(1, Some(6), "Gear {value}")],
        ..ValueTable::new("gears", "Gears")
    });
    p
}

fn image() -> Image {
    let mut b = vec![0u8; 32];
    b[4] = 3;
    b[8] = 0x02;
    b[9] = 0x58; // 600 x 0.1 - 40 = 20
    b[12] = 50;
    b[16] = 0b0000_1100;
    Image::new(b)
}

#[test]
fn a_file_symbol_is_read_through_factor_offset_formula_value_table_and_bits() {
    let p = pack();
    let img = image();
    let v = |id: &str| p.symbol_value(p.symbol(id).unwrap(), &img).unwrap();
    assert_eq!((v("gear").raw, v("gear").text.as_str()), (3, "Gear 3"));
    assert!((v("temp").number - 20.0).abs() < 1e-9, "{}", v("temp").number);
    assert!((v("curve").number - 25.0).abs() < 1e-9, "x * x / 100");
    assert_eq!(v("flag").raw, 3, "bits 2-3");
    assert!(!v("gear").changed);
    // A RAM symbol has no value here, and a file symbol past the end has none either.
    assert!(p.symbol_value(p.symbol("nmot_w").unwrap(), &img).is_none());
    let far = Symbol::file("far", "Far", "flash", 1000, DataMode::U8);
    assert!(p.symbol_value(&far, &img).is_none());
    // The same conversion a map of the same layout has: one implementation.
    let s = p.symbol("temp").unwrap();
    assert_eq!(p.with_table(&s.as_map()).value_of(0x0258), v("temp").number);
}

#[test]
fn a_file_symbol_is_set_through_the_single_cell_map_code() {
    let p = pack();
    let img = image();
    let prop = p.propose_symbol_value("temp", &img, "25").unwrap();
    assert_eq!(prop.cells, 1);
    assert_eq!(prop.patches[0].offset, 8);
    assert_eq!(prop.patches[0].after, vec![0x02, 0x8A], "650 stored");
    // A name from the value table is typed in place of its number.
    let prop = p.propose_symbol_value("gear", &img, "neutral").unwrap();
    assert_eq!(prop.patches[0].after, vec![0]);
    // A bit field keeps the other bits.
    let prop = p.propose_symbol_value("flag", &img, "1").unwrap();
    assert_eq!(prop.patches[0].after, vec![0b0000_0100]);
    assert!(p.propose_symbol_value("temp", &img, "warm").unwrap_err().contains("not a number"));
    assert!(p.propose_symbol_value("nmot_w", &img, "1").unwrap_err().contains("RAM"));
    assert!(p.propose_symbol_value("nope", &img, "1").is_err());
}

#[test]
fn a_ram_symbol_says_which_range_holds_it_and_flags_one_outside_every_range() {
    let mut p = pack();
    let s = p.symbol("nmot_w").unwrap().clone();
    assert!(p.ram_note(&s).is_none(), "no ranges, no note");
    p.memory = Some(crate::maps::Memory {
        regions: Vec::new(),
        ram: vec![RamRange { name: "RAM".into(), cpu_address: 0xD000_0000, length: 0x4000 }],
    });
    assert_eq!(p.ram_region_of(&s).map(|r| r.name.as_str()), Some("RAM"));
    assert_eq!(p.ram_note(&s).as_deref(), Some("in RAM"));
    let mut out = s.clone();
    out.cpu_address = Some(0xC000_0000);
    assert!(p.ram_note(&out).unwrap().contains("outside every RAM range"));
    let mut edge = s.clone();
    edge.cpu_address = Some(0xD000_3FFF);
    assert!(p.ram_note(&edge).unwrap().contains("outside"), "its second byte is past the range");
    assert!(p.ram_note(p.symbol("gear").unwrap()).is_none(), "a file symbol is not in RAM");
}

#[test]
fn symbols_are_found_by_name_id_description_and_address() {
    let mut p = pack();
    p.symbols[0].description = "crank speed".into();
    let ids = |q: &str| p.find_symbols(q).iter().map(|s| s.id.clone()).collect::<Vec<_>>();
    assert_eq!(ids("engine"), ["nmot_w"]);
    assert_eq!(ids("NMOT"), ["nmot_w"]);
    assert_eq!(ids("crank"), ["nmot_w"]);
    assert_eq!(ids("d0001234"), ["nmot_w"]);
    assert_eq!(ids("0xD000"), ["nmot_w"]);
    assert_eq!(ids("").len(), 5);
    assert!(ids("zzz").is_empty());
}

#[test]
fn inputs_name_symbols_and_show_name_and_address() {
    let mut p = pack();
    let mut m = MapDef::new("Ignition", "flash", 0x20, 4, 4, DataMode::U8);
    m.inputs = Inputs { x: Some("nmot_w".into()), y: Some("gear".into()), output: None };
    p.maps.push(m.clone());
    assert!(p.validate().is_ok());
    assert_eq!(p.symbols_used(None), ["nmot_w", "gear"]);
    assert!(p.symbol_in_use("gear") && !p.symbol_in_use("temp"));
    let lines = p.input_lines(&m);
    assert_eq!(lines[0], ("X input", "Engine speed (nmot_w), RAM 0xD0001234".to_string()));
    assert_eq!(lines[1], ("Y input", "Gear (gear), file 0x4".to_string()));
    assert_eq!(lines.len(), 2);
    // Dangling: the pack is refused, naming the map and the symbol.
    p.maps[0].inputs.output = Some("ghost".into());
    let e = p.validate().unwrap_err();
    assert!(e.contains("Ignition") && e.contains("ghost"), "{e}");
    assert_eq!(p.input_lines(&p.maps[0].clone())[2].1, "ghost");
}

#[test]
fn adopting_symbols_follows_the_rules_for_value_tables() {
    let mut from = pack();
    let mut m = MapDef::new("Ignition", "flash", 0x20, 4, 4, DataMode::U8);
    m.inputs = Inputs { x: Some("nmot_w".into()), y: Some("gear".into()), output: Some("ghost".into()) };
    from.maps.push(m);
    // Into an empty pack: the symbols come, and the value table the file symbol names.
    let mut to = Pack::new("To", Origin::User);
    let mut moved = [from.maps[0].clone()];
    to.adopt_symbols(&from, &mut moved);
    assert_eq!(to.symbols.iter().map(|s| s.id.as_str()).collect::<Vec<_>>(), ["nmot_w", "gear"], "only what the map names");
    assert_eq!(moved[0].inputs.output, None, "a symbol the source pack does not have is dropped");
    assert_eq!(to.table("gears").map(|t| t.entries.len()), Some(2));
    // Again: equal content is shared, nothing is added twice.
    let mut again = [from.maps[0].clone()];
    to.adopt_symbols(&from, &mut again);
    assert_eq!(to.symbols.len(), 2);
    assert_eq!(again[0].inputs, moved[0].inputs);
    // Another symbol of the same ID in the target: the incoming one is added under a new ID.
    let mut other = Pack::new("Other", Origin::User);
    other.symbols.push(Symbol::ram("nmot_w", "Different", 0xD000_0000, DataMode::U8));
    let mut third = [from.maps[0].clone()];
    other.adopt_symbols(&from, &mut third);
    let new_id = third[0].inputs.x.clone().unwrap();
    assert_ne!(new_id, "nmot_w");
    assert_eq!(other.symbol(&new_id).unwrap().name, "Engine speed");
    assert_eq!(other.symbol("nmot_w").unwrap().name, "Different", "the target's own is untouched");
    other.maps.push(MapDef { map_id: "m".into(), ..third[0].clone() });
    assert!(other.validate().is_ok());
    // Unreferenced symbols of the source come only through add_new_symbols, and only when their ID is new.
    let mut fresh = Pack::new("Fresh", Origin::User);
    assert_eq!(fresh.add_new_symbols(&from), 3, "temp, curve and flag are named by no map; nmot_w and gear are");
    assert_eq!(fresh.add_new_symbols(&from), 0);
}

#[test]
fn serde_matches_the_spec() {
    let j = serde_json::to_value(ram()).unwrap();
    assert_eq!(
        j,
        serde_json::json!({ "id": "nmot_w", "name": "Engine speed", "description": "", "kind": "ram", "cpuAddress": 3489665588u64,
                "storage": "u16HiLo", "signed": false, "factor": 0.25, "offset": 0.0, "unit": "1/min" })
    );
    assert_eq!(serde_json::from_value::<Symbol>(j).unwrap(), ram());
    // The spec's own example, with its explicit nulls.
    let spec: Symbol = serde_json::from_str(
            r#"{ "id": "nmot_w", "name": "Engine speed", "description": "", "kind": "ram", "cpuAddress": 3489661234,
                 "storage": "u16HiLo", "signed": false, "bits": null, "factor": 0.25, "offset": 0, "unit": "1/min", "precision": 0, "future": 1 }"#,
        )
        .unwrap();
    assert_eq!((spec.cpu_address, spec.precision, spec.bits), (Some(3489661234), Some(0), None));
    let f = serde_json::to_value(Symbol::file("t", "T", "flash", 5, DataMode::U8)).unwrap();
    assert_eq!(f["address"], 5);
    assert_eq!(f["elementId"], "flash");
    assert!(f.get("cpuAddress").is_none());
}
