use super::*;
use crate::DataMode;
use crate::edit::{History, Op};
use crate::maps::{Along, BitField, Origin, corners, interpolate};

fn join(kind: Kind, parts: &[&MapDef], image: &Image) -> Joined {
    Joined::build("Joined", kind, None, parts, "e", image).unwrap()
}

fn refusal(kind: Kind, parts: &[&MapDef], image: &Image) -> String {
    Joined::build("Joined", kind, None, parts, "e", image).unwrap_err()
}

fn every_cell(def: &MapDef) -> Vec<(usize, usize)> {
    (0..def.rows as usize).flat_map(|r| (0..def.columns as usize).map(move |c| (r, c))).collect()
}

fn offsets(p: &Proposal) -> Vec<Range<usize>> {
    p.patches.iter().map(|patch| patch.offset..patch.offset + patch.after.len()).collect()
}

struct Random(u64);

impl Random {
    fn below(&mut self, n: u64) -> u64 {
        self.0 = self.0.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
        (self.0 >> 33) % n
    }

    fn flag(&mut self) -> bool {
        self.below(2) == 1
    }
}

/// Two to four parts that fit together as `kind`, each laid out its own way
/// (strides, storage order, transposed, mirrored, rows reversed), with spare
/// bytes between them, joined in an order that is not the order in the file,
/// over an image of random bytes.
fn random_parts(random: &mut Random, kind: Kind) -> (Vec<MapDef>, Image) {
    let storage = [DataMode::U8, DataMode::U16HiLo, DataMode::U16LoHi, DataMode::U32HiLo, DataMode::U32LoHi, DataMode::F32HiLo]
        [random.below(6) as usize];
    let bits = (!storage.is_float() && random.below(3) == 0).then(|| {
        let offset = random.below(storage.width() as u64 * 8);
        BitField { offset: offset as u8, width: 1 + random.below(storage.width() as u64 * 8 - offset) as u8 }
    });
    let signed = bits.is_none() && !storage.is_float() && random.flag();
    let shared = 1 + random.below(5) as u32;
    let mut parts = Vec::new();
    let mut next = random.below(9);
    for i in 0..2 + random.below(3) {
        let own = 1 + random.below(4) as u32;
        let (columns, rows) = if kind == Kind::Rows { (shared, own) } else { (own, shared) };
        let mut part = MapDef::new(&format!("Part {i}"), "e", next, columns, rows, storage);
        (part.signed, part.bits) = (signed, bits);
        (part.cell_stride, part.row_stride) = (random.below(3) as u32, random.below(4) as u32);
        (part.column_major, part.transpose) = (random.flag(), random.flag());
        (part.mirror_x, part.mirror_y, part.rows_reversed) = (random.flag(), random.flag(), random.flag());
        next = part.extent().end as u64 + random.below(6);
        parts.push(part);
    }
    if random.flag() {
        parts.reverse();
    }
    let (a, b) = (random.below(parts.len() as u64) as usize, random.below(parts.len() as u64) as usize);
    parts.swap(a, b);
    let image = Image::new((0..next + 4).map(|_| random.below(256) as u8).collect());
    (parts, image)
}

/// The part and its cell a joined cell must be, counted here without the join's own table.
fn expected_owner(kind: Kind, parts: &[MapDef], row: usize, col: usize) -> Owner {
    let mut along = if kind == Kind::Rows { row } else { col };
    for (part, map) in parts.iter().enumerate() {
        let own = map.axis_len(if kind == Kind::Rows { AxisDir::Y } else { AxisDir::X });
        if along < own {
            return if kind == Kind::Rows { Owner { part, row: along, col } } else { Owner { part, row, col: along } };
        }
        along -= own;
    }
    panic!("row {row}, column {col} is past the joined table");
}

#[test]
fn an_edit_of_one_joined_cell_changes_only_that_parts_cell() {
    let mut random = Random(24);
    for case in 0..80 {
        let kind = if case % 2 == 0 { Kind::Rows } else { Kind::Columns };
        let (parts, mut real) = random_parts(&mut random, kind);
        let joined = join(kind, &parts.iter().collect::<Vec<_>>(), &real);
        let def = joined.def();
        let image = joined.image(&real).unwrap();
        let opened = real.data().to_vec();
        let mask = match parts[0].bits {
            Some(bits) => bits.low_mask(),
            None => u32::MAX >> (32 - 8 * parts[0].width()),
        };
        let mut history = History::default();
        for (row, col) in every_cell(def) {
            let at = format!("case {case}, row {row}, column {col}");
            let owner = expected_owner(kind, &parts, row, col);
            let part = &parts[owner.part];
            let cell = part.ranges([(owner.row, owner.col)]);
            assert_eq!(joined.owner(row, col), Some(owner), "{at}");
            assert_eq!(joined.real_ranges(row, col), cell, "{at}");
            // It reads the cell of the part that owns it.
            let now = def.raw_at(&image, row, col).unwrap();
            assert_eq!(part.raw_at(&real, owner.row, owner.col), Some(now), "{at}");
            assert_eq!(def.value_at(&image, row, col), part.value_at(&real, owner.row, owner.col), "{at}");
            // Another raw number set through the join is written to that cell's bytes and no others.
            let new = now ^ (1 + random.below(mask as u64) as u32);
            let change = def.propose(&image, [(row, col)], &Op::SetRaw(new)).unwrap();
            let change = joined.proposal(&change, &real).unwrap();
            assert_eq!(offsets(&change), cell, "{at}");
            history.apply(&mut real, change);
            assert_eq!(part.raw_at(&real, owner.row, owner.col), Some(new), "{at}");
            assert!((0..opened.len()).all(|i| real.data()[i] == opened[i] || cell[0].contains(&i)), "{at}");
            history.undo(&mut real);
            assert_eq!(real.data(), opened, "{at}");
        }
        // The whole table at once: every part reads the new number, and no byte outside the parts' cells moves.
        let new = random.below(mask as u64 + 1) as u32;
        let change = joined.proposal(&def.propose(&image, every_cell(def), &Op::SetRaw(new)).unwrap(), &real).unwrap();
        history.apply(&mut real, change);
        let own: Vec<Range<usize>> = parts.iter().flat_map(|p| p.cell_ranges()).collect();
        assert!((0..opened.len()).all(|i| real.data()[i] == opened[i] || own.iter().any(|r| r.contains(&i))), "case {case}");
        for part in &parts {
            for (row, col) in every_cell(part) {
                assert_eq!(part.raw_at(&real, row, col), Some(new), "case {case}, {} row {row}, column {col}", part.name);
                // A bit field keeps the other bits of its word.
                let other = !part.bits.map_or(u32::MAX, BitField::mask);
                let word = |bytes: &[u8]| crate::decode(bytes, part.cell_offset(row, col), part.storage).unwrap() & other;
                assert_eq!(word(real.data()), word(&opened), "case {case}, {} row {row}, column {col}", part.name);
            }
        }
    }
}

/// Top at 40h and Bottom at 10h: two rows of two 16-bit cells each, Top first in the join.
fn two_blocks() -> (MapDef, MapDef, Image) {
    let top = MapDef::new("Top", "e", 0x40, 2, 2, DataMode::U16HiLo);
    let bottom = MapDef::new("Bottom", "e", 0x10, 2, 2, DataMode::U16HiLo);
    (top, bottom, Image::new((0..0x60).map(|i| i as u8).collect()))
}

#[test]
fn an_edit_across_the_boundary_is_one_step_and_undo_puts_every_block_back() {
    let (top, bottom, mut real) = two_blocks();
    let joined = join(Kind::Rows, &[&top, &bottom], &real);
    assert_eq!((joined.def().columns, joined.def().rows, joined.boundaries()), (2, 4, &[2][..]));
    let opened = real.data().to_vec();
    let mut history = History::default();
    // The two middle rows: the last of Top and the first of Bottom.
    let middle = [(1, 0), (1, 1), (2, 0), (2, 1)];
    let change = joined.def().propose(&joined.image(&real).unwrap(), middle, &Op::Add(1.0)).unwrap();
    let change = joined.proposal(&change, &real).unwrap();
    assert_eq!((offsets(&change), change.cells, change.label.as_str()), (vec![0x10..0x14, 0x44..0x48], 4, "add 1"));
    history.apply(&mut real, change);
    assert_eq!(history.len(), 1);
    assert_eq!((top.raw_at(&real, 1, 1), bottom.raw_at(&real, 0, 0)), (Some(0x4647 + 1), Some(0x1011 + 1)));
    assert_eq!((top.raw_at(&real, 0, 0), bottom.raw_at(&real, 1, 0)), (Some(0x4041), Some(0x1415)), "the outer rows are not touched");
    history.undo(&mut real);
    assert_eq!(real.data(), opened);
    assert!(!history.can_undo());
    // Held steps over the boundary stay one step: the merge key and the runs are kept.
    for _ in 0..3 {
        let change = joined.def().propose(&joined.image(&real).unwrap(), middle, &Op::Step(1)).unwrap();
        let change = joined.proposal(&change, &real).unwrap();
        history.apply(&mut real, change);
    }
    assert_eq!((history.len(), top.raw_at(&real, 1, 0), bottom.raw_at(&real, 0, 1)), (1, Some(0x4445 + 3), Some(0x1213 + 3)));
    history.undo(&mut real);
    assert_eq!(real.data(), opened);
}

#[test]
fn gap_bytes_and_unchanged_cells_keep_their_bytes() {
    // Left: 2 × 2, one spare byte after each cell and two more after each row
    // (cells at 0, 2, 6 and 8). Right: one column of two, at 10h and 11h.
    let mut left = MapDef::new("Left", "e", 0, 2, 2, DataMode::U8);
    (left.cell_stride, left.row_stride) = (1, 2);
    let right = MapDef::new("Right", "e", 0x10, 1, 2, DataMode::U8);
    let mut bytes = vec![0xEE; 0x18];
    for (at, value) in [(0, 7), (2, 1), (6, 2), (8, 7), (0x10, 3), (0x11, 7)] {
        bytes[at] = value;
    }
    let mut real = Image::new(bytes.clone());
    let joined = join(Kind::Columns, &[&left, &right], &real);
    let image = joined.image(&real).unwrap();
    assert_eq!(image.data(), [7, 1, 3, 2, 7, 7], "row after row, with no gap byte");
    let change = joined.def().propose(&image, every_cell(joined.def()), &Op::Set(7.0)).unwrap();
    let change = joined.proposal(&change, &real).unwrap();
    assert_eq!((offsets(&change), change.cells), (vec![2..3, 6..7, 0x10..0x11], 3), "the cells already at 7 are left out");
    History::default().apply(&mut real, change);
    for (at, value) in [(2, 7), (6, 7), (0x10, 7)] {
        bytes[at] = value;
    }
    assert_eq!(real.data(), bytes);
    // Two curves whose cells alternate in the file, each in the other's spare
    // bytes: their bytes touch, so one run is written, and every cell is its own part's.
    let mut even = MapDef::new("Even", "e", 0, 3, 1, DataMode::U8);
    let mut odd = MapDef::new("Odd", "e", 1, 3, 1, DataMode::U8);
    (even.cell_stride, odd.cell_stride) = (1, 1);
    let mut real = Image::new(vec![0, 10, 1, 11, 2, 12, 0xEE]);
    let joined = join(Kind::Rows, &[&odd, &even], &real);
    assert_eq!(joined.image(&real).unwrap().data(), [10, 11, 12, 0, 1, 2]);
    let change = joined.def().propose(&joined.image(&real).unwrap(), [(0, 0), (0, 1), (1, 0), (1, 2)], &Op::Add(100.0)).unwrap();
    let change = joined.proposal(&change, &real).unwrap();
    assert_eq!(offsets(&change), vec![0..2, 3..5]);
    History::default().apply(&mut real, change);
    assert_eq!(real.data(), [100, 110, 1, 111, 102, 12, 0xEE]);
}

#[test]
fn restore_puts_back_the_parts_original_bytes() {
    let (top, bottom, opened) = two_blocks();
    let mut now = opened.data().to_vec();
    // One cell of each part changed since the file was opened, and a byte that belongs to neither.
    (now[0x42], now[0x17], now[0x30]) = (0xAA, 0xBB, 0xCC);
    let mut real = Image::with_baseline(opened.data().to_vec(), now).unwrap();
    let joined = join(Kind::Rows, &[&top, &bottom], &real);
    let image = joined.image(&real).unwrap();
    assert_eq!(image.changed_bytes(), 2, "only the parts' cells are in the table");
    let change = joined.def().propose(&image, every_cell(joined.def()), &Op::Original).unwrap();
    let change = joined.proposal(&change, &real).unwrap();
    assert_eq!((offsets(&change), change.cells), (vec![0x16..0x18, 0x42..0x44], 2));
    History::default().apply(&mut real, change);
    assert_eq!((real.data()[0x42], real.data()[0x17], real.data()[0x30]), (0x42, 0x17, 0xCC));
    // With a comparison reference chosen, restoring the original and restoring the reference each write their own bytes.
    real.write(0x40, &[9, 9]);
    let mut reference = opened.data().to_vec();
    reference[0x40] = 0x77;
    real.set_sources(opened.data(), reference, true);
    let image = joined.image(&real).unwrap();
    let written = |op: Op| joined.proposal(&joined.def().propose(&image, [(0, 0)], &op).unwrap(), &real).unwrap().patches[0].after.clone();
    assert_eq!((written(Op::Original), written(Op::Reference)), (vec![0x40, 0x41], vec![0x77, 0x41]));
}

#[test]
fn a_proposal_made_on_older_bytes_is_refused() {
    let (top, bottom, mut real) = two_blocks();
    let joined = join(Kind::Rows, &[&top, &bottom], &real);
    let image = joined.image(&real).unwrap();
    let change = joined.def().propose(&image, [(0, 0), (3, 1)], &Op::Set(9.0)).unwrap();
    assert!(joined.proposal(&change, &real).is_ok());
    // One of the two cells is changed elsewhere before the change is applied.
    real.write(bottom.cell_offset(1, 1), &[0, 1]);
    assert_eq!(joined.proposal(&change, &real).unwrap_err(), EXPIRED);
    // A change that was worked out for a larger table has no bytes here.
    let stray = Proposal { patches: vec![Patch { offset: image.len(), before: vec![0], after: vec![1] }], ..change };
    assert_eq!(joined.proposal(&stray, &real).unwrap_err(), EXPIRED);
    assert!(joined.image(&Image::new(vec![0; 0x41])).is_none(), "an image too short for the parts");
}

#[test]
fn a_locked_part_locks_the_table() {
    let (top, mut bottom, real) = two_blocks();
    bottom.read_only = true;
    let joined = join(Kind::Rows, &[&top, &bottom], &real);
    let image = joined.image(&real).unwrap();
    assert_eq!(joined.locked().unwrap(), "Bottom is read-only; untick it in Properties to edit");
    // Not even the cells of the part that is not locked.
    assert!(joined.def().propose(&image, [(0, 0)], &Op::Set(1.0)).unwrap_err().contains("read-only"));
    assert!(joined.def().propose_values(&image, &[(0, 1.0)], "paste").is_err());
    assert!(joined.def().propose(&image, [(0, 0)], &Op::Original).is_ok());
    assert_eq!(join(Kind::Rows, &[&top, &MapDef { read_only: false, ..bottom }], &real).locked(), None);
}

#[test]
fn the_joined_axis_runs_through_the_parts_and_interpolating_follows_it() {
    // Two curves side by side: 0, 10, 20 and then 40, 80 along X.
    let mut left = MapDef::new("Left", "e", 0, 3, 1, DataMode::U8);
    left.x_axis.source = AxisSource::Fixed { values: vec![0.0, 10.0, 20.0] };
    let mut right = MapDef::new("Right", "e", 8, 2, 1, DataMode::U8);
    // Read from the file: 40 and 80 at 0Ch.
    right.x_axis.source =
        AxisSource::Memory { address: 0xC, storage: DataMode::U8, signed: false, factor: 1.0, offset: 0.0, formula: None };
    let mut real = Image::new(vec![0, 1, 1, 0, 0, 0, 0, 0, 1, 80, 0, 0, 40, 80]);
    let joined = join(Kind::Columns, &[&left, &right], &real);
    let def = joined.def();
    assert_eq!(def.axis_values(AxisDir::X, &real), [0.0, 10.0, 20.0, 40.0, 80.0]);
    assert_eq!(def.y_axis.source, AxisSource::Index, "both parts count their one row");
    let image = joined.image(&real).unwrap();
    // A straight line from 0 at 0 to 80 at 80 crosses the boundary by breakpoint value, not by cell count.
    let line = interpolate(def, &image, corners((0, 0), (0, 4)), Along::Rows).unwrap();
    let change = joined.proposal(&def.propose_values(&image, &line, "interpolate").unwrap(), &real).unwrap();
    History::default().apply(&mut real, change);
    assert_eq!(&real.data()[..3], [0, 10, 20]);
    assert_eq!(&real.data()[8..10], [40, 80]);
    // Below each other the two would have to share their X axis.
    assert_eq!(refusal(Kind::Rows, &[&left, &right], &real), "Right has 2 columns, Left has 3.");
}

#[test]
fn parts_that_share_bytes_or_differ_in_size_storage_scaling_or_breakpoints_are_refused() {
    let a = MapDef::new("A", "e", 0x10, 4, 2, DataMode::U8);
    let b = MapDef::new("B", "e", 0x40, 4, 2, DataMode::U8);
    let mut bytes = vec![0u8; 0x80];
    bytes[0x70..0x74].copy_from_slice(&f32::NAN.to_be_bytes());
    let image = Image::new(bytes);
    let with = |change: &dyn Fn(&mut MapDef)| {
        let mut other = b.clone();
        change(&mut other);
        other
    };
    assert_eq!(join(Kind::Rows, &[&a, &b], &image).def().size_text(), "4×4");
    assert_eq!(join(Kind::Columns, &[&a, &b], &image).def().size_text(), "8×2");

    assert_eq!(refusal(Kind::Rows, &[&a], &image), "Select at least two maps.");
    assert_eq!(refusal(Kind::Rows, &vec![&a; 257], &image), "A join takes at most 256 maps.");
    assert_eq!(refusal(Kind::Rows, &[&a, &with(&|m| m.potential = true)], &image), "Confirm B first.");
    assert_eq!(refusal(Kind::Rows, &[&a, &with(&|m| m.element_id = "f".into())], &image), "Choose maps in one memory.");
    assert_eq!(Joined::build("J", Kind::Rows, None, &[&a, &b], "f", &image).unwrap_err(), "Switch to the join's memory to open it.");
    assert!(refusal(Kind::Rows, &[&a, &with(&|m| m.address = 0x7C)], &image).starts_with("B: it runs past the end of the file"));

    assert_eq!(refusal(Kind::Rows, &[&a, &with(&|m| m.columns = 3)], &image), "B has 3 columns, A has 4.");
    assert_eq!(refusal(Kind::Columns, &[&a, &with(&|m| m.rows = 1)], &image), "B has 1 row, A has 2.");
    let differently = "B is stored or converted differently from A.";
    assert_eq!(refusal(Kind::Rows, &[&a, &with(&|m| m.signed = true)], &image), differently);
    assert_eq!(refusal(Kind::Rows, &[&a, &with(&|m| m.factor = 0.5)], &image), differently);
    assert_eq!(refusal(Kind::Rows, &[&a, &with(&|m| m.unit = "bar".into())], &image), differently);
    assert_eq!(refusal(Kind::Rows, &[&a, &with(&|m| m.bounds.max = Some(100.0))], &image), differently);
    // Two 16-bit maps of the same size, so that the byte order is all that differs.
    let wide = MapDef::new("A", "e", 0x10, 4, 2, DataMode::U16HiLo);
    let other_order = MapDef { storage: DataMode::U16LoHi, ..b.clone() };
    assert_eq!(refusal(Kind::Rows, &[&wide, &other_order], &image), differently);

    assert_eq!(refusal(Kind::Rows, &[&a, &with(&|m| m.address = 0x17)], &image), "A and B use the same bytes.");
    assert_eq!(refusal(Kind::Columns, &[&a, &a], &image), "A and A use the same bytes.", "the same map twice");

    let fixed = |values: &[f64]| AxisSource::Fixed { values: values.to_vec() };
    let ax = MapDef { x_axis: Axis { source: fixed(&[1.0, 2.0, 3.0, 4.0]), unit: "rpm".into(), ..Axis::default() }, ..a.clone() };
    let same = with(&|m| m.x_axis = ax.x_axis.clone());
    assert_eq!(join(Kind::Rows, &[&ax, &same], &image).def().x_axis.source, fixed(&[1.0, 2.0, 3.0, 4.0]));
    let other_value = MapDef { x_axis: Axis { source: fixed(&[1.0, 2.0, 3.0, 5.0]), ..ax.x_axis.clone() }, ..b.clone() };
    let other_unit = MapDef { x_axis: Axis { unit: "%".into(), ..ax.x_axis.clone() }, ..b.clone() };
    assert_eq!(refusal(Kind::Rows, &[&ax, &other_value], &image), "X breakpoints or units differ.");
    assert_eq!(refusal(Kind::Rows, &[&ax, &other_unit], &image), "X breakpoints or units differ.");
    // A breakpoint read from the file that is no number: a float axis over NaN bytes.
    let nan = AxisSource::Memory { address: 0x70, storage: DataMode::F32HiLo, signed: false, factor: 1.0, offset: 0.0, formula: None };
    let broken = MapDef { rows: 1, y_axis: Axis { source: nan, ..Axis::default() }, ..b.clone() };
    assert_eq!(refusal(Kind::Rows, &[&a, &broken], &image), "A breakpoint of B is not a number.");

    // Each alone is a map; together they are more cells than one may have.
    let large = Image::new(vec![0; 0x2_0000]);
    let (c, d) = (MapDef::new("C", "e", 0, 256, 200, DataMode::U8), MapDef::new("D", "e", 0x1_0000, 256, 200, DataMode::U8));
    assert_eq!(refusal(Kind::Rows, &[&c, &d], &large), "102400 cells is more than the 65536 a map may have");
}

#[test]
fn a_saved_join_is_built_from_the_packs_that_are_switched_on() {
    let image = Image::new(vec![0; 0x80]);
    let mut pack = Pack::new("Mine", Origin::User);
    pack.maps = vec![MapDef::new("A", "e", 0x10, 4, 2, DataMode::U8), MapDef::new("B", "e", 0x40, 4, 2, DataMode::U8)];
    let member = |map: usize| (pack.pack_id.clone(), pack.maps[map].map_id.clone());
    let mut record = Record { name: "Both".into(), kind: Kind::Rows, members: vec![member(1), member(0)], value: None };
    let joined = Joined::from_record(&record, &[(&pack, true)], "e", &image).unwrap();
    assert_eq!((joined.def().name.as_str(), joined.parts()[0].name.as_str(), joined.def().rows), ("Both", "B", 4));
    assert_eq!(Joined::from_record(&record, &[(&pack, false)], "e", &image).unwrap_err(), "Missing or disabled pack.");
    record.members[0].1 = "gone".into();
    assert_eq!(Joined::from_record(&record, &[(&pack, true)], "e", &image).unwrap_err(), "Missing map.");
    // The record is written with the keys the project file uses.
    let text =
        serde_json::to_string(&Record { name: "N".into(), kind: Kind::Columns, members: vec![("p".into(), "m".into())], value: None });
    assert_eq!(text.unwrap(), r#"{"name":"N","kind":"columns","members":[["p","m"]]}"#);
}

#[test]
fn high_and_low_bytes_are_one_number_and_a_carry_writes_both_blocks_in_one_step() {
    // The low bytes lie before the high bytes, with other bytes between and around them.
    let high = MapDef::new("High", "e", 0x10, 2, 1, DataMode::U8);
    let low = MapDef::new("Low", "e", 0x04, 2, 1, DataMode::U8);
    let mut bytes = vec![0xEE; 0x14];
    (bytes[0x10], bytes[0x04]) = (0x12, 0x34);
    (bytes[0x11], bytes[0x05]) = (0x00, 0xFF);
    let mut real = Image::new(bytes.clone());
    let joined = Joined::build("Limit", Kind::Bytes, None, &[&high, &low], "e", &real).unwrap();
    let def = joined.def();
    let image = joined.image(&real).unwrap();
    assert_eq!((def.columns, def.rows, joined.boundaries().len()), (2, 1, 0));
    assert_eq!((def.raw_at(&image, 0, 0), def.raw_at(&image, 0, 1)), (Some(0x1234), Some(0x00FF)));
    assert_eq!(joined.owner(0, 1), Some(Owner { part: 0, row: 0, col: 1 }));
    assert_eq!(joined.real_ranges(0, 1), vec![0x05..0x06, 0x11..0x12]);
    // 00FFh + 1 = 0100h: the high block and the low block change together, and one undo puts both back.
    let change = joined.proposal(&def.propose(&image, [(0, 1)], &Op::Step(1)).unwrap(), &real).unwrap();
    assert_eq!((offsets(&change), change.cells), (vec![0x05..0x06, 0x11..0x12], 1));
    let mut history = History::default();
    history.apply(&mut real, change);
    assert_eq!((history.len(), real.data()[0x11], real.data()[0x05]), (1, 0x01, 0x00));
    assert_eq!((high.raw_at(&real, 0, 1), low.raw_at(&real, 0, 1)), (Some(1), Some(0)));
    (bytes[0x11], bytes[0x05]) = (0x01, 0x00);
    assert_eq!(real.data(), bytes, "no other byte moved");
    history.undo(&mut real);
    assert_eq!((real.data()[0x11], real.data()[0x05]), (0x00, 0xFF));
    // The other way round the same bytes are another number, and signed they are below zero.
    let swapped = Joined::build("Limit", Kind::Bytes, None, &[&low, &high], "e", &real).unwrap();
    assert_eq!(swapped.def().raw_at(&swapped.image(&real).unwrap(), 0, 0), Some(0x3412));
    let value = ValueSpec { signed: true, factor: 0.5, offset: 1.0, unit: "mbar".into(), precision: Some(1) };
    let real = Image::new(vec![0xFF, 0xFE]);
    let (high, low) = (MapDef::new("High", "e", 0, 1, 1, DataMode::U8), MapDef::new("Low", "e", 1, 1, 1, DataMode::U8));
    let signed = Joined::build("Limit", Kind::Bytes, Some(&value), &[&high, &low], "e", &real).unwrap();
    assert_eq!(signed.def().value_at(&signed.image(&real).unwrap(), 0, 0), Some(-2.0 * 0.5 + 1.0));
    assert_eq!((signed.def().unit.as_str(), signed.def().precision), ("mbar", Some(1)));
    // What cannot be high and low bytes, each with its words.
    let wide = MapDef::new("Wide", "e", 0, 1, 1, DataMode::U16HiLo);
    let tall = MapDef::new("Tall", "e", 0, 1, 2, DataMode::U8);
    let refused = |parts: &[&MapDef]| Joined::build("Limit", Kind::Bytes, None, parts, "e", &real).unwrap_err();
    assert_eq!(refused(&[&high, &low, &low]), "Choose one map of high bytes and one of low bytes.");
    assert_eq!(refused(&[&high, &wide]), "Wide must be an 8-bit map without a bit field.");
    assert_eq!(refused(&[&high, &tall]), "Tall has 2 rows, High has 1.");
    assert_eq!(refused(&[&high, &high]), "High and High use the same bytes.");
}
