use super::*;
use crate::view::Base;

fn hex8() -> DataView {
    DataView::default()
}

fn q(text: &str) -> Query {
    Query { text: text.into(), ..Query::default() }
}

fn all(c: &Compiled, bytes: &[u8]) -> Vec<usize> {
    find_all(c, bytes, &Scope::default(), usize::MAX).starts
}

/// Check a compiled query against a slow, obvious scan.
fn agrees(c: &Compiled, bytes: &[u8]) -> Vec<usize> {
    let fast = all(c, bytes);
    let slow: Vec<usize> = (0..bytes.len()).filter(|&s| (!c.aligned || s % c.width == 0) && c.matches_at(bytes, s)).collect();
    assert_eq!(fast, slow, "anchored and plain scans agree");
    fast
}

#[test]
fn hex_wildcards_nibbles_alternatives_and_ranges() {
    let b = [0x10, 0xFF, 0x11, 0x3F, 0xFF, 0x22, 0x3A, 0x6E, 0x70, 0x78];
    let v = hex8();
    assert_eq!(agrees(&compile(&q("ff"), &v).unwrap(), &b), vec![1, 4]);
    assert_eq!(agrees(&compile(&q("ff ?? 3?"), &v).unwrap(), &b), vec![1, 4]);
    assert_eq!(agrees(&compile(&q("?f"), &v).unwrap(), &b), vec![1, 3, 4]);
    assert_eq!(agrees(&compile(&q("ff 11/22"), &v).unwrap(), &b), vec![1, 4]);
    assert_eq!(agrees(&compile(&q(">6E<78"), &v).unwrap(), &b), vec![8]);
    assert_eq!(agrees(&compile(&q("<11"), &v).unwrap(), &b), vec![0]);
    assert!(compile(&q("?? ?"), &v).is_err());
    assert!(compile(&q("fff"), &v).unwrap_err().contains("at most 2"));
    assert!(compile(&q(">20<10"), &v).is_err());
    assert!(compile(&q("zz"), &v).is_err());
}

#[test]
fn sixteen_bit_cells_follow_byte_order_and_alignment() {
    // 0x1234 HiLo at 0 and at 3 (odd), LoHi at 6.
    let b = [0x12, 0x34, 0x00, 0x12, 0x34, 0x00, 0x34, 0x12];
    let hilo = DataView { mode: DataMode::U16HiLo, ..hex8() };
    let c = compile(&q("1234"), &hilo).unwrap();
    assert_eq!(agrees(&c, &b), vec![0, 3]);
    let aligned = compile(&Query { aligned: true, ..q("1234") }, &hilo).unwrap();
    assert_eq!(all(&aligned, &b), vec![0]);
    let scope = Scope { phase: 1, ..Scope::default() };
    assert_eq!(find_all(&aligned, &b, &scope, 10).starts, vec![3], "cells start where the origin puts them");
    let lohi = DataView { mode: DataMode::U16LoHi, ..hex8() };
    assert_eq!(all(&compile(&q("1234"), &lohi).unwrap(), &b), vec![6]);
    // Short tokens are numbers: "34" in 16-bit is 0x0034.
    assert_eq!(all(&compile(&q("34"), &hilo).unwrap(), &b), vec![5]);
    assert_eq!(agrees(&compile(&q("12??"), &hilo).unwrap(), &b), vec![0, 3]);
}

#[test]
fn decimal_matches_what_is_shown_and_tolerance_widens() {
    // Signed 16-bit with factor 0.1: raw 250 shows 25.0, raw -30 shows -3.0.
    let v = DataView { mode: DataMode::U16HiLo, signed: true, base: Base::Decimal, factor: 0.1, ..hex8() };
    let mut b = vec![0u8; 8];
    for (i, raw) in [250i16, -30, 252, 260].iter().enumerate() {
        DataMode::U16HiLo.encode(*raw as u16 as u32, &mut b[i * 2..i * 2 + 2]);
    }
    let dec = |text: &str, down: f64, up: f64| Query {
        text: text.into(),
        kind: Kind::Decimal,
        tolerance_down: down,
        tolerance_up: up,
        aligned: true,
        ..Query::default()
    };
    assert_eq!(all(&compile(&dec("25", 0.0, 0.0), &v).unwrap(), &b), vec![0]);
    assert_eq!(all(&compile(&dec("-3", 0.0, 0.0), &v).unwrap(), &b), vec![2]);
    assert_eq!(all(&compile(&dec("25", 0.0, 0.3), &v).unwrap(), &b), vec![0, 4]);
    assert_eq!(all(&compile(&dec(">25.1", 0.0, 0.0), &v).unwrap(), &b), vec![4, 6]);
    // Hex with tolerance works on the stored number.
    let h = DataView { mode: DataMode::U16HiLo, ..hex8() };
    let c = compile(&Query { text: "FA".into(), tolerance_up: 2.0, aligned: true, ..Query::default() }, &h).unwrap();
    assert_eq!(all(&c, &b), vec![0, 4]);
}

#[test]
fn monotonic_finds_axes() {
    let b = [5, 1, 2, 3, 3, 9, 8, 7, 6, 0];
    let v = hex8();
    let up = compile(&Query { monotonic: Monotonic::Rising, ..q("?? ?? ??") }, &v);
    assert!(up.is_err(), "a pattern of only ? is refused");
    let up = compile(&Query { monotonic: Monotonic::Rising, ..q(">0 ? ?") }, &v).unwrap();
    assert_eq!(all(&up, &b), vec![1]);
    let down = compile(&Query { monotonic: Monotonic::Falling, ..q(">0 ? ? ?") }, &v).unwrap();
    assert_eq!(all(&down, &b), vec![5, 6]);
}

#[test]
fn text_with_and_without_case() {
    let b = b"xxBosch ME7..bosch..BOSCH";
    let t = |s: &str, case| Query { text: s.into(), kind: Kind::Text, match_case: case, ..Query::default() };
    assert_eq!(all(&compile(&t("Bosch", true), &hex8()).unwrap(), b), vec![2]);
    assert_eq!(all(&compile(&t("bosch", false), &hex8()).unwrap(), b), vec![2, 13, 20]);
}

#[test]
fn scope_selection_code_and_limit() {
    let mut b = vec![0u8; BLOCK * 3];
    for i in (0..b.len()).step_by(16) {
        b[i] = 0xAA;
    }
    let c = compile(&q("aa"), &hex8()).unwrap();
    let sel = [32..64, 500..520];
    let within = find_all(&c, &b, &Scope { within: Some(&sel), ..Scope::default() }, 100).starts;
    assert_eq!(within, vec![32, 48, 512]);
    let classes = [Class::Data, Class::Code, Class::Data];
    let code = find_all(&c, &b, &Scope { classes: Some(&classes), code: CodeScope::OnlyCode, ..Scope::default() }, 100).starts;
    assert!(code.iter().all(|&s| (BLOCK..2 * BLOCK).contains(&s)) && code.len() == 16);
    let capped = find_all(&c, &b, &Scope::default(), 5);
    assert_eq!((capped.starts.len(), capped.truncated), (5, true));
}

#[test]
fn replace_keeps_question_marks_and_nibbles() {
    let b = [0x12, 0x34, 0xFF, 0x12, 0x99, 0xFF];
    let c = compile(&q("12 ?? ff"), &hex8()).unwrap();
    let hits = all(&c, &b);
    assert_eq!(hits, vec![0, 3]);
    let r = replacement(&c, "a? ?? 00").unwrap();
    let p = replace(&c, &b, &hits, &r);
    let mut out = b.to_vec();
    for patch in &p.patches {
        out[patch.offset..patch.offset + patch.after.len()].copy_from_slice(&patch.after);
    }
    assert_eq!(out, [0xA2, 0x34, 0x00, 0xA2, 0x99, 0x00]);
    assert_eq!(p.cells, 4);
    assert!(replacement(&c, "00").is_err(), "one value per cell");
    let t = compile(&Query { text: "ME7".into(), kind: Kind::Text, ..Query::default() }, &hex8()).unwrap();
    assert!(replacement(&t, "ME17").is_err(), "the length never changes");
    // Decimal replacement goes in as shown.
    let dv = DataView { base: Base::Decimal, factor: 0.5, ..hex8() };
    let d = compile(&Query { text: "9".into(), kind: Kind::Decimal, ..Query::default() }, &dv).unwrap();
    assert_eq!(replacement(&d, "10").unwrap().cells, vec![Some((20, 0xFF))]);
}

#[test]
fn range_keeps_hits_wholly_inside() {
    let mut b = vec![0u8; 64];
    for at in [4, 20, 30, 40] {
        b[at] = 0xAA;
        b[at + 1] = 0xBB;
    }
    let v = hex8();
    let c = compile(&q("aa bb"), &v).unwrap();
    let s = |r: Range<usize>| Scope { range: Some(r), ..Scope::default() };
    assert_eq!(find_all(&c, &b, &s(20..41), 99).starts, vec![20, 30], "the hit at 40 runs past the end");
    assert_eq!(find_all(&c, &b, &s(21..42), 99).starts, vec![30, 40], "the hit at 20 starts before");
    assert_eq!(find_all(&c, &b, &s(0..1000), 99).starts, vec![4, 20, 30, 40], "an end past the file is the end");
    assert!(find_all(&c, &b, &s(41..44), 99).starts.is_empty());
    // Without an anchor (a range test) and aligned 16-bit, the range and phase both hold.
    let h = DataView { mode: DataMode::U16HiLo, ..hex8() };
    let r = compile(&Query { aligned: true, ..q(">AA00") }, &h).unwrap();
    assert_eq!(find_all(&r, &b, &s(19..42), 99).starts, vec![20, 30, 40]);
    assert_eq!(find_all(&r, &b, &Scope { phase: 1, ..s(0..64) }, 99).starts, vec![5, 21, 31, 41], "odd cells read BB00");
}

#[test]
fn original_searches_the_baseline() {
    let base = vec![1u8, 2, 3, 4, 1, 2];
    let mut work = base.clone();
    work[4] = 9;
    let img = Image::with_baseline(base, work).unwrap();
    let now = compile(&q("01 02"), &hex8()).unwrap();
    assert_eq!(all(&now, now.source(&img)), vec![0]);
    let orig = compile(&Query { original: true, ..q("01 02") }, &hex8()).unwrap();
    assert_eq!(all(&orig, orig.source(&img)), vec![0, 4]);
}

#[test]
fn map_scope_inside_shapes_or_outside() {
    let mut b = vec![0u8; 100];
    for at in [5, 25, 55, 85] {
        b[at] = 0x77;
    }
    // A value at 5, a curve over 20..30, a table over 50..60 touching a curve at 60..70.
    let maps = [(5..6, Shape::Value), (20..30, Shape::Curve), (50..60, Shape::Table), (60..70, Shape::Curve)];
    let c = compile(&q("77"), &hex8()).unwrap();
    let run = |ms: MapScope| find_all(&c, &b, &Scope { maps: Some(&maps), map_scope: ms, ..Scope::default() }, 99).starts;
    assert_eq!(run(MapScope::Anywhere), vec![5, 25, 55, 85]);
    assert_eq!(run(MapScope::Inside(Shapes::default())), vec![5, 25, 55]);
    assert_eq!(run(MapScope::Inside(Shapes { value: false, curve: true, table: false })), vec![25]);
    assert_eq!(run(MapScope::Inside(Shapes { value: true, curve: false, table: true })), vec![5, 55]);
    assert_eq!(run(MapScope::Outside), vec![85]);
    // A two-cell hit across a table and the curve after it is inside maps, but not inside tables alone.
    b[59] = 0x12;
    b[60] = 0x34;
    let two = compile(&q("12 34"), &hex8()).unwrap();
    let s = |ms| find_all(&two, &b, &Scope { maps: Some(&maps), map_scope: ms, ..Scope::default() }, 9).starts;
    assert_eq!(s(MapScope::Inside(Shapes::default())), vec![59]);
    assert!(s(MapScope::Inside(Shapes { value: false, curve: false, table: true })).is_empty());
    assert!(s(MapScope::Outside).is_empty());
    // No maps at all: nothing is inside one.
    assert!(find_all(&c, &b, &Scope { map_scope: MapScope::Inside(Shapes::default()), ..Scope::default() }, 9).starts.is_empty());
}

#[test]
fn monotonic_runs_of_a_minimum_length() {
    // 16-bit HiLo cells: 1 2 3 4 | 4 | 9 8 7 | 0 10 20 (0 fails ">0")
    let cells = [1u16, 2, 3, 4, 4, 9, 8, 7, 0, 10, 20];
    let mut b = vec![0u8; cells.len() * 2];
    for (i, v) in cells.iter().enumerate() {
        DataMode::U16HiLo.encode(*v as u32, &mut b[i * 2..i * 2 + 2]);
    }
    let v = DataView { mode: DataMode::U16HiLo, ..hex8() };
    let rq = |text: &str, m, min| Query { text: text.into(), monotonic: m, run_min: min, ..Query::default() };
    let up = compile(&rq("", Monotonic::Rising, 3), &v).unwrap();
    assert!(up.finds_runs());
    let f = find_all(&up, &b, &Scope::default(), 99);
    assert_eq!((f.starts.clone(), f.lens.clone()), (vec![0, 16], vec![8, 6]), "1 2 3 4, and 0 10 20");
    assert_eq!(f.range(0, &up), 0..8);
    let up_pos = compile(&rq(">0", Monotonic::Rising, 3), &v).unwrap();
    assert_eq!(find_all(&up_pos, &b, &Scope::default(), 99).starts, vec![0], "0 breaks the last run, 10 20 is too short");
    let down = compile(&rq("", Monotonic::Falling, 3), &v).unwrap();
    assert_eq!(find_all(&down, &b, &Scope::default(), 99).starts, vec![10], "9 8 7 0");
    assert_eq!(find_all(&down, &b, &Scope::default(), 99).lens, vec![8]);
    // Runs stop at the scope: inside 0..6 only three cells of the first run remain.
    let sel = 0..6;
    let f = find_all(&up, &b, &Scope { within: Some(std::slice::from_ref(&sel)), ..Scope::default() }, 99);
    assert_eq!((f.starts, f.lens), (vec![0], vec![6]));
    assert!(compile(&rq("", Monotonic::Rising, 1), &v).is_err());
    assert!(compile(&rq("1 2", Monotonic::Rising, 3), &v).is_err(), "one condition only");
    let capped = find_all(&up, &b, &Scope::default(), 1);
    assert!(capped.truncated && capped.starts == vec![0]);
}

#[test]
fn selection_and_tolerance_together() {
    let b = [10u8, 11, 12, 13, 14, 10, 11, 12];
    let c = compile(&Query { text: "0C".into(), tolerance_down: 1.0, tolerance_up: 1.0, ..Query::default() }, &hex8()).unwrap();
    assert_eq!(all(&c, &b), vec![1, 2, 3, 6, 7]);
    let sel = [0..4, 6..7];
    assert_eq!(find_all(&c, &b, &Scope { within: Some(&sel), ..Scope::default() }, 99).starts, vec![1, 2, 3, 6]);
}

#[test]
fn maps_match_by_field_and_shape() {
    let mut m = MapDef::new("Torque limiter", "e", 0x1A20, 8, 1, DataMode::U16HiLo);
    m.symbol = "KFMIRL".into();
    m.description = "Max torque request".into();
    m.folder = "Torque/Limits".into();
    let all = Shapes::default();
    assert!(map_matches(&m, "torque", MapField::Name, all));
    assert!(map_matches(&m, "kfm", MapField::Symbol, all));
    assert!(!map_matches(&m, "kfm", MapField::Name, all));
    assert!(map_matches(&m, "request max", MapField::Description, all), "every word, any order");
    assert!(map_matches(&m, "limits", MapField::Everywhere, all), "the folder counts everywhere");
    assert!(map_matches(&m, "0x1a24", MapField::Address, all), "inside the values");
    assert!(map_matches(&m, "1A2", MapField::Address, all), "digits of the start");
    assert!(!map_matches(&m, "torque", MapField::Address, all));
    assert!(!map_matches(&m, "torque", MapField::Name, Shapes { value: true, curve: false, table: true }), "a curve");
}

#[test]
fn eight_mib_patterns_are_quick() {
    let img = crate::synthetic_image(8 << 20, 5);
    let v = DataView { mode: DataMode::U16HiLo, ..hex8() };
    for text in ["12 34 ?? 56", ">1000<1200 ? ?", "?f 3?", "11/22/33 44", "<10", "??3? ?? 0?"] {
        let c = compile(&q(text), &v).unwrap();
        let t = std::time::Instant::now();
        let found = find_all(&c, &img, &Scope::default(), 200_000);
        let ms = t.elapsed().as_millis();
        eprintln!("find {text:?}: {} hits in {:.1} ms", found.starts.len(), t.elapsed().as_secs_f64() * 1e3);
        // Debug builds are several times slower; the bar (150 ms) is for release.
        // A shared build machine is slower again: there only a runaway search fails.
        let limit = if std::env::var_os("CI").is_some() { 15_000 } else { 1500 };
        assert!(ms < limit, "{text}: {ms} ms, {} hits", found.starts.len());
    }
    // Runs check every cell, and a narrow range only scans its bytes.
    let runs = compile(&Query { monotonic: Monotonic::Rising, run_min: 6, ..q("") }, &v).unwrap();
    let t = std::time::Instant::now();
    let found = find_all(&runs, &img, &Scope::default(), 200_000);
    eprintln!("find runs of 6: {} hits in {:.1} ms", found.starts.len(), t.elapsed().as_secs_f64() * 1e3);
    assert!(t.elapsed().as_millis() < 1500);
    let c = compile(&q("<10"), &v).unwrap();
    let t = std::time::Instant::now();
    let found = find_all(&c, &img, &Scope { range: Some(0x10000..0x20000), ..Scope::default() }, 200_000);
    eprintln!("find \"<10\" in 64 KiB: {} hits in {:.1} ms", found.starts.len(), t.elapsed().as_secs_f64() * 1e3);
    assert!(found.starts.iter().all(|s| (0x10000..0x20000).contains(s)));
}

#[test]
fn element_scope_searches_the_current_or_every_element() {
    let a = vec![0u8, 0x12, 0x34, 0, 0x12, 0x34];
    let b = vec![0x12u8, 0x34, 0, 0, 0, 0, 0x12, 0x34];
    let c = compile(&q("12 34"), &hex8()).unwrap();
    // The selection belongs to the current element only.
    let sel = [0..3];
    let scope = Scope { within: Some(&sel), ..Scope::default() };
    let cur = find_in_elements(&c, &[&a, &b], 0, ElementScope::Current, &scope, 100);
    assert_eq!(cur, vec![(0, Found { starts: vec![1], ..Found::default() })]);
    let every = find_in_elements(&c, &[&a, &b], 0, ElementScope::All, &scope, 100);
    assert_eq!(every.iter().map(|(i, f)| (*i, f.starts.clone())).collect::<Vec<_>>(), vec![(0, vec![1]), (1, vec![0, 6])]);
    // The limit counts across elements.
    let limited = find_in_elements(&c, &[&a, &b], 1, ElementScope::All, &Scope::default(), 3);
    assert_eq!(limited.iter().map(|(_, f)| f.starts.len()).sum::<usize>(), 3);
    assert!(limited.last().unwrap().1.truncated || limited.iter().map(|(_, f)| f.starts.len()).sum::<usize>() == 3);
}

#[test]
fn difference_search_by_amount_direction_and_percent() {
    let base: Vec<u8> = [100u16, 200, 300, 400, 500, 0].iter().flat_map(|v| v.to_be_bytes()).collect();
    let now: Vec<u8> = [110u16, 150, 300, 401, 1000, 5].iter().flat_map(|v| v.to_be_bytes()).collect();
    let v = DataView { mode: DataMode::U16HiLo, ..hex8() };
    let find = |q: DiffQuery| find_differences(&now, &base, &v, &q, &Scope::default(), 100).starts;
    assert_eq!(find(DiffQuery::default()), vec![0, 2, 6, 8, 10], "every changed cell");
    assert_eq!(find(DiffQuery { direction: Direction::Up, ..DiffQuery::default() }), vec![0, 6, 8, 10]);
    assert_eq!(find(DiffQuery { direction: Direction::Down, ..DiffQuery::default() }), vec![2]);
    assert_eq!(find(DiffQuery { at_least: 10.0, ..DiffQuery::default() }), vec![0, 2, 8]);
    assert_eq!(find(DiffQuery { at_least: 10.0, at_most: Some(50.0), ..DiffQuery::default() }), vec![0, 2]);
    // Percent of the baseline: +10 %, −25 %, +0.25 %, +100 %, and from 0 (infinite).
    assert_eq!(find(DiffQuery { percent: true, at_least: 20.0, ..DiffQuery::default() }), vec![2, 8, 10]);
    assert_eq!(find(DiffQuery { percent: true, at_least: 5.0, at_most: Some(50.0), direction: Direction::Up }), vec![0]);
    // The factor is the shown unit: ×0.5 halves every change.
    let scaled = DataView { factor: 0.5, ..v.clone() };
    assert_eq!(
        find_differences(&now, &base, &scaled, &DiffQuery { at_least: 10.0, ..DiffQuery::default() }, &Scope::default(), 100).starts,
        vec![2, 8]
    );
    // Scope and the cell phase apply; the limit stops it.
    assert_eq!(
        find_differences(&now, &base, &v, &DiffQuery::default(), &Scope { range: Some(4..9), ..Scope::default() }, 100).starts,
        vec![6]
    );
    assert_eq!(
        find_differences(&now, &base, &v, &DiffQuery::default(), &Scope { phase: 1, ..Scope::default() }, 100).starts,
        vec![1, 3, 7, 9],
        "odd cells straddle the changes"
    );
    let limited = find_differences(&now, &base, &v, &DiffQuery::default(), &Scope::default(), 2);
    assert_eq!((limited.starts, limited.truncated), (vec![0, 2], true));
    // Inside maps only.
    let maps = [(8..12, Shape::Curve)];
    let inside = Scope { maps: Some(&maps), map_scope: MapScope::Inside(Shapes::default()), ..Scope::default() };
    assert_eq!(find_differences(&now, &base, &v, &DiffQuery::default(), &inside, 100).starts, vec![8, 10]);
}

#[test]
fn difference_search_matches_a_plain_scan_and_is_quick() {
    let base = crate::synthetic_image(8 << 20, 5);
    let mut now = base.clone();
    let mut x = 7u64;
    for _ in 0..20_000 {
        x = x.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        let at = (x >> 20) as usize % now.len();
        now[at] = now[at].wrapping_add((x >> 8) as u8 | 1);
    }
    let v = DataView { mode: DataMode::U16LoHi, signed: true, ..hex8() };
    let q = DiffQuery { direction: Direction::Down, at_least: 3.0, ..DiffQuery::default() };
    let t = std::time::Instant::now();
    let fast = find_differences(&now, &base, &v, &q, &Scope::default(), usize::MAX).starts;
    let ms = t.elapsed().as_secs_f64() * 1e3;
    eprintln!("difference search on 8 MiB: {} hits in {ms:.1} ms", fast.len());
    let slow: Vec<usize> = (0..now.len() - 1)
        .step_by(2)
        .filter(|&o| {
            now[o..o + 2] != base[o..o + 2]
                && q.accepts(v.value(decode(&base, o, v.mode).unwrap()), v.value(decode(&now, o, v.mode).unwrap()))
        })
        .collect();
    assert_eq!(fast, slow);
    assert!(ms < 1500.0, "{ms} ms");
}

#[test]
fn review_failed_anchor_must_not_hide_an_overlapping_candidate() {
    let c = compile(&q("AA AA B?"), &hex8()).unwrap();
    let bytes = [0xaa, 0xaa, 0xaa, 0xbb];
    assert!(c.matches_at(&bytes, 1));
    assert_eq!(agrees(&c, &bytes), vec![1]);
}

#[test]
fn overlapping_matches_obey_selection_and_cell_phase() {
    let bytes = [0xaa; 6];
    let c = compile(&q("AA AA"), &hex8()).unwrap();
    assert_eq!(agrees(&c, &bytes), vec![0, 1, 2, 3, 4]);
    let within = 1..4;
    let scope = Scope { within: Some(std::slice::from_ref(&within)), ..Scope::default() };
    assert_eq!(find_all(&c, &bytes, &scope, 10).starts, vec![1, 2]);
    let view = DataView { mode: DataMode::U16HiLo, ..hex8() };
    let aligned = compile(&Query { aligned: true, ..q("AAAA") }, &view).unwrap();
    assert_eq!(find_all(&aligned, &bytes, &Scope { phase: 1, ..Scope::default() }, 10).starts, vec![1, 3]);
    let r = replacement(&c, "11 22").unwrap();
    let p = replace(&c, &bytes, &[1, 2], &r);
    assert_eq!(p.patches.len(), 1);
    assert_eq!(p.patches[0].offset, 1);
    assert_eq!(p.patches[0].after, [0x11, 0x22]);
}

#[test]
fn repeated_anchors_agree_with_a_plain_scan_for_all_short_binary_inputs() {
    for pattern in ["AA AA", "AA AA B?", "B? AA AA", "AA BB AA ??", "?? AA AA B?"] {
        let c = compile(&q(pattern), &hex8()).unwrap();
        for len in 0..=9 {
            for mask in 0..1 << len {
                let bytes: Vec<_> = (0..len).map(|i| if mask & (1 << i) == 0 { 0xaa } else { 0xbb }).collect();
                agrees(&c, &bytes);
            }
        }
    }
}

#[test]
fn map_search_excludes_interleaved_padding_and_patterns_crossing_gaps() {
    let mut m = MapDef::new("two cells", "flash", 0, 2, 1, DataMode::U8);
    m.cell_stride = 1;
    let data = [10, 0xaa, 20];
    let areas = map_areas([&m]);
    let inside = Scope { map_scope: MapScope::Inside(Shapes::default()), maps: Some(&areas), ..Scope::default() };
    let outside = Scope { map_scope: MapScope::Outside, ..inside.clone() };
    for (text, expected) in [("aa", vec![]), ("0a aa", vec![]), ("0a ? 14", vec![]), ("14", vec![2])] {
        let c = compile(&q(text), &hex8()).unwrap();
        assert_eq!(find_all(&c, &data, &inside, 10).starts, expected);
    }
    let c = compile(&q("aa"), &hex8()).unwrap();
    assert_eq!(find_all(&c, &data, &outside, 10).starts, [1]);
    assert_eq!(find_all(&c, &data, &Scope::default(), 10).starts, [1]);
    let proposed = replace(&c, &data, &find_all(&c, &data, &inside, 10).starts, &replacement(&c, "bb").unwrap());
    assert!(proposed.patches.is_empty());
    m.rows = 3;
    m.row_stride = 2;
    m.column_major = true;
    m.transpose = true;
    for i in 0..m.extent().end + 3 {
        assert_eq!(m.contains_cell_byte(i), m.cell_ranges().iter().any(|r| r.contains(&i)));
    }
}

#[test]
fn memory_scope_keeps_filters_and_matches_by_memory() {
    let bytes = [0xaa, 0xaa];
    let c = compile(&q("aa"), &hex8()).unwrap();
    let areas = [(0..1, Shape::Value)];
    let second = [(1..2, Shape::Value)];
    let scope = Scope { map_scope: MapScope::Inside(Shapes::default()), maps: Some(&areas), ..Scope::default() };
    let found = find_in_elements(&c, &[&bytes, &bytes], 0, ElementScope::All, &scope, 10);
    assert_eq!(found[0].1.starts, [0]);
    assert!(found[1].1.starts.is_empty());
    let hits = find_in_scoped_elements(&c, [(4, &bytes[..], scope.clone()), (7, &bytes[..], Scope { maps: Some(&second), ..scope })], 10);
    assert_eq!(hits[0].1.starts, [0]);
    assert_eq!(hits[1].0, 7);
    assert_eq!(hits[1].1.starts, [1]);
    let only_code = Scope { code: CodeScope::OnlyCode, classes: Some(&[Class::Code]), ..Scope::default() };
    let hits = find_in_elements(&c, &[&bytes, &bytes], 0, ElementScope::All, &only_code, 10);
    assert_eq!(hits[0].1.starts.len(), 2);
    assert!(hits[1].1.starts.is_empty());
}

#[test]
fn quoted_alternatives_bind_the_whole_pattern() {
    let view = DataView { mode: DataMode::U8, ..Default::default() };
    let query = |s: &str| compile(&Query { text: s.into(), ..Default::default() }, &view);
    let find = |s: &str| find_all(&query(s).unwrap(), &[0xaa, 0x11, 0x11, 0xaa, 0xaa], &Scope::default(), 10).starts;
    assert_eq!(find(r#""AA 11"/"11 AA""#), [0, 2]);
    assert_eq!(find("AA/11 11/AA"), [0, 1, 2, 3]);
    assert!(query(r#""AA"/"11 AA""#).is_err());
    assert!(query(r#""AA"/"#).is_err());
}

#[test]
fn replacement_counts_only_applicable_non_overlapping_hits() {
    let c = compile(&Query { text: "AA AA".into(), ..Default::default() }, &DataView { mode: DataMode::U8, ..Default::default() }).unwrap();
    let data = [0xaa; 3];
    let (p, counts) = replacement_review(&c, &data, &[0, 1], &replacement(&c, "BB BB").unwrap());
    assert_eq!(counts, ReplaceCounts { matched: 2, applicable: 1, overlapping: 1, ..Default::default() });
    assert_eq!(p.patches[0].after, [0xbb, 0xbb]);
    let (none, counts) = replacement_review(&c, &data, &[0, 1], &replacement(&c, "AA AA").unwrap());
    assert_eq!(counts.unchanged, 1);
    assert!(none.is_empty());
}

#[test]
fn changed_map_cells_counts_cells_and_maps_of_an_edit() {
    let words = MapDef::new("Words", "e", 0, 4, 1, DataMode::U16HiLo);
    let same = MapDef::new("Same cells", "e", 0, 4, 1, DataMode::U16HiLo);
    let other = MapDef::new("Other", "e", 16, 2, 2, DataMode::U8);
    let far = MapDef::new("Far", "e", 64, 2, 2, DataMode::U8);
    let patch = |offset: usize, before: &[u8], after: &[u8]| Patch { offset, before: before.to_vec(), after: after.to_vec() };
    let edit = |patches| Proposal { label: String::new(), patches, cells: 0, clamped: 0, merge_key: None };
    let all = [&words, &same, &other, &far];

    assert_eq!(changed_map_cells(&edit(vec![]), all), (0, 0), "nothing is changed");
    // One byte of a two-byte cell is that cell, once, in both definitions of it.
    assert_eq!(changed_map_cells(&edit(vec![patch(3, &[0], &[1])]), all), (1, 2));
    // Bytes a patch carries but does not change are not counted.
    assert_eq!(changed_map_cells(&edit(vec![patch(0, &[5, 0, 5, 0], &[5, 1, 5, 0])]), [&words]), (1, 1));
    // The first and the last byte of a map count; the byte after it does not.
    assert_eq!(changed_map_cells(&edit(vec![patch(16, &[0, 0, 0, 0, 0], &[1, 0, 0, 1, 1])]), all), (2, 1));
    assert_eq!(changed_map_cells(&edit(vec![patch(7, &[0, 0], &[1, 1]), patch(64, &[0], &[9])]), all), (2, 3));
    assert_eq!(changed_map_cells(&edit(vec![patch(3, &[0], &[1])]), [] as [&MapDef; 0]), (0, 0), "no map was picked");
}
