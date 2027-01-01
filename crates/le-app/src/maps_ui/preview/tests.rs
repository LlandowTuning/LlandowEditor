use le_core::DataMode;
use le_core::maps::MAX_CELLS;

use super::*;

fn one(start: usize, len: usize) -> Source {
    Source::new(std::slice::from_ref(&(start..start + len)))
}

fn block(start: usize, across: usize, rows: usize, stride: usize) -> Source {
    Source::new(&(0..rows).map(|i| start + i * stride..start + i * stride + across).collect::<Vec<_>>())
}

#[test]
fn a_table_holds_whole_rows_and_counts_what_it_leaves_out() {
    let s = one(0x100, 33);
    let t = s.table(1, 16);
    assert_eq!((t.columns, t.rows, t.partial, t.spare, t.cut), (16, 2, 1, 0, false));
    let t = s.table(2, 8);
    assert_eq!((t.rows, t.partial, t.spare), (2, 0, 1));
    let t = s.table(4, 3);
    assert_eq!((t.rows, t.partial, t.spare), (2, 2, 1));
}

#[test]
fn columns_stay_between_one_and_the_number_of_values() {
    let s = one(0, 6);
    let t = s.table(1, 0);
    assert_eq!((t.columns, t.rows), (1, 6));
    let t = s.table(1, 100);
    assert_eq!((t.columns, t.rows, t.partial), (6, 1, 0));
    // Smaller than one value: nothing to show.
    let t = one(0, 3).table(4, 8);
    assert_eq!((t.rows, t.spare), (0, 3));
}

#[test]
fn a_selection_past_the_largest_map_is_cut_to_it() {
    let exact = one(0, MAX_CELLS).table(1, 256);
    assert_eq!((exact.rows, exact.cut), (256, false));
    let over = one(0, MAX_CELLS + 1).table(1, 256);
    assert_eq!((over.rows, over.partial, over.cut), (256, 0, true));
    let huge = one(0, MAX_BYTES * 8);
    assert_eq!(huge.table(4, 256).rows, 256);
    assert!(huge.table(4, 256).cut);
    assert_eq!(huge.gather(&vec![0; MAX_BYTES * 8], 2).len(), MAX_CELLS * 2);
    // Many areas: whole ones are kept, and the rest is said to be missing.
    let many = block(0, 1000, 300, 2000);
    assert!(many.table(4, 250).cut);
    assert_eq!(many.parts.last().unwrap().len(), 1000);
}

#[test]
fn the_values_are_the_selected_bytes_end_to_end() {
    let data: Vec<u8> = (0..32).collect();
    let s = block(1, 3, 2, 8);
    assert_eq!(s.gather(&data, 1), [1, 2, 3, 9, 10, 11]);
    // A 16-bit value never joins two rows: the third byte of each is left out.
    assert_eq!(s.gather(&data, 2), [1, 2, 9, 10]);
    assert_eq!((s.offset_of(1, 3), s.offset_of(2, 1), s.offset_of(1, 6)), (Some(9), Some(9), None));
    // A selection past the end of a shorter file stops there.
    assert_eq!(one(30, 8).gather(&data, 1), [30, 31]);
}

#[test]
fn one_run_of_bytes_is_a_map_at_its_start_with_any_columns() {
    let s = one(0x40, 24);
    assert_eq!(s.place(1, 8), Ok((0x40, 0)));
    assert_eq!(s.place(1, 5), Ok((0x40, 0)));
    assert_eq!(s.place(2, 4), Ok((0x40, 0)));
}

#[test]
fn a_block_is_a_map_with_the_gap_between_its_rows() {
    let s = block(0x10, 4, 3, 16);
    assert_eq!(s.place(1, 4), Ok((0x10, 12)));
    assert_eq!(s.place(2, 2), Ok((0x10, 12)));
    assert_eq!(s.place(1, 6), Err("Set Columns to 4 to define the selected block as a map.".into()));
    // Columns that fit in the first row read one run of bytes.
    assert_eq!(block(0x10, 8, 1, 16).place(1, 8), Ok((0x10, 0)));
    // An odd width in 16 bit: the byte left over is part of the gap.
    assert_eq!(block(0x10, 5, 3, 16).place(2, 2), Ok((0x10, 12)));
}

#[test]
fn scattered_areas_are_not_a_map() {
    let words = "The selected areas are not evenly spaced, so they cannot be one map.";
    let unequal = Source::new(&[0..4, 16..22]);
    assert_eq!(unequal.place(1, 5), Err(words.into()));
    let uneven = Source::new(&[0..4, 16..20, 40..44]);
    assert_eq!(uneven.place(1, 4), Err(words.into()));
    assert_eq!(one(0, 1).place(2, 1), Err("The selection does not fill one row.".into()));
}

#[test]
fn the_notes_name_what_is_left_out() {
    let note = |s: Source, width: usize, columns: usize, mode: DataMode| left_out(&s.table(width, columns), mode);
    assert!(note(one(0, 16), 1, 8, DataMode::U8).is_empty());
    assert_eq!(note(one(0, 9), 1, 8, DataMode::U8), ["The last value does not fill a row and is left out."]);
    assert_eq!(
        note(one(0, 15), 2, 4, DataMode::U16HiLo),
        ["The last 3 values do not fill a row and are left out.", "1 byte does not make a whole 16-bit value and is left out."]
    );
    assert_eq!(note(one(0, 7), 4, 1, DataMode::U32LoHi), ["3 bytes do not make whole 32-bit values and are left out."]);
    assert_eq!(note(one(0, MAX_CELLS + 8), 1, 16, DataMode::U8), ["Only the first 65536 values of the selection are shown."]);
}
