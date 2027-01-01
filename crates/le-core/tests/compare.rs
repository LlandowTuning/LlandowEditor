//! Compare core: alignment, offsets, differences at an
//! offset, signed cell differences, map matching by every route, and the
//! donor rows. Hand-made data first, then Volvo ME7 files of your own, named
//! by environment variables, when they are set (read only; a shifted copy is
//! written to a temp folder).

use std::fs;
use std::path::PathBuf;

use le_core::compare::{self, Direction, How, MapMatch, RowFilter};
use le_core::maps::{AxisSource, MapDef, Pack};
use le_core::{DataMode, ltdef, synthetic_image};
use sha2::{Digest, Sha256};

/// Bytes with no structure, so every window is placeable.
fn noise(len: usize, seed: u64) -> Vec<u8> {
    let mut s = seed | 1;
    (0..len)
        .map(|_| {
            s ^= s << 13;
            s ^= s >> 7;
            s ^= s << 17;
            (s >> 24) as u8
        })
        .collect()
}

// ---------------------------------------------------------------------------
// Alignment
// ---------------------------------------------------------------------------

#[test]
fn positions_map_across_files_of_different_lengths() {
    assert_eq!(compare::map_a_to_b(0x10, 0, 100), Some(0x10));
    assert_eq!(compare::map_a_to_b(-5, 4, 100), None, "before the start of B");
    assert_eq!(compare::map_a_to_b(-5, 5, 100), Some(0));
    assert_eq!(compare::map_a_to_b(10, 89, 100), Some(99));
    assert_eq!(compare::map_a_to_b(10, 90, 100), None, "past the end of B");
    assert_eq!(compare::map_b_to_a(10, 99, 1000), Some(89));
    assert_eq!(compare::map_a_to_b(i64::MAX, usize::MAX, 100), None);
    let al = compare::Alignment { offset: -3 };
    assert_eq!(al.a_to_b(3, 10), Some(0));
    assert_eq!(al.b_to_a(9, 10), None, "B's 9 is A's 12, past A's end");
    assert_eq!(compare::matched_range(-5, 100, 50), 5..55);
    assert_eq!(compare::matched_range(20, 100, 50), 0..30);
    assert_eq!(compare::matched_range(200, 100, 50), 0..0);
    assert_eq!(compare::matched_range(-200, 100, 50), 100..100);
}

// ---------------------------------------------------------------------------
// best_offset
// ---------------------------------------------------------------------------

#[test]
fn best_offset_finds_a_shift_even_with_changes_in_the_window() {
    let a = synthetic_image(1 << 20, 3);
    let shift = 0x1234usize;
    let mut b = noise(shift, 9);
    b.extend_from_slice(&a);
    b.extend_from_slice(&noise(0x777, 10));
    // The synthetic image repeats its tables, so a window may fit several
    // places equally; the true shift is always among them.
    let mut placed = 0;
    for around in (0x800..a.len() - 0x800).step_by(0x9_1A3) {
        let c = compare::best_offset(&a, &b, around, 512, 1 << 20);
        // Empty, or a table repeating more often than the list holds.
        if c.is_empty() || (c.len() == compare::MAX_CANDIDATES && c.iter().all(|x| x.score == 1.0)) {
            continue;
        }
        assert!(c.iter().any(|c| c.offset == shift as i64 && c.score == 1.0), "around {around:#x}: {c:?}");
        placed += 1;
    }
    assert!(placed >= 6, "most windows of the synthetic image are placeable ({placed})");
    // Bytes that do not repeat: exactly one answer.
    let n = noise(1 << 20, 4);
    let mut nb = noise(shift, 9);
    nb.extend_from_slice(&n);
    for around in (0x800..n.len() - 0x800).step_by(0x9_1A3) {
        let c = compare::best_offset(&n, &nb, around, 512, 1 << 20);
        assert_eq!(c, vec![compare::Candidate { offset: shift as i64, score: 1.0 }], "around {around:#x}");
    }

    // A tuned map in the window: fewer equal bytes, same offset.
    let a_noise = noise(1 << 16, 5);
    let mut b_noise = noise(shift, 6);
    b_noise.extend_from_slice(&a_noise);
    for x in &mut b_noise[0x8000 + shift - 40..0x8000 + shift + 40] {
        *x = x.wrapping_add(7);
    }
    let c = compare::best_offset(&a_noise, &b_noise, 0x8000, 512, 1 << 16);
    assert_eq!(c[0].offset, shift as i64);
    assert!(c[0].score > 0.8 && c[0].score < 1.0, "{:?}", c[0]);

    // Out of reach: the shift is larger than allowed.
    assert!(compare::best_offset(&a_noise, &b_noise, 0x8000, 512, 0x1000).iter().all(|c| c.offset != shift as i64));
    // Erased flash cannot be placed.
    assert!(compare::best_offset(&[0xFF; 4096], &[0xFF; 4096], 2048, 512, 4096).is_empty());
}

#[test]
fn a_repeated_pattern_gives_several_candidates() {
    let pattern = noise(256, 77);
    let mut a = vec![0xFFu8; 0x8000];
    a[0x1000..0x1100].copy_from_slice(&pattern);
    let mut b = vec![0xFFu8; 0x8000];
    for at in [0x0800, 0x3000, 0x5000] {
        b[at..at + 256].copy_from_slice(&pattern);
    }
    let c = compare::best_offset(&a, &b, 0x1080, 256, 0x8000);
    let offsets: Vec<i64> = c.iter().map(|c| c.offset).collect();
    assert_eq!(offsets, vec![-0x800, 0x2000, 0x4000], "every copy, equal scores, nearest zero first");
    assert!(c.iter().all(|c| c.score == 1.0));
    // Searching near another offset puts that one first.
    let c = compare::best_offset_near(&a, &b, 0x1080, 256, 0x4100, 0x8000);
    assert_eq!(c[0].offset, 0x4000);
}

// ---------------------------------------------------------------------------
// region_offsets and diff_runs
// ---------------------------------------------------------------------------

#[test]
fn region_offsets_follow_code_that_moved_by_different_amounts() {
    let a = noise(0x30000, 21);
    // B: a's first 0x10000, 0x100 inserted, the next 0x10000, 0x40 more inserted, the rest.
    let mut b = a[..0x10000].to_vec();
    b.extend_from_slice(&noise(0x100, 22));
    b.extend_from_slice(&a[0x10000..0x20000]);
    b.extend_from_slice(&noise(0x40, 23));
    b.extend_from_slice(&a[0x20000..]);
    let r = compare::region_offsets(&a, &b);
    let offsets: Vec<i64> = r.iter().map(|r| r.offset).collect();
    assert_eq!(offsets, vec![0, 0x100, 0x140], "{r:?}");
    assert!(r[0].a.start < 0x100 && r[0].a.end <= 0x10000 && r[0].a.end > 0xFF00);
    assert!(r.iter().all(|r| r.anchors > 900));
    assert_eq!(compare::offset_at(&r, 0x1_5000), Some(0x100));
    assert_eq!(compare::offset_at(&r, 0x2_FFFF), Some(0x140));
    assert!(compare::region_offsets(&a, &[]).is_empty());
}

#[test]
fn diff_runs_at_an_offset_are_in_a_positions_and_skip_unmatched_bytes() {
    let a = noise(4096, 31);
    // B starts at A's 0x100 (offset -0x100) and is shorter.
    let mut b = a[0x100..0xF00].to_vec();
    for at in [0x200usize, 0x201, 0x800] {
        b[at - 0x100] ^= 0x55;
    }
    let d = compare::diff_runs(&a, &b, -0x100);
    assert_eq!(d.matched, 0x100..0xF00);
    assert_eq!(d.diffs.runs(), &[0x200..0x202, 0x800..0x801]);
    // Lined up wrongly, nearly everything differs, but only where matched.
    let d = compare::diff_runs(&a, &b, 0);
    assert_eq!(d.matched, 0..0xE00);
    assert!(d.diffs.bytes() > 0xD00 && d.diffs.runs().last().unwrap().end <= 0xE00);
    // No overlap at all.
    let d = compare::diff_runs(&a, &b, 10_000);
    assert!(d.matched.is_empty() && d.diffs.is_empty());
}

// ---------------------------------------------------------------------------
// Cell differences
// ---------------------------------------------------------------------------

#[test]
fn cell_deltas_are_signed_in_map_units_and_shade_by_direction() {
    // A 2×2 16-bit HiLo map at 0x10 with factor 0.5; B holds it 4 bytes later.
    let mut map = MapDef::new("m", "e", 0x10, 2, 2, DataMode::U16HiLo);
    map.factor = 0.5;
    let mut a = vec![0u8; 0x40];
    let mut b = vec![0u8; 0x40];
    for (i, (va, vb)) in [(100u16, 100u16), (100, 120), (200, 150), (7, 7)].into_iter().enumerate() {
        a[0x10 + 2 * i..0x12 + 2 * i].copy_from_slice(&va.to_be_bytes());
        b[0x14 + 2 * i..0x16 + 2 * i].copy_from_slice(&vb.to_be_bytes());
    }
    let d = compare::cell_delta(&map, &a, &b, 4);
    assert_eq!(d, vec![Some(0.0), Some(10.0), Some(-25.0), Some(0.0)]);
    // Past the end of B: no value.
    let d = compare::cell_delta(&map, &a, &b, 0x2C);
    assert_eq!(d, vec![Some(-50.0), Some(-50.0), None, None]);

    let span = compare::value_span(&map, &a, &b, 4);
    assert_eq!(span, 100.0 - 3.5, "smallest 3.5 to largest 100 over both sides");
    assert_eq!(compare::type_span(&map), 65535.0 * 0.5);
    let up = compare::shade(Some(10.0), 100.0);
    assert_eq!((up.direction, up.strength), (Direction::Higher, 0.1));
    let down = compare::shade(Some(-250.0), 100.0);
    assert_eq!((down.direction, down.strength), (Direction::Lower, 1.0));
    assert_eq!(compare::shade(Some(0.0), 100.0).direction, Direction::Same);
    assert_eq!(compare::shade(None, 100.0).strength, 0.0);
    assert!(compare::shade(Some(1e-9), 100.0).strength > 0.0, "any difference shows");
}

// ---------------------------------------------------------------------------
// Map matching
// ---------------------------------------------------------------------------

const OFF: i64 = 0x300;

/// A image with a 4×3 16-bit table at 0x1000 whose X axis is stored at
/// 0x0F00, a 12-cell curve at 0x2000 with no axis, a single value at 0x3000;
/// B is A moved by `OFF`.
fn fixture() -> (Vec<u8>, Vec<u8>, Vec<MapDef>) {
    let mut a = noise(0x4000, 41);
    // Breakpoints that rise.
    for i in 0..4u16 {
        a[0x0F00 + 2 * i as usize..0x0F02 + 2 * i as usize].copy_from_slice(&(1000 + 500 * i).to_be_bytes());
    }
    let mut table = MapDef::new("Ignition", "e", 0x1000, 4, 3, DataMode::U16HiLo);
    table.symbol = "KFZW".into();
    table.x_axis.source =
        AxisSource::Memory { address: 0x0F00, storage: DataMode::U16HiLo, signed: false, factor: 1.0, offset: 0.0, formula: None };
    let mut curve = MapDef::new("Lambda curve", "e", 0x2000, 12, 1, DataMode::U8);
    curve.symbol = "KLAM".into();
    let value = MapDef::new("Limit", "e", 0x3000, 1, 1, DataMode::U16HiLo);
    let mut b = noise(OFF as usize, 42);
    b.extend_from_slice(&a);
    (a, b, vec![table, curve, value])
}

fn moved_with_new_id(m: &MapDef, delta: i64) -> MapDef {
    let mut x = compare::moved(m, delta).unwrap();
    x.map_id = le_core::maps::new_id();
    x
}

/// A map of B at `OFF + extra`, its axis where the offset puts A's axis (so
/// the breakpoints read the same).
fn b_map_at(m: &MapDef, extra: i64) -> MapDef {
    let mut x = moved_with_new_id(m, OFF);
    x.address = (x.address as i64 + extra) as u64;
    x
}

fn one(a_maps: &[MapDef], b_maps: &[MapDef], a: &[u8], b: &[u8]) -> MapMatch {
    compare::match_maps(&a_maps[..1], b_maps, a, b, OFF).remove(0)
}

#[test]
fn matching_by_id_symbol_and_name() {
    let (a, b, maps) = fixture();
    let t = &maps[0];

    // Same ID: the pack was copied between the projects.
    let same_id = compare::moved(t, OFF).unwrap();
    let m = one(&maps, std::slice::from_ref(&same_id), &a, &b);
    assert_eq!((m.how, m.b.unwrap().map, m.b.unwrap().address, m.same_structure), (How::ById, Some(0), 0x1300, true));

    // Same symbol, another name and ID.
    let mut sym = b_map_at(t, 0x40);
    sym.name = "Zündwinkel".into();
    let m = one(&maps, &[sym], &a, &b);
    assert_eq!((m.how, m.b.unwrap().address), (How::BySymbol, 0x1340));

    // Same name, no symbol.
    let mut named = moved_with_new_id(t, OFF);
    named.symbol.clear();
    let m = one(&maps, &[named], &a, &b);
    assert_eq!((m.how, m.b.unwrap().address), (How::ByName, 0x1300));
}

#[test]
fn a_name_alone_never_matches_when_the_structure_differs() {
    let (a, mut b, maps) = fixture();
    let t = &maps[0];
    // B's map of that name and symbol has another size.
    let mut wider = moved_with_new_id(t, OFF);
    wider.columns = 5;
    // And A's bytes are not in B, so nothing else finds it either.
    for x in &mut b[0x1200..0x1400] {
        *x = !*x;
    }
    let m = one(&maps, std::slice::from_ref(&wider), &a, &b);
    assert_eq!(m.how, How::StructureDiffers);
    assert_eq!(m.b.map(|p| p.address), Some(0x1300), "the one map of that name is shown");
    assert!(!m.same_structure);

    // Same size but other axis breakpoints: also a different structure.
    let (a, b, maps) = fixture();
    let mut other_axis = moved_with_new_id(&maps[0], OFF);
    other_axis.x_axis.source = AxisSource::Fixed { values: vec![1.0, 2.0, 3.0, 4.0] };
    let m = one(&maps, &[other_axis], &a, &b);
    assert_eq!(m.how, How::ByBytes, "the name is passed over; the bytes still find it");
    assert_eq!(m.b.unwrap(), compare::BPlace { map: None, address: 0x1300 });
}

#[test]
fn matching_by_structure_and_by_bytes() {
    let (a, b, maps) = fixture();
    // A map of B with no name in common, the same structure, a little past
    // where the offset puts it.
    let mut anon = moved_with_new_id(&maps[1], OFF + 0x20);
    anon.name = "Unnamed 1".into();
    anon.symbol.clear();
    let m = compare::match_maps(&maps[1..2], &[anon], &a, &b, OFF).remove(0);
    assert_eq!((m.how, m.b.unwrap().address, m.b.unwrap().map), (How::ByStructure, 0x2320, Some(0)));

    // No maps in B: the table is found by its axis and its bytes, the curve
    // by its bytes; even with the offset a little wrong.
    let ms = compare::match_maps(&maps, &[], &a, &b, OFF - 6);
    assert_eq!((ms[0].how, ms[0].b.unwrap().address), (How::ByBytes, 0x1300));
    assert_eq!((ms[1].how, ms[1].b.unwrap().address), (How::ByBytes, 0x2300));
    // A single 16-bit value is too little to place by bytes.
    assert_eq!(ms[2].how, How::NotFound);
    assert!(ms[2].b.is_none());
}

/// The axis is in the file, the cells are not all: unmatched, not a panic.
#[test]
fn a_map_whose_cells_run_past_the_end_of_the_file_is_not_found() {
    let bytes = noise(64, 7);
    let mut m = MapDef::new("Cut off", "e", 56, 8, 2, DataMode::U8);
    m.x_axis.source = AxisSource::Memory { address: 8, storage: DataMode::U8, signed: false, factor: 1.0, offset: 0.0, formula: None };
    let mut longer = bytes.clone();
    longer.extend(noise(64, 8));
    for b in [&bytes, &longer] {
        let found = compare::match_maps(std::slice::from_ref(&m), &[], &bytes, b, 0).remove(0);
        assert_eq!((found.how, found.b), (How::NotFound, None));
    }
    // One row fewer fits, and is found by its bytes.
    m.rows = 1;
    let found = compare::match_maps(std::slice::from_ref(&m), &[], &bytes, &longer, 0).remove(0);
    assert_eq!((found.how, found.b.map(|p| p.address)), (How::ByBytes, Some(56)));
}

#[test]
fn a_map_with_other_stock_values_is_found_by_its_axis() {
    let (a, mut b, maps) = fixture();
    // B's table holds other values in every cell (another stock
    // calibration); its axis is where the offset puts A's.
    for x in &mut b[0x1300..0x1318] {
        *x = !*x;
    }
    let m = compare::match_maps(&maps[..1], &[], &a, &b, OFF).remove(0);
    assert_eq!((m.how, m.b.unwrap().address), (How::ByAxis, 0x1300));
    assert!(m.how.is_found() && m.how.is_weak() && m.same_structure);
    assert_eq!(m.how.label(), "by axis");
    // The routes before it still win when they can.
    let m = compare::match_maps(&maps[..1], &[], &a, &a, 0).remove(0);
    assert_eq!(m.how, How::ByBytes);
    assert!(!m.how.is_weak());

    // The offset a little wrong: the axis still places it.
    let m = compare::match_maps(&maps[..1], &[], &a, &b, OFF - 6).remove(0);
    assert_eq!((m.how, m.b.unwrap().address), (How::ByAxis, 0x1300));

    // A curve with no axis stored apart has nothing to place it by.
    for x in &mut b[0x2300..0x230C] {
        *x = !*x;
    }
    let m = compare::match_maps(&maps[1..2], &[], &a, &b, OFF).remove(0);
    assert_eq!(m.how, How::NotFound);
}

#[test]
fn an_axis_match_needs_the_axis_unchanged_and_one_clear_place() {
    let (a, mut b, maps) = fixture();
    for x in &mut b[0x1300..0x1318] {
        *x = !*x;
    }
    // A second copy of the axis nearby: the one where the offset puts it is
    // chosen, the other kept as an alternative.
    let axis = a[0x0F00..0x0F08].to_vec();
    let decoy = 0x0F00 + OFF as usize + 0x400;
    b[decoy..decoy + 8].copy_from_slice(&axis);
    let m = compare::match_maps(&maps[..1], &[], &a, &b, OFF).remove(0);
    assert_eq!((m.how, m.b.unwrap().address), (How::ByAxis, 0x1300));
    assert_eq!(m.alternatives.iter().map(|p| p.address).collect::<Vec<_>>(), vec![0x1700]);
    // With the offset off, neither is where it puts the map: ambiguous.
    let m = compare::match_maps(&maps[..1], &[], &a, &b, OFF + 0x200).remove(0);
    assert_eq!(m.how, How::Ambiguous);
    assert_eq!(m.alternatives.len(), 2);

    // The axis itself changed in B: not found.
    let (a, mut b, maps) = fixture();
    for x in &mut b[0x1300..0x1318] {
        *x = !*x;
    }
    b[0x0F00 + OFF as usize + 3] ^= 0x55;
    let m = compare::match_maps(&maps[..1], &[], &a, &b, OFF).remove(0);
    assert_eq!(m.how, How::NotFound);
}

#[test]
fn an_axis_copied_elsewhere_does_not_mislead_by_bytes() {
    let (a, mut b, maps) = fixture();
    // A second copy of the axis nearby in B, with other bytes after it.
    let axis = a[0x0F00..0x0F08].to_vec();
    let decoy = 0x0F00 + OFF as usize + 0x400;
    b[decoy..decoy + 8].copy_from_slice(&axis);
    let m = compare::match_maps(&maps[..1], &[], &a, &b, OFF).remove(0);
    assert_eq!((m.how, m.b.unwrap().address), (How::ByBytes, 0x1300));
    assert!(m.alternatives.is_empty());
}

#[test]
fn several_equal_places_are_ambiguous_unless_one_is_where_the_offset_puts_it() {
    let (a, b, maps) = fixture();
    let t = &maps[0];
    let mut x = b_map_at(t, 0x10);
    let mut y = b_map_at(t, -0x10);
    x.symbol.clear();
    y.symbol.clear();
    let m = one(&maps, &[x.clone(), y.clone()], &a, &b);
    assert_eq!(m.how, How::Ambiguous);
    assert!(m.b.is_none());
    let mut alts: Vec<u64> = m.alternatives.iter().map(|p| p.address).collect();
    alts.sort();
    assert_eq!(alts, vec![0x12F0, 0x1310]);

    // One of them exactly at the offset: that one, the other kept as an alternative.
    let exact = {
        let mut e = moved_with_new_id(t, OFF);
        e.symbol.clear();
        e
    };
    let m = one(&maps, &[x, exact, y], &a, &b);
    assert_eq!((m.how, m.b.unwrap().address, m.b.unwrap().map), (How::ByName, 0x1300, Some(1)));
    assert_eq!(m.alternatives.len(), 2);

    // The same bytes twice in B, neither at the offset: ambiguous by bytes.
    let mut a2 = noise(0x2000, 51);
    let pattern = a2[0x800..0x820].to_vec();
    let mut b2 = noise(0x2000, 52);
    b2[0x840..0x860].copy_from_slice(&pattern);
    b2[0x7C0..0x7E0].copy_from_slice(&pattern);
    a2[0x800..0x820].copy_from_slice(&pattern);
    let curve = MapDef::new("c", "e", 0x800, 32, 1, DataMode::U8);
    let m = compare::match_maps(std::slice::from_ref(&curve), &[], &a2, &b2, 0).remove(0);
    assert_eq!(m.how, How::Ambiguous);
    assert_eq!(m.alternatives.len(), 2);
}

#[test]
fn matching_by_the_regions_offset_per_map() {
    let (a, mut b, maps) = fixture();
    // Everything from B's 0x2000 on moves 0x80 further.
    b.splice(0x2000..0x2000, noise(0x80, 61));
    let regions = compare::region_offsets(&a, &b);
    let ms = compare::match_maps_with(&maps, &[], &a, &b, |m| compare::offset_at(&regions, m.address as usize).unwrap_or(0));
    assert_eq!(ms[0].b.unwrap().address, 0x1300);
    assert_eq!(ms[1].b.unwrap().address, 0x2380);
}

// ---------------------------------------------------------------------------
// Donor rows
// ---------------------------------------------------------------------------

#[test]
fn each_definition_decodes_its_own_cells_and_reference_independently_of_the_bytes() {
    let mut a = MapDef::new("Velocity", "e", 0, 2, 1, DataMode::U8);
    a.unit = "km/h".into();
    let mut b = compare::moved(&a, 1).unwrap();
    b.factor = 2.0;
    let a_maps = [a];
    let b_maps = [b];
    let am = [20, 30];
    let matches = compare::match_maps(&a_maps, &b_maps, &am, &[0, 10, 15], 0);
    let row = |bytes: &[u8]| {
        compare::donor_changes_with_maps(&a_maps, &b_maps, &matches, &am, Some(&[40, 60]), bytes, Some(&[0, 10, 15])).remove(0)
    };
    let same_bytes = row(&[0, 20, 30]);
    assert_eq!(same_bytes.equal_bytes, Some(true));
    assert_eq!(same_bytes.b_equals_a, Some(false));
    assert_eq!(same_bytes.b_equals_a_ref, Some(true));
    assert_eq!(same_bytes.changed_in_b, Some(2));
    assert_eq!((same_bytes.max_abs_delta, same_bytes.max_pct_delta), (Some(30.), Some(100.)));
    assert!(RowFilter::DifferentBetweenSides.keeps(&same_bytes));
    assert!(!RowFilter::DifferentBytes.keeps(&same_bytes));
    let same_values = row(&[0, 10, 15]);
    assert_eq!(same_values.equal_bytes, Some(false));
    assert_eq!(same_values.b_equals_a, Some(true));
    assert_eq!(same_values.b_equals_a_ref, Some(false));
    assert_eq!(same_values.max_abs_delta, Some(0.));
    assert!(!RowFilter::DifferentBetweenSides.keeps(&same_values));
    assert!(RowFilter::DifferentBytes.keeps(&same_values));
    let truncated = row(&[0, 10]);
    assert_eq!((truncated.equal_bytes, truncated.b_equals_a), (None, None));
}

#[test]
fn bytes_exclude_padding_but_include_whole_packed_words_and_independently_stored_axes() {
    let mut a = MapDef::new("Field", "e", 0, 2, 1, DataMode::U8);
    a.cell_stride = 1;
    a.bits = Some(le_core::maps::BitField { offset: 0, width: 4 });
    a.x_axis.source = AxisSource::Memory { address: 3, storage: DataMode::U8, signed: false, factor: 1., offset: 0., formula: None };
    let mut b = a.clone();
    b.x_axis.source = AxisSource::Memory { address: 5, storage: DataMode::U8, signed: false, factor: 2., offset: 0., formula: None };
    let left = [3, 99, 4, 10, 20];
    let right = [3, 5, 4, 0, 0, 5, 10];
    let row = |b: &MapDef, bytes: &[u8]| {
        let am = std::slice::from_ref(&a);
        let bm = std::slice::from_ref(b);
        let matches = compare::match_maps(am, bm, &left, bytes, 0);
        compare::donor_changes_with_maps(am, bm, &matches, &left, None, bytes, None).remove(0)
    };
    let moved = row(&b, &right);
    assert_eq!((moved.equal_bytes, moved.b_equals_a), (Some(false), Some(true)));
    let padded = row(&a, &[3, 9, 4, 10, 20]);
    assert_eq!((padded.equal_bytes, padded.b_equals_a), (Some(true), Some(true)));
    let packed = row(&a, &[0xF3, 9, 4, 10, 20]);
    assert_eq!((packed.equal_bytes, packed.b_equals_a), (Some(false), Some(true)));
}

#[test]
fn comparison_converts_compatible_units_and_withholds_values_for_incompatible_axes() {
    let mut a = MapDef::new("Pressure", "e", 0, 2, 1, DataMode::U8);
    a.unit = "bar".into();
    a.x_axis.source = AxisSource::Fixed { values: vec![10., 20.] };
    a.x_axis.unit = "rpm".into();
    let mut b = a.clone();
    b.unit = "kPa".into();
    let row = |b: &MapDef| {
        let am = std::slice::from_ref(&a);
        let bm = std::slice::from_ref(b);
        let matches = compare::match_maps(am, bm, &[1, 2], &[100, 200], 0);
        compare::donor_changes_with_maps(am, bm, &matches, &[1, 2], None, &[100, 200], None).remove(0)
    };
    let converted = row(&b);
    assert_eq!((converted.b_equals_a, converted.max_abs_delta), (Some(true), Some(0.)));
    assert!(converted.unit_note.unwrap().contains("kPa"));
    b.x_axis.unit = "kPa".into();
    let refused = row(&b);
    assert_eq!((refused.b_equals_a, refused.max_abs_delta), (None, None));
    assert!(refused.unit_issue.unwrap().contains("rpm"));
}

#[test]
fn donor_rows_count_axis_only_changes_on_either_side_at_the_correct_addresses() {
    let (a_ref, mut b_ref, maps) = fixture();
    let mut a_cur = a_ref.clone();
    a_cur[0x0F01] ^= 1;
    let matches = compare::match_maps(&maps[..1], &[], &a_ref, &b_ref, OFF);
    let row = compare::donor_changes(&maps, &matches, &a_cur, Some(&a_ref), &b_ref, Some(&b_ref)).remove(0);
    assert_eq!((row.changed_in_a, row.axes_changed_in_a), (Some(0), Some(true)));
    assert!(RowFilter::ChangedInA.keeps(&row));
    assert!(RowFilter::DifferentBetweenSides.keeps(&row));
    assert_eq!(row.b_equals_a_ref, Some(true));

    // B's cells move again, independently of the stored X axis.
    let b_maps = [b_map_at(&maps[0], 0x40)];
    b_ref.copy_within(0x1300..0x1318, 0x1340);
    let matches = compare::match_maps(&maps[..1], &b_maps, &a_ref, &b_ref, OFF);
    let mut b_cur = b_ref.clone();
    b_cur[0x1201] ^= 1;
    let row = compare::donor_changes_with_maps(&maps, &b_maps, &matches, &a_cur, Some(&a_ref), &b_cur, Some(&b_ref)).remove(0);
    assert_eq!((row.changed_in_b, row.axes_changed_in_b), (Some(0), Some(true)));
    assert_eq!((row.b_equals_a_ref, row.b_equals_a), (Some(false), Some(true)));
    assert!(!RowFilter::DifferentBetweenSides.keeps(&row));
}

#[test]
fn donor_rows_show_what_the_tune_changed_and_whether_it_applies() {
    let (a_ref, b_ref, mut maps) = fixture();
    // Use a ratio-scale output for the percentage assertion. Leave the
    // curve unlabelled to check that its absolute change still appears.
    maps[0].name = "Torque".into();
    maps[0].symbol.clear();
    maps[0].unit = "Nm".into();
    maps[0].x_axis.unit = "rpm".into();
    // The donor's tune: the table +10 in every cell, the curve left alone.
    let mut a_cur = a_ref.clone();
    for r in 0..3 {
        for c in 0..4 {
            let at = maps[0].cell_offset(r, c);
            let v = u16::from_be_bytes([a_cur[at], a_cur[at + 1]]).wrapping_add(10);
            a_cur[at..at + 2].copy_from_slice(&v.to_be_bytes());
        }
    }
    // The recipient already has its curve changed, by 1 in one cell.
    let mut b_cur = b_ref.clone();
    b_cur[0x2300 + 2] = b_cur[0x2302].wrapping_add(1);

    let matches = compare::match_maps(&maps, &[], &a_ref, &b_ref, OFF);
    let rows = compare::donor_changes(&maps, &matches, &a_cur, Some(&a_ref), &b_cur, Some(&b_ref));
    assert_eq!(rows.len(), 3);

    let t = &rows[0];
    assert_eq!((t.changed_in_a, t.axes_changed_in_a, t.changed_in_b), (Some(12), Some(false), Some(0)));
    assert_eq!((t.b_equals_a_ref, t.b_equals_a), (Some(true), Some(false)), "stock in B: the change applies cleanly");
    assert_eq!(t.max_abs_delta, Some(10.0));
    assert!(t.max_pct_delta.unwrap() > 0.0);

    let c = &rows[1];
    assert_eq!((c.changed_in_a, c.changed_in_b), (Some(0), Some(1)));
    assert_eq!((c.b_equals_a_ref, c.b_equals_a), (Some(false), Some(false)));
    assert_eq!(c.max_abs_delta, Some(1.0));
    assert_eq!(c.max_pct_delta, None);
    assert!(c.unit_note.as_deref().is_some_and(|s| s.contains("No unit labels")));

    let v = &rows[2];
    assert_eq!(v.how, How::NotFound);
    assert_eq!((v.b_equals_a, v.max_abs_delta), (None, None));

    let kept = |f: RowFilter| rows.iter().filter(|r| f.keeps(r)).map(|r| r.a).collect::<Vec<_>>();
    assert_eq!(kept(RowFilter::default()), vec![0]);
    assert_eq!(kept(RowFilter::DifferentBetweenSides), vec![0, 1]);
    assert_eq!(kept(RowFilter::NotFoundInB), vec![2]);
    assert_eq!(kept(RowFilter::All).len(), 3);

    // With no reference on A, nothing is known about A's changes.
    let rows = compare::donor_changes(&maps, &matches, &a_cur, None, &b_cur, None);
    assert_eq!((rows[0].changed_in_a, rows[0].b_equals_a_ref, rows[0].changed_in_b), (None, None, None));
    assert_eq!(rows[0].b_equals_a, Some(false));
}

// ---------------------------------------------------------------------------
// Real data: Volvo ME7 files of your own (read only)
// ---------------------------------------------------------------------------

/// The files these tests read are your own: each is named by an environment
/// variable, and the test skips when it is not set (nothing private is in the
/// repository). Here, a Volvo ME7 file and its native definition pack.
const PRIVATE_DATA: &str = "set LLANDOWEDITOR_TEST_ME7_BIN and LLANDOWEDITOR_TEST_ME7_LTDEF (and, for the last test, LLANDOWEDITOR_TEST_OTHER_BIN and LLANDOWEDITOR_TEST_OTHER_LTDEF) to run it";

fn private_file(var: &str) -> std::io::Result<Vec<u8>> {
    std::fs::read(std::env::var_os(var).ok_or_else(|| std::io::Error::other(format!("{var} is not set")))?)
}

fn volvo() -> Option<(Vec<u8>, Pack)> {
    private_pair("ME7")
}

fn other_car() -> Option<(Vec<u8>, Pack)> {
    private_pair("OTHER")
}

fn private_pair(name: &str) -> Option<(Vec<u8>, Pack)> {
    let bin = private_file(&format!("LLANDOWEDITOR_TEST_{name}_BIN")).ok()?;
    let def = private_file(&format!("LLANDOWEDITOR_TEST_{name}_LTDEF")).ok()?;
    let element = ltdef::ElementInfo {
        element_id: "e".into(),
        name: name.into(),
        length: bin.len() as u64,
        sha256: format!("{:x}", Sha256::digest(&bin)),
    };
    let result = ltdef::read(&def, &[element], Some(&bin)).unwrap();
    assert!(!matches!(result.placement.fit, ltdef::Fit::Different(_)));
    assert!(result.imported.skipped.is_empty());
    Some((bin, result.imported.pack))
}

/// A folder for one test's files, removed when dropped.
struct Temp(PathBuf);

impl Temp {
    fn new() -> Temp {
        let n = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
        let dir = std::env::temp_dir().join(format!("lt-compare-test-{}-{n}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        Temp(dir)
    }
}

impl Drop for Temp {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn real_file_shifted_copy_is_lined_up_and_its_maps_found() {
    let Some((a, pack)) = volvo() else {
        eprintln!("skipped: {PRIVATE_DATA}");
        return;
    };
    // The shifted copy: 0x800 bytes in front, and 0x40 more inserted at 0x48000.
    let mut shifted = noise(0x800, 71);
    shifted.extend_from_slice(&a[..0x48000]);
    shifted.extend_from_slice(&noise(0x40, 72));
    shifted.extend_from_slice(&a[0x48000..]);
    let tmp = Temp::new();
    let path = tmp.0.join("shifted.bin");
    fs::write(&path, &shifted).unwrap();
    let b = fs::read(&path).unwrap();

    // best_offset around maps that sit before the insert.
    let mut placed = 0;
    for m in pack.maps.iter().filter(|m| (m.address as usize) < 0x47000).step_by(25) {
        let c = compare::best_offset(&a, &b, m.address as usize, 512, 1 << 20);
        if let Some(top) = c.first() {
            assert_eq!((top.offset, top.score), (0x800, 1.0), "{} at {:#x}", m.name, m.address);
            placed += 1;
        }
    }
    assert!(placed >= 10, "{placed}");

    // region_offsets: the two shifts.
    let r = compare::region_offsets(&a, &b);
    let big: Vec<i64> = r.iter().filter(|r| r.anchors > 50).map(|r| r.offset).collect();
    assert!(big.contains(&0x800) && big.contains(&0x840), "{r:?}");
    assert!(r.iter().all(|r| r.offset == 0x800 || r.offset == 0x840), "no stray regions: {r:?}");

    // No maps in B: found by bytes at the right place, never at a wrong one.
    let offset_for = |m: &MapDef| compare::offset_at(&r, m.address as usize).unwrap_or(0);
    let ms = compare::match_maps_with(&pack.maps, &[], &a, &b, offset_for);
    let right = |m: &MapMatch| {
        m.b.unwrap().address as i64 == pack.maps[m.a].address as i64 + if pack.maps[m.a].address < 0x48000 { 0x800 } else { 0x840 }
    };
    let found: Vec<&MapMatch> = ms.iter().filter(|m| m.how.is_found()).collect();
    assert!(found.iter().all(|m| right(m)), "a map found at a wrong place");
    // Maps under 8 bytes are mostly too little to place; the rest nearly all are.
    let large = |m: &MapMatch| pack.maps[m.a].cell_ranges().iter().map(|r| r.len()).sum::<usize>() >= 8;
    let (large_found, large_all) = (found.iter().filter(|m| large(m)).count(), ms.iter().filter(|m| large(m)).count());
    assert!(large_found * 100 >= large_all * 95, "{large_found} of {large_all} maps of 8 bytes or more found by bytes");

    // B with its own copy of the pack (new IDs): every map by symbol or name, in place.
    let b_maps: Vec<MapDef> = pack.maps.iter().map(|m| moved_with_new_id(m, offset_for(m))).collect();
    let ms = compare::match_maps_with(&pack.maps, &b_maps, &a, &b, offset_for);
    for m in &ms {
        assert!(matches!(m.how, How::BySymbol | How::ByName), "{:?} for {}", m.how, pack.maps[m.a].name);
        assert!(right(m) && m.same_structure);
    }

    // A pretend Stage 1: ten maps raised by one step. The rows show exactly those,
    // each applying cleanly to B.
    let mut a_cur = a.clone();
    let tuned: Vec<usize> = (0..pack.maps.len()).filter(|&i| pack.maps[i].bits.is_none()).step_by(37).take(10).collect();
    for &i in &tuned {
        let m = &pack.maps[i];
        for range in m.cell_ranges() {
            a_cur[range.start] = a_cur[range.start].wrapping_add(1);
        }
    }
    let rows = compare::donor_changes(&pack.maps, &ms, &a_cur, Some(&a), &b, Some(&b));
    let changed: Vec<usize> = rows.iter().filter(|r| RowFilter::ChangedInA.keeps(r)).map(|r| r.a).collect();
    // The tuned maps, and any map sharing bytes with them.
    let touched: Vec<usize> =
        (0..pack.maps.len()).filter(|&i| pack.maps[i].occupied().iter().any(|r| a_cur.get(r.clone()) != a.get(r.clone()))).collect();
    assert!(tuned.iter().all(|i| changed.contains(i)));
    assert_eq!(changed, touched);
    for i in &tuned {
        assert_eq!((rows[*i].b_equals_a_ref, rows[*i].b_equals_a), (Some(true), Some(false)));
    }
}

#[test]
fn real_pair_of_different_software_lines_up_and_matches() {
    let (Some((a, pack)), Some((b, b_pack))) = (volvo(), other_car()) else {
        eprintln!("skipped: {PRIVATE_DATA}");
        return;
    };
    let r = compare::region_offsets(&a, &b);
    assert!(r.len() > 20, "the software moved by many different amounts ({})", r.len());

    let offset_for = |m: &MapDef| compare::offset_at(&r, m.address as usize).unwrap_or(0);
    let ms = compare::match_maps_with(&pack.maps, &b_pack.maps, &a, &b, offset_for);
    // Symbol and name matches always keep the structure.
    for m in ms.iter().filter(|m| matches!(m.how, How::BySymbol | How::ByName | How::ByStructure | How::ByBytes)) {
        assert!(m.same_structure);
    }
    let by_symbol: Vec<&MapMatch> = ms.iter().filter(|m| m.how == How::BySymbol).collect();
    assert!(by_symbol.len() > 200, "{}", by_symbol.len());
    // Found by bytes: most of A's map bytes are there.
    for m in ms.iter().filter(|m| m.how == How::ByBytes) {
        let am = &pack.maps[m.a];
        let at = m.b.unwrap().address as i64 - am.address as i64;
        assert!(compare::agreement(&a, &b, am.extent(), at) >= 0.5, "{}", am.name);
    }

    // best_offset around each symbol-matched map mostly gives that map's offset.
    let (mut top, mut listed) = (0, 0);
    for m in &by_symbol {
        let am = &pack.maps[m.a];
        let want = m.b.unwrap().address as i64 - am.address as i64;
        let c = compare::best_offset(&a, &b, am.address as usize, 256, 1 << 20);
        top += usize::from(c.first().is_some_and(|c| c.offset == want));
        listed += usize::from(c.iter().any(|c| c.offset == want));
    }
    assert!(top * 10 >= by_symbol.len() * 7, "top {top} of {}", by_symbol.len());
    assert!(listed * 10 >= by_symbol.len() * 8, "listed {listed} of {}", by_symbol.len());
}
