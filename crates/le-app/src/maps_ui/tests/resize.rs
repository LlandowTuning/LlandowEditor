//! "Drag start" and "Drag end" on maps with spare bytes between their rows.

use super::*;
use crate::grid::EdgeDrag;

/// Save `map`, drag one edge of it to the value at `to` as the hex view does,
/// and return the range the drag showed and the definition saved.
fn drag(mut map: MapDef, start: bool, to: usize) -> (std::ops::Range<usize>, MapDef) {
    let mut h = harness();
    let s = h.state_mut();
    let address = map.address as usize;
    map.element_id = element_of(&s.project);
    let mut pack = Pack::new("Mine", Origin::User);
    pack.maps.push(map);
    s.project.save_pack(pack.clone()).unwrap();
    s.maps.shared_packs_changed(&s.project);
    h.run();
    let s = h.state_mut();
    let label = s.grid.map_at(address).cloned().expect("the map is shown");
    let mut edge = EdgeDrag { start, from: label.range.clone(), step: label.step, proposed: label.range.clone() };
    edge.follow(to, 1);
    let new = edge.proposed;
    s.maps.resize_map(&mut s.project, &label.pack_id, &label.map_id, new.start, new.end);
    (new, s.project.pack(&pack.pack_id).unwrap().maps[0].clone())
}

/// 4 × 3 bytes at 0x200 with 4 spare bytes between stored lines: 20 bytes.
fn gapped(column_major: bool) -> MapDef {
    let (columns, rows) = if column_major { (3, 4) } else { (4, 3) };
    let mut map = MapDef::new("Gapped", "", 0x200, columns, rows, DataMode::U8);
    map.column_major = column_major;
    map.row_stride = 4;
    map
}

#[test]
fn drag_end_counts_the_rows_of_a_map_with_gaps() {
    // The first and the last value of the new row.
    for to in [0x218, 0x21B] {
        let (range, map) = drag(gapped(false), false, to);
        assert_eq!(range, 0x200..0x21C);
        assert_eq!((map.columns, map.rows, map.address), (4, 4, 0x200));
    }
}

#[test]
fn drag_start_puts_a_map_with_gaps_on_a_row_start() {
    let (range, map) = drag(gapped(false), true, 0x1F8);
    assert_eq!(range, 0x1F8..0x214);
    assert_eq!((map.columns, map.rows, map.address), (4, 4, 0x1F8));
}

#[test]
fn drag_end_counts_the_columns_of_a_column_map_with_gaps() {
    let (range, map) = drag(gapped(true), false, 0x218);
    assert_eq!(range, 0x200..0x21C);
    assert_eq!((map.columns, map.rows), (4, 4));
}

#[test]
fn drag_end_counts_the_points_of_a_curve_with_gaps() {
    let mut curve = MapDef::new("Curve", "", 0x200, 4, 1, DataMode::U8);
    curve.cell_stride = 1;
    let (range, map) = drag(curve, false, 0x208);
    assert_eq!(range, 0x200..0x209);
    assert_eq!((map.columns, map.rows), (5, 1));
}

#[test]
fn drag_end_on_a_map_without_gaps_adds_whole_rows() {
    let (range, map) = drag(MapDef::new("Plain", "", 0x200, 4, 3, DataMode::U8), false, 0x20F);
    assert_eq!(range, 0x200..0x210);
    assert_eq!((map.columns, map.rows), (4, 4));
}
