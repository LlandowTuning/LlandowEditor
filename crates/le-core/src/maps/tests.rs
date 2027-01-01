use super::*;

#[test]
fn layout_offsets_and_ranges() {
    let mut m = MapDef::new("Torque", "e", 0x100, 4, 3, DataMode::U16HiLo);
    assert_eq!(m.extent(), 0x100..0x118);
    assert_eq!(m.cell_offset(1, 2), 0x100 + (4 + 2) * 2);
    assert_eq!(m.ranges([(0, 0), (0, 1), (1, 0)]), vec![0x100..0x104, 0x108..0x10A]);
    m.column_major = true;
    assert_eq!(m.cell_offset(1, 2), 0x100 + (2 * 3 + 1) * 2);
    assert_eq!(m.ranges([(0, 0), (1, 0), (2, 0)]), vec![0x100..0x106], "a column is contiguous when stored by columns");
    assert_eq!(m.shape(), Shape::Table);
    assert_eq!(m.size_text(), "4×3");
}

#[test]
fn axes_read_from_memory_with_conversion() {
    let mut bytes = vec![0u8; 64];
    bytes[0x10..0x16].copy_from_slice(&[0x03, 0xE8, 0x07, 0xD0, 0x0B, 0xB8]); // 1000, 2000, 3000
    let image = Image::new(bytes);
    let axis = Axis {
        source: AxisSource::Memory { address: 0x10, storage: DataMode::U16HiLo, signed: false, factor: 0.5, offset: 0.0, formula: None },
        ..Axis::default()
    };
    assert_eq!(axis.values(3, &image), vec![500.0, 1000.0, 1500.0]);
    assert!(axis.values(40, &image)[39].is_nan(), "past the end reads as NaN");
    assert_eq!(axis.extent(3), Some(0x10..0x16));
    assert_eq!(Axis { source: AxisSource::Fixed { values: vec![1.25, 2.0] }, ..Axis::default() }.digits(), 2);
}

#[test]
fn validation_and_overlap() {
    let a = MapDef::new("A", "e", 0x100, 8, 8, DataMode::U8);
    assert!(a.validate(0x140).is_ok());
    assert!(a.validate(0x13F).unwrap_err().contains("past the end"));
    let mut b = MapDef::new("B", "e", 0x13F, 2, 1, DataMode::U8);
    assert_eq!(overlap(&a, &b), Some(0x13F..0x140));
    b.address = 0x140;
    assert_eq!(overlap(&a, &b), None);
    b.y_axis.source = AxisSource::Memory { address: 0x120, storage: DataMode::U8, signed: false, factor: 1.0, offset: 0.0, formula: None };
    assert_eq!(overlap(&a, &b), Some(0x120..0x121), "axes count");
    let mut bad = a.clone();
    bad.factor = 0.0;
    assert!(bad.validate(0x1000).is_err());
    assert_eq!(layout_from(48, 3), GridSize::new(16, 3));
    assert_eq!(layout_from(10, 3), GridSize::new(10, 1));
}

fn ramp_map() -> (MapDef, Image) {
    // 5 × 3, 8-bit, factor 0.5; X axis 0, 10, 30, 60, 100 (uneven).
    let mut m = MapDef::new("t", "e", 0, 5, 3, DataMode::U8);
    m.factor = 0.5;
    m.x_axis.source = AxisSource::Fixed { values: vec![0.0, 10.0, 30.0, 60.0, 100.0] };
    let bytes: Vec<u8> = (0..15).map(|i| (i * 7) as u8).collect();
    (m, Image::new(bytes))
}

#[test]
fn interpolation_follows_the_axis_and_keeps_the_ends() {
    let (m, image) = ramp_map();
    // Row 1 is stored 35, 42, 49, 56, 63: shown 17.5 … 31.5.
    let out = interpolate(&m, &image, corners((1, 0), (1, 4)), Along::Rows).unwrap();
    let got: Vec<(usize, f64)> = out.iter().map(|&(o, v)| (o, (v * 1000.0).round() / 1000.0)).collect();
    // Positions 10, 30, 60 of 0..100 between 17.5 and 31.5.
    assert_eq!(got, vec![(6, 18.9), (7, 21.7), (8, 25.9)]);
    assert!(interpolate(&m, &image, corners((0, 0), (2, 1)), Along::Rows).is_err(), "two cells across is not enough");
    let down = interpolate(&m, &image, corners((0, 2), (2, 2)), Along::Columns).unwrap();
    assert_eq!(down.len(), 1, "one cell between the ends of a 3-row column");
    // Through the edit path: rounded to the stored step and only changed cells written.
    let p = crate::edit::propose_values(&image, &m.view(Show::Current), &out, "interpolate").unwrap();
    assert_eq!(p.patches.len(), 1);
    assert_eq!(p.patches[0].offset, 6);
    assert_eq!(p.patches[0].after, vec![38, 43, 52], "18.9→37.8→38, 21.7→43.4→43, 25.9→51.8→52");
}

#[test]
fn interpolation_in_both_directions_keeps_only_the_four_corners_fixed() {
    let mut m = MapDef::new("t", "e", 0, 5, 4, DataMode::U8);
    m.rows_reversed = true;
    m.x_axis.source = AxisSource::Fixed { values: vec![0.0, 5.0, 6.0, 9.0, 20.0] };
    m.y_axis.source = AxisSource::Fixed { values: vec![20.0, 18.0, 12.0, 10.0] };
    let at = |r, c| m.cell_offset(r, c);
    let mut bytes = vec![201; 20];
    for (r, c, v) in [(1, 1, 0), (1, 3, 40), (3, 1, 80), (3, 3, 160)] {
        bytes[at(r, c)] = v;
    }
    let image = Image::new(bytes);
    // Select backwards. The centre lies 1/4 of the way across and 3/4 down.
    let cells = interpolate_both(&m, &image, corners((3, 3), (1, 1))).unwrap();
    assert_eq!(cells, [(at(1, 2), 10.0), (at(2, 1), 60.0), (at(2, 2), 77.5), (at(2, 3), 130.0), (at(3, 2), 100.0)]);
    assert!(interpolate_both(&m, &image, corners((0, 0), (1, 2))).is_err());
    assert!(interpolate_both(&m, &image, corners((0, 0), (2, 1))).is_err());
    assert!(interpolate_both(&m, &image, corners((1, 1), (4, 3))).is_err());
    assert!(interpolate_both(&m, &Image::new(vec![0; 10]), corners((1, 1), (3, 3))).is_err());
}

#[test]
fn smoothing_flattens_a_spike_and_leaves_the_rest() {
    let mut m = MapDef::new("t", "e", 0, 3, 3, DataMode::U8);
    m.factor = 1.0;
    let mut bytes = vec![10u8; 9];
    bytes[4] = 100;
    let image = Image::new(bytes);
    let out = smooth(&m, &image, corners((1, 1), (1, 1)));
    assert_eq!(out, vec![(4, (10.0 * 12.0 + 100.0 * 4.0) / 16.0)]);
}

#[test]
fn copy_and_paste_as_text() {
    let (m, image) = ramp_map();
    let text = to_text(&m, &image, corners((0, 0), (1, 2)), false);
    assert_eq!(text, "0.0\t3.5\t7.0\n17.5\t21.0\t24.5\n");
    let with = to_text(&m, &image, corners((0, 3), (0, 4)), true);
    assert_eq!(with, "\t60\t100\n0\t10.5\t14.0\n");
    let table = parse_table(&text).unwrap();
    assert_eq!(table, vec![vec![0.0, 3.5, 7.0], vec![17.5, 21.0, 24.5]]);
    assert_eq!(parse_table("1,5;2,5\n3;4").unwrap(), vec![vec![1.5, 2.5], vec![3.0, 4.0]], "semicolons and decimal commas");
    assert!(parse_table("1 2\n3").unwrap_err().contains("row 2"));
    // Onto a block the same size, or from one cell if it fits.
    assert_eq!(paste_cells(&m, corners((1, 1), (2, 3)), &table).unwrap().len(), 6);
    assert!(paste_cells(&m, corners((0, 0), (0, 1)), &table).unwrap_err().contains("3 × 2"));
    assert_eq!(paste_cells(&m, corners((1, 2), (1, 2)), &table).unwrap()[0].0, m.cell_offset(1, 2));
    assert!(paste_cells(&m, corners((2, 3), (2, 3)), &table).unwrap_err().contains("past the map's edge"));
}

#[test]
fn two_point_scaling() {
    assert_eq!(two_point(0.0, -40.0, 200.0, 60.0).unwrap(), (0.5, -40.0));
    assert!(two_point(5.0, 1.0, 5.0, 2.0).is_err());
    assert!(two_point(1.0, 3.0, 2.0, 3.0).is_err());
}

#[test]
fn a_pack_round_trips_through_json() {
    let mut p = Pack::new("My maps", Origin::User);
    let mut m = MapDef::new("Boost target", "e1", 0x4_0000, 16, 12, DataMode::U16LoHi);
    m.factor = 0.001;
    m.unit = "bar".into();
    m.x_axis = Axis {
        name: "rpm".into(),
        unit: "1/min".into(),
        source: AxisSource::Memory {
            address: 0x3_FFE0,
            storage: DataMode::U16LoHi,
            signed: false,
            factor: 1.0,
            offset: 0.0,
            formula: None,
        },
        precision: None,
        ..Axis::default()
    };
    m.y_axis.source = AxisSource::Fixed { values: vec![0.0, 10.5, 20.0] };
    p.maps.push(m);
    let text = serde_json::to_string_pretty(&p).unwrap();
    assert!(text.contains("\"storage\": \"u16LoHi\"") && text.contains("\"kind\": \"memory\""), "{text}");
    let back: Pack = serde_json::from_str(&text).unwrap();
    assert_eq!(back, p);
    assert!(back.validate().is_ok());
}

#[test]
fn a_side_may_be_longer_than_256() {
    let image = Image::new(vec![0u8; 4096]);
    let curve = MapDef::new("c", "e", 0, 512, 1, DataMode::U16LoHi);
    assert!(curve.validate(image.len()).is_ok());
    let table = MapDef::new("t", "e", 0, 300, 2, DataMode::U8);
    assert!(table.validate(image.len()).is_ok());
    // The total is still limited.
    let huge = MapDef::new("h", "e", 0, 70_000, 1, DataMode::U8);
    assert!(huge.validate(1 << 20).is_err());
    // A long selection is offered as one curve.
    assert_eq!(layout_from(600, 1), GridSize::new(600, 1));
}

#[test]
fn limit_leaves_cells_that_hold_no_number() {
    let mut bytes = vec![0u8; 8];
    DataMode::F32LoHi.encode(u32::MAX, &mut bytes[..4]); // erased flash reads as NaN
    DataMode::F32LoHi.encode((-5.0f32).to_bits(), &mut bytes[4..]);
    let image = Image::new(bytes);
    let m = MapDef::new("t", "e", 0, 2, 1, DataMode::F32LoHi);
    for (min, max, expected) in [(Some(0.0), None, 0.0f32), (None, Some(-10.0), -10.0)] {
        let p = m.propose(&image, [(0, 0), (0, 1)], &crate::edit::Op::Limit { min, max }).unwrap();
        assert_eq!((p.cells, p.clamped, p.patches.len()), (1, 0, 1));
        assert_eq!((p.patches[0].offset, p.patches[0].after.clone()), (4, expected.to_le_bytes().to_vec()));
    }
}
