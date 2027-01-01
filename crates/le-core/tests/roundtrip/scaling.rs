//! Stored number to shown value and back, for the hex view's factor and offset
//! and for every kind of map conversion.

use le_core::maps::{
    AxisDir, AxisSource, BitField, Bounds, CellPos, Corners, Formula, MapDef, NamedScale, Pack, ValueEntry, ValueTable, ValueText,
};
use le_core::maps::{Origin, parse_table, paste_cells, to_text};
use le_core::view::{Base, DataView};
use le_core::{DataMode, Image};

use crate::modes::{MODES, mask};
use crate::{Rng, cases};

const NARROW: [DataMode; 3] = [DataMode::U8, DataMode::U16HiLo, DataMode::U16LoHi];

/// Every raw value of a narrow type; the ends and a random sample of a wide one.
fn raws(mode: DataMode, seed: u64, sample: u32) -> Vec<u32> {
    if mode.width() <= 2 {
        return (0..=mask(mode)).collect();
    }
    let mut out = vec![0, 1, 0x7FFF_FFFF, 0x8000_0000, u32::MAX];
    cases(seed, sample, |rng| out.push(rng.u32()));
    out
}

/// Without a factor, what a cell shows reads back as the same cell in every base.
///
/// A float in decimal shows three decimals, so different floats share one text.
/// The rule there: typing back the text a cell shows keeps its bytes, and the
/// full number gives them exactly (a NaN comes back as a NaN, not its payload).
#[test]
fn the_hex_view_reads_back_what_it_shows() {
    for mode in MODES {
        for signed in [false, true] {
            for base in [Base::Hex, Base::Binary, Base::Decimal] {
                let view = DataView { mode, signed, base, ..DataView::default() };
                for raw in raws(mode, 0x2001, 600) {
                    let shown = view.format_value(raw);
                    assert_eq!(view.parse(&shown, raw), Ok(raw), "{mode:?} {base:?} signed {signed} {raw:#X} \"{shown}\"");
                    if !(mode.is_float() && base == Base::Decimal) {
                        assert_eq!(view.parse_exact(&shown), Ok(raw), "{mode:?} {base:?} signed {signed} {raw:#X} \"{shown}\"");
                        continue;
                    }
                    let number = f32::from_bits(raw);
                    let back = view.parse_exact(&number.to_string()).unwrap();
                    assert!(back == raw || number.is_nan() && f32::from_bits(back).is_nan(), "{mode:?} {raw:#X} gave {back:#X}");
                }
            }
        }
    }
}

/// With a factor and offset the full number reads back as the same cell, which
/// is what a copy carries. The shown text may be shorter (fixed decimals, or
/// "1.23e9" for a large number): typing that back over the cell still keeps it.
#[test]
fn a_factor_and_offset_go_there_and_back() {
    let fixed = [(1.0, 0.5), (0.01, 0.0), (0.75, -48.0), (-0.5, 12.5), (10.0, -40.0), (0.0078125, 0.0), (0.001, 273.15)];
    let check = |mode, signed, factor: f64, offset: f64, raw: u32| {
        let view = DataView { mode, signed, factor, offset, base: Base::Decimal, ..DataView::default() };
        let what = || format!("{mode:?} signed {signed} factor {factor} offset {offset} raw {raw:#X}");
        let value = view.value(raw);
        assert_eq!(view.parse_exact(&value.to_string()), Ok(raw), "{}", what());
        let shown = view.format_value(raw);
        assert_eq!(view.parse(&shown, raw), Ok(raw), "{} \"{shown}\"", what());
        if shown.parse::<f64>() == Ok(value) {
            assert_eq!(view.parse_exact(&shown), Ok(raw), "{} \"{shown}\"", what());
        }
    };
    for (i, (factor, offset)) in fixed.into_iter().enumerate() {
        let signed = i % 2 == 0;
        for mode in [DataMode::U8, if i < 4 { DataMode::U16HiLo } else { DataMode::U16LoHi }] {
            raws(mode, 0, 0).into_iter().for_each(|raw| check(mode, signed, factor, offset, raw));
        }
    }
    cases(0x2002, 4000, |rng| {
        let mode = rng.pick(&[DataMode::U8, DataMode::U16HiLo, DataMode::U16LoHi, DataMode::U32HiLo, DataMode::U32LoHi]);
        let (factor, offset) = random_line(rng);
        check(mode, rng.flag(), factor, offset, rng.u32() & mask(mode));
    });
    // A float with a factor; an offset far larger than the number would lose it.
    cases(0x2008, 1000, |rng| {
        let (factor, _) = random_line(rng);
        let raw = rng.u32();
        // Left out: NaN (it shows as NaN, without its payload) and the zeros.
        if f32::from_bits(raw).is_nan() || f32::from_bits(raw) == 0.0 {
            return;
        }
        check(rng.pick(&[DataMode::F32HiLo, DataMode::F32LoHi]), false, factor, 0.0, raw);
    });
}

/// Fewer decimals than the factor needs: by design several cells show one text.
/// Typing it over a cell keeps the cell; typed anywhere else it gives a cell
/// within half a shown unit.
#[test]
fn too_few_decimals_keep_the_cell_typed_over() {
    let view = DataView { base: Base::Decimal, factor: 0.25, precision: Some(0), ..DataView::default() };
    for raw in 0..=255u32 {
        let shown = view.format_value(raw);
        assert_eq!(view.parse(&shown, raw), Ok(raw));
        match view.parse_exact(&shown) {
            Ok(elsewhere) => assert!((view.value(elsewhere) - view.value(raw)).abs() <= 0.5, "{raw} shown {shown} gave {elsewhere}"),
            // The largest value, 63.75, shows as "64", which is past the cell.
            Err(_) => assert!(shown.parse::<f64>().unwrap() > view.value(255), "{raw} shown {shown} was refused"),
        }
    }
}

/// A refusal never names a limit that reads the same as the number refused.
#[test]
fn a_refused_value_is_told_limits_that_differ_from_it() {
    let view = DataView { base: Base::Decimal, factor: 0.25, precision: Some(0), ..DataView::default() };
    // The largest cell, 63.75, shows as "64".
    assert_eq!(view.parse_exact("64"), Err("64 is outside 0 to 63.75".into()));
    assert_eq!(view.parse_exact("64,0"), Err("64,0 is outside 0 to 63.75".into()));
    assert_eq!(view.parse_exact("65"), Err("65 is outside 0 to 64".into()));
    // The same at the low end: the smallest cell, -0.75, shows as "-1".
    let lowered = DataView { offset: -0.75, ..view.clone() };
    assert_eq!(lowered.parse_exact("-1"), Err("-1 is outside -0.75 to 63".into()));
    let signed = DataView { signed: true, ..view };
    assert_eq!(signed.parse_exact("-32.2"), Err("-32.2 is outside -32 to 32".into()));
    assert_eq!(signed.parse_exact("32"), Err("32 is outside -32 to 31.75".into()));
}

/// A factor and offset a definition could well carry.
fn random_line(rng: &mut Rng) -> (f64, f64) {
    let factor = (1 + rng.below(100_000)) as f64 / rng.pick(&[1.0, 10.0, 1000.0, 1024.0]);
    let offset = (rng.below(200_001) as f64 - 100_000.0) / rng.pick(&[1.0, 8.0, 100.0]);
    (if rng.flag() { factor } else { -factor }, offset)
}

fn set(m: &mut MapDef, factor: f64, offset: f64, pre_offset: f64, reciprocal: bool) {
    (m.factor, m.offset, m.pre_offset, m.reciprocal) = (factor, offset, pre_offset, reciprocal);
}

fn formula(m: &mut MapDef, to_shown: &str, to_stored: Option<&str>) {
    m.set_formula(Some(Formula::new(to_shown, to_stored.map(str::to_string))));
}

/// A name, whether signed storage suits it, and what it does to a plain map.
type Conversion = (&'static str, bool, fn(&mut MapDef));

/// One of each kind of conversion a map can have, over unsigned storage and,
/// where the formula still rises or falls steadily, over signed storage too.
fn conversions() -> Vec<Conversion> {
    vec![
        ("plain", true, |_| {}),
        ("factor and offset", true, |m| set(m, 0.75, -48.0, 0.0, false)),
        ("falling factor", true, |m| set(m, -0.01, 100.0, 0.0, false)),
        ("leading offset", true, |m| set(m, 0.5, 3.0, -128.0, false)),
        ("reciprocal", true, |m| set(m, 1000.0, 0.0, 0.0, true)),
        ("reciprocal with offsets", true, |m| set(m, -500.0, 2.0, 3.0, true)),
        ("formula both ways", true, |m| formula(m, "x * 0.75 - 48", Some("(y + 48) / 0.75"))),
        ("rising formula, searched", true, |m| formula(m, "x * x * x / 1000 + x", None)),
        ("rising formula, unsigned", false, |m| formula(m, "sqrt(x + 4)", None)),
        ("falling formula, searched", false, |m| formula(m, "1000 / (x + 1)", None)),
        ("named scale", true, |m| {
            m.scales.push(NamedScale {
                name: "Bar".into(),
                unit: "bar".into(),
                formula: Formula::new("x / 10 - 1", Some("(y + 1) * 10".into())),
                precision: Some(2),
                bounds: Bounds::default(),
                read_only: false,
            });
            *m = m.in_scale("Bar").unwrap();
        }),
    ]
}

/// The stored number a map's shown value goes back to is the one it came from.
/// A stored number with no finite value (a reciprocal's pole) is refused.
fn value_goes_back(m: &MapDef, raw: u32, name: &str) {
    let value = m.value_of(raw);
    let back = m.try_raw_for(value);
    if value.is_finite() {
        assert_eq!(back, Ok((raw, false)), "{name}: {:?} signed {} bits {:?} {raw:#X} is {value}", m.storage, m.signed, m.bits);
    } else {
        assert!(back.is_err(), "{name}: {raw:#X} has no value but gave {back:?}");
    }
}

#[test]
fn every_map_conversion_goes_there_and_back() {
    // A map's shown text is rounded. That typing it back keeps the bytes is the
    // map window's entry's promise, tested in le-app.
    for (name, both_signs, apply) in conversions() {
        for mode in NARROW {
            // Signed and unsigned on 8 bits; 16 bits once in each byte order.
            let signs: &[bool] = match mode {
                DataMode::U8 => &[false, true],
                DataMode::U16HiLo => &[false],
                _ => &[true],
            };
            for &signed in signs {
                if signed && !both_signs {
                    continue;
                }
                let mut m = MapDef::new(name, "e", 0, 1, 1, mode);
                m.signed = signed;
                apply(&mut m);
                for raw in 0..=mask(mode) {
                    let raw = m.field(raw);
                    value_goes_back(&m, raw, name);
                }
            }
        }
    }
}

/// A sample of 32-bit cells. A reciprocal with an offset is left to the narrow
/// types: by design of double precision, `f / n + offset` cannot tell
/// neighbouring 32-bit `n` apart once `f / n` is tiny beside the offset.
#[test]
fn wide_and_float_maps_go_there_and_back() {
    cases(0x2003, 3000, |rng| {
        let mode = rng.pick(&[DataMode::U32HiLo, DataMode::U32LoHi]);
        let mut m = MapDef::new("wide", "e", 0, 1, 1, mode);
        m.signed = rng.flag();
        let (factor, offset) = random_line(rng);
        match rng.below(4) {
            0 => set(&mut m, factor, offset, 0.0, false),
            1 => set(&mut m, factor, offset, -1000.0, false),
            2 => set(&mut m, 1000.0, 0.0, 0.0, true),
            _ => formula(&mut m, "x * 0.75 - 48", None),
        }
        value_goes_back(&m, rng.u32(), "wide");
    });
    // Floats, with no offset (an offset much larger than the number loses it).
    // NaN and infinity have no way back.
    // Left out: a zero whose sign does not survive the sums (+0 and -0 show alike).
    cases(0x2004, 3000, |rng| {
        let mut m = MapDef::new("float", "e", 0, 1, 1, rng.pick(&[DataMode::F32HiLo, DataMode::F32LoHi]));
        m.factor = rng.pick(&[1.0, -1.0, 0.1, 0.75, 1000.0, 1.0 / 128.0]);
        let raw = rng.u32();
        let raw = if f32::from_bits(raw) == 0.0 { 1.0f32.to_bits() } else { raw };
        value_goes_back(&m, raw, "float");
    });
}

/// Bit fields: any position and width, in any storage. A write changes only the
/// field's bits, and the field reads back through the map's conversion.
#[test]
fn bit_fields_go_there_and_back_and_keep_their_neighbours() {
    cases(0x2005, 600, |rng| {
        let mode = rng.pick(&[DataMode::U8, DataMode::U16HiLo, DataMode::U16LoHi, DataMode::U32HiLo, DataMode::U32LoHi]);
        let width = 1 + rng.below(mode.width() * 8);
        let bits = BitField { offset: rng.below(mode.width() * 8 - width + 1) as u8, width: width as u8 };
        let mut m = MapDef::new("field", "e", 0, 1, 1, mode);
        (m.signed, m.bits) = (rng.flag(), Some(bits));
        if rng.flag() {
            set(&mut m, 0.5, -16.0, 0.0, false);
        }
        for _ in 0..40 {
            let word = rng.u32() & mask(mode);
            let raw = m.field(word);
            value_goes_back(&m, raw, "field");
            assert_eq!(bits.insert(word, raw), word, "{bits:?} {word:#X}");
            let other = rng.u32() & mask(mode);
            let written = bits.insert(other, raw);
            assert_eq!((m.field(written), written & !bits.mask()), (raw, other & !bits.mask()), "{bits:?} {word:#X} into {other:#X}");
        }
    });
}

/// Copy a table as text and paste it: unchanged values change no byte, and
/// pasted values arrive in the cells they were copied from, whatever the layout.
#[test]
fn a_copied_table_pastes_back_the_same() {
    let kinds = conversions();
    cases(0x2006, 400, |rng| {
        let (name, both_signs, apply) = kinds[rng.below(kinds.len())];
        let mode = rng.pick(&NARROW);
        let mut m = MapDef::new(name, "e", rng.below(8) as u64, 1 + rng.below(5) as u32, 1 + rng.below(5) as u32, mode);
        m.signed = both_signs && rng.flag();
        (m.column_major, m.transpose) = (rng.flag(), rng.flag());
        (m.mirror_x, m.mirror_y, m.rows_reversed) = (rng.flag(), rng.flag(), rng.flag());
        (m.cell_stride, m.row_stride) = (rng.below(3) as u32, rng.below(3) as u32);
        apply(&mut m);
        let len = 160;
        let source = Image::new(rng.bytes(len));
        let all = Corners::new(CellPos::new(0, 0), CellPos::new(m.rows as usize - 1, m.columns as usize - 1));
        let cells = || (0..m.rows as usize).flat_map(|r| (0..m.columns as usize).map(move |c| (r, c)));
        // A cell with no value (a reciprocal's pole) is copied as "NaN", which a
        // paste refuses; by design.
        if cells().any(|(r, c)| !m.value_of(m.raw_at(&source, r, c).unwrap()).is_finite()) {
            return;
        }
        let text = to_text(&m, &source, all, false);
        let values = paste_cells(&m, all, &parse_table(&text).unwrap()).unwrap();
        let same = m.propose_values(&source, &values, "paste").unwrap();
        assert!(same.is_empty(), "{name}: pasting a copy changed {:?}\n{text}", same.patches);

        let mut target = Image::new(rng.bytes(len));
        if cells().any(|(r, c)| !m.value_of(m.raw_at(&target, r, c).unwrap()).is_finite()) {
            return;
        }
        for patch in m.propose_values(&target, &values, "paste").unwrap().patches {
            assert!(target.write(patch.offset, &patch.after));
        }
        for (r, c) in cells() {
            assert_eq!(m.raw_at(&target, r, c), m.raw_at(&source, r, c), "{name}: row {r} column {c}\n{text}");
        }
    });
}

/// Named numbers. A text of one number types back as that number; a text shared
/// by a range or by several numbers types back as the first of them (by design);
/// the default text names no particular number, so it types back as none.
#[test]
fn named_numbers_type_back() {
    let mut table = ValueTable::new("modes", "Modes");
    table.entries = vec![
        ValueEntry::new(0, None, "Off"),
        ValueEntry::new(1, None, "On"),
        ValueEntry::new(2, Some(9), "Gear {value}"),
        ValueEntry::new(10, Some(20), "Reserved"),
        ValueEntry::new(-3, None, "Error"),
        ValueEntry::new(30, None, "On"),
    ];
    table.default = Some("Unknown {value}".into());
    let mut pack = Pack::new("p", Origin::User);
    pack.value_tables.push(table);

    for signed in [false, true] {
        let mut shared = MapDef::new("shared", "e", 0, 1, 1, DataMode::U8);
        (shared.signed, shared.value_table) = (signed, Some("modes".into()));
        let shared = pack.with_table(&shared);
        let mut own = MapDef::new("own", "e", 0, 1, 1, DataMode::U8);
        own.signed = signed;
        own.value_texts = [(0, "Off"), (1, "On"), (-3, "Error"), (200, "On"), (7, " Auto ")]
            .map(|(stored, text)| ValueText { stored, text: text.into() })
            .to_vec();
        for m in [&shared, &own] {
            for raw in 0..=255u32 {
                let n = m.storage.number(raw, signed);
                let Some(text) = m.text_of(raw) else {
                    assert_eq!(m.format_value(raw).parse::<f64>(), Ok(n), "{} {raw} has no text", m.name);
                    continue;
                };
                let back = m.raw_for_text(&text);
                let listed = n == -3.0 || n == 30.0 || (0.0..=20.0).contains(&n);
                if m.value_table.is_some() && !listed {
                    assert_eq!(back, None, "{raw} \"{text}\"");
                    continue;
                }
                let back = back.unwrap_or_else(|| panic!("{} {raw} \"{text}\" does not type back", m.name));
                assert_eq!(m.text_of(back), Some(text.clone()), "{} {raw}", m.name);
                if text == "Reserved" {
                    assert_eq!(back, 10);
                } else if text != "On" {
                    assert_eq!(back, raw, "{} \"{text}\"", m.name);
                } else {
                    assert_eq!(back, 1, "the first of the two numbers named On");
                }
            }
        }
    }
}

/// A breakpoint read from the file: putting point `i` at the value another
/// stored number shows stores that number, and leaves the others alone.
#[test]
fn breakpoints_go_there_and_back() {
    cases(0x2007, 300, |rng| {
        let storage = rng.pick(&NARROW);
        let signed = rng.flag();
        let (factor, offset) = random_line(rng);
        let formula = rng.flag().then(|| Formula::new("x * 0.75 - 48", None));
        let mut m = MapDef::new("axis", "e", 64, 4, 1, DataMode::U8);
        m.x_axis.source = AxisSource::Memory { address: 0, storage, signed, factor, offset, formula };
        m.mirror_x = rng.flag();
        m.x_axis.backwards = rng.flag();
        let image = Image::new(rng.bytes(68));
        let (i, raw) = (rng.below(4), rng.u32() & mask(storage));
        let plan = m.plan_axis(AxisDir::X, &image, &[(i, m.x_axis.shown(raw))], "set").unwrap();
        assert_eq!(plan.words[i], raw, "{:?}", m.x_axis);
        let mut after = Image::new(image.data().to_vec());
        for patch in &plan.proposal.patches {
            assert!(after.write(patch.offset, &patch.after));
        }
        let (was, now) = (m.axis_values(AxisDir::X, &image), m.axis_values(AxisDir::X, &after));
        for (n, (was, now)) in was.iter().zip(&now).enumerate() {
            assert_eq!(*now, if n == i { m.x_axis.shown(raw) } else { *was }, "point {n} of {:?}", m.x_axis);
        }
    });
}
