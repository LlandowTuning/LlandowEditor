//! `.ltdef` out and in: a pack of random but valid maps is written as a
//! definition file and read back.

use le_core::DataMode;
use le_core::ltdef::{self, ElementInfo, Fit, Target};
use le_core::maps::{Axis, AxisEncoding, AxisSource, BitField, Bounds, Formula, MapDef, Origin, Pack, ValueEntry, ValueTable, ValueText};
use le_core::view::Show;

use crate::modes::MODES;
use crate::{Rng, cases};

const LEN: usize = 1 << 20;

/// Text with the characters JSON has to escape.
fn text(rng: &mut Rng) -> String {
    let parts = ["Boost", " ", "\"", "\\", "ä", "°C", "/", "{value}", "—", "7", "λ"];
    let body: String = (0..rng.below(6)).map(|_| rng.pick(&parts)).collect();
    format!("n{body}")
}

/// Any finite number a double can carry, mostly ordinary ones.
fn number(rng: &mut Rng) -> f64 {
    match rng.below(4) {
        0 => rng.pick(&[0.0, 1.0, -40.0, 0.1, 1.0 / 3.0, 1e-12, 6.02e23]),
        1 => Some(f64::from_bits(rng.next_u64())).filter(|n| n.is_finite()).unwrap_or(2.5),
        _ => (rng.below(2_000_001) as f64 - 1_000_000.0) / rng.pick(&[1.0, 7.0, 1000.0, 1024.0]),
    }
}

fn factor(rng: &mut Rng) -> f64 {
    Some(number(rng)).filter(|&n| n != 0.0).unwrap_or(0.75)
}

fn formula(rng: &mut Rng) -> Formula {
    let to_stored = rng.flag().then(|| "(y + 48) / 0.75".to_string());
    Formula::new("x * 0.75 - 48", to_stored)
}

fn axis(rng: &mut Rng, len: u32) -> Axis {
    let mut a = Axis { name: text(rng), unit: text(rng), precision: rng.flag().then(|| rng.below(7) as u8), ..Axis::default() };
    match rng.below(3) {
        0 => {}
        1 => a.source = AxisSource::Fixed { values: (0..len).map(|_| number(rng)).collect() },
        _ => {
            let storage = rng.pick(&MODES);
            // Far enough in to hold the longest axis with its stride.
            a.source = AxisSource::Memory {
                address: rng.below(LEN - 1024) as u64,
                storage,
                signed: rng.flag(),
                factor: factor(rng),
                offset: number(rng),
                formula: rng.flag().then(|| formula(rng)),
            };
            (a.stride, a.backwards) = (rng.below(3) as u32, rng.flag());
            if let AxisSource::Memory { formula: None, .. } = a.source
                && !storage.is_float()
            {
                a.encoding = rng.pick(&[AxisEncoding::Direct, AxisEncoding::Add, AxisEncoding::Subtract]);
            }
        }
    }
    a
}

/// A map with everything a definition carries, each part present now and then.
fn map(rng: &mut Rng, n: usize) -> MapDef {
    let storage = rng.pick(&MODES);
    let (columns, rows) = (1 + rng.below(12) as u32, 1 + rng.below(12) as u32);
    let mut m = MapDef::new(&format!("{} {n}", text(rng)), "", rng.below(LEN - 4096) as u64, columns, rows, storage);
    m.symbol = text(rng);
    m.description = text(rng);
    m.comment = text(rng);
    m.unit = text(rng);
    if rng.flag() {
        m.folder = "Fuel/Base".into();
    }
    m.signed = rng.flag();
    (m.column_major, m.cell_stride, m.row_stride) = (rng.flag(), rng.below(4) as u32, rng.below(8) as u32);
    if !storage.is_float() && rng.flag() {
        let bits = storage.width() * 8;
        let width = 1 + rng.below(bits);
        m.bits = Some(BitField { offset: rng.below(bits - width + 1) as u8, width: width as u8 });
    }
    (m.factor, m.offset, m.pre_offset, m.reciprocal) = (factor(rng), number(rng), number(rng), rng.flag());
    if rng.below(4) == 0 {
        m.set_formula(Some(formula(rng)));
    }
    m.precision = rng.flag().then(|| rng.below(7) as u8);
    if rng.flag() {
        m.bounds = Bounds { min: rng.flag().then_some(-1e6), max: rng.flag().then(|| 1e6 + number(rng).abs()) };
    }
    match rng.below(4) {
        0 => m.value_texts = vec![ValueText { stored: -1, text: text(rng) }, ValueText { stored: 7, text: text(rng) }],
        1 => m.value_table = Some("modes".into()),
        _ => {}
    }
    m.initial_show = rng.pick(&[Show::Current, Show::Original, Show::Difference, Show::Percent]);
    (m.read_only, m.step, m.coarse_steps) =
        (rng.flag(), rng.flag().then(|| factor(rng).abs()), rng.flag().then(|| 1 + rng.below(50) as u32));
    m.x_axis = axis(rng, m.columns);
    m.y_axis = axis(rng, m.rows);

    // An axis inside the rows needs the map stored as shown, with room for it.
    if rng.below(8) == 0 {
        m.column_major = false;
        m.row_stride = 4 + rng.below(4) as u32;
        m.address = m.address.max(4);
        let storage = rng.pick(&[DataMode::U8, DataMode::U16HiLo, DataMode::U32LoHi]);
        m.y_axis = Axis {
            source: AxisSource::EmbeddedInRow { storage, signed: rng.flag(), factor: factor(rng), offset: number(rng), formula: None },
            ..Axis::default()
        };
    } else {
        (m.transpose, m.mirror_x, m.mirror_y, m.rows_reversed) = (rng.flag(), rng.flag(), rng.flag(), rng.flag());
    }
    m
}

fn pack(rng: &mut Rng) -> Pack {
    let mut p = Pack::new(&text(rng), Origin::User);
    (p.description, p.author, p.licence, p.revision) = (text(rng), text(rng), text(rng), text(rng));
    p.folders = vec!["Fuel".into(), "Fuel/Base".into(), "Empty".into()];
    let mut table = ValueTable::new("modes", &text(rng));
    table.entries = vec![ValueEntry::new(rng.below(100) as i64 - 50, None, &text(rng)), ValueEntry::new(100, Some(200), "{value} %")];
    table.entries[0].colour = Some(format!("#{:06X}", rng.u32() & 0xFF_FFFF));
    table.entries[1].tooltip = Some(text(rng));
    table.default = rng.flag().then(|| text(rng));
    p.value_tables.push(table);
    p.maps = (0..1 + rng.below(6)).map(|n| map(rng, n)).collect();
    p
}

#[test]
fn a_definition_reads_back_as_the_pack_it_was_written_from() {
    let here = [ElementInfo { element_id: "flash".into(), name: "Flash".into(), length: LEN as u64, sha256: "ab".repeat(32) }];
    let target = Target { name: "Flash".into(), length: LEN as u64, sha256: here[0].sha256.clone(), ..Target::default() };
    cases(0x5001, 300, |rng| {
        let mut sent = pack(rng);
        for m in &mut sent.maps {
            m.element_id = here[0].element_id.clone();
            assert_eq!(m.validate(LEN), Ok(()), "the test made a map that is not valid: {m:?}");
        }
        let file = ltdef::write(&sent, None, target.clone(), None);
        let read = ltdef::read(file.as_bytes(), &here, None).unwrap_or_else(|why| panic!("{why}\n{file}"));
        assert_eq!(read.imported.skipped, []);
        assert_eq!(read.placement.fit, Fit::Same);
        let got = read.imported.pack;

        // With a formula, the factor and offsets are the line nearest to it,
        // worked out on the way out and in.
        sent.sync_linear_fits();
        assert_eq!(got.maps.len(), sent.maps.len());
        for (got, sent) in got.maps.iter().zip(&sent.maps) {
            assert_eq!(got, sent);
        }
        assert_eq!(got.value_tables, sent.value_tables);
        assert_eq!(got.folders, sent.folders);
        assert_eq!(
            (&got.pack_id, &got.name, &got.created_at, &got.description, &got.author, &got.licence, &got.revision),
            (&sent.pack_id, &sent.name, &sent.created_at, &sent.description, &sent.author, &sent.licence, &sent.revision)
        );
    });
}
