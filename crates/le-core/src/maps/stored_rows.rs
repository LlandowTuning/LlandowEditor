use super::*;
use crate::compare::{self, How};
use crate::edit::{History, Op};

fn fixture() -> (MapDef, Image) {
    let mut bytes = vec![0u8; 0x2C];
    bytes[0x10..0x16].copy_from_slice(&[0x03, 0xE8, 0x07, 0xD0, 0x0B, 0xB8]);
    bytes[0x20..].copy_from_slice(&[0, 50, 0, 51, 0, 30, 0, 31, 0, 10, 0, 11]);
    let mut m = MapDef::new("Reversed", "e", 0x20, 2, 3, DataMode::U16HiLo);
    m.y_axis.source =
        AxisSource::Memory { address: 0x10, storage: DataMode::U16HiLo, signed: false, factor: 1.0, offset: 0.0, formula: None };
    m.rows_reversed = true;
    (m, Image::new(bytes))
}

fn offsets(m: &MapDef) -> Vec<usize> {
    (0..m.rows as usize).flat_map(|r| (0..m.columns as usize).map(move |c| m.cell_offset(r, c))).collect()
}

#[test]
fn reversed_rows_keep_ascending_breakpoints_and_edit_the_right_word() {
    let (mut m, mut image) = fixture();
    let before = image.data().to_vec();
    assert!(m.validate(before.len()).is_ok());
    assert_eq!(m.extent(), 0x20..0x2C);
    assert_eq!(m.cell_ranges(), [0x20..0x2C]);
    assert_eq!(offsets(&m), [0x28, 0x2A, 0x24, 0x26, 0x20, 0x22]);
    assert_eq!(m.positions(Along::Columns, &image), [1000.0, 2000.0, 3000.0]);
    assert_eq!(m.axis_offset(AxisDir::Y, 0), Some(0x10));
    let text = to_text(&m, &image, corners((0, 0), (2, 1)), true);
    assert!(text.ends_with("\n1000\t10\t11\n2000\t30\t31\n3000\t50\t51\n"), "{text}");
    assert_eq!(paste_cells(&m, corners((0, 0), (0, 1)), &[vec![10.0, 12.0]]).unwrap(), [(0x28, 10.0), (0x2A, 12.0)]);

    let mut history = History::default();
    let edit = m.propose(&image, [(0, 1)], &Op::Set(12.0)).unwrap();
    history.apply(&mut image, edit);
    assert_eq!(&image.data()[0x2A..], [0, 12]);
    assert_eq!(&image.data()[..0x2A], &before[..0x2A]);
    assert_eq!(compare::cell_delta(&m, &before, image.data(), 0), [0., 1., 0., 0., 0., 0.].map(Some));
    history.undo(&mut image).unwrap();
    assert_eq!(image.data(), before);

    m.mirror_y = true;
    assert_eq!(m.axis_values(AxisDir::Y, &image), [3000.0, 2000.0, 1000.0]);
    assert_eq!(m.axis_offset(AxisDir::Y, 0), Some(0x14));
    assert_eq!(to_text(&m, &image, corners((0, 0), (0, 1)), false), "50\t51\n");
}

#[test]
fn reversal_follows_transpose_of_a_non_square_grid() {
    let (mut m, _) = fixture();
    m.transpose = true;
    assert_eq!(m.stored_size(), (2, 3));
    assert_eq!(offsets(&m), [0x26, 0x20, 0x28, 0x22, 0x2A, 0x24]);
    m.mirror_x = true;
    assert_eq!(offsets(&m), [0x20, 0x26, 0x22, 0x28, 0x24, 0x2A]);
    m.mirror_y = true;
    assert_eq!(offsets(&m), [0x24, 0x2A, 0x22, 0x28, 0x20, 0x26]);
}

#[test]
fn column_major_reverses_rows_within_each_column() {
    let (mut m, _) = fixture();
    m.column_major = true;
    assert_eq!(offsets(&m), [0x24, 0x2A, 0x22, 0x28, 0x20, 0x26]);
    assert_eq!(m.extent(), 0x20..0x2C);
}

#[test]
fn strides_leave_physical_ranges_and_next_copy_intact() {
    let (mut m, _) = fixture();
    m.cell_stride = 1;
    m.row_stride = 2;
    assert_eq!(offsets(&m), [0x30, 0x33, 0x28, 0x2B, 0x20, 0x23]);
    assert_eq!(m.extent(), 0x20..0x35);
    assert_eq!(m.cell_ranges(), [0x20..0x22, 0x23..0x25, 0x28..0x2A, 0x2B..0x2D, 0x30..0x32, 0x33..0x35]);
    let copy = m.next_copy();
    assert!(copy.rows_reversed);
    assert_eq!(copy.address, 0x38);
    assert_eq!(copy.cell_offset(0, 0), 0x48);
    assert_eq!(copy.axis_offset(AxisDir::Y, 0), Some(0x10));
}

#[test]
fn reversing_a_single_stored_row_does_not_reverse_its_columns() {
    let mut curve = MapDef::new("Curve", "e", 0x20, 3, 1, DataMode::U16HiLo);
    curve.rows_reversed = true;
    assert_eq!(offsets(&curve), [0x20, 0x22, 0x24]);
}

#[test]
fn stored_row_order_is_layout_but_not_detection_identity() {
    let (m, image) = fixture();
    let bytes = image.data();
    let mut other = compare::moved(&m, 0).unwrap();
    assert!(other.rows_reversed && compare::same_structure(&m, bytes, &other, bytes));
    let text = serde_json::to_string(&m).unwrap();
    assert!(text.contains("\"rowsReversed\":true"));
    assert_eq!(serde_json::from_str::<MapDef>(&text).unwrap(), m);
    other.rows_reversed = false;
    assert_eq!(m.find_key(), other.find_key());
    assert!(!compare::same_structure(&m, bytes, &other, bytes));
    other.map_id = new_id();
    let found = compare::match_maps(&[m], &[other], bytes, bytes, 0);
    assert_eq!(found[0].how, How::StructureDiffers, "matching bytes must not hide a storage disagreement");
}
