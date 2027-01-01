use super::*;

fn checkpoint(h: &mut egui_kittest::Harness<'static, State>, action: &str) {
    let menu = if action == "Set checkpoint" { "Checkpoint" } else { "Checkpoint ✓" };
    h.get_by_label(menu).click();
    h.run();
    #[cfg(feature = "render-tests")]
    if action == "Replace checkpoint"
        && let Some(folder) = std::env::var_os("LT_RENDER_DIR")
    {
        h.render().expect("renderer").save(std::path::Path::new(&folder).join("map-checkpoint.png")).unwrap();
    }
    h.get_by_label(action).click();
    h.run();
}

#[test]
fn checkpoint_follows_its_map_and_restores_working_bytes_without_changing_original() {
    let mut h = harness();
    let s = h.state_mut();
    let element = element_of(&s.project);
    let value = MapDef::new("Value", &element, 0x40, 1, 1, DataMode::U8);
    let mut table = MapDef::new("Table", &element, 0x80, 2, 2, DataMode::U8);
    table.x_axis.source =
        maps::AxisSource::Memory { address: 0x20, storage: DataMode::U8, signed: false, factor: 1.0, offset: 0.0, formula: None };
    let mut pack = Pack::new("Pack", Origin::User);
    let id = pack.pack_id.clone();
    pack.maps = vec![value.clone(), table.clone()];
    assert!(s.maps.change_packs(&mut s.project, "new pack", vec![(id.clone(), Some(pack))]));
    settle(s);
    s.maps.open_window(&id, &value.map_id);
    h.run();
    h.get_by_label("Step up").click();
    h.run();
    checkpoint(&mut h, "Set checkpoint");
    h.get_by_label("Next map").click();
    h.run();
    h.run();
    checkpoint(&mut h, "Set checkpoint");
    h.event(egui::Event::Paste("12 13".into()));
    h.run();
    checkpoint(&mut h, "Replace checkpoint");
    assert_eq!(h.state().maps.checkpoints.len(), 2);
    h.get_by_label("Close map").click();
    h.run();
    let s = h.state_mut();
    let expected = s.grid.image.data().to_vec();
    assert_eq!(&expected[0x80..0x82], &[12, 13]);
    for at in [0x20, 0x40, 0x80, 0x83] {
        s.grid.commit(Proposal::bytes(&s.grid.image, at, &[7], "hex edit").unwrap());
    }
    settle(s);
    s.maps.open_window(&id, &table.map_id);
    h.run();
    h.run();
    checkpoint(&mut h, "Restore checkpoint");
    let s = h.state_mut();
    assert_eq!(s.project.working(0).unwrap()[0x20], expected[0x20]);
    assert_eq!(&s.project.working(0).unwrap()[0x80..0x84], &expected[0x80..0x84]);
    assert_eq!(s.project.working(0).unwrap()[0x40], 7, "the other map is untouched");
    assert_eq!(s.project.original(0).unwrap()[0x80], 0x80);
    s.grid.undo();
    settle(s);
    for at in [0x20, 0x80, 0x83] {
        assert_eq!(s.project.working(0).unwrap()[at], 7);
    }
    s.grid.redo();
    settle(s);
    checkpoint(&mut h, "Clear checkpoint");
    assert_eq!(h.state().maps.checkpoints.len(), 1);
    h.get_by_label("Previous map").click();
    h.run();
    h.run();
    checkpoint(&mut h, "Restore checkpoint");
    assert_eq!(h.state().project.working(0).unwrap(), expected);
    assert_eq!(h.state().project.original(0).unwrap()[0x40], 0x40);
    h.state_mut().maps.reset();
    assert!(h.state().maps.checkpoints.is_empty());
}

#[test]
fn checkpoint_is_discarded_when_the_map_moves() {
    let mut h = harness();
    define_three_rows(&mut h);
    checkpoint(&mut h, "Set checkpoint");
    let s = h.state_mut();
    let w = &s.maps.windows[0];
    s.maps.resize_map(&mut s.project, &w.pack_id.clone(), &w.map_id.clone(), 0x210, 0x240);
    h.run();
    assert!(h.state().maps.checkpoints.is_empty());
}

#[test]
fn checkpoint_lists_only_the_axes_sharing_changed_breakpoints_before_restore() {
    let mut h = harness();
    let s = h.state_mut();
    let element = element_of(&s.project);
    let axis =
        |address| maps::AxisSource::Memory { address, storage: DataMode::U8, signed: false, factor: 1.0, offset: 0.0, formula: None };
    let mut source = MapDef::new("Fuel", &element, 0x100, 4, 2, DataMode::U8);
    source.x_axis.source = axis(0x20);
    let mut first = Pack::new("Primary", Origin::User);
    let id = first.pack_id.clone();
    first.maps.push(source.clone());
    let mut shared = MapDef::new("Pressure", &element, 0x200, 2, 2, DataMode::U8);
    shared.x_axis.source = axis(0x20); // Only the two unchanged breakpoints.
    shared.y_axis.source = axis(0x22); // Both changed bytes, one entry.
    let mut neighbour = MapDef::new("Nearby", &element, 0x300, 2, 1, DataMode::U8);
    neighbour.x_axis.source = axis(0x20);
    let mut second = Pack::new("Other", Origin::Imported);
    second.maps = vec![shared, neighbour];
    assert!(s.maps.change_packs(&mut s.project, "packs", vec![(id.clone(), Some(first)), (second.pack_id.clone(), Some(second))]));
    settle(s);
    s.maps.open_window(&id, &source.map_id);
    h.run();
    checkpoint(&mut h, "Set checkpoint");
    let s = h.state_mut();
    s.grid.commit(Proposal::bytes(&s.grid.image, 0x22, &[90, 91], "edit X").unwrap());
    settle(s);
    h.get_by_label("Checkpoint ✓").click();
    h.run();
    assert_eq!(h.get_all_by_label("Other · Pressure (Y axis)").count(), 1);
    assert!(h.query_by_label("Other · Pressure (X axis)").is_none());
    assert!(h.query_by_label_contains("Other · Nearby").is_none());
    assert_eq!(&h.state().project.working(0).unwrap()[0x22..0x24], &[90, 91]);
    h.get_by_label("Restore checkpoint").click();
    h.run();
    assert_eq!(&h.state().project.working(0).unwrap()[0x22..0x24], &[0x22, 0x23]);
    h.get_by_label("Checkpoint ✓").click();
    h.run();
    assert!(h.query_by_label_contains("Restoring shared axes").is_none());
    assert!(h.query_by_label_contains("Other · Pressure").is_none());
}
