use super::*;
use crate::view::Base;

fn image(bytes: &[u8]) -> Image {
    Image::new(bytes.to_vec())
}

fn dec(mode: DataMode) -> DataView {
    DataView { mode, base: Base::Decimal, ..DataView::default() }
}

fn run(img: &mut Image, h: &mut History, ranges: &[Range<usize>], view: &DataView, op: Op) -> Proposal {
    let p = propose(img, ranges, view, &op, Source::Current).unwrap();
    h.apply(img, p.clone());
    p
}

#[test]
fn set_add_percent_and_step_work_in_shown_units_and_clamp() {
    let mut img = image(&[10, 20, 30, 250]);
    let mut h = History::default();
    let v = dec(DataMode::U8);
    run(&mut img, &mut h, &[0..2], &v, Op::Set(7.0));
    assert_eq!(img.data(), &[7, 7, 30, 250]);
    let p = run(&mut img, &mut h, &[2..4], &v, Op::Add(10.0));
    assert_eq!(img.data(), &[7, 7, 40, 255]);
    assert_eq!((p.cells, p.clamped), (2, 1));
    run(&mut img, &mut h, &[2..3], &v, Op::Percent(-25.0));
    assert_eq!(img.data()[2], 30);
    // A factor: shown = raw × 0.5 + 10. Adding 5 shown is 10 raw.
    let scaled = DataView { factor: 0.5, offset: 10.0, ..v.clone() };
    run(&mut img, &mut h, &[0..1], &scaled, Op::Add(5.0));
    assert_eq!(img.data()[0], 17);
    run(&mut img, &mut h, &[0..1], &scaled, Op::Step(-2));
    assert_eq!(img.data()[0], 15, "steps count in the stored number");
    // Percent from the original rather than the current value.
    let p = propose(&img, &[2..3], &v, &Op::Percent(10.0), Source::Original).unwrap();
    assert_eq!(p.patches[0].after, vec![33]);
}

#[test]
fn signed_16_bit_and_float_cells() {
    let mut bytes = vec![0u8; 8];
    DataMode::U16HiLo.encode((-5i16) as u16 as u32, &mut bytes[0..2]);
    DataMode::F32LoHi.encode(1.5f32.to_bits(), &mut bytes[4..8]);
    let mut img = image(&bytes);
    let mut h = History::default();
    let v = DataView { signed: true, ..dec(DataMode::U16HiLo) };
    run(&mut img, &mut h, &[0..2], &v, Op::Add(-33_000.0));
    assert_eq!(decode(img.data(), 0, DataMode::U16HiLo), Some(i16::MIN as u16 as u32), "clamped at the bottom");
    let f = dec(DataMode::F32LoHi);
    run(&mut img, &mut h, &[4..8], &f, Op::Percent(100.0));
    assert_eq!(f32::from_bits(decode(img.data(), 4, DataMode::F32LoHi).unwrap()), 3.0);
}

#[test]
fn shift_moves_each_run_and_holds_or_wraps_the_ends() {
    let v = dec(DataMode::U8);
    let start = [1, 2, 3, 4, 9, 5, 6, 7, 8];
    let shifted = |ranges: &[Range<usize>], by: i64, wrap: bool| {
        let mut img = image(&start);
        let mut h = History::default();
        run(&mut img, &mut h, ranges, &v, Op::Shift { by, wrap });
        img.data().to_vec()
    };
    // Two runs (two rows of a map), each shifted on its own; byte 4 is not selected.
    assert_eq!(shifted(&[0..4, 5..9], 1, false), vec![1, 1, 2, 3, 9, 5, 5, 6, 7]);
    assert_eq!(shifted(&[0..4, 5..9], -2, false), vec![3, 4, 4, 4, 9, 7, 8, 8, 8]);
    assert_eq!(shifted(&[0..4], 1, true), vec![4, 1, 2, 3, 9, 5, 6, 7, 8]);
    assert_eq!(shifted(&[0..4], -5, true), vec![2, 3, 4, 1, 9, 5, 6, 7, 8], "past the run's length it goes round again");
    assert_eq!(shifted(&[0..4], 9, false), vec![1, 1, 1, 1, 9, 5, 6, 7, 8]);
    // 16-bit cells move whole, with no rounding even under a factor.
    let mut bytes = vec![0u8; 6];
    for (i, x) in [0x1234u32, 0xABCD, 0x0F0F].iter().enumerate() {
        DataMode::U16HiLo.encode(*x, &mut bytes[i * 2..i * 2 + 2]);
    }
    let mut img16 = image(&bytes);
    let scaled = DataView { factor: 0.37, offset: 3.0, ..dec(DataMode::U16HiLo) };
    let p = run(&mut img16, &mut History::default(), &[0..6], &scaled, Op::Shift { by: 1, wrap: true });
    assert_eq!((p.cells, p.clamped), (3, 0));
    assert_eq!(img16.data(), &[0x0F, 0x0F, 0x12, 0x34, 0xAB, 0xCD]);
    // Undo puts it back.
    let mut img = image(&start);
    let mut h = History::default();
    run(&mut img, &mut h, &[0..4], &v, Op::Shift { by: 2, wrap: false });
    h.undo(&mut img);
    assert_eq!(img.data(), &[1, 2, 3, 4, 9, 5, 6, 7, 8]);
    assert_eq!(Op::Shift { by: -1, wrap: false }.label(), "shift left 1 cell");
    assert_eq!(Op::Shift { by: 3, wrap: true }.label(), "shift right 3 cells, wrapping");
}

#[test]
fn interpolate_draws_a_line_between_the_neighbours() {
    let mut img = image(&[10, 0, 0, 0, 50, 9]);
    let mut h = History::default();
    let v = dec(DataMode::U8);
    run(&mut img, &mut h, &[1..4], &v, Op::Interpolate);
    assert_eq!(img.data(), &[10, 20, 30, 40, 50, 9]);
    // At the start of the file only one side exists: it is copied.
    run(&mut img, &mut h, &[0..2], &v, Op::Interpolate);
    assert_eq!(&img.data()[..3], &[30, 30, 30]);
    assert!(propose(&img, &[0..6], &v, &Op::Interpolate, Source::Current).is_err());
}

#[test]
fn round_limit_and_original() {
    let mut img = image(&[3, 17, 26, 200]);
    let mut h = History::default();
    let tenth = DataView { factor: 0.1, ..dec(DataMode::U8) };
    run(&mut img, &mut h, &[0..4], &tenth, Op::Round(0));
    assert_eq!(img.data(), &[0, 20, 30, 200]);
    run(&mut img, &mut h, &[0..4], &tenth, Op::Limit { min: Some(1.0), max: Some(15.0) });
    assert_eq!(img.data(), &[10, 20, 30, 150]);
    assert!(propose(&img, &[0..1], &tenth, &Op::Limit { min: Some(5.0), max: Some(1.0) }, Source::Current).is_err());
    run(&mut img, &mut h, &[1..3], &tenth, Op::Original);
    assert_eq!(img.data(), &[10, 17, 26, 150]);
}

#[test]
fn undo_and_redo_run_in_order_and_steps_merge() {
    let mut img = image(&[1, 2, 3, 4]);
    let mut h = History::default();
    let v = dec(DataMode::U8);
    run(&mut img, &mut h, &[0..2], &v, Op::Set(9.0));
    for _ in 0..5 {
        run(&mut img, &mut h, &[0..4], &v, Op::Step(1));
    }
    assert_eq!(img.data(), &[14, 14, 8, 9]);
    assert_eq!(h.len(), 2, "holding + is one undo step");
    let (label, writes) = h.undo(&mut img).unwrap();
    assert_eq!(label, "step +1");
    assert_eq!(writes, vec![(0, vec![9, 9, 3, 4])]);
    assert_eq!(img.data(), &[9, 9, 3, 4]);
    h.redo(&mut img);
    assert_eq!(img.data(), &[14, 14, 8, 9]);
    h.undo(&mut img);
    h.undo(&mut img);
    assert_eq!(img.data(), &[1, 2, 3, 4]);
    assert!(!h.can_undo() && h.can_redo());
    assert_eq!(img.changed_bytes(), 0);
    // A new edit drops what could be redone.
    run(&mut img, &mut h, &[3..4], &v, Op::Set(0.0));
    assert!(!h.can_redo());
}

/// HEX-8 acceptance: any mix of edits, all undone, gives the starting bytes exactly.
#[test]
fn undoing_everything_restores_the_starting_bytes() {
    let start = crate::synthetic_image(64 * 1024, 7);
    let mut img = Image::new(start.clone());
    let mut h = History::default();
    let mut seed = 0x9E37_79B9_7F4A_7C15u64;
    let mut rnd = move |n: usize| {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        (seed % n as u64) as usize
    };
    let modes = [DataMode::U8, DataMode::U16HiLo, DataMode::U16LoHi, DataMode::U32HiLo, DataMode::F32LoHi];
    let mut applied = 0;
    for round in 0..400 {
        let mode = modes[rnd(modes.len())];
        let w = mode.width();
        let view = DataView { signed: rnd(2) == 0, factor: [1.0, 0.01, 2.5][rnd(3)], offset: [0.0, -40.0][rnd(2)], ..dec(mode) };
        let mut ranges = Vec::new();
        let mut at = rnd(4096) * w;
        for _ in 0..1 + rnd(4) {
            let len = (1 + rnd(40)) * w;
            if at + len + w > start.len() {
                break;
            }
            ranges.push(at..at + len);
            at += len + (1 + rnd(30)) * w;
        }
        let op = match rnd(8) {
            0 => Op::Set(rnd(1000) as f64 - 200.0),
            1 => Op::Add(rnd(100) as f64 - 50.0),
            2 => Op::Percent(rnd(60) as f64 - 30.0),
            3 => Op::Step(rnd(7) as i64 - 3),
            4 => Op::Interpolate,
            5 => Op::Round(rnd(3) as u8),
            6 => Op::Limit { min: Some(-10.0), max: Some(300.0) },
            _ => Op::Original,
        };
        let source = if rnd(4) == 0 { Source::Original } else { Source::Current };
        if let Ok(p) = propose(&img, &ranges, &view, &op, source) {
            applied += !p.is_empty() as usize;
            h.apply(&mut img, p);
        }
        if round % 50 == 49 {
            // Undo and redo a few in the middle too.
            for _ in 0..3 {
                h.undo(&mut img);
            }
            for _ in 0..2 {
                h.redo(&mut img);
            }
        }
    }
    assert!(applied > 300, "the test really changed things ({applied})");
    assert_ne!(img.data(), &start[..]);
    while h.undo(&mut img).is_some() {}
    assert_eq!(img.data(), &start[..]);
    assert_eq!(img.changed_bytes(), 0);
}

#[test]
fn limit_leaves_float_cells_that_hold_no_number() {
    let mut bytes = vec![0u8; 8];
    DataMode::F32LoHi.encode(u32::MAX, &mut bytes[..4]); // erased flash reads as NaN
    DataMode::F32LoHi.encode((-5.0f32).to_bits(), &mut bytes[4..]);
    let img = image(&bytes);
    let f = dec(DataMode::F32LoHi);
    for (min, max, expected) in [(Some(0.0), None, 0.0f32), (None, Some(-10.0), -10.0)] {
        let p = propose(&img, std::slice::from_ref(&(0..8)), &f, &Op::Limit { min, max }, Source::Current).unwrap();
        assert_eq!((p.cells, p.clamped, p.patches.len()), (1, 0, 1));
        assert_eq!((p.patches[0].offset, p.patches[0].after.clone()), (4, expected.to_le_bytes().to_vec()));
    }
}

#[test]
fn the_steps_are_listed_in_the_order_made_whatever_is_undone() {
    let mut img = image(&[0; 8]);
    let mut h = History::default();
    assert_eq!((h.step(0).is_none(), h.steps_to(0), h.steps_to(9)), (true, Jump::Stay, Jump::Stay));
    for (at, bytes, label) in [(0, [1, 9], "one"), (1, [9, 2], "two"), (2, [3, 9], "three")] {
        let p = Proposal::bytes(&img, at, &bytes, label).unwrap();
        h.apply(&mut img, p);
    }
    let labels = |h: &History| (0..4).map(|i| h.step(i).map(|s| s.label.clone())).collect::<Vec<_>>();
    let all = vec![Some("one".to_string()), Some("two".into()), Some("three".into()), None];
    assert_eq!(labels(&h), all);
    let ids: Vec<u64> = (0..3).map(|i| h.step(i).unwrap().id()).collect();
    assert!(ids[0] != ids[1] && ids[1] != ids[2] && ids[0] != ids[2]);
    // The first byte of "two" was 9 already (written by "one"), so only one of its bytes changes.
    assert_eq!((h.step(0).unwrap().changed_bytes(), h.step(1).unwrap().changed_bytes()), (2, 1));
    assert_eq!(h.step(2).unwrap().first_offset(), Some(2));
    h.undo(&mut img);
    h.undo(&mut img);
    assert_eq!(labels(&h), all, "undone steps keep their place after the done ones");
    assert_eq!((h.len(), h.redo_len()), (1, 2));
    assert_eq!((0..3).map(|i| h.step(i).unwrap().id()).collect::<Vec<_>>(), ids);
    assert_eq!((h.steps_to(0), h.steps_to(1), h.steps_to(3), h.steps_to(99)), (Jump::Undo(1), Jump::Stay, Jump::Redo(2), Jump::Redo(2)));
    // A step that takes in a further edit is a new step to a list that kept its figures.
    let mut h = History::default();
    let v = dec(DataMode::U8);
    run(&mut img, &mut h, &[0..1], &v, Op::Step(1));
    let first = h.step(0).unwrap().id();
    run(&mut img, &mut h, &[0..1], &v, Op::Step(1));
    assert_eq!(h.len(), 1);
    assert_ne!(h.step(0).unwrap().id(), first);
}
