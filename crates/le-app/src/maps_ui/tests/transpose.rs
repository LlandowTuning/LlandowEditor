//! Transpose in one click: the definition it makes, and the button's way to it.
use super::*;
use crate::maps_ui::transpose::transposed;

#[test]
fn a_transposed_map_shows_every_stored_cell_at_its_column_and_row() {
    // Every way a map can be laid out already: transposed, mirrored either way, rows reversed, stored by columns.
    for layout in 0..32u32 {
        let mut m = MapDef::new("KF", "e", 0x40, 3, 2, DataMode::U16HiLo);
        m.x_axis.source = maps::AxisSource::Fixed { values: vec![10.0, 20.0, 30.0] };
        m.y_axis.source = maps::AxisSource::Fixed { values: vec![1.0, 2.0] };
        m.inputs.x = Some("rpm".into());
        m.transpose = layout & 1 != 0;
        m.mirror_x = layout & 2 != 0;
        m.mirror_y = layout & 4 != 0;
        m.rows_reversed = layout & 8 != 0;
        m.column_major = layout & 16 != 0;
        m.validate(4096).unwrap();
        let t = transposed(&m);
        t.validate(4096).unwrap();
        assert_eq!((t.columns, t.rows), (2, 3));
        assert!(t.x_axis == m.y_axis && t.y_axis == m.x_axis, "the axes change places");
        assert_eq!((t.inputs.x.as_deref(), t.inputs.y.as_deref()), (None, Some("rpm")));
        for row in 0..2 {
            for column in 0..3 {
                assert_eq!(t.cell_offset(column, row), m.cell_offset(row, column), "layout {layout:05b}, cell ({row}, {column})");
            }
        }
        assert!(transposed(&t) == m, "twice is back where it began");
    }
}

#[test]
fn the_transpose_button_turns_the_shown_map_as_one_undo_step() {
    let mut h = harness();
    let s = h.state_mut();
    let element = element_of(&s.project);
    let mut m = MapDef::new("KF", &element, 0x100, 4, 2, DataMode::U8);
    m.x_axis.source = maps::AxisSource::Fixed { values: vec![1.0, 2.0, 3.0, 4.0] };
    let mut pack = Pack::new("Pack", Origin::User);
    let (id, map_id) = (pack.pack_id.clone(), m.map_id.clone());
    pack.maps.push(m.clone());
    assert!(s.maps.change_packs(&mut s.project, "new pack", vec![(id.clone(), Some(pack))]));
    settle(s);
    s.maps.open_window(&id, &map_id);
    h.run();
    h.state_mut().maps.windows[0].cursor = (1, 3);
    h.run();

    h.get_by_label("Transpose").click();
    h.run();
    h.run();
    let s = h.state_mut();
    settle(s);
    let now = s.project.pack(&id).unwrap().map(&map_id).unwrap().clone();
    assert_eq!((now.columns, now.rows, now.transpose), (2, 4, true));
    assert!(now.y_axis == m.x_axis, "the column breakpoints are the row breakpoints now");
    assert_eq!(now.value_at(&s.grid.image, 3, 1), m.value_at(&s.grid.image, 1, 3), "the same cell, at (column, row)");
    assert_eq!(s.grid.changes.undo_label(), Some("transpose KF"));
    assert_eq!(s.maps.windows.len(), 1);
    assert_eq!(s.maps.windows[0].cursor, (3, 1), "the cursor stays on its cell");

    s.grid.undo();
    settle(s);
    assert!(*s.project.pack(&id).unwrap().map(&map_id).unwrap() == m, "one undo puts the definition back");
}
