use super::*;
use crate::edit::{History, Op};
use crate::view::Show;

fn all(m: &MapDef) -> Vec<(usize, usize)> {
    (0..m.rows as usize).flat_map(|r| (0..m.columns as usize).map(move |c| (r, c))).collect()
}

fn apply(image: &mut Image, p: crate::edit::Proposal) {
    History::default().apply(image, p);
}

#[test]
fn a_leading_offset_comes_before_the_factor_both_ways() {
    let mut image = Image::new(vec![10, 20, 0, 0]);
    let mut m = MapDef::new("lead", "e", 0, 2, 1, DataMode::U8);
    m.factor = 0.5;
    m.offset = 1.0;
    m.pre_offset = -4.0;
    // (10 − 4) × 0.5 + 1 = 4
    assert_eq!(m.value_at(&image, 0, 0), Some(4.0));
    assert_eq!(m.view(Show::Current).value(10), 4.0, "the view folds it into its offset");
    // (20 − 4) × 0.5 + 1 = 9
    assert_eq!(m.raw_for(9.0), (20, false));
    let p = m.propose(&image, [(0, 1)], &Op::Set(9.0)).unwrap();
    apply(&mut image, p);
    assert_eq!(image.data()[1], 20);
    assert_eq!(m.formula_text(), "(x − 4) × 0.5 + 1");
}

#[test]
fn a_reciprocal_is_read_and_written_and_shown() {
    // rpm = 6 000 000 / period
    let mut image = Image::new(vec![0x0B, 0xB8, 0x00, 0x00, 0x00, 0x00]); // 3000, then 0
    let mut m = MapDef::new("rpm", "e", 0, 3, 1, DataMode::U16HiLo);
    m.factor = 6_000_000.0;
    m.reciprocal = true;
    m.precision = Some(0);
    assert_eq!(m.value_at(&image, 0, 0), Some(2000.0));
    assert_eq!(m.value_at(&image, 0, 1), None, "6e6 / 0 is no number");
    let mut s = String::new();
    m.format_cell(Show::Current, 3000, 3000, &mut s);
    assert_eq!(s, "2000");
    // Writing 4000 rpm stores 1500.
    let p = m.propose_values(&image, &[(2, 4000.0)], "set").unwrap();
    apply(&mut image, p);
    assert_eq!(&image.data()[2..4], &[0x05, 0xDC]);
    assert_eq!(m.value_at(&image, 0, 1), Some(4000.0));
    // Add works in shown values: 2000 + 400 = 2400 → 2500 stored.
    let p = m.propose(&image, [(0, 0)], &Op::Add(400.0)).unwrap();
    apply(&mut image, p);
    assert_eq!(&image.data()[0..2], &[0x09, 0xC4]);
    m.format_cell(Show::Difference, 2500, 3000, &mut s);
    assert_eq!(s, "+400");
    assert_eq!(m.formula_text(), "6000000 / x");
}

#[test]
fn a_formula_of_x_becomes_factor_and_offsets() {
    assert_eq!(eval_formula("(x + 2) * 3 - 1", 4.0), Ok(17.0));
    assert_eq!(eval_formula("2^3 + -x", 1.0), Ok(7.0));
    assert!(eval_formula("x +", 1.0).is_err() && eval_formula("sin(x)", 1.0).is_err());
    let s = scaling_from_formula("x * 0.75 - 48").unwrap();
    assert_eq!((s.factor, s.offset, s.reciprocal), (0.75, -48.0, false), "fitted numbers are tidied");
    let s = scaling_from_formula("(x+10)/4").unwrap();
    assert!((s.factor - 0.25).abs() < 1e-12 && (s.offset - 2.5).abs() < 1e-9);
    let s = scaling_from_formula("60000000 / (x + 3) + 1").unwrap();
    assert!(s.reciprocal);
    assert!((s.factor - 6e7).abs() < 1e-3 && s.pre_offset == 3.0 && (s.offset - 1.0).abs() < 1e-6, "{s:?}");
    assert!(scaling_from_formula("x*x").unwrap_err().contains("straight line"));
    assert!(scaling_from_formula("5").unwrap_err().contains("depend"));
}

#[test]
fn named_numbers_show_as_text_and_type_back() {
    let image = Image::new(vec![0, 1, 2]);
    let mut m = MapDef::new("switch", "e", 0, 3, 1, DataMode::U8);
    m.value_texts = parse_value_texts("0 = Off\n1: On\n").unwrap();
    assert_eq!(m.format_value(0), "Off");
    assert_eq!(m.format_value(2), "2", "an unnamed number shows as a number");
    let mut s = String::new();
    m.format_cell(Show::Original, 0, 1, &mut s);
    assert_eq!(s, "On");
    m.format_cell(Show::Difference, 1, 0, &mut s);
    assert_eq!(s, "+1", "differences stay numbers");
    assert_eq!(m.raw_for_text("on"), Some(1));
    assert_eq!(m.raw_for_text("auto"), None);
    assert!(m.cell_chars(Show::Current) >= 3);
    assert!(parse_value_texts("0 = a\n0 = b").is_err() && parse_value_texts("x = a").is_err() && parse_value_texts("1 =").is_err());
    assert_eq!(value_texts_text(&m.value_texts), "0 = Off\n1 = On");
    let p = m.propose(&image, [(0, 2)], &Op::SetRaw(1)).unwrap();
    assert_eq!(p.patches[0].after, vec![1]);
}

#[test]
fn bounds_refuse_a_change_past_them_and_allow_restore() {
    let mut image = Image::new(vec![10, 50, 90]);
    let mut m = MapDef::new("limited", "e", 0, 3, 1, DataMode::U8);
    m.bounds = Bounds { min: Some(5.0), max: Some(95.0) };
    m.unit = "%".into();
    let e = m.propose(&image, all(&m), &Op::Add(10.0)).unwrap_err();
    assert!(e.contains("1 cell would go past") && e.contains("5 to 95 %"), "{e}");
    assert!(m.propose_values(&image, &[(0, 2.0)], "paste").is_err());
    assert!(m.propose(&image, [(0, 2)], &Op::Step(6)).is_err());
    // Inside them is fine, and a cell already outside that does not change is not counted.
    let p = m.propose(&image, [(0, 0), (0, 1)], &Op::Add(5.0)).unwrap();
    apply(&mut image, p);
    assert_eq!(image.data(), &[15, 55, 90]);
    image.write(2, &[99]);
    assert!(m.propose(&image, [(0, 0)], &Op::Set(20.0)).is_ok());
    // Restoring the original is always allowed, and the bounds are clamped to.
    let p = m.propose(&image, all(&m), &Op::Original).unwrap();
    assert_eq!(p.cells, 3);
    assert_eq!(m.bounds.clamp(120.0), 95.0);
    m.bounds.min = Some(100.0);
    assert!(m.validate(3).unwrap_err().contains("lowest bound"));
}

#[test]
fn round_limit_and_restore_on_a_map() {
    let mut image = Image::new(vec![12, 37, 81, 4]);
    let mut m = MapDef::new("ops", "e", 0, 2, 2, DataMode::U8);
    m.factor = 0.1;
    let p = m.propose(&image, all(&m), &Op::Round(0)).unwrap();
    apply(&mut image, p);
    assert_eq!(image.data(), &[10, 40, 80, 0]);
    let p = m.propose(&image, all(&m), &Op::Limit { min: Some(2.0), max: Some(6.0) }).unwrap();
    apply(&mut image, p);
    assert_eq!(image.data(), &[20, 40, 60, 20]);
    assert!(m.propose(&image, all(&m), &Op::Limit { min: Some(6.0), max: Some(2.0) }).is_err());
    let p = m.propose(&image, [(0, 0), (0, 1)], &Op::Original).unwrap();
    apply(&mut image, p);
    assert_eq!(image.data(), &[12, 37, 60, 20], "only the selection is restored");
    let p = m.propose(&image, all(&m), &Op::Original).unwrap();
    apply(&mut image, p);
    assert_eq!(image.data(), &[12, 37, 81, 4]);
}

#[test]
fn transpose_and_mirror_change_which_bytes_a_cell_is() {
    // Stored 3 × 2, row after row: 1 2 3 / 4 5 6.
    let mut image = Image::new(vec![1, 2, 3, 4, 5, 6, 0xEE]);
    let mut m = MapDef::new("t", "e", 0, 2, 3, DataMode::U8);
    m.transpose = true;
    let read = |m: &MapDef, image: &Image| -> Vec<f64> { all(m).into_iter().map(|(r, c)| m.value_at(image, r, c).unwrap()).collect() };
    // Shown 2 columns × 3 rows: 1 4 / 2 5 / 3 6.
    assert_eq!(read(&m, &image), vec![1.0, 4.0, 2.0, 5.0, 3.0, 6.0]);
    assert_eq!(m.extent(), 0..6);
    assert_eq!(m.cell_ranges(), vec![0..6]);
    m.mirror_x = true;
    assert_eq!(read(&m, &image), vec![4.0, 1.0, 5.0, 2.0, 6.0, 3.0]);
    m.mirror_y = true;
    assert_eq!(read(&m, &image), vec![6.0, 3.0, 5.0, 2.0, 4.0, 1.0]);
    // Writing the shown top-left writes the last stored byte.
    let p = m.propose(&image, [(0, 0)], &Op::Set(60.0)).unwrap();
    apply(&mut image, p);
    assert_eq!(image.data(), &[1, 2, 3, 4, 5, 60, 0xEE]);
    assert_eq!(m.extent(), 0..6, "the extent does not move with the mirror");
    // A mirrored axis read from memory reads backwards with its cells.
    let mut c = MapDef::new("c", "e", 4, 3, 1, DataMode::U8);
    c.x_axis.source = AxisSource::Memory { address: 0, storage: DataMode::U8, signed: false, factor: 1.0, offset: 0.0, formula: None };
    c.mirror_x = true;
    assert_eq!(c.axis_values(AxisDir::X, &image), vec![3.0, 2.0, 1.0]);
    assert_eq!(c.axis_offset(AxisDir::X, 0), Some(2));
    assert_eq!(c.value_at(&image, 0, 0), Some(0xEE as f64));
    // An axis inside the rows cannot be reorganised.
    let mut d = MapDef::new("d", "e", 1, 2, 2, DataMode::U8);
    d.row_stride = 1;
    d.y_axis.source = AxisSource::EmbeddedInRow { storage: DataMode::U8, signed: false, factor: 1.0, offset: 0.0, formula: None };
    assert!(d.validate(7).is_ok());
    d.mirror_y = true;
    assert!(d.validate(7).is_err());
}

#[test]
fn the_new_fields_round_trip_through_the_pack_json_and_old_packs_load() {
    let mut p = Pack::new("p", Origin::User);
    let mut m = MapDef::new("all", "e", 0x10, 4, 2, DataMode::U16LoHi);
    m.pre_offset = -3.0;
    m.reciprocal = true;
    m.bounds = Bounds { min: Some(-1.5), max: None };
    m.value_texts = vec![ValueText { stored: -1, text: "unused".into() }];
    m.transpose = true;
    m.mirror_x = true;
    m.mirror_y = true;
    p.maps.push(m);
    p.maps.push(MapDef::new("plain", "e", 0x40, 2, 1, DataMode::U8));
    let text = serde_json::to_string_pretty(&p).unwrap();
    for key in ["preOffset", "reciprocal", "bounds", "valueTexts", "transpose", "mirrorX", "mirrorY"] {
        assert!(text.contains(key), "{key} saved");
    }
    let back: Pack = serde_json::from_str(&text).unwrap();
    assert_eq!(back, p);
    // A plain map writes none of them, so older packs are unchanged.
    let plain = serde_json::to_string(&p.maps[1]).unwrap();
    assert!(!plain.contains("bounds") && !plain.contains("transpose") && !plain.contains("preOffset"), "{plain}");
    let old: MapDef =
        serde_json::from_str(r#"{"mapId":"a","name":"n","elementId":"e","address":16,"columns":2,"rows":1,"storage":"u8","factor":1.0}"#)
            .unwrap();
    assert!(old.bounds.is_none() && !old.reciprocal && old.pre_offset == 0.0 && !old.transpose);
}

#[test]
fn copy_to_the_next_address_repeats_the_layout() {
    let mut m = MapDef::new("Trim cyl 1", "e", 0x100, 4, 3, DataMode::U16HiLo);
    m.symbol = "KFTRIM1".into();
    m.row_stride = 2;
    m.factor = 0.1;
    let n = m.next_copy();
    assert_ne!(n.map_id, m.map_id);
    assert_eq!(n.address, 0x100 + 3 * (4 * 2 + 2));
    assert_eq!((n.name.as_str(), n.symbol.as_str(), n.factor, n.columns, n.rows), ("Trim cyl 2", "KFTRIM2", 0.1, 4, 3));
    assert!(overlap(&m, &n).is_none());
    assert_eq!(next_name("KF09"), "KF10");
    let a = MapDef::new("Map at 1F0", "e", 0x1F0, 8, 1, DataMode::U8);
    assert_eq!(a.next_copy().name, "Map at 1F8", "named after its address: the new address");
    assert_eq!(next_name("Boost"), "Boost 2");
    m.column_major = true;
    assert_eq!(m.next_address(), 0x100 + 4 * (3 * 2 + 2));
}

#[test]
fn resampling_is_linear_along_a_curve_and_bilinear_over_a_table() {
    // Breakpoints 0 10 20 at 0..3, values 0 100 400 at 3..6.
    let mut image = Image::new(vec![0, 10, 20, 0, 100, 200, 0]);
    let mut c = MapDef::new("curve", "e", 3, 3, 1, DataMode::U8);
    c.factor = 2.0;
    c.x_axis.source = AxisSource::Memory { address: 0, storage: DataMode::U8, signed: false, factor: 1.0, offset: 0.0, formula: None };
    let r = resample(&c, &image, Some(&[0.0, 5.0, 25.0]), None).unwrap();
    assert_eq!(r.method, "linear");
    assert_eq!(r.values, vec![vec![0.0, 100.0, 400.0]], "5 is half way to 200; 25 holds the end");
    assert_eq!(r.held, 1);
    let p = r.proposal(&c, &image).unwrap();
    apply(&mut image, p);
    assert_eq!(image.data(), &[0, 5, 25, 0, 50, 200, 0], "breakpoints and values in one step");
    // Errors: wrong count, an axis not in the file, breakpoints that turn back.
    assert!(resample(&c, &image, Some(&[0.0, 1.0]), None).unwrap_err().contains("3 breakpoints"));
    assert!(resample(&c, &image, Some(&[0.0, 9.0, 3.0]), None).unwrap_err().contains("rise or fall"));
    assert!(resample(&c, &image, None, Some(&[1.0])).unwrap_err().contains("not stored in the file"));
    assert!(resample(&c, &image, Some(&[0.0, 1.0, 300.0]), None).unwrap_err().contains("does not fit"));

    // A 2 × 2 table over x 0,10 and y 0,10 with corners 0 10 / 20 30.
    let old = [0.0, 10.0];
    let (g, held) = resample_grid(&old, &old, &[vec![0.0, 10.0], vec![20.0, 30.0]], &[5.0, 10.0], &[5.0, 0.0]);
    assert_eq!(g, vec![vec![15.0, 20.0], vec![5.0, 10.0]]);
    assert_eq!(held, 0);
    // Falling breakpoints work the same.
    let (g, _) = resample_grid(&[10.0, 0.0], &[0.0], &[vec![10.0, 0.0]], &[2.5], &[0.0]);
    assert_eq!(g, vec![vec![2.5]]);
    // A whole table, both axes in the file.
    let mut bytes = vec![0u8, 10, 0, 10, 0, 10, 20, 30];
    bytes.push(0);
    let image = Image::new(bytes);
    let mut t = MapDef::new("t", "e", 4, 2, 2, DataMode::U8);
    t.x_axis.source = AxisSource::Memory { address: 0, storage: DataMode::U8, signed: false, factor: 1.0, offset: 0.0, formula: None };
    t.y_axis.source = AxisSource::Memory { address: 2, storage: DataMode::U8, signed: false, factor: 1.0, offset: 0.0, formula: None };
    let r = resample(&t, &image, Some(&[0.0, 5.0]), Some(&[5.0, 10.0])).unwrap();
    assert_eq!(r.method, "bilinear");
    assert_eq!(r.values, vec![vec![10.0, 15.0], vec![20.0, 25.0]]);
}

#[test]
fn marked_original_and_comparison_reference_restore_independently() {
    let mut image = Image::with_baseline(vec![80], vec![84]).unwrap();
    let map = MapDef::new("restore", "e", 0, 1, 1, DataMode::U8);
    let hex = |image: &Image, op: Op| crate::edit::propose(image, &[0..1], &map.view(Show::Current), &op, crate::edit::Source::Current);
    assert!(hex(&image, Op::Reference).is_err());
    assert!(image.replace_baseline(vec![90]));
    assert_eq!(image.read_original(0, DataMode::U8), Some(80));
    assert_eq!(image.read_baseline(0, DataMode::U8), Some(90));
    for (op, expected) in [(Op::Original, 80), (Op::Reference, 90)] {
        let p = hex(&image, op.clone()).unwrap();
        assert_eq!(p.patches[0].after, [expected]);
        assert_eq!(map.propose(&image, all(&map), &op).unwrap().patches[0].after, [expected]);
    }
    let from_original =
        crate::edit::propose(&image, &[0..1], &map.view(Show::Current), &Op::Add(2.), crate::edit::Source::Original).unwrap();
    assert_eq!(from_original.patches[0].after, [82]);
    assert!(image.set_sources(&[79], vec![84], false));
    assert!(map.propose(&image, all(&map), &Op::Reference).is_err());
    assert!(hex(&image, Op::Reference).is_err());
    assert_eq!(hex(&image, Op::Original).unwrap().patches[0].after, [79]);
    assert_eq!(map.propose(&image, all(&map), &Op::Original).unwrap().patches[0].after, [79]);
    assert_eq!(image.data(), &[84]);
}

#[test]
fn reciprocal_three_point_fit_round_trips_and_rejects_singular_examples() {
    let s = reciprocal_from_points([(2., 30.), (8., 15.), (0., 55.)]).unwrap();
    assert_eq!((s.factor, s.pre_offset, s.offset, s.reciprocal), (100., 2., 5., true));
    let mut map = MapDef::new("Fit", "e", 0, 1, 1, DataMode::U8);
    (map.factor, map.pre_offset, map.offset, map.reciprocal) = (s.factor, s.pre_offset, s.offset, s.reciprocal);
    assert_eq!(map.value_of(18), 10.);
    assert_eq!(map.try_raw_for(10.).unwrap(), (18, false));
    for bad in [
        [(0., 55.), (0., 30.), (8., 15.)],
        [(0., 55.), (2., 55.), (8., 15.)],
        [(0., 55.), (2., 30.), (8., 60.)],
        [(0., 55.), (2., 45.), (8., 15.)],
        [(0., 55.), (2., f64::INFINITY), (8., 15.)],
    ] {
        assert!(reciprocal_from_points(bad).is_err());
    }
}
