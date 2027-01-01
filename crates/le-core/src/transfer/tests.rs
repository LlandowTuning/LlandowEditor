use super::*;
use crate::DataMode;
use crate::edit::History;
use crate::maps::{self, Axis, BitField};

fn sides<'a>(d_o: &'a Image, d_n: &'a Image, r_o: &'a Image, r_c: &'a Image) -> Sides<'a> {
    Sides { donor_original: d_o, donor_edited: d_n, recipient_original: r_o, recipient_current: r_c }
}

/// An image with a map's cells set to these values.
fn with_values(len: usize, map: &MapDef, values: &[f64]) -> Image {
    let mut img = Image::new(vec![0; len]);
    set(&mut img, map, values);
    Image::new(img.data().to_vec())
}

fn set(img: &mut Image, map: &MapDef, values: &[f64]) {
    let cells: Vec<(usize, f64)> = (0..map.rows as usize)
        .flat_map(|r| (0..map.columns as usize).map(move |c| (r, c)))
        .zip(values)
        .map(|((r, c), v)| (map.cell_offset(r, c), *v))
        .collect();
    let p = map.propose_values(img, &cells, "set").unwrap();
    for patch in p.patches {
        img.write(patch.offset, &patch.after);
    }
}

fn read(img: &Image, map: &MapDef) -> Vec<f64> {
    (0..map.rows as usize)
        .flat_map(|r| (0..map.columns as usize).map(move |c| (r, c)))
        .map(|(r, c)| map.value_at(img, r, c).unwrap())
        .collect()
}

fn fixed(values: &[f64]) -> Axis {
    Axis { source: AxisSource::Fixed { values: values.to_vec() }, ..Axis::default() }
}

#[test]
fn cmp6_worked_example() {
    assert_eq!(transfer_value(Mode::Absolute, 100.0, 110.0, 80.0), Ok(110.0));
    assert_eq!(transfer_value(Mode::Difference, 100.0, 110.0, 80.0), Ok(90.0));
    assert!((transfer_value(Mode::Percent, 100.0, 110.0, 80.0).unwrap() - 88.0).abs() < 1e-9);

    // The same through maps: one value in Nm, the recipient already at 84.
    let mut d = MapDef::new("Torque limit", "e", 0x10, 1, 1, DataMode::U16HiLo);
    d.unit = "Nm".into();
    let mut r = MapDef::new("Torque limit", "e", 0x20, 1, 1, DataMode::U16HiLo);
    r.unit = "Nm".into();
    let d_o = with_values(64, &d, &[100.0]);
    let d_n = with_values(64, &d, &[110.0]);
    let r_o = with_values(64, &r, &[80.0]);
    let r_c = with_values(64, &r, &[84.0]);
    let s = sides(&d_o, &d_n, &r_o, &r_c);
    for (mode, want) in [(Mode::Absolute, 110.0), (Mode::Difference, 90.0), (Mode::Percent, 88.0)] {
        let t = transfer_map(&d, &r, &s, &Options::new(mode)).unwrap();
        assert_eq!(t.placement, Placement::CellByCell);
        let c = &t.cells[0];
        assert_eq!(c.recipient_current, 84.0, "the recipient's current value is shown beside the proposal");
        assert_eq!(c.recipient_original, 80.0);
        assert_eq!(c.stored, Some(want), "{mode:?}");
        assert!(!c.clamped);
        assert_eq!(t.proposal.patches, vec![Patch { offset: 0x20, before: vec![0, 84], after: vec![0, want as u8] }]);
    }
}

#[test]
fn the_above_and_below_filters_keep_cells_by_their_direction_against_the_recipient() {
    let mut d = MapDef::new("Limit", "e", 0x10, 4, 1, DataMode::U16HiLo);
    d.unit = "Nm".into();
    let mut r = MapDef::new("Limit", "e", 0x30, 4, 1, DataMode::U16HiLo);
    r.unit = "Nm".into();
    let d_o = with_values(64, &d, &[10.0, 10.0, 10.0, 10.0]);
    let d_n = with_values(64, &d, &[20.0, 30.0, 40.0, 10.0]);
    let r_o = with_values(64, &r, &[10.0, 10.0, 10.0, 10.0]);
    let r_c = with_values(64, &r, &[15.0, 30.0, 50.0, 10.0]);
    let s = sides(&d_o, &d_n, &r_o, &r_c);
    let columns = |above, below| {
        let t = transfer_map(&d, &r, &s, &Options::new(Mode::Absolute).only(above, below)).unwrap();
        t.cells.iter().map(|c| c.col).collect::<Vec<_>>()
    };
    // The donor changed three cells; the second equals the recipient's.
    assert_eq!(columns(false, false), vec![0, 1, 2]);
    assert_eq!(columns(true, false), vec![0]);
    assert_eq!(columns(false, true), vec![2]);
    assert_eq!(columns(true, true), vec![0, 2]);
}

/// Existing number-transfer fixtures represent the same quantity on both sides.
fn labelled(name: &str, element: &str, address: u64, columns: u32, rows: u32, storage: DataMode) -> MapDef {
    let mut m = MapDef::new(name, element, address, columns, rows, storage);
    m.unit = "Nm".into();
    m
}

fn physical(values: &[f64]) -> Axis {
    Axis { unit: "rpm".into(), ..fixed(values) }
}

#[test]
fn a_formula_map_is_transferred_through_its_formula_and_one_with_no_way_back_is_refused_by_cell() {
    use crate::maps::Formula;
    // Shown = x * x / 10: rising, so a typed value is found by search.
    let mut d = labelled("d", "e", 0, 2, 1, DataMode::U8);
    d.set_formula(Some(Formula::new("x * x / 10", None)));
    let mut r = d.clone();
    r.address = 8;
    let d_o = with_values(32, &d, &[10.0, 40.0]);
    let d_n = with_values(32, &d, &[40.0, 90.0]);
    let r_o = with_values(32, &r, &[10.0, 10.0]);
    let s = sides(&d_o, &d_n, &r_o, &r_o);
    // Absolute: the donor's new shown values, stored as 20 and 30.
    let t = transfer_map(&d, &r, &s, &Options::new(Mode::Absolute)).unwrap();
    assert_eq!((t.cells[0].proposed, t.cells[0].stored), (Some(40.0), Some(40.0)));
    assert_eq!((t.cells[1].proposed, t.cells[1].stored), (Some(90.0), Some(90.0)));
    assert_eq!(t.proposal.patches.iter().flat_map(|p| p.after.clone()).collect::<Vec<u8>>(), [20, 30]);
    // Difference works on the shown numbers: 10 + 30 and 10 + 50 are 40 and 60 (stored 20 and 24.49 → 24).
    let t = transfer_map(&d, &r, &s, &Options::new(Mode::Difference)).unwrap();
    assert_eq!(t.cells[0].stored, Some(40.0));
    assert!((t.cells[1].stored.unwrap() - 57.6).abs() < 1e-9, "24 * 24 / 10 is what is stored: {:?}", t.cells[1].stored);

    // A formula that dips and has no inverse: the donor reads, the recipient cannot be written.
    let mut dip = labelled("dip", "e", 8, 2, 1, DataMode::U8);
    dip.set_formula(Some(Formula::new("(x - 100) * (x - 100)", None)));
    let mut donor = dip.clone();
    donor.address = 0;
    let img = Image::new(vec![101, 102, 0, 0, 0, 0, 0, 0, 101, 101, 0, 0]);
    let edited = Image::new(vec![102, 103, 0, 0, 0, 0, 0, 0, 101, 101, 0, 0]);
    let s = sides(&img, &edited, &img, &img);
    match transfer_map(&donor, &dip, &s, &Options::new(Mode::Absolute)) {
        Err(SkipReason::IncompatibleStorage(why)) => assert!(why.contains("read-only") && why.contains("dip"), "{why}"),
        other => panic!("{other:?}"),
    }
    // With a way back it is written.
    dip.set_formula(Some(Formula::new("(x - 100) * (x - 100)", Some("100 + sqrt(y)".into()))));
    let t = transfer_map(&donor, &dip, &s, &Options::new(Mode::Absolute)).unwrap();
    assert!(t.cells.iter().all(|c| c.refused.is_none()));
    assert_eq!((t.cells[0].stored, t.cells[1].stored), (Some(4.0), Some(9.0)));

    // A reciprocal conversion is read through the reciprocal on both sides.
    let mut rd = labelled("rd", "e", 0, 1, 1, DataMode::U8);
    rd.reciprocal = true;
    rd.factor = 100.0;
    let mut rr = rd.clone();
    rr.address = 4;
    let d_o = with_values(8, &rd, &[10.0]);
    let d_n = with_values(8, &rd, &[20.0]);
    let r_o = with_values(8, &rr, &[10.0]);
    let s = sides(&d_o, &d_n, &r_o, &r_o);
    let t = transfer_map(&rd, &rr, &s, &Options::new(Mode::Absolute)).unwrap();
    assert_eq!((t.cells[0].donor_edited, t.cells[0].stored), (20.0, Some(20.0)));
}

#[test]
fn quantisation_and_clamping_on_each_storage() {
    // u8, 0.5 per step: 80 + 10.3 = 90.3 is stored as 181 → 90.5.
    let mut d = labelled("d", "e", 0, 2, 1, DataMode::U8);
    d.factor = 0.5;
    let mut r = labelled("r", "e", 8, 2, 1, DataMode::U8);
    r.factor = 0.5;
    let d_o = with_values(32, &d, &[100.0, 100.0]);
    let d_n = with_values(32, &d, &[110.3, 127.5]);
    let r_o = with_values(32, &r, &[80.0, 120.0]);
    let s = sides(&d_o, &d_n, &r_o, &r_o);
    let t = transfer_map(&d, &r, &s, &Options::new(Mode::Difference)).unwrap();
    assert_eq!(t.cells[0].stored, Some(90.5));
    assert!(!t.cells[0].clamped);
    // The donor's 110.3 is stored as 110.5. 120 + 27.5 = 147.5, but 0.5 × 255 = 127.5 is the most a cell holds.
    assert_eq!(t.cells[1].proposed, Some(147.5));
    assert_eq!(t.cells[1].stored, Some(127.5));
    assert!(t.cells[1].clamped);
    assert_eq!(t.proposal.clamped, 1);

    // u16: Absolute with an offset.
    let mut d16 = labelled("d", "e", 0, 1, 1, DataMode::U16LoHi);
    d16.factor = 0.1;
    d16.offset = -40.0;
    let mut r16 = d16.clone();
    r16.address = 4;
    let d_o = with_values(16, &d16, &[20.0]);
    let d_n = with_values(16, &d16, &[95.04]);
    let r_o = with_values(16, &r16, &[30.0]);
    let s = sides(&d_o, &d_n, &r_o, &r_o);
    let t = transfer_map(&d16, &r16, &s, &Options::new(Mode::Absolute)).unwrap();
    assert!((t.cells[0].stored.unwrap() - 95.0).abs() < 1e-9, "rounded to the 0.1 step");

    // Signed 16-bit clamps at the bottom.
    let mut ds = labelled("d", "e", 0, 1, 1, DataMode::U16HiLo);
    ds.signed = true;
    let mut rs = ds.clone();
    rs.address = 4;
    let d_o = with_values(16, &ds, &[0.0]);
    let d_n = with_values(16, &ds, &[-30000.0]);
    let r_o = with_values(16, &rs, &[-10000.0]);
    let s = sides(&d_o, &d_n, &r_o, &r_o);
    let t = transfer_map(&ds, &rs, &s, &Options::new(Mode::Difference)).unwrap();
    assert_eq!(t.cells[0].stored, Some(-32768.0));
    assert!(t.cells[0].clamped);

    // Float: stored at single precision, not clamped.
    let df = labelled("d", "e", 0, 1, 1, DataMode::F32HiLo);
    let mut rf = df.clone();
    rf.address = 8;
    let d_o = with_values(16, &df, &[1.0]);
    let d_n = with_values(16, &df, &[1.1]);
    let r_o = with_values(16, &rf, &[2.0]);
    let s = sides(&d_o, &d_n, &r_o, &r_o);
    let t = transfer_map(&df, &rf, &s, &Options::new(Mode::Percent)).unwrap();
    assert_eq!(t.cells[0].stored, Some(2.2f32 as f64));
    assert!(!t.cells[0].clamped);

    // A 4-bit field: 20 is clamped to 15 and the word's other bits stay.
    let mut db = labelled("d", "e", 0, 1, 1, DataMode::U8);
    db.bits = Some(BitField { offset: 4, width: 4 });
    let mut rb = db.clone();
    rb.address = 2;
    let d_o = Image::new(vec![0x30, 0, 0x50]);
    let d_n = Image::new(vec![0xF0, 0, 0x50]);
    let r_o = Image::new(vec![0, 0, 0x5A]);
    let s = sides(&d_o, &d_n, &r_o, &r_o);
    let t = transfer_map(&db, &rb, &s, &Options::new(Mode::Difference)).unwrap();
    assert_eq!((t.cells[0].proposed, t.cells[0].stored, t.cells[0].clamped), (Some(17.0), Some(15.0), true));
    assert_eq!(t.proposal.patches[0].after, vec![0xFA], "the low nibble is kept");
}

#[test]
fn percent_refused_at_zero_and_off_ratio_scale() {
    let d = labelled("Correction", "e", 0, 3, 1, DataMode::U8);
    let r = labelled("Correction", "e", 8, 3, 1, DataMode::U8);
    let d_o = with_values(16, &d, &[0.0, 0.0, 50.0]);
    let d_n = with_values(16, &d, &[5.0, 0.0, 60.0]);
    let r_o = with_values(16, &r, &[10.0, 10.0, 100.0]);
    let s = sides(&d_o, &d_n, &r_o, &r_o);
    let t = transfer_map(&d, &r, &s, &Options::new(Mode::Percent)).unwrap();
    assert_eq!(t.refused, 1);
    assert_eq!(t.cells[0].refused, Some(CellRefusal::ZeroOriginal));
    assert_eq!(t.cells[0].proposed, None);
    assert_eq!(t.cells[1].stored, Some(120.0), "the cell at 0 the donor left alone is not considered; the next is");
    assert_eq!(t.proposal.cells, 1, "the refused cell is left out of the proposal");
    // Every cell: an unchanged 0 keeps the recipient original rather than refusing.
    let all = Options { all_cells: true, ..Options::new(Mode::Percent) };
    let t = transfer_map(&d, &r, &s, &all).unwrap();
    assert_eq!(t.refused, 1);
    assert_eq!(t.cells[1].stored, Some(10.0));

    // The plan skips the map, naming the cell.
    let items = [PlanItem { donor: &d, recipient: Some(&r), options: Options::new(Mode::Percent) }];
    let p = plan(&items, &s, std::slice::from_ref(&r));
    assert!(p.planned.is_empty() && p.proposal.is_empty());
    assert_eq!(p.skipped[0].reason, SkipReason::PercentAtZero(vec![(0, 0)]));
    assert!(p.skipped[0].reason.to_string().contains("row 1 column 1"));

    // Not a ratio scale: refused with the caller's reason.
    let opts = Options { not_ratio_scale: Some("°C is not a ratio scale".into()), ..Options::new(Mode::Percent) };
    assert_eq!(transfer_map(&d, &r, &s, &opts).unwrap_err(), SkipReason::NotRatioScale("°C is not a ratio scale".into()));
    // Difference is fine.
    assert!(transfer_map(&d, &r, &s, &Options { not_ratio_scale: Some("x".into()), ..Options::new(Mode::Difference) }).is_ok());
}

#[test]
fn interpolates_a_curve_with_shifted_breakpoints() {
    let mut d = labelled("Boost", "e", 0, 4, 1, DataMode::U8);
    d.x_axis = physical(&[0.0, 10.0, 20.0, 30.0]);
    let mut r = labelled("Boost", "e", 16, 4, 1, DataMode::U8);
    r.x_axis = physical(&[5.0, 15.0, 25.0, 35.0]);
    let d_o = with_values(32, &d, &[10.0, 20.0, 30.0, 40.0]);
    let d_n = with_values(32, &d, &[10.0, 30.0, 30.0, 50.0]);
    let r_o = with_values(32, &r, &[100.0; 4]);
    let s = sides(&d_o, &d_n, &r_o, &r_o);

    assert_eq!(axis_match(&d, &r, &s), AxisMatch::SameSize);
    assert!(matches!(transfer_map(&d, &r, &s, &Options::new(Mode::Difference)), Err(SkipReason::Axes(_))));
    // By index: cell by cell, with a warning.
    let t = transfer_map(&d, &r, &s, &Options::new(Mode::Difference).axes(AxisPolicy::ByIndex)).unwrap();
    assert_eq!(t.placement, Placement::ByIndex);
    assert_eq!(t.cells.iter().map(|c| c.stored.unwrap()).collect::<Vec<_>>(), vec![110.0, 110.0]);
    assert!(!t.warnings.is_empty());

    // Interpolated: at 5 the donor goes 15 → 20 (+5), at 15 25 → 30 (+5),
    // at 25 35 → 40 (+5), and 35 is past the end: held at 40 → 50 (+10).
    let t = transfer_map(&d, &r, &s, &Options::new(Mode::Difference).axes(AxisPolicy::Interpolate)).unwrap();
    assert_eq!(t.placement, Placement::Interpolated);
    assert_eq!(t.cells.iter().map(|c| c.stored.unwrap()).collect::<Vec<_>>(), vec![105.0, 105.0, 105.0, 110.0]);
    assert_eq!(t.cells.iter().map(|c| c.outside_donor).collect::<Vec<_>>(), vec![false, false, false, true]);
    assert!(t.warnings.iter().any(|w| w.contains("row 1 column 4")), "{:?}", t.warnings);
    let mut applied = r_o.data().to_vec();
    for p in &t.proposal.patches {
        applied[p.offset..p.offset + p.after.len()].copy_from_slice(&p.after);
    }
    assert_eq!(read(&Image::new(applied), &r), vec![105.0, 105.0, 105.0, 110.0]);

    // A shorter recipient: by index is refused, interpolation is not.
    let mut short = labelled("Boost", "e", 16, 3, 1, DataMode::U8);
    short.x_axis = physical(&[0.0, 15.0, 30.0]);
    assert_eq!(axis_match(&d, &short, &s), AxisMatch::DifferentSize);
    assert!(matches!(transfer_map(&d, &short, &s, &Options::new(Mode::Difference).axes(AxisPolicy::ByIndex)), Err(SkipReason::Axes(_))));
    let t = transfer_map(&d, &short, &s, &Options::new(Mode::Absolute).axes(AxisPolicy::Interpolate)).unwrap();
    assert_eq!(t.cells.iter().map(|c| c.stored.unwrap()).collect::<Vec<_>>(), vec![30.0, 50.0], "the donor's own values at 15 and 30");
    assert!(t.warnings.is_empty());

    // Counting axes give nothing to interpolate by.
    let plain = labelled("Boost", "e", 16, 3, 1, DataMode::U8);
    assert!(matches!(
        transfer_map(&d, &plain, &s, &Options::new(Mode::Difference).axes(AxisPolicy::Interpolate)),
        Err(SkipReason::Axes(_))
    ));
}

#[test]
fn interpolates_a_table_bilinearly_with_axes_in_memory() {
    // Axes stored as u8 in the image, ×10 for X (rpm/100 style) and ×1 for Y.
    let axis = |address: u64, factor: f64| Axis {
        source: AxisSource::Memory { address, storage: DataMode::U8, signed: false, factor, offset: 0.0, formula: None },
        unit: "rpm".into(),
        ..Axis::default()
    };
    let mut d = labelled("Torque", "e", 0x20, 3, 3, DataMode::U8);
    d.x_axis = axis(0x00, 10.0);
    d.y_axis = axis(0x04, 1.0);
    let mut r = labelled("Torque", "e", 0x60, 3, 3, DataMode::U8);
    r.x_axis = axis(0x40, 10.0);
    r.y_axis = axis(0x44, 1.0);
    let mut base = vec![0u8; 0x80];
    base[0x00..0x03].copy_from_slice(&[0, 1, 2]); // donor X: 0, 10, 20
    base[0x04..0x07].copy_from_slice(&[0, 100, 200]); // donor Y
    base[0x40..0x43].copy_from_slice(&[0, 1, 2]); // recipient X: 0, 10, 20 (the same)
    base[0x44..0x47].copy_from_slice(&[50, 100, 150]); // recipient Y: shifted
    let mut d_o = Image::new(base.clone());
    set(&mut d_o, &d, &[50.0; 9]);
    let mut d_n = Image::new(d_o.data().to_vec());
    set(&mut d_n, &d, &[50.0, 50.0, 50.0, 50.0, 62.0, 50.0, 50.0, 50.0, 50.0]);
    let mut r_o = Image::new(base);
    set(&mut r_o, &r, &[100.0; 9]);
    let s = sides(&d_o, &d_n, &r_o, &r_o);

    let t = transfer_map(&d, &r, &s, &Options::new(Mode::Difference).axes(AxisPolicy::Interpolate)).unwrap();
    // The +12 at (100, 10) is half way in Y from the rows at 50 and 150: +6
    // in the middle column of those rows, +12 at (100, 10), nothing at X 0 or 20.
    let mut got = vec![100.0; 9];
    for c in &t.cells {
        got[c.row * 3 + c.col] = c.stored.unwrap();
    }
    assert_eq!(got, vec![100.0, 106.0, 100.0, 100.0, 112.0, 100.0, 100.0, 106.0, 100.0]);
    assert!(t.warnings.is_empty(), "the recipient lies inside the donor's range: {:?}", t.warnings);

    // A recipient with X between the donor's: bilinear in both directions.
    let mut r2 = r.clone();
    let mut img = r_o.data().to_vec();
    img[0x40..0x43].copy_from_slice(&[0, 0, 0]);
    r2.x_axis = physical(&[5.0, 10.0, 15.0]);
    let r_o2 = Image::new(img);
    let s2 = sides(&d_o, &d_n, &r_o2, &r_o2);
    let t = transfer_map(&d, &r2, &s2, &Options::new(Mode::Difference).axes(AxisPolicy::Interpolate)).unwrap();
    let mut got = vec![100.0; 9];
    for c in &t.cells {
        got[c.row * 3 + c.col] = c.stored.unwrap();
    }
    assert_eq!(got, vec![103.0, 106.0, 103.0, 106.0, 112.0, 106.0, 103.0, 106.0, 103.0]);
}

#[test]
fn overlapping_destinations_are_both_skipped() {
    let d1 = labelled("A", "e", 0, 4, 1, DataMode::U8);
    let d2 = labelled("B", "e", 8, 4, 1, DataMode::U8);
    let d3 = labelled("C", "e", 16, 2, 1, DataMode::U8);
    // In the recipient, A and B were matched to maps that overlap by two bytes.
    let r1 = labelled("A", "e", 32, 4, 1, DataMode::U8);
    let r2 = labelled("B", "e", 34, 4, 1, DataMode::U8);
    let r3 = labelled("C", "e", 48, 2, 1, DataMode::U8);
    let d_o = Image::new(vec![1; 64]);
    let d_n = Image::new(vec![2; 64]);
    let r_o = Image::new(vec![10; 64]);
    let s = sides(&d_o, &d_n, &r_o, &r_o);
    let items = [
        PlanItem { donor: &d1, recipient: Some(&r1), options: Options::new(Mode::Difference) },
        PlanItem { donor: &d2, recipient: Some(&r2), options: Options::new(Mode::Difference) },
        PlanItem { donor: &d3, recipient: Some(&r3), options: Options::new(Mode::Difference) },
    ];
    let p = plan(&items, &s, &[r1.clone(), r2.clone(), r3.clone()]);
    assert_eq!(p.planned.len(), 1);
    assert_eq!(p.planned[0].recipient_name, "C");
    assert_eq!(p.skipped.len(), 2);
    assert_eq!(p.skipped[0].reason, SkipReason::Overlap { with: 1, bytes: 34..36 });
    assert_eq!(p.skipped[1].reason, SkipReason::Overlap { with: 0, bytes: 34..36 });
    assert!(p.skipped[0].reason.to_string().contains("item 2"));
    assert_eq!(p.proposal.patches, vec![Patch { offset: 48, before: vec![10, 10], after: vec![11, 11] }]);

    // The same recipient map twice is an overlap too.
    let items = [
        PlanItem { donor: &d1, recipient: Some(&r3), options: Options::new(Mode::Difference) },
        PlanItem { donor: &d3, recipient: Some(&r3), options: Options::new(Mode::Difference) },
    ];
    let mut d1_short = d1.clone();
    d1_short.columns = 2;
    let items2 = [PlanItem { donor: &d1_short, ..items[0].clone() }, items[1].clone()];
    let p = plan(&items2, &s, std::slice::from_ref(&r3));
    assert!(p.planned.is_empty());
    assert!(p.skipped.iter().all(|k| matches!(k.reason, SkipReason::Overlap { .. })));
    // Different sizes are refused before overlap is even looked at.
    let p = plan(&items, &s, std::slice::from_ref(&r3));
    assert!(matches!(p.skipped[0].reason, SkipReason::Axes(_)));
}

#[test]
fn opposite_byte_orders_compare_field_masks_in_file_order_in_either_import_order() {
    for (le, be) in [(DataMode::U16LoHi, DataMode::U16HiLo), (DataMode::U32LoHi, DataMode::U32HiLo)] {
        let width = le.width();
        let mut low = labelled("Low", "e", 0, 1, 1, le);
        low.bits = Some(BitField { offset: 0, width: 4 });
        let stock = Image::new(vec![0; 2 * width]);
        for clash in [true, false] {
            let mut high = labelled("High", "e", 0, 1, 1, be);
            let last = (width - 1) as u8 * 8;
            high.bits = Some(BitField { offset: if clash { last } else { 0 }, width: 4 });
            assert_eq!(maps::overlap(&low, &high).is_some(), clash);
            let mut donor = high.clone();
            donor.address = width as u64;
            let mut bytes = stock.data().to_vec();
            bytes[0] = 3;
            bytes[if clash { width } else { 2 * width - 1 }] = 7;
            let edited = Image::new(bytes);
            let sides = sides(&stock, &edited, &stock, &stock);
            let mut items = [
                PlanItem { donor: &low, recipient: Some(&low), options: Options::new(Mode::Difference) },
                PlanItem { donor: &donor, recipient: Some(&high), options: Options::new(Mode::Difference) },
            ];
            for _ in 0..2 {
                let result = plan(&items, &sides, &[low.clone(), high.clone()]);
                if clash {
                    assert!(result.proposal.is_empty() && result.planned.is_empty());
                    assert_eq!(result.skipped.len(), 2);
                    assert_eq!(result.skipped[0].reason, SkipReason::Overlap { with: 1, bytes: 0..1 });
                    assert_eq!(result.skipped[1].reason, SkipReason::Overlap { with: 0, bytes: 0..1 });
                } else {
                    assert!(result.skipped.is_empty());
                    let mut image = Image::new(stock.data().to_vec());
                    History::default().apply(&mut image, result.proposal);
                    assert_eq!(image.data()[0], 3);
                    assert_eq!(image.data()[width - 1], 7);
                }
                items.reverse();
            }
        }
    }
}

#[test]
fn reused_map_ids_neither_hide_an_axis_nor_make_disjoint_destinations_overlap() {
    let a = labelled("First", "e", 8, 4, 1, DataMode::U8);
    let mut b = labelled("Second", "e", 16, 4, 1, DataMode::U8);
    b.map_id.clone_from(&a.map_id);
    let items = [&a, &b].map(|map| PlanItem { donor: map, recipient: Some(map), options: Options::new(Mode::Difference) });
    let stock = Image::new(vec![10; 32]);
    let edited = Image::new(vec![11; 32]);
    let sides = sides(&stock, &edited, &stock, &stock);
    let mut definitions = vec![a.clone(), b.clone()];
    let p = plan(&items, &sides, &definitions);
    assert_eq!(p.planned.len(), 2);
    assert!(p.skipped.is_empty());

    let mut other = labelled("Other pack", "e", 24, 2, 1, DataMode::U8);
    other.map_id.clone_from(&a.map_id);
    other.x_axis.source = AxisSource::Memory { address: 10, storage: DataMode::U8, signed: false, factor: 1.0, offset: 0.0, formula: None };
    definitions.push(other);
    let p = plan(&items, &sides, &definitions);
    assert_eq!(p.skipped.len(), 1);
    assert_eq!(p.skipped[0].reason, SkipReason::WritesAxisOf(vec!["Other pack".into()]));
    assert_eq!(p.proposal.patches, vec![Patch { offset: 16, before: vec![10; 4], after: vec![11; 4] }]);
}

#[test]
fn combined_proposal_applies_and_undoes_as_one_step() {
    // Two bit fields of the same words, one whole-word map, a shared axis,
    // a map whose values are another map's axis, and one with no match.
    let mut lo = labelled("Low", "e", 0, 2, 1, DataMode::U8);
    lo.bits = Some(BitField { offset: 0, width: 4 });
    let mut hi = labelled("High", "e", 0, 2, 1, DataMode::U8);
    hi.bits = Some(BitField { offset: 4, width: 4 });
    let shared = Axis {
        source: AxisSource::Memory { address: 0x30, storage: DataMode::U8, signed: false, factor: 1.0, offset: 0.0, formula: None },
        unit: "rpm".into(),
        ..Axis::default()
    };
    let mut word = labelled("Word", "e", 0x10, 2, 1, DataMode::U16HiLo);
    word.x_axis = shared.clone();
    let mut other = labelled("Other", "e", 0x20, 2, 1, DataMode::U8);
    other.x_axis = shared;
    let axis_map = labelled("Axis values", "e", 0x30, 2, 1, DataMode::U8);
    let missing = labelled("Missing", "e", 0x38, 1, 1, DataMode::U8);

    // The donor uses the same layout as the recipient here.
    let mut donor = vec![0u8; 0x40];
    donor[0x30..0x32].copy_from_slice(&[10, 20]); // the shared axis, as in the recipient
    let d_o = Image::new(donor.clone());
    donor[0] = 0x21; // Low +1, High +2 in the first word
    donor[1] = 0x00;
    donor[0x10..0x14].copy_from_slice(&[0x01, 0x00, 0x00, 0x05]); // Word: +256, +5
    let d_n = Image::new(donor);
    let mut d_n_axis = d_n.data().to_vec();
    d_n_axis[0x30] = 11;
    let mut recipient = vec![0u8; 0x40];
    recipient[0] = 0x33;
    recipient[1] = 0x44;
    recipient[0x10..0x14].copy_from_slice(&[0x00, 0x10, 0x00, 0x20]);
    recipient[0x30..0x32].copy_from_slice(&[10, 20]);
    let r_o = Image::new(recipient);
    let s = sides(&d_o, &d_n, &r_o, &r_o);
    let all = vec![lo.clone(), hi.clone(), word.clone(), other.clone(), axis_map.clone()];
    let items = [
        PlanItem { donor: &lo, recipient: Some(&lo), options: Options::new(Mode::Difference) },
        PlanItem { donor: &hi, recipient: Some(&hi), options: Options::new(Mode::Difference) },
        PlanItem { donor: &word, recipient: Some(&word), options: Options::new(Mode::Difference) },
        PlanItem { donor: &missing, recipient: None, options: Options::new(Mode::Absolute) },
    ];
    let p = plan(&items, &s, &all);
    assert_eq!(p.planned.iter().map(|x| x.recipient_name.as_str()).collect::<Vec<_>>(), vec!["Low", "High", "Word"]);
    assert_eq!(p.skipped, vec![Skipped { index: 3, donor_name: "Missing".into(), reason: SkipReason::NoMatch }]);
    assert_eq!(p.planned[2].shared_axes, vec![SharedAxis { dir: AxisDir::X, with: vec!["Other".into()] }]);
    assert!(p.planned[0].shared_axes.is_empty());
    assert_eq!(p.planned[2].ranges, vec![0x10..0x14]);
    assert_eq!(p.proposal.cells, 4);
    assert!(p.summary().starts_with("3 maps to import, 1 skipped"), "{}", p.summary());

    let mut img = Image::new(r_o.data().to_vec());
    let mut h = History::default();
    h.apply(&mut img, p.proposal.clone());
    assert_eq!(img.data()[0], 0x54, "both nibbles of the shared byte changed");
    assert_eq!(img.data()[1], 0x44);
    assert_eq!(&img.data()[0x10..0x14], &[0x01, 0x10, 0x00, 0x25]);
    assert_eq!(&img.data()[0x30..0x32], &[10, 20], "no axis is written");
    assert_eq!(h.len(), 1);
    h.undo(&mut img);
    assert_eq!(img.data(), r_o.data(), "one undo puts every map back");

    // Carrying "Axis values" over would rewrite the breakpoints of Word and Other.
    let d_n2 = Image::new(d_n_axis);
    let s2 = sides(&d_o, &d_n2, &r_o, &r_o);
    let items = [PlanItem { donor: &axis_map, recipient: Some(&axis_map), options: Options::new(Mode::Absolute) }];
    let p = plan(&items, &s2, &all);
    assert_eq!(p.skipped[0].reason, SkipReason::WritesAxisOf(vec!["Word".into(), "Other".into()]));
    assert!(p.proposal.is_empty());
}

#[test]
fn incompatible_units_and_shapes_are_refused() {
    let mut d = MapDef::new("d", "e", 0, 2, 1, DataMode::U8);
    d.unit = "Nm".into();
    let mut r = MapDef::new("r", "e", 4, 2, 1, DataMode::U8);
    r.unit = "%".into();
    let img = Image::new(vec![0; 8]);
    let s = sides(&img, &img, &img, &img);
    assert!(matches!(transfer_map(&d, &r, &s, &Options::new(Mode::Absolute)), Err(SkipReason::IncompatibleStorage(_))));
    r.unit = "nm".into();
    assert!(transfer_map(&d, &r, &s, &Options::new(Mode::Absolute)).is_ok());
    let column = MapDef::new("r", "e", 4, 1, 2, DataMode::U8);
    assert!(matches!(axis_match(&d, &column, &s), AxisMatch::Incompatible(_)));
    let far = MapDef::new("r", "e", 7, 2, 1, DataMode::U8);
    assert!(matches!(transfer_map(&d, &far, &s, &Options::new(Mode::Absolute)), Err(SkipReason::IncompatibleStorage(_))));
}

#[test]
fn equal_numbers_and_manual_review_cannot_override_incompatible_quantities() {
    let mut d = MapDef::new("d", "e", 0, 2, 2, DataMode::U8);
    d.x_axis = fixed(&[1., 2.]);
    d.x_axis.unit = "rpm".into();
    d.y_axis = fixed(&[1., 2.]);
    d.y_axis.unit = "bar".into();
    d.unit = "Nm".into();
    let img = Image::new(vec![0; 4]);
    let s = sides(&img, &img, &img, &img);
    for change in ["X", "Y", "index", "output"] {
        let mut r = d.clone();
        match change {
            "X" => r.x_axis.unit = "bar".into(),
            "Y" => r.y_axis.unit = "rpm".into(),
            "index" => r.x_axis.source = AxisSource::Index,
            _ => r.unit = "%".into(),
        }
        assert!(matches!(axis_match(&d, &r, &s), AxisMatch::Incompatible(_)));
        for policy in [AxisPolicy::Refuse, AxisPolicy::ByIndex, AxisPolicy::Interpolate] {
            let opts = Options::new(Mode::Absolute).axes(policy).review_units(true);
            assert!(transfer_map(&d, &r, &s, &opts).is_err());
        }
    }
}

#[test]
fn review_converts_axes_before_interpolation_and_values_before_applying_a_change() {
    let mut d = MapDef::new("d", "e", 0, 2, 1, DataMode::U8);
    d.x_axis = fixed(&[1., 2.]);
    d.x_axis.unit = "bar".into();
    d.unit = "°F".into();
    let mut r = d.clone();
    r.x_axis = fixed(&[100., 200.]);
    r.x_axis.unit = "kPa".into();
    r.unit = "°C".into();
    let d_o = with_values(2, &d, &[32., 50.]);
    let d_n = with_values(2, &d, &[50., 86.]);
    let r_o = with_values(2, &r, &[40., 60.]);
    let s = sides(&d_o, &d_n, &r_o, &r_o);
    assert_eq!(unit_review(&d, &r).unwrap().conversions.len(), 2);
    assert_eq!(axis_match(&d, &r, &s), AxisMatch::Equal);
    assert!(transfer_map(&d, &r, &s, &Options::new(Mode::Difference)).is_err());
    let opts = Options::new(Mode::Difference).review_units(true);
    let t = transfer_map(&d, &r, &s, &opts).unwrap();
    assert_eq!(t.placement, Placement::CellByCell);
    assert_eq!(t.warnings.len(), 2);
    assert_eq!(t.cells[0].stored, Some(50.));
    assert_eq!(t.cells[1].stored, Some(80.));
    r.x_axis.source = AxisSource::Fixed { values: vec![100., 150.] };
    let opts = Options::new(Mode::Absolute).review_units(true).axes(AxisPolicy::Interpolate);
    let t = transfer_map(&d, &r, &s, &opts).unwrap();
    assert_eq!(t.placement, Placement::Interpolated);
    assert_eq!(t.cells[1].stored, Some(20.));
    assert!(!t.cells[1].outside_donor);
}

#[test]
fn missing_and_unknown_units_are_flagged_without_guessing_a_conversion() {
    let mut d = MapDef::new("d", "e", 0, 2, 1, DataMode::U8);
    d.x_axis = fixed(&[10., 20.]);
    let mut r = d.clone();
    let img = Image::new(vec![1, 2]);
    let s = sides(&img, &img, &img, &img);
    let blank = unit_review(&d, &r).unwrap();
    assert_eq!(blank.unlabelled.len(), 2);
    assert!(blank.needs_review());
    assert!(blank.ratio_refusal.is_some());
    assert!(transfer_map(&d, &r, &s, &Options::new(Mode::Difference)).is_err());
    assert!(transfer_map(&d, &r, &s, &Options::new(Mode::Difference).review_units(true)).is_ok());
    assert!(transfer_map(&d, &r, &s, &Options::new(Mode::Percent).review_units(true)).is_err());
    d.x_axis.unit = "kPa".into();
    for (a, b) in [("Nm", ""), ("", "Nm"), ("custom", "custom")] {
        d.unit = a.into();
        r.unit = b.into();
        let review = unit_review(&d, &r).unwrap();
        assert!(review.conversions.is_empty());
        assert_eq!(review.unknown.len(), 2);
        let opts = Options::new(Mode::Absolute);
        assert!(transfer_map(&d, &r, &s, &opts).is_err());
        assert!(transfer_map(&d, &r, &s, &opts.review_units(true)).is_ok());
        assert!(matches!(transfer_map(&d, &r, &s, &Options::new(Mode::Percent).review_units(true)), Err(SkipReason::NotRatioScale(_))));
    }
    r.unit = "other".into();
    assert!(unit_review(&d, &r).is_err());
}

#[test]
fn automatic_ratio_refusal_protects_both_sides_and_the_combined_plan() {
    let img = Image::new(vec![1]);
    let s = sides(&img, &img, &img, &img);
    for why in ["°C", "Fahrenheit", "°", "raw", "offset", "pre-offset", "signed", "states", "reciprocal"] {
        let mut d = labelled("d", "e", 0, 1, 1, DataMode::U8);
        let mut r = d.clone();
        match why {
            "offset" => d.offset = 1.,
            "pre-offset" => r.pre_offset = 1.,
            "signed" => d.signed = true,
            "states" => r.value_table = Some("flags".into()),
            "reciprocal" => r.reciprocal = true,
            _ => {
                d.unit = why.into();
                r.unit = why.into();
            }
        }
        let options = Options::new(Mode::Percent).review_units(true);
        if why == "states" {
            assert!(unit_review(&d, &r).is_err());
        } else {
            assert!(!unit_review(&d, &r).unwrap().needs_review());
        }
        let p = plan(&[PlanItem { donor: &d, recipient: Some(&r), options }], &s, std::slice::from_ref(&r));
        assert!(p.proposal.is_empty());
        assert!(matches!(p.skipped[0].reason, SkipReason::NotRatioScale(_)), "{why}");
    }
}

#[test]
fn moved_recipient_breakpoints_use_the_original_surface_at_current_coordinates() {
    let mut m = labelled("Curve", "e", 0, 3, 1, DataMode::U8);
    m.x_axis = Axis {
        source: AxisSource::Memory { address: 3, storage: DataMode::U8, signed: false, factor: 1., offset: 0., formula: None },
        unit: "kPa".into(),
        ..Axis::default()
    };
    let d_o = Image::new(vec![10, 25, 30, 0, 15, 20]);
    let d_n = Image::new(vec![10, 27, 30, 0, 15, 20]);
    let r_o = Image::new(vec![10, 20, 30, 0, 10, 20]);
    let s = sides(&d_o, &d_n, &r_o, &d_o);
    assert_eq!(axis_match(&m, &m, &s), AxisMatch::RecipientMoved);
    for mode in [Mode::Difference, Mode::Percent] {
        let transfer = transfer_map(&m, &m, &s, &Options::new(mode)).unwrap();
        assert_eq!(transfer.cells[0].recipient_original, 25.);
        assert_eq!(transfer.cells[0].stored, Some(27.));
        assert_eq!(transfer.proposal.patches[0].after, vec![27]);
        assert!(transfer.warnings.iter().any(|msg| msg.contains("breakpoints changed")));
    }
    for original in [[0, 5, 10], [0, 20, 10], [0, 0, 20]] {
        let mut bytes = r_o.data().to_vec();
        bytes[3..].copy_from_slice(&original);
        let old = Image::new(bytes);
        let s = sides(&d_o, &d_n, &old, &d_o);
        assert!(matches!(transfer_map(&m, &m, &s, &Options::new(Mode::Difference)), Err(SkipReason::Axes(_))));
        assert!(transfer_map(&m, &m, &s, &Options::new(Mode::Absolute)).is_ok());
    }
}

#[test]
fn recipient_original_resampling_is_bilinear_with_descending_axes() {
    let mut m = labelled("Surface", "e", 0, 3, 3, DataMode::U8);
    let axis = |address| Axis {
        source: AxisSource::Memory { address, storage: DataMode::U8, signed: false, factor: 1., offset: 0., formula: None },
        unit: "kPa".into(),
        ..Axis::default()
    };
    m.x_axis = axis(9);
    m.y_axis = axis(12);
    let r_o = Image::new(vec![40, 30, 20, 30, 20, 10, 20, 10, 0, 20, 10, 0, 20, 10, 0]);
    let d_o = Image::new(vec![40, 35, 20, 35, 30, 15, 20, 15, 0, 20, 15, 0, 20, 15, 0]);
    let mut new = d_o.data().to_vec();
    new[4] = 33;
    let d_n = Image::new(new);
    let s = sides(&d_o, &d_n, &r_o, &d_o);
    let t = transfer_map(&m, &m, &s, &Options::new(Mode::Difference)).unwrap();
    assert_eq!((t.cells[0].recipient_original, t.cells[0].stored), (30., Some(33.)));
}

#[test]
fn physical_axis_labels_require_review_but_index_axes_and_known_ratio_outputs_do_not() {
    let mut m = labelled("Ratio", "e", 0, 2, 1, DataMode::U8);
    m.unit = "ratio".into();
    let original = Image::new(vec![10, 20]);
    let edited = Image::new(vec![12, 20]);
    let s = sides(&original, &edited, &original, &original);
    let opts = Options::new(Mode::Percent);
    assert!(transfer_map(&m, &m, &s, &opts).is_ok());
    m.x_axis = fixed(&[10., 20.]);
    assert!(unit_review(&m, &m).unwrap().needs_review());
    assert!(transfer_map(&m, &m, &s, &opts).is_err());
    assert!(transfer_map(&m, &m, &s, &opts.review_units(true)).is_ok());
}

#[test]
fn one_count_u32_changes_survive_the_preview_and_the_combined_plan() {
    let map = labelled("Absolute counts", "e", 0, 1, 1, DataMode::U32HiLo);
    let original = Image::new(2_000_000_000u32.to_be_bytes().to_vec());
    let edited = Image::new(2_000_000_001u32.to_be_bytes().to_vec());
    let s = sides(&original, &edited, &original, &original);
    let item = PlanItem { donor: &map, recipient: Some(&map), options: Options::new(Mode::Difference) };
    let p = plan(&[item], &s, std::slice::from_ref(&map));
    assert_eq!(p.planned[0].transfer.cells[0].stored, Some(2_000_000_001.));
    let mut output = Image::new(original.data().to_vec());
    History::default().apply(&mut output, p.proposal);
    assert_eq!(output.data(), edited.data());
    assert!(close(0.1 + 0.2, 0.3));
}

#[test]
fn reversed_state_codes_require_a_reviewed_bijection() {
    let mut d = labelled("d", "e", 0, 1, 1, DataMode::U8);
    let mut r = d.clone();
    d.value_texts = crate::maps::parse_value_texts("0 = Off\n1 = On").unwrap();
    r.value_texts = crate::maps::parse_value_texts("0 = On\n1 = Off").unwrap();
    let zero = Image::new(vec![0]);
    let one = Image::new(vec![1]);
    let s = sides(&zero, &one, &zero, &zero);
    let units = unit_review(&d, &r).unwrap();
    assert!(units.needs_review());
    assert_eq!(units.convert_value(1.), 0.);
    let (a, b) = (std::slice::from_ref(&d), std::slice::from_ref(&r));
    for (raw, equal) in [(1, false), (0, true)] {
        let matched = crate::compare::match_maps(a, b, &[1], &[raw], 0);
        let row = crate::compare::donor_changes_with_maps(a, b, &matched, &[1], Some(&[0]), &[raw], Some(&[0])).remove(0);
        assert_eq!(row.b_equals_a, Some(equal));
    }
    let opts = Options::new(Mode::Absolute);
    assert!(transfer_map(&d, &r, &s, &opts).is_err());
    let approved = opts.review_units(true);
    assert!(transfer_map(&d, &r, &s, &approved).unwrap().proposal.is_empty());
    assert_eq!(transfer_map(&d, &r, &sides(&zero, &one, &one, &one), &approved).unwrap().proposal.patches[0].after, [0]);
    assert!(transfer_map(&d, &r, &s, &approved.axes(AxisPolicy::Interpolate)).is_err());
    assert!(transfer_map(&d, &r, &s, &Options::new(Mode::Difference).review_units(true)).is_err());
    r.value_texts[1].text = "ON".into();
    assert!(unit_review(&d, &r).is_err());
}

#[test]
fn speed_units_match_display_and_measurement_conversion() {
    let mut d = labelled("d", "e", 0, 1, 1, DataMode::U8);
    let mut r = d.clone();
    d.unit = "m/s".into();
    r.unit = "km/h".into();
    assert_eq!(unit_review(&d, &r).unwrap().convert_value(10.), 36.);
    let a = Image::new(vec![0]);
    let b = Image::new(vec![10]);
    let t = transfer_map(&d, &r, &sides(&a, &b, &a, &a), &Options::new(Mode::Absolute).review_units(true)).unwrap();
    assert_eq!(t.proposal.patches[0].after, [36]);
}

#[test]
fn independent_stock_uses_its_own_grid_storage_and_preserves_target_changes() {
    let curve = |at, points: &[f64]| {
        let mut m = labelled("Torque", "e", at, points.len() as u32, 1, DataMode::U8);
        m.x_axis = fixed(points);
        m.x_axis.unit = "rpm".into();
        m
    };
    let stock = curve(4, &[100., 300.]);
    let edited = curve(8, &[100., 200., 300.]);
    let target = curve(12, &[100., 200., 300.]);
    let a = with_values(16, &stock, &[100., 120.]);
    let b = with_values(16, &edited, &[110., 120., 130.]);
    let c = with_values(16, &target, &[80., 80., 80.]);
    let work = with_values(16, &target, &[80., 80., 88.]);
    let input = sides(&a, &b, &c, &work);
    let mut options = Options::new(Mode::Difference);
    options.original_map = Some(std::sync::Arc::new(stock));
    assert!(transfer_map(&edited, &target, &input, &options).is_err());
    options.axes = AxisPolicy::ByIndex;
    assert!(transfer_map(&edited, &target, &input, &options).is_err());
    options.axes = AxisPolicy::Interpolate;
    let plan = plan(&[PlanItem { donor: &edited, recipient: Some(&target), options }], &input, std::slice::from_ref(&target));
    assert_eq!(plan.proposal.patches.len(), 1, "{:?}", plan.skipped);
    assert_eq!(plan.proposal.patches[0].offset, 12);
    assert_eq!(plan.proposal.patches[0].after, [90, 90]);
    assert_eq!(a.data()[4], 100);
    assert_eq!(b.data()[8], 110);
}

#[test]
fn two_items_for_one_map_clash_even_when_neither_has_a_cell_to_write() {
    let map = labelled("Limit", "e", 0x10, 2, 1, DataMode::U16HiLo);
    let image = Image::new(vec![0; 64]);
    let s = sides(&image, &image, &image, &image);
    let item = PlanItem { donor: &map, recipient: Some(&map), options: Options::new(Mode::Absolute) };
    let p = plan(&[item.clone(), item], &s, std::slice::from_ref(&map));
    assert!(p.planned.is_empty());
    let reasons: Vec<_> = p.skipped.into_iter().map(|k| k.reason).collect();
    assert_eq!(reasons, [SkipReason::Overlap { with: 1, bytes: 0x10..0x14 }, SkipReason::Overlap { with: 0, bytes: 0x10..0x14 }]);
}

/// A small repeatable random sequence, so the generated files never change.
struct Seeded(u64);

impl Seeded {
    fn below(&mut self, n: u64) -> u64 {
        self.0 = self.0.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
        (self.0 >> 33) % n
    }

    fn one_in(&mut self, n: u64) -> bool {
        self.below(n) == 0
    }
}

/// Cells live below this address, most axes above it.
const CELLS_END: u64 = 0x3_0000;
const IMAGE_LEN: usize = 0x4_0000;

/// Recipient maps of every kind the plan has to tell apart: overlapping
/// cells, shared and strided axes, axes over other maps' cells, axes inside
/// the map, bit fields of one word, and two elements.
fn crowd(rng: &mut Seeded, count: usize) -> Vec<MapDef> {
    let mut maps: Vec<MapDef> = Vec::new();
    while maps.len() < count {
        let n = maps.len();
        let element = if rng.one_in(5) { "f" } else { "e" };
        let storage = [DataMode::U8, DataMode::U16HiLo, DataMode::U16LoHi][rng.below(3) as usize];
        let (columns, rows) = (1 + rng.below(6) as u32, 1 + rng.below(5) as u32);
        let mut m = labelled(&format!("map {n}"), element, 16 + rng.below(CELLS_END - 512), columns, rows, storage);
        if rng.one_in(10) {
            m.cell_stride = 1;
        }
        if rng.one_in(20) {
            m.row_stride = 4;
            m.y_axis.source = AxisSource::EmbeddedInRow { storage: DataMode::U8, signed: false, factor: 1., offset: 0., formula: None };
        }
        for dir in [AxisDir::X, AxisDir::Y] {
            if m.axis(dir).is_stored() || !rng.one_in(3) {
                continue;
            }
            let address = if rng.one_in(20) { rng.below(CELLS_END) } else { CELLS_END + rng.below(600) * 8 };
            let stride = if rng.one_in(8) { 2 } else { 0 };
            let axis = m.axis_mut(dir);
            axis.stride = stride;
            axis.source = AxisSource::Memory { address, storage: DataMode::U8, signed: false, factor: 1., offset: 0., formula: None };
        }
        if rng.one_in(25) {
            // Two fields of the same words: apart, or sharing a bit.
            let mut high = m.clone();
            m.bits = Some(BitField { offset: 0, width: 4 });
            high.bits = Some(BitField { offset: if rng.one_in(3) { 3 } else { 4 }, width: 4 });
            high.name = format!("map {n} high");
            maps.push(m);
            maps.push(high);
        } else {
            maps.push(m);
        }
    }
    maps
}

/// A plan over a few thousand maps, recorded whole: any change in what it
/// skips, writes, names or reports first changes the hash.
#[test]
fn a_crowded_plan_keeps_its_items_names_and_first_clashes() {
    use sha2::{Digest, Sha256};
    let mut rng = Seeded(12);
    let maps = crowd(&mut rng, 4000);

    let base: Vec<u8> = (0..IMAGE_LEN).map(|_| if rng.one_in(60) { 0 } else { 1 + rng.below(120) as u8 }).collect();
    let mut edited = base.clone();
    for byte in &mut edited[..CELLS_END as usize] {
        if rng.one_in(2) {
            *byte = byte.wrapping_add(1 + rng.below(9) as u8);
        }
    }
    let mut current = base.clone();
    for byte in &mut current[..CELLS_END as usize] {
        if rng.one_in(9) {
            *byte = byte.wrapping_add(1);
        }
    }
    let (donor_original, donor_edited, recipient_current) = (Image::new(base), Image::new(edited), Image::new(current));
    let s = sides(&donor_original, &donor_edited, &donor_original, &recipient_current);

    let mut chosen: Vec<usize> = (0..900).map(|_| rng.below(maps.len() as u64) as usize).collect();
    // Some maps twice, and both fields of some words.
    for i in 0..30 {
        chosen.push(chosen[i * 7]);
    }
    let pairs: Vec<usize> = (0..maps.len()).filter(|&i| maps[i].name.ends_with("high")).take(20).collect();
    chosen.extend(pairs.iter().flat_map(|&i| [i - 1, i]));
    let items: Vec<PlanItem> = chosen
        .iter()
        .enumerate()
        .map(|(n, &i)| {
            let mode = [Mode::Absolute, Mode::Difference, Mode::Percent][n % 3];
            let mut options = Options::new(mode).axes(AxisPolicy::ByIndex).review_units(true);
            // Some keep only one direction, so twins can share no cell or have none.
            if n % 11 == 0 {
                options = options.only(n % 2 == 0, n % 2 == 1);
            }
            PlanItem { donor: &maps[i], recipient: (n % 97 != 5).then_some(&maps[i]), options }
        })
        .collect();

    let p = plan(&items, &s, &maps);

    let count = |f: fn(&SkipReason) -> bool| p.skipped.iter().filter(|k| f(&k.reason)).count();
    let overlaps = count(|r| matches!(r, SkipReason::Overlap { .. }));
    let axis_writes = count(|r| matches!(r, SkipReason::WritesAxisOf(_)));
    let shared = p.planned.iter().filter(|i| !i.shared_axes.is_empty()).count();
    let first_overlap = p.skipped.iter().find(|k| matches!(k.reason, SkipReason::Overlap { .. })).map(|k| (k.index, k.reason.to_string()));
    let first_axis = p.skipped.iter().find(|k| matches!(k.reason, SkipReason::WritesAxisOf(_))).map(|k| (k.index, k.reason.to_string()));
    let text = format!("{p:?}");
    let hash: String = Sha256::digest(text.as_bytes()).iter().map(|b| format!("{b:02x}")).collect();
    let got = format!(
        "planned {} skipped {} overlaps {overlaps} axis writes {axis_writes} shared {shared}\n{}\n{first_overlap:?}\n{first_axis:?}\n{hash}",
        p.planned.len(),
        p.skipped.len(),
        p.summary()
    );
    assert_eq!(
        got,
        [
            "planned 633 skipped 337 overlaps 281 axis writes 17 shared 332",
            "633 maps to import, 337 skipped; import changes: 633 maps: 3629 cells change",
            r#"Some((0, "its bytes 1E878h–1E879h overlap item 901 of this import"))"#,
            r#"Some((34, "its values are axis breakpoints of map 2893"))"#,
            "460626828b377918ea9f032d574ad0e553d939f80a46e07cdc99b6e35e97e059",
        ]
        .join("\n")
    );
}
