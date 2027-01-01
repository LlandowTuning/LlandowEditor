use super::*;

fn with_x_axis(name: &str, address: u64, axis_at: u64) -> MapDef {
    let mut m = MapDef::new(name, "e", address, 4, 2, DataMode::U8);
    m.x_axis.source =
        AxisSource::Memory { address: axis_at, storage: DataMode::U8, signed: false, factor: 1.0, offset: 0.0, formula: None };
    m
}

#[test]
fn a_shared_axis_is_not_an_overlap_and_its_users_are_found() {
    let a = with_x_axis("A", 0x100, 0x10);
    let b = with_x_axis("B", 0x200, 0x10);
    let c = with_x_axis("C", 0x300, 0x12); // reads part of the same bytes, differently
    assert_eq!(overlap(&a, &b), None, "the same axis bytes: shared, not overlapping");
    assert_eq!(overlap(&a, &c), Some(0x12..0x14), "a different axis over some of the bytes is an overlap");
    let maps = [a.clone(), b.clone(), c.clone()];
    let users: Vec<(&str, AxisDir)> = axis_users(&maps, "e", &(0x11..0x12)).into_iter().map(|(m, d)| (m.name.as_str(), d)).collect();
    assert_eq!(users, [("A", AxisDir::X), ("B", AxisDir::X)]);
    assert_eq!(axis_users(&maps, "e", &(0x13..0x14)).len(), 3);
    assert!(axis_users(&maps, "other", &(0x10..0x14)).is_empty());
    let v = a.x_axis.view().unwrap();
    assert_eq!(v.mode, DataMode::U8);
    assert!(MapDef::new("plain", "e", 0, 2, 2, DataMode::U8).x_axis.view().is_none());
}
