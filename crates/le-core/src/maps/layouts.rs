use super::*;
use crate::edit::{History, Op};

#[test]
fn strides_move_the_cells_and_leave_the_gaps_to_others() {
    // 3 × 2, 16-bit, one spare byte after each cell and two after each row:
    // row 0 at 0x100 (cells 100, 103, 106), row 1 at 0x10B.
    let mut m = MapDef::new("s", "e", 0x100, 3, 2, DataMode::U16HiLo);
    m.cell_stride = 1;
    m.row_stride = 2;
    assert_eq!((m.cell_step(), m.line_step()), (3, 11));
    assert_eq!(m.cell_offset(0, 2), 0x106);
    assert_eq!(m.cell_offset(1, 0), 0x10B);
    assert_eq!(m.extent(), 0x100..0x113, "first to last value byte");
    assert_eq!(m.cell_ranges().len(), 6, "no two cells touch");
    assert_eq!(m.ranges([(0, 0), (0, 1)]), vec![0x100..0x102, 0x103..0x105]);
    // Stored by columns, the row stride follows each column.
    m.column_major = true;
    assert_eq!(m.line_step(), 2 * 3 + 2);
    assert_eq!((m.cell_offset(1, 0), m.cell_offset(0, 1)), (0x103, 0x108));
    m.column_major = false;
    // A map in the gaps is not an overlap; one over a cell is.
    // Cells are 100–101, 103–104, 106–107, then 10B–10C …: 102, 105, 108–10A are gaps.
    let mut gap = MapDef::new("g", "e", 0x102, 1, 1, DataMode::U8);
    assert_eq!(overlap(&m, &gap), None);
    gap.address = 0x109;
    assert_eq!(overlap(&m, &gap), None, "the row gap");
    gap.address = 0x104;
    assert_eq!(overlap(&m, &gap), Some(0x104..0x105));
}

#[test]
fn shift_moves_along_the_shown_rows_whatever_the_storage_order() {
    // 2 rows × 3 columns, stored column by column: bytes are (r0c0, r1c0, r0c1, r1c1, r0c2, r1c2).
    let mut image = Image::new(vec![1, 4, 2, 5, 3, 6]);
    let mut m = MapDef::new("s", "e", 0, 3, 2, DataMode::U8);
    m.column_major = true;
    let all: Vec<(usize, usize)> = (0..2).flat_map(|r| (0..3).map(move |c| (r, c))).collect();
    let p = m.propose(&image, all.clone(), &Op::Shift { by: 1, wrap: false }).unwrap();
    assert_eq!((p.cells, p.clamped), (4, 0));
    History::default().apply(&mut image, p);
    let row = |image: &Image, r: usize| (0..3).map(|c| m.value_at(image, r, c).unwrap()).collect::<Vec<f64>>();
    assert_eq!((row(&image, 0), row(&image, 1)), (vec![1.0, 1.0, 2.0], vec![4.0, 4.0, 5.0]));
    // Back one with wrap, on the second and third columns of row 1 only.
    let p = m.propose(&image, [(1, 1), (1, 2)], &Op::Shift { by: -1, wrap: true }).unwrap();
    History::default().apply(&mut image, p);
    assert_eq!((row(&image, 0), row(&image, 1)), (vec![1.0, 1.0, 2.0], vec![4.0, 5.0, 4.0]));
}

#[test]
fn a_read_only_map_refuses_edits_but_can_be_restored() {
    let mut image = Image::new(vec![1, 2, 3]);
    image.write(0, &[9]);
    let mut m = MapDef::new("Locked", "e", 0, 3, 1, DataMode::U8);
    m.read_only = true;
    for op in [Op::Set(5.0), Op::Step(1), Op::Add(1.0), Op::Shift { by: 1, wrap: false }, Op::Interpolate] {
        assert!(m.propose(&image, [(0, 0), (0, 1), (0, 2)], &op).unwrap_err().contains("read-only"), "{op:?}");
    }
    assert!(m.propose_values(&image, &[(1, 7.0)], "paste").is_err());
    let p = m.propose(&image, [(0, 0)], &Op::Original).unwrap();
    History::default().apply(&mut image, p);
    assert_eq!(image.data(), &[1, 2, 3], "restoring stays allowed");
    // Round trip, and older packs read as writable with no step.
    let back: MapDef = serde_json::from_str(&serde_json::to_string(&m).unwrap()).unwrap();
    assert!(back.read_only);
    let plain = serde_json::to_string(&MapDef::new("p", "e", 0, 1, 1, DataMode::U8)).unwrap();
    assert!(!plain.contains("readOnly") && !plain.contains("step"), "{plain}");
}

#[test]
fn a_map_step_counts_in_shown_units_with_a_coarse_multiple() {
    let mut image = Image::new(vec![100, 100]);
    let mut m = MapDef::new("Timing", "e", 0, 2, 1, DataMode::U8);
    m.factor = 0.25;
    m.step = Some(0.5);
    let p = m.propose(&image, [(0, 0)], &m.step_op(1, false)).unwrap();
    History::default().apply(&mut image, p);
    assert_eq!(image.data()[0], 102, "0.5 shown is two counts of 0.25");
    m.coarse_steps = Some(4);
    let p = m.propose(&image, [(0, 0)], &m.step_op(-1, true)).unwrap();
    History::default().apply(&mut image, p);
    assert_eq!(image.data()[0], 94, "a coarse step is four steps");
    // No map step: one stored count, ten to a coarse step.
    m.step = None;
    m.coarse_steps = None;
    assert_eq!(m.step_op(-1, true), Op::Step(-10));
    // A step finer than a count still moves one count, the right way even when the factor is negative.
    m.step = Some(0.01);
    m.factor = -0.25;
    let p = m.propose(&image, [(0, 1)], &Op::Step(1)).unwrap();
    History::default().apply(&mut image, p);
    assert_eq!(image.data()[1], 99, "up in value is down in counts");
}

#[test]
fn values_are_read_and_written_through_the_strides() {
    let mut bytes = vec![0xEEu8; 32];
    // 2 × 2 bytes with one spare byte after each cell and one after each row.
    for (at, v) in [(0usize, 1u8), (2, 2), (5, 3), (7, 4)] {
        bytes[at] = v;
    }
    let mut image = Image::new(bytes);
    let mut m = MapDef::new("s", "e", 0, 2, 2, DataMode::U8);
    m.cell_stride = 1;
    m.row_stride = 1;
    let all = [(0, 0), (0, 1), (1, 0), (1, 1)];
    assert_eq!(all.map(|(r, c)| m.value_at(&image, r, c)), [Some(1.0), Some(2.0), Some(3.0), Some(4.0)]);
    let p = m.propose(&image, all, &Op::Add(10.0)).unwrap();
    assert_eq!(p.cells, 4);
    History::default().apply(&mut image, p);
    assert_eq!(&image.data()[..9], &[11, 0xEE, 12, 0xEE, 0xEE, 13, 0xEE, 14, 0xEE], "the spare bytes are untouched");
    assert!(m.validate(9).is_ok());
    assert!(m.validate(7).is_err());
}

#[test]
fn existing_packs_load_and_save_as_before() {
    let old = r#"{"mapId":"a","name":"n","elementId":"e","address":16,"columns":2,"rows":1,"storage":"u8","factor":1.0}"#;
    let m: MapDef = serde_json::from_str(old).unwrap();
    assert!(!m.rows_reversed && !m.reorganised());
    assert_eq!(m.cell_offset(0, 1), 17);
    assert!(!serde_json::to_string(&m).unwrap().contains("rowsReversed"));
    assert_eq!((m.cell_stride, m.row_stride, m.bits), (0, 0, None));
    let text = serde_json::to_string(&m).unwrap();
    assert!(!text.contains("Stride") && !text.contains("bits"), "{text}");
    let mut s = m.clone();
    s.cell_stride = 1;
    s.bits = Some(BitField { offset: 2, width: 3 });
    s.y_axis.source = AxisSource::EmbeddedInRow { storage: DataMode::U8, signed: false, factor: 1.0, offset: 0.0, formula: None };
    let text = serde_json::to_string(&s).unwrap();
    assert!(
        text.contains("\"cellStride\":1") && text.contains("\"bits\":{\"offset\":2,\"width\":3}") && text.contains("embeddedInRow"),
        "{text}"
    );
    assert_eq!(serde_json::from_str::<MapDef>(&text).unwrap(), s);
}

/// The Denso layout: X axis at 0x0C, then each row as its Y breakpoint and
/// its three values, from 0x0F: [100] 1 2 3 [200] 4 5 6 [250] 7 8 9.
fn denso() -> (MapDef, Image) {
    let mut b = vec![0u8; 0x30];
    b[0x0C..0x0F].copy_from_slice(&[10, 20, 30]);
    b[0x0F..0x1B].copy_from_slice(&[100, 1, 2, 3, 200, 4, 5, 6, 250, 7, 8, 9]);
    let mut m = MapDef::new("d", "e", 0x10, 3, 3, DataMode::U8);
    m.row_stride = 1;
    m.x_axis.source = AxisSource::Memory { address: 0x0C, storage: DataMode::U8, signed: false, factor: 1.0, offset: 0.0, formula: None };
    m.y_axis.source = AxisSource::EmbeddedInRow { storage: DataMode::U8, signed: false, factor: 2.0, offset: 0.0, formula: None };
    (m, Image::new(b))
}

#[test]
fn changes_include_stored_axes_but_ignore_stride_gaps_and_unrelated_bits() {
    let (mut m, mut image) = denso();
    m.row_stride = 2;
    m.bits = Some(BitField { offset: 0, width: 4 });
    assert!(!m.is_changed(&image));
    image.set_byte(0x13, 99); // padding before the next Y breakpoint
    image.set_byte(0x10, 0xF1); // the low four bits still hold 1
    assert!(!m.is_changed(&image));
    for (dir, at) in [(AxisDir::X, 0x0D), (AxisDir::Y, 0x14)] {
        let old = image.set_byte(at, 77).unwrap();
        assert!(m.is_changed(&image));
        assert!(m.axis_changed(dir, &image));
        assert!(m.breakpoint_changed(dir, 1, &image));
        assert!(!m.breakpoint_changed(dir, 0, &image));
        image.set_byte(at, old);
        assert!(!m.is_changed(&image));
    }
    image.set_byte(0x10, 0xF2);
    assert!(m.is_changed(&image));
    assert!(!m.axis_changed(AxisDir::Y, &image), "a cell inside the Y axis span is not a breakpoint");
}

#[test]
fn a_mirrored_axis_marks_the_right_breakpoint_in_a_multibyte_word() {
    let mut m = MapDef::new("curve", "e", 0, 3, 1, DataMode::U8);
    m.mirror_x = true;
    m.x_axis.source = AxisSource::Memory { address: 4, storage: DataMode::U16LoHi, signed: false, factor: 1.0, offset: 0.0, formula: None };
    m.y_axis.source = AxisSource::Fixed { values: vec![1.0] };
    let mut image = Image::new(vec![0; 12]);
    image.set_byte(5, 1);
    assert!(m.breakpoint_changed(AxisDir::X, 2, &image));
    assert!(!m.breakpoint_changed(AxisDir::X, 0, &image));
    assert!(!m.axis_changed(AxisDir::Y, &image));
    assert!(m.is_changed(&image));
    m.x_axis = Axis::default();
    assert!(!m.is_changed(&image), "fixed and index axes read no bytes");
}

#[test]
fn an_axis_inside_the_rows_is_read_from_before_each_row() {
    let (m, image) = denso();
    assert_eq!(m.axis_values(AxisDir::Y, &image), vec![200.0, 400.0, 500.0]);
    assert_eq!(m.value_at(&image, 2, 2), Some(9.0));
    assert_eq!(m.axis_ranges(AxisDir::Y), vec![0x0F..0x10, 0x13..0x14, 0x17..0x18]);
    assert_eq!(m.axis_offset(AxisDir::Y, 1), Some(0x13));
    assert_eq!(m.axis_extent(AxisDir::Y), Some(0x0F..0x18));
    assert_eq!(m.positions(Along::Columns, &image), vec![200.0, 400.0, 500.0]);
    assert!(m.axis(AxisDir::Y).view().is_some(), "it can be written");
    assert!(m.validate(0x30).is_ok());
    assert!(m.occupied().contains(&(0x13..0x14)));
    // The breakpoint bytes belong to the map: a map over one overlaps it, and
    // an edit of one finds this map as its user.
    let over = MapDef::new("o", "e", 0x13, 1, 1, DataMode::U8);
    assert_eq!(overlap(&m, &over), Some(0x13..0x14));
    let maps = [m.clone()];
    assert_eq!(axis_users(&maps, "e", &(0x17..0x18)).len(), 1);
    assert!(axis_users(&maps, "e", &(0x18..0x19)).is_empty(), "0x18 is a value, not a breakpoint");
    // Another map with the same axis inside the same rows shares it.
    let mut twin = m.clone();
    twin.map_id = new_id();
    assert_eq!(overlap(&m, &twin), Some(0x10..0x13), "the values overlap, the shared axis does not count");
    // It needs room between rows and the map stored row after row.
    let mut tight = m.clone();
    tight.row_stride = 0;
    assert!(tight.validate(0x30).unwrap_err().contains("row stride"));
    let mut reversed = m.clone();
    reversed.rows_reversed = true;
    assert!(reversed.validate(0x30).unwrap_err().contains("inside its rows"));
    let mut turned = m.clone();
    turned.column_major = true;
    assert!(turned.validate(0x30).is_err());
    assert!(to_text(&m, &image, corners((0, 0), (1, 1)), true).starts_with("\t10\t20\n200\t1\t2\n"));
}

#[test]
fn bit_fields_read_and_write_only_their_bits() {
    // 16-bit words; the field is bits 4–9 (6 bits), signed.
    let words: [u16; 2] = [0b1111_0010_1011_0101, 0b0000_0000_0011_1111];
    let bytes: Vec<u8> = words.iter().flat_map(|w| w.to_be_bytes()).collect();
    let mut image = Image::new(bytes);
    let mut m = MapDef::new("b", "e", 0, 2, 1, DataMode::U16HiLo);
    m.signed = true;
    m.bits = Some(BitField { offset: 4, width: 6 });
    // Word 0: bits 4–9 = 0b10_1011 = 43, as 6-bit signed -21. Word 1: 0b00_0011 = 3.
    assert_eq!(m.value_at(&image, 0, 0), Some(-21.0));
    assert_eq!(m.value_at(&image, 0, 1), Some(3.0));
    // Setting writes the field only.
    let p = m.propose_values(&image, &[(0, 5.0), (2, 100.0)], "set").unwrap();
    assert_eq!(p.clamped, 1, "100 does not fit 6 signed bits");
    History::default().apply(&mut image, p);
    let w0 = u16::from_be_bytes([image.data()[0], image.data()[1]]);
    let w1 = u16::from_be_bytes([image.data()[2], image.data()[3]]);
    assert_eq!(w0 & !0x03F0, words[0] & !0x03F0, "the other bits are kept");
    assert_eq!((w0 & 0x03F0) >> 4, 5);
    assert_eq!(w1 & !0x03F0, words[1] & !0x03F0);
    assert_eq!(m.value_at(&image, 0, 1), Some(31.0), "clamped to the field's top");
    // Ops through the map's propose keep the other bits too, and step the field.
    let p = m.propose(&image, [(0, 0)], &Op::Step(-7)).unwrap();
    History::default().apply(&mut image, p);
    assert_eq!(m.value_at(&image, 0, 0), Some(-2.0));
    let w0 = u16::from_be_bytes([image.data()[0], image.data()[1]]);
    assert_eq!(w0 & !0x03F0, words[0] & !0x03F0);
    // Putting back the original restores the field and nothing else.
    let p = m.propose(&image, [(0, 0), (0, 1)], &Op::Original).unwrap();
    History::default().apply(&mut image, p);
    assert_eq!(image.data(), &words.iter().flat_map(|w| w.to_be_bytes()).collect::<Vec<u8>>()[..]);
    // The raw number shown for a value is the field's.
    assert_eq!(m.raw_for(-1.0), (0xFFFF, false), "-1 sign-extended to the word, as the view reads it");
    assert_eq!(m.view(Show::Current).value(m.raw_for(-1.0).0), -1.0);
}

#[test]
fn bit_fields_in_the_same_words_do_not_overlap_unless_their_bits_do() {
    let mut low = MapDef::new("low", "e", 0x100, 4, 1, DataMode::U16LoHi);
    low.bits = Some(BitField { offset: 0, width: 4 });
    let mut high = low.clone();
    high.map_id = new_id();
    high.bits = Some(BitField { offset: 4, width: 12 });
    assert_eq!(overlap(&low, &high), None);
    assert_eq!(low.extent(), 0x100..0x108);
    high.bits = Some(BitField { offset: 3, width: 2 });
    assert_eq!(overlap(&low, &high), Some(0x100..0x108), "bit 3 is in both");
    // Different bits but the words do not line up: an overlap.
    high.bits = Some(BitField { offset: 8, width: 8 });
    high.address = 0x101;
    assert!(overlap(&low, &high).is_some());
    // A whole-word map over a field's word overlaps it.
    let plain = MapDef::new("p", "e", 0x104, 1, 1, DataMode::U16LoHi);
    assert_eq!(overlap(&low, &plain), Some(0x104..0x106));
    // What a field must be.
    let mut bad = low.clone();
    bad.bits = Some(BitField { offset: 12, width: 8 });
    assert!(bad.validate(0x1000).unwrap_err().contains("do not fit"));
    bad.bits = Some(BitField { offset: 0, width: 4 });
    bad.storage = DataMode::F32LoHi;
    assert!(bad.validate(0x1000).is_err());
    assert_eq!(BitField { offset: 3, width: 1 }.label(), "bit 3");
}

#[test]
fn review_fine_steps_at_the_unsigned_maximum_keep_their_direction() {
    let mut m = MapDef::new("Step", "e", 0, 1, 1, DataMode::U8);
    m.step = Some(0.1);
    let mut got = Vec::new();
    for direction in [1, -1] {
        let mut image = Image::new(vec![255]);
        let proposal = m.propose(&image, [(0, 0)], &m.step_op(direction, false)).unwrap();
        History::default().apply(&mut image, proposal);
        got.push(image.data()[0]);
    }
    assert_eq!(got, [255, 254]);
}

#[test]
fn review_quantisation_must_not_land_on_the_reciprocal_pole() {
    let mut m = MapDef::new("Reciprocal", "e", 0, 1, 1, DataMode::U8);
    m.factor = 100.;
    m.reciprocal = true;
    let image = Image::new(vec![1]);
    assert!(m.propose(&image, [(0, 0)], &Op::Set(250.)).is_err());
}

#[test]
fn review_x_only_resampling_preserves_distinct_rows_with_equal_y_labels() {
    let mut m = MapDef::new("Rows", "e", 0, 2, 2, DataMode::U8);
    m.x_axis.source = AxisSource::Memory { address: 4, storage: DataMode::U8, signed: false, factor: 1., offset: 0., formula: None };
    m.y_axis.source = AxisSource::Fixed { values: vec![0., 0.] };
    let mut image = Image::new(vec![10, 20, 100, 120, 0, 10]);
    m.validate(6).unwrap();
    let plan = resample(&m, &image, Some(&[0., 5.]), None).unwrap();
    let proposal = plan.proposal(&m, &image).unwrap();
    let mut history = History::default();
    history.apply(&mut image, proposal);
    assert_eq!(image.data(), &[10, 15, 100, 110, 0, 5]);
    history.undo(&mut image).unwrap();
    assert_eq!(image.data(), &[10, 20, 100, 120, 0, 10]);
}

#[test]
fn y_only_resampling_preserves_columns_with_repeated_labels_on_a_falling_axis() {
    let mut m = MapDef::new("Columns", "e", 0, 2, 2, DataMode::U8);
    m.x_axis.source = AxisSource::Fixed { values: vec![1., 1.] };
    m.y_axis.source = AxisSource::Memory { address: 4, storage: DataMode::U16HiLo, signed: false, factor: 1., offset: 0., formula: None };
    let mut image = Image::new(vec![10, 100, 20, 120, 0, 10, 0, 0]);
    let plan = resample(&m, &image, None, Some(&[10., 5.])).unwrap();
    assert_eq!(plan.changed_axis_offsets(), vec![7]);
    let proposal = plan.proposal(&m, &image).unwrap();
    History::default().apply(&mut image, proposal);
    assert_eq!(image.data(), &[10, 100, 15, 110, 0, 10, 0, 5]);
}

#[test]
fn fine_steps_follow_the_shown_sign_and_preserve_adjacent_bits() {
    let mut m = MapDef::new("Field", "e", 0, 1, 1, DataMode::U8);
    m.signed = true;
    m.bits = Some(BitField { offset: 0, width: 4 });
    m.step = Some(0.1);
    // A signed four-bit field stores -8 to 7. A negative factor reverses the keys.
    for (factor, raw, delta, expected) in [
        (1., 0xA7, 1, 0xA7),
        (1., 0xA7, -1, 0xA6),
        (-1., 0xA7, 1, 0xA6),
        (-1., 0xA7, -1, 0xA7),
        (-1., 0xA8, 1, 0xA8),
        (-1., 0xA8, -1, 0xA9),
    ] {
        m.factor = factor;
        let mut image = Image::new(vec![raw]);
        let p = m.propose(&image, [(0, 0)], &Op::Step(delta)).unwrap();
        assert_eq!(p.clamped, usize::from(raw == expected));
        History::default().apply(&mut image, p);
        assert_eq!(image.data(), &[expected]);
    }
}

#[test]
fn a_reciprocal_pole_is_refused_by_direct_entry_paste_and_batch() {
    let mut m = MapDef::new("Reciprocal", "e", 0, 1, 1, DataMode::U8);
    m.factor = 100.;
    m.reciprocal = true;
    let image = Image::new(vec![1]);
    for value in [0., 200., 250.] {
        assert!(m.try_raw_for(value).is_err());
        assert!(m.propose_values(&image, &[(0, value)], "paste").is_err());
        assert!(batch::Preview::edit(&m, &image, &Op::Set(value)).is_err());
    }
    assert_eq!(m.try_raw_for(100.).unwrap(), (1, false));
}

#[test]
fn only_structurally_supported_formulas_can_be_replaced_by_scaling() {
    for expression in ["abs(x)", "min(x,100)", "max(x,0)", "x/x", "x + 0/(x-1)", "x + x^2 * 1e-16"] {
        assert!(scaling_from_formula(expression).is_err(), "{expression}");
    }
    let small = scaling_from_formula("-x * 1e-12 + 2").unwrap();
    assert_eq!((small.factor, small.offset), (-1e-12, 2.));
}

#[test]
fn saved_percentage_display_for_unsigned_counts_is_display_only() {
    let mut map = MapDef::new("Counts", "e", 0, 2, 1, DataMode::U16LoHi);
    let image = Image::new(vec![100, 0, 150, 0]);
    let mut text = String::new();
    for label in ["-", ""] {
        map.unit = label.into();
        map.initial_show = Show::Current;
        assert!(map.check_percentage_display().is_err());
        map.initial_show = Show::Percent;
        assert!(map.check_percentage_display().is_ok());
        assert!(map.check_percentage().is_err());
        assert!(map.propose(&image, [(0, 0)], &Op::Percent(10.)).is_err());
        for (raw, original, shown, label) in [
            (100, 100, Some(0.), "0%"),
            (150, 100, Some(50.), "+50.0%"),
            (75, 100, Some(-25.), "-25.0%"),
            (0, 0, Some(0.), "0%"),
            (1, 0, None, "new"),
        ] {
            map.format_cell(map.initial_show, raw, original, &mut text);
            assert_eq!(text, label);
            assert_eq!(map.shown(map.initial_show, raw, original), shown);
        }
        assert_eq!(map.value_of(150), 150.);
    }
    for invalid in [
        MapDef { signed: true, ..map.clone() },
        MapDef { storage: DataMode::F32LoHi, ..map.clone() },
        MapDef { offset: 1., ..map.clone() },
        MapDef { pre_offset: 1., ..map.clone() },
        MapDef { reciprocal: true, ..map.clone() },
        MapDef { formula: Some(Formula::new("x * x", None)), ..map.clone() },
        MapDef { unit: "°C".into(), ..map.clone() },
        MapDef { value_texts: vec![ValueText { stored: 0, text: "Off".into() }], ..map.clone() },
        MapDef { value_table: Some("states".into()), ..map.clone() },
    ] {
        assert!(invalid.check_percentage_display().is_err());
        assert_eq!(invalid.shown(Show::Percent, 150, 100), None);
        invalid.format_cell(Show::Percent, 150, 100, &mut text);
        assert_eq!(text, "–");
    }
}

#[test]
fn percent_edits_and_display_share_the_transfer_rule() {
    let mut m = MapDef::new("Scale", "e", 0, 2, 1, DataMode::U8);
    let image = Image::new(vec![100, 150]);
    let cells = [(0, 0), (0, 1)];
    let fill = || selection_fill::Fill::Weighted { adjustments: [50.; 4], percent: true, from_original: false };
    for (unit, offset) in [("°C", 0.), ("°F", 32.), ("deg", 0.), ("", 0.)] {
        m.unit = unit.into();
        m.offset = offset;
        assert!(m.propose(&image, cells, &Op::Percent(50.)).unwrap_err().contains("ratio scale"));
        assert!(selection_fill::preview(&m, &image, corners(cells[0], cells[1]), fill()).is_err());
        assert_eq!(m.shown(Show::Percent, 150, 100), None);
        let mut text = String::new();
        m.format_cell(Show::Percent, 150, 100, &mut text);
        assert_eq!(text, "–");
    }
    for (unit, factor) in [("kPa", 1.), ("bar", 0.01)] {
        m.unit = unit.into();
        m.factor = factor;
        let p = m.propose(&image, cells, &Op::Percent(50.)).unwrap();
        assert_eq!(p.patches[0].after[0], 150);
        assert_eq!(m.shown(Show::Percent, 150, 100), Some(50.));
        let f = selection_fill::preview(&m, &image, corners(cells[0], cells[1]), fill()).unwrap();
        assert_eq!(p.patches, f.proposal.patches);
    }
}

#[test]
fn shifting_rejects_new_violations_and_keeps_packed_neighbours() {
    let mut m = MapDef::new("Shift", "e", 0, 3, 1, DataMode::U8);
    m.bounds.max = Some(10.);
    m.bits = Some(BitField { offset: 0, width: 4 });
    let mut image = Image::new(vec![0xaf, 0xb5, 0xc7]);
    for (by, wrap) in [(1, false), (-1, true), (i64::MIN, true)] {
        assert!(m.propose(&image, [(0, 0), (0, 1), (0, 2)], &Op::Shift { by, wrap }).unwrap_err().contains("bounds"));
    }
    let p = m.propose(&image, [(0, 1), (0, 2)], &Op::Shift { by: -1, wrap: false }).unwrap();
    let mut history = History::default();
    history.apply(&mut image, p);
    assert_eq!(image.data(), &[0xaf, 0xb7, 0xc7]);
    history.undo(&mut image).unwrap();
    assert_eq!(image.data(), &[0xaf, 0xb5, 0xc7]);
}

#[test]
fn numeric_zero_preserves_the_sign_bit_while_raw_entry_can_change_it() {
    for (storage, bytes) in [(DataMode::F32HiLo, [128, 0, 0, 0]), (DataMode::F32LoHi, [0, 0, 0, 128])] {
        let map = MapDef::new("zero", "e", 0, 1, 1, storage);
        let image = Image::new(bytes.to_vec());
        for op in [Op::Set(0.), Op::Add(0.)] {
            assert!(map.propose(&image, [(0, 0)], &op).unwrap().is_empty());
        }
        assert!(map.propose_values(&image, &[(0, 0.)], "point").unwrap().is_empty());
        assert!(!map.propose(&image, [(0, 0)], &Op::SetRaw(0)).unwrap().is_empty());
    }
}
