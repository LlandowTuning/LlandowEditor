//! Maps with a formula (`.ltdef` 6.1) and with a shared value table (7), through
//! the map's own functions: what a cell shows, what an edit stores, and what
//! is refused. The file side is in `ltdef` and `format_example`.

use le_core::DataMode;
use le_core::Image;
use le_core::edit::Op;
use le_core::maps::{self, Axis, AxisDir, AxisSource, Formula, MapDef, Origin, Pack, ValueEntry, ValueTable};

fn formula_map(columns: u32, storage: DataMode, shown: &str, stored: Option<&str>) -> MapDef {
    let mut m = MapDef::new("F", "e", 0, columns, 1, storage);
    m.set_formula(Some(Formula::new(shown, stored.map(String::from))));
    m
}

/// Apply a proposal's patches to the image.
fn apply(img: &mut Image, p: le_core::edit::Proposal) {
    for patch in p.patches {
        img.write(patch.offset, &patch.after);
    }
}

fn set_all(m: &MapDef, img: &mut Image, op: Op) -> Result<(), String> {
    let cells: Vec<(usize, usize)> = (0..m.rows as usize).flat_map(|r| (0..m.columns as usize).map(move |c| (r, c))).collect();
    let p = m.propose(img, cells, &op)?;
    apply(img, p);
    Ok(())
}

fn shown(m: &MapDef, img: &Image) -> Vec<f64> {
    (0..m.rows as usize).flat_map(|r| (0..m.columns as usize).map(move |c| (r, c))).map(|(r, c)| m.value_at(img, r, c).unwrap()).collect()
}

#[test]
fn an_explicit_inverse_is_used_then_rounded_and_clamped_like_a_straight_line() {
    // Shown is a square law; the way back is the square root.
    let m = formula_map(2, DataMode::U8, "x * x / 10", Some("sqrt(y * 10)"));
    assert!(m.locked().is_none());
    assert_eq!(m.value_of(30), 90.0);
    assert!((m.stored_for(90.0) - 30.0).abs() < 1e-9);
    assert_eq!(m.try_raw_for(90.0), Ok((30, false)));
    // 91 is between two stored numbers: rounded to the nearer.
    assert_eq!(m.try_raw_for(91.0).unwrap(), (30, false));
    // Past the top of the cell: clamped, and said so.
    assert_eq!(m.try_raw_for(1.0e9).unwrap(), (255, true));
    // Below the lowest: the inverse of a negative is no number at all.
    assert!(m.try_raw_for(-5.0).is_err());
    assert!(m.try_raw_for(f64::NAN).is_err());

    let mut img = Image::new(vec![0u8; 8]);
    set_all(&m, &mut img, Op::Set(40.0)).unwrap();
    assert_eq!(img.data()[..2], [20, 20]);
    // A write round-trips: the cell shows what the stored number shows.
    assert_eq!(shown(&m, &img), [40.0, 40.0]);
}

#[test]
fn without_an_inverse_a_steady_formula_is_searched_rising_and_falling_signed_and_float() {
    // Rising, unsigned.
    let up = formula_map(1, DataMode::U8, "x * x / 10 + 1", None);
    assert!(up.locked().is_none());
    assert_eq!(up.try_raw_for(41.0), Ok((20, false)));
    // Past both ends: the end, flagged.
    assert_eq!(up.try_raw_for(0.0), Ok((0, true)));
    assert_eq!(up.try_raw_for(1.0e9), Ok((255, true)));
    // Between two stored numbers: the nearer shown value.
    assert_eq!(up.try_raw_for(1.0 + 10.0 * 10.0 / 10.0 + 0.3).unwrap().0, 10);

    // Falling, signed 16-bit: shown = 500 - x * 2 for x in -32768..=32767.
    let mut down = MapDef::new("D", "e", 0, 1, 1, DataMode::U16HiLo);
    down.signed = true;
    down.set_formula(Some(Formula::new("500 - x * 2", None)));
    assert!(down.locked().is_none());
    let (raw, clamped) = down.try_raw_for(100.0).unwrap();
    assert!(!clamped);
    assert_eq!(down.storage.number(raw, true), 200.0);
    assert_eq!(down.value_of(raw), 100.0);
    // Past the high end of the shown values: the lowest stored number, flagged.
    let (raw, clamped) = down.try_raw_for(1.0e9).unwrap();
    assert!(clamped && down.storage.number(raw, true) == -32768.0);
    let (raw, clamped) = down.try_raw_for(-1.0e9).unwrap();
    assert!(clamped && down.storage.number(raw, true) == 32767.0);

    // Floating point storage, rising.
    let f = formula_map(1, DataMode::F32HiLo, "x * 4 + 1", None);
    assert!(f.locked().is_none());
    let (raw, clamped) = f.try_raw_for(11.0).unwrap();
    assert!(!clamped);
    assert!((f.storage.number(raw, false) - 2.5).abs() < 1e-5);
    let mut img = Image::new(vec![0u8; 8]);
    set_all(&f, &mut img, Op::Set(11.0)).unwrap();
    assert!((shown(&f, &img)[0] - 11.0).abs() < 1e-4);
}

#[test]
fn a_formula_that_turns_back_is_read_only_and_refuses_every_write_but_the_original() {
    // Dips at 100: two stored numbers show the same value, so there is no way back.
    let m = formula_map(2, DataMode::U8, "(x - 100) * (x - 100)", None);
    let why = m.locked().expect("read-only");
    assert!(why.contains("read-only") && why.contains("to stored"), "{why}");
    let mut img = Image::new(vec![101, 102, 0, 0]);
    let cells = [(0, 0), (0, 1)];
    for op in [Op::Set(4.0), Op::Add(1.0), Op::Percent(10.0), Op::Step(1), Op::SetRaw(3), Op::Round(0)] {
        let e = m.propose(&img, cells, &op).unwrap_err();
        assert!(e.contains("read-only"), "{op:?}: {e}");
    }
    assert!(m.propose_values(&img, &[(0, 4.0)], "t").unwrap_err().contains("read-only"));
    assert!(m.try_raw_for(4.0).is_err());
    // What it shows is still read.
    assert_eq!(shown(&m, &img), [1.0, 4.0]);
    // Putting back the original is not a conversion and stays allowed.
    img.write(0, &[200, 200]);
    assert!(m.propose(&img, cells, &Op::Original).is_ok());
    // Given a way back, the same formula can be written.
    let mut with_inverse = m.clone();
    with_inverse.set_formula(Some(Formula::new("(x - 100) * (x - 100)", Some("100 + sqrt(y)".into()))));
    assert!(with_inverse.locked().is_none());
    assert_eq!(with_inverse.try_raw_for(9.0), Ok((103, false)));
    // The read-only box locks a map with a formula as well.
    let mut locked = with_inverse.clone();
    locked.read_only = true;
    assert!(locked.locked().unwrap().contains("read-only"));
}

#[test]
fn a_formula_that_is_not_a_number_somewhere_is_an_error_cell_and_never_written() {
    // 10 / x is no number at 0.
    let m = formula_map(2, DataMode::U8, "10 / x", Some("10 / y"));
    assert!(!m.value_of(0).is_finite());
    let img = Image::new(vec![0, 5, 0, 0]);
    // The cell that shows an error is not a value; the next one is.
    assert_eq!(m.value_at(&img, 0, 1), Some(2.0));
    assert!(m.value_at(&img, 0, 0).is_none_or(|v| !v.is_finite()));
    // Writing 0 would need 10 / 0: refused, nothing changed.
    assert!(m.try_raw_for(0.0).is_err());
    // A value whose stored number the formula itself shows as an error is refused too.
    let m = formula_map(1, DataMode::U8, "10 / x", Some("0 * y"));
    assert!(m.try_raw_for(3.0).unwrap_err().contains("error"));
}

#[test]
fn bounds_and_step_apply_to_the_shown_values_of_a_formula_map() {
    let mut m = formula_map(1, DataMode::U8, "x * x / 10", None);
    m.bounds = maps::Bounds { min: Some(0.0), max: Some(100.0) };
    let mut img = Image::new(vec![10, 0]);
    // 90 is inside, 160 (x = 40) is not: refused, nothing changed.
    set_all(&m, &mut img, Op::Set(90.0)).unwrap();
    assert_eq!(img.data()[0], 30);
    let e = set_all(&m, &mut img, Op::Set(160.0)).unwrap_err();
    assert!(e.contains("bounds"), "{e}");
    assert_eq!(img.data()[0], 30);
    // A step of 10 shown units goes through the formula: 90 + 10 is 100, x = sqrt(1000).
    m.bounds.max = Some(110.0);
    m.step = Some(10.0);
    set_all(&m, &mut img, Op::Step(1)).unwrap();
    assert_eq!(img.data()[0], 32, "the stored number whose shown value is nearest 100");
    // A step smaller than one stored count still moves by one (the shown value rises with x).
    m.step = Some(0.001);
    img.write(0, &[10]);
    set_all(&m, &mut img, Op::Step(1)).unwrap();
    assert_eq!(img.data()[0], 11);
    set_all(&m, &mut img, Op::Step(-1)).unwrap();
    assert_eq!(img.data()[0], 10);
}

#[test]
fn an_axis_with_a_formula_shows_and_stores_through_it() {
    let mut m = MapDef::new("A", "e", 8, 3, 1, DataMode::U8);
    // Breakpoints at 0..3: shown = x * x (rising, searched), the y axis from memory with a way back.
    m.x_axis = Axis {
        name: "x".into(),
        unit: String::new(),
        source: AxisSource::Memory {
            address: 0,
            storage: DataMode::U8,
            signed: false,
            factor: 1.0,
            offset: 0.0,
            formula: Some(Formula::new("x * x", None)),
        },
        precision: None,
        ..Axis::default()
    };
    m.y_axis = Axis {
        name: "y".into(),
        unit: String::new(),
        source: AxisSource::Memory {
            address: 4,
            storage: DataMode::U8,
            signed: false,
            factor: 1.0,
            offset: 0.0,
            formula: Some(Formula::new("x - 40", Some("y + 40".into()))),
        },
        precision: None,
        ..Axis::default()
    };
    m.sync_linear_fit();
    let mut img = Image::new(vec![2, 4, 6, 0, 50, 0, 0, 0, 1, 2, 3, 0]);
    assert_eq!(m.axis_values(AxisDir::X, &img), [4.0, 16.0, 36.0]);
    assert_eq!(m.axis_values(AxisDir::Y, &img), [10.0]);
    // Writing a breakpoint: 25 is 5 * 5, found by search.
    let p = m.x_axis.propose_values(&img, &[(1, 25.0)], "axis").unwrap();
    apply(&mut img, p);
    assert_eq!(img.data()[1], 5);
    assert_eq!(m.axis_values(AxisDir::X, &img)[1], 25.0);
    // The other one goes through its stated inverse.
    let p = m.y_axis.propose_values(&img, &[(4, 0.0)], "axis").unwrap();
    apply(&mut img, p);
    assert_eq!(img.data()[4], 40);
    // An axis whose formula turns back cannot be written, and says so.
    let dip = Axis {
        name: String::new(),
        unit: String::new(),
        source: AxisSource::Memory {
            address: 0,
            storage: DataMode::U8,
            signed: false,
            factor: 1.0,
            offset: 0.0,
            formula: Some(Formula::new("(x - 3) * (x - 3)", None)),
        },
        precision: None,
        ..Axis::default()
    };
    assert!(dip.propose_values(&img, &[(0, 4.0)], "axis").unwrap_err().contains("cannot be edited"));
    // The nearest line is what a reader without formulas gets.
    let AxisSource::Memory { factor, .. } = &m.x_axis.source else { panic!() };
    assert!(*factor > 0.5 && *factor < 1000.0 && *factor != 1.0, "{factor}");

    // The breakpoints inside the map's rows go through the formula too.
    let mut inrow = MapDef::new("R", "e", 0, 2, 2, DataMode::U8);
    inrow.row_stride = 1;
    inrow.y_axis.source = AxisSource::EmbeddedInRow {
        storage: DataMode::U8,
        signed: false,
        factor: 1.0,
        offset: 0.0,
        formula: Some(Formula::new("x * 100", None)),
    };
    assert_eq!(inrow.y_axis.shown(3), 300.0);
}

#[test]
fn resampling_through_a_formula_axis_stores_what_the_axis_shows() {
    let mut m = MapDef::new("S", "e", 16, 3, 1, DataMode::U8);
    m.x_axis.source = AxisSource::Memory {
        address: 0,
        storage: DataMode::U8,
        signed: false,
        factor: 1.0,
        offset: 0.0,
        formula: Some(Formula::new("x * 10", None)),
    };
    m.sync_linear_fit();
    let mut img = Image::new(vec![0; 32]);
    img.write(0, &[1, 2, 3]);
    img.write(16, &[10, 20, 30]);
    let r = maps::resample(&m, &img, Some(&[10.0, 20.0, 30.0, 35.0]), None);
    // Four breakpoints are asked for but the map has three columns: the call says so rather than guess.
    assert!(r.is_err(), "{:?}", r.map(|r| r.x));
    let r = maps::resample(&m, &img, Some(&[10.0, 25.0, 30.0]), None).unwrap();
    // 25 is stored as 2.5 → 2 or 3 (ties to even: 2); what is stored shows 20.
    assert_eq!(r.x, [10.0, 20.0, 30.0]);
}

// --- value tables --------------------------------------------------------------

fn gear_table() -> ValueTable {
    ValueTable {
        id: "gear".into(),
        name: "Gear".into(),
        entries: vec![
            ValueEntry::new(0, None, "Neutral"),
            ValueEntry::new(1, Some(6), "Gear {value}"),
            ValueEntry::new(3, None, "Never (shadowed)"),
        ],
        default: Some("Unknown {value}".into()),
    }
}

fn pack_with_table() -> Pack {
    let mut p = Pack::new("Gears", Origin::User);
    let mut m = MapDef::new("Gear", "e", 0, 2, 1, DataMode::U8);
    m.value_table = Some("gear".into());
    p.maps.push(m);
    p.value_tables.push(gear_table());
    p.resolve_tables();
    p
}

#[test]
fn a_shared_table_names_a_cells_number_as_the_maps_own_texts_do() {
    let p = pack_with_table();
    let m = &p.maps[0];
    assert_eq!(m.text_of(0).as_deref(), Some("Neutral"));
    assert_eq!(m.text_of(4).as_deref(), Some("Gear 4"), "{{value}} is the stored number");
    assert_eq!(m.text_of(3).as_deref(), Some("Gear 3"), "the first match wins");
    assert_eq!(m.text_of(9).as_deref(), Some("Unknown 9"), "the default");
    assert_eq!(m.format_value(5), "Gear 5");
    // The number itself is still there for copying and for colours.
    assert_eq!(m.format_number(5), "5");
    // Typed back by its text, in any case.
    assert_eq!(m.raw_for_text("neutral"), Some(0));
    assert_eq!(m.raw_for_text("gear 5"), Some(5));
    assert_eq!(m.raw_for_text("gear 99"), None, "99 would show as the default, not as Gear 99");
    let mut img = Image::new(vec![0u8; 4]);
    let raw = m.raw_for_text("Gear 6").unwrap();
    let prop = m.propose(&img, [(0, 0)], &Op::SetRaw(raw)).unwrap();
    apply(&mut img, prop);
    assert_eq!(img.data()[0], 6);
    // The cell is as wide as its longest text.
    assert!(m.cell_chars(le_core::view::Show::Current) >= "Unknown 4294967295".len().min(16));
    // A table with no default names only what it lists.
    let mut q = p.clone();
    q.value_tables[0].default = None;
    q.resolve_tables();
    assert_eq!(q.maps[0].text_of(9), None);
    // A map that was not given its table shows plain numbers (the table is attached by the pack).
    assert_eq!(p.maps[0].clone().text_of(0).as_deref(), Some("Neutral"));
    let loose: MapDef = serde_json::from_value(serde_json::to_value(&p.maps[0]).unwrap()).unwrap();
    assert_eq!(loose.text_of(0), None);
    // with_table does the same for one map taken out of a pack.
    assert_eq!(p.with_table(&loose).text_of(0).as_deref(), Some("Neutral"));
}

#[test]
fn value_table_rules_are_checked() {
    let ok = pack_with_table();
    assert!(ok.validate().is_ok());
    // A map names a table the pack does not have.
    let mut p = ok.clone();
    p.maps[0].value_table = Some("nowhere".into());
    assert!(p.validate().unwrap_err().contains("nowhere"));
    // Two tables with one ID.
    let mut p = ok.clone();
    p.value_tables.push(gear_table());
    assert!(p.validate().unwrap_err().contains("share an ID"));
    // An ID that is not safe, on the table and on the reference.
    let mut p = ok.clone();
    p.value_tables[0].id = "../up".into();
    assert!(p.validate().is_err());
    let mut m = ok.maps[0].clone();
    m.value_table = Some("a b".into());
    assert!(m.validate(1 << 20).unwrap_err().contains("value table ID"));
    // A range that ends before it starts.
    let mut p = ok.clone();
    p.value_tables[0].entries[1].to = Some(0);
    assert!(p.validate().unwrap_err().contains("before it starts"));
    // Texts of its own and a table: refused (the file says "not both").
    let mut m = ok.maps[0].clone();
    m.value_texts = maps::parse_value_texts("1 = One").unwrap();
    assert!(m.validate(1 << 20).unwrap_err().contains("not both"));
    // Too many entries, too many tables.
    let mut p = ok.clone();
    p.value_tables[0].entries = (0..10_001).map(|i| ValueEntry::new(i, None, "x")).collect();
    assert!(p.validate().is_err());
    let mut p = ok.clone();
    p.value_tables = (0..=maps::MAX_VALUE_TABLES).map(|i| ValueTable::new(&format!("t{i}"), "")).collect();
    p.maps[0].value_table = None;
    assert!(p.validate().is_err());
}

#[test]
fn the_pack_file_keeps_value_tables_and_formulas_and_leaves_out_what_is_empty() {
    let mut p = pack_with_table();
    p.maps.push(formula_map(1, DataMode::U8, "x * 2.5 + sqrt(x)", Some("y / 3")));
    p.maps[1].map_id = "formula".into();
    p.maps[1].name = "Formula".into();
    let text = serde_json::to_string(&p).unwrap();
    let v: serde_json::Value = serde_json::from_str(&text).unwrap();
    assert_eq!(v["maps"][0]["valueTable"], "gear");
    assert_eq!(v["valueTables"][0]["id"], "gear");
    assert_eq!(v["maps"][1]["formula"], serde_json::json!({ "toShown": "x * 2.5 + sqrt(x)", "toStored": "y / 3" }));
    // A pack without any has none of the keys.
    let plain = serde_json::to_value(Pack::new("Plain", Origin::User)).unwrap();
    assert!(plain.get("valueTables").is_none());
    let one = serde_json::to_value(MapDef::new("M", "e", 0, 1, 1, DataMode::U8)).unwrap();
    assert!(one.get("formula").is_none() && one.get("valueTable").is_none());
    // And back: equal, and the table is resolved only once the pack says so.
    let mut back: Pack = serde_json::from_str(&text).unwrap();
    assert_eq!(back, p);
    assert_eq!(back.maps[0].text_of(0), None);
    back.resolve_tables();
    assert_eq!(back.maps[0].text_of(0).as_deref(), Some("Neutral"));
    // A formula that does not parse is no map.
    let mut bad = v.clone();
    bad["maps"][1]["formula"]["toShown"] = serde_json::json!("x +");
    let bad: Pack = serde_json::from_value(bad).unwrap();
    assert!(bad.maps[1].validate(1 << 20).unwrap_err().contains("formula"));
}

#[test]
fn a_subset_takes_only_the_tables_its_maps_use() {
    let mut p = pack_with_table();
    p.value_tables.push(ValueTable { id: "spare".into(), ..gear_table() });
    p.maps.push(MapDef::new("Plain", "e", 8, 1, 1, DataMode::U8));
    let plain = p.maps[1].map_id.clone();
    let gear = p.maps[0].map_id.clone();
    let both = le_core::pack_io::subset(&p, Some(&[plain.clone(), gear.clone()]));
    assert_eq!(both.value_tables.iter().map(|t| t.id.as_str()).collect::<Vec<_>>(), ["gear"]);
    let only_plain = le_core::pack_io::subset(&p, Some(&[plain]));
    assert!(only_plain.value_tables.is_empty());
    // Everything keeps every table, used or not.
    assert_eq!(le_core::pack_io::subset(&p, None).value_tables.len(), 2);
    assert!(both.validate().is_ok() && only_plain.validate().is_ok());
}

#[test]
fn adopting_tables_shares_an_equal_table_renames_a_clashing_one_and_drops_a_dangling_reference() {
    let from = pack_with_table();
    let mut moved = [from.maps[0].clone()];
    // A pack without it gets it.
    let mut empty = Pack::new("Empty", Origin::User);
    empty.adopt_tables(&from, &mut moved);
    assert_eq!(empty.value_tables, from.value_tables);
    assert_eq!(moved[0].value_table.as_deref(), Some("gear"));
    // Again: the same table is shared, not added twice.
    empty.adopt_tables(&from, &mut moved);
    assert_eq!(empty.value_tables.len(), 1);
    // Another table under the same ID: the incoming one gets a new ID, and the map follows.
    let mut other = Pack::new("Other", Origin::User);
    other.value_tables.push(ValueTable { entries: vec![ValueEntry::new(0, None, "Different")], ..gear_table() });
    let mut moved = [from.maps[0].clone()];
    other.adopt_tables(&from, &mut moved);
    assert_eq!(other.value_tables.len(), 2);
    let new_id = moved[0].value_table.clone().unwrap();
    assert_ne!(new_id, "gear");
    assert_eq!(other.table(&new_id).unwrap().entries, from.value_tables[0].entries);
    assert_eq!(other.table("gear").unwrap().entries[0].text, "Different", "the pack's own table is untouched");
    other.maps.push(moved[0].clone());
    assert!(other.validate().is_ok());
    // A map naming a table its pack lacks ends up with none.
    let mut dangling = [MapDef { value_table: Some("ghost".into()), ..from.maps[0].clone() }];
    other.adopt_tables(&from, &mut dangling);
    assert_eq!(dangling[0].value_table, None);
}
