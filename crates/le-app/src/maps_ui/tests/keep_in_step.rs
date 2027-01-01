//! A bank group kept in step: what an edit in one member's map window does to
//! the others, and what leaves them alone.

use super::batch::banks;
use super::*;

/// Save a group of these maps as a current editor writes it.
fn save_group(project: &Project, pack: &Pack, members: &[usize], keep_in_step: bool) {
    let ids: Vec<_> = members.iter().map(|&i| serde_json::json!([pack.pack_id, pack.maps[i].map_id])).collect();
    let group = serde_json::json!({ "name": "Approved", "source": ids[0], "targets": ids[1..], "keepInStep": keep_in_step });
    let file = serde_json::json!({ "schemaVersion": 2, "groups": [group] });
    std::fs::write(project.root().join("bank-groups.json"), serde_json::to_vec_pretty(&file).unwrap()).unwrap();
}

#[test]
fn an_edit_of_one_member_is_listed_then_written_to_all_and_one_undo_takes_it_back() {
    let mut h = banks();
    let before = h.state().grid.image.data().to_vec();
    h.get_by_label("Torque bank 1").click();
    h.run();
    h.get_by_label("Torque bank 3").click_modifiers(egui::Modifiers::CTRL);
    h.run();
    h.get_by_label("Bank groups…").click();
    h.run();
    h.get_by_label("Group name").click();
    h.run();
    h.get_by_label("Group name").type_text("Approved");
    h.run();
    h.get_by_label("Save bank group").click();
    h.run();
    h.get_by_label("Keep in step").click();
    h.run();
    let file: serde_json::Value =
        serde_json::from_slice(&std::fs::read(h.state().project.root().join("bank-groups.json")).unwrap()).unwrap();
    assert_eq!((&file["schemaVersion"], &file["groups"][0]["keepInStep"]), (&serde_json::json!(2), &serde_json::json!(true)));

    let s = h.state_mut();
    let pack = s.project.pack_list().next().unwrap().0.clone();
    s.maps.open_window(&pack.pack_id, &pack.maps[0].map_id);
    h.run();
    h.get_by_label_contains("Kept in step · Approved · 2 maps");

    // The edit waits: nothing is written until the list of maps has been seen.
    let s = h.state_mut();
    let win = &mut s.maps.windows[0];
    win.anchor = Some((0, 0));
    win.cursor = (1, 1);
    table_edit::run(&pack.maps[0], win, &mut s.grid, Op::Add(5.0));
    h.run();
    assert_eq!(h.state().grid.image.data(), &before);
    h.get_by_label_contains("This map · Torque bank 1 · 0x100 · 4 cells");
    h.get_by_label_contains("Torque maps · Torque bank 3 · 0x300 · 4 cells · 4 differed before");
    h.get_by_label("Apply to 2 maps").click();
    h.run();

    let mut expected = before.clone();
    expected[0x100..0x104].copy_from_slice(&[15, 25, 35, 45]);
    expected[0x300..0x304].copy_from_slice(&[15, 25, 35, 45]);
    assert_eq!(h.state().grid.image.data(), &expected, "the member left out of the group keeps its values");
    assert_eq!(h.state().project.working(0).unwrap(), &expected);
    assert!(
        h.state().grid.note.as_deref().is_some_and(|note| note.contains("Approved") && note.contains("2 maps")),
        "{:?}",
        h.state().grid.note
    );
    assert_eq!(h.state().grid.changes.len(), 1);
    h.state_mut().grid.undo();
    h.run();
    assert_eq!(h.state().grid.image.data(), &before);
    assert_eq!(h.state().project.working(0).unwrap(), &before);
}

#[test]
fn a_member_that_cannot_take_the_edit_stops_the_whole_edit() {
    let folder = tempfile::tempdir().unwrap();
    let mut bytes = vec![0u8; 64];
    for at in [0, 8, 16] {
        bytes[at..at + 4].copy_from_slice(&[10, 20, 30, 40]);
    }
    let mut project = Project::create(&folder.path().join("Step.ltproj"), "Step", bytes.clone()).unwrap();
    let mut pack = Pack::new("Torque maps", Origin::User);
    for bank in 0..3 {
        pack.maps.push(MapDef::new(&format!("Torque bank {}", bank + 1), &element_of(&project), bank * 8, 2, 2, DataMode::U8));
    }
    project.save_pack(pack.clone()).unwrap();
    save_group(&project, &pack, &[0, 1, 2], true);
    let mut tools = selection_tools::Tools::default();
    tools.reload_groups(&project);
    let mut grid = HexGrid::new(Image::new(bytes.clone()));
    let mut win = MapWindow::new(&pack.pack_id, &pack.maps[0].map_id);
    win.anchor = Some((0, 0));
    win.cursor = (1, 1);

    let good = pack.clone();
    let mut locked = good.clone();
    locked.maps[2].read_only = true;
    let mut bounded = good.clone();
    bounded.maps[2].bounds.max = Some(20.0);
    let mut smaller = good.clone();
    smaller.maps[2].rows = 1;
    let mut missing = good.clone();
    missing.maps.pop();
    for (pack, why) in [(locked, "read-only"), (bounded, "out of bounds"), (smaller, "dimensions"), (missing, "missing")] {
        project.save_pack(pack.clone()).unwrap();
        win.in_step.refresh(&tools, &project, &pack, &pack.maps[0]);
        table_edit::run(&pack.maps[0], &mut win, &mut grid, Op::Add(5.0));
        let note = win.note.take().unwrap_or_default();
        assert!(note.starts_with("Not applied") && note.contains(why), "{why}: {note}");
        assert!(win.pending.is_none() && !grid.changes.can_undo(), "{why}");
        assert_eq!(grid.image.data(), &bytes, "{why}: not even the edited map changes");
    }

    // The same edit goes through once every member can take it, and comes back in one undo.
    project.save_pack(good.clone()).unwrap();
    win.in_step.refresh(&tools, &project, &good, &good.maps[0]);
    table_edit::run(&good.maps[0], &mut win, &mut grid, Op::Add(5.0));
    assert!(win.pending.is_some());
    assert_eq!(grid.image.data(), &bytes);
    table_edit::accept_pending(&good.maps[0], &mut win, &mut grid);
    for at in [0, 8, 16] {
        assert_eq!(&grid.image.data()[at..at + 4], &[15, 25, 35, 45]);
    }
    assert_eq!(grid.changes.len(), 1);
    grid.undo();
    assert_eq!(grid.image.data(), &bytes);
}

#[test]
fn a_group_that_is_not_ticked_and_edits_made_another_way_change_one_map_only() {
    let mut h = banks();
    let before = h.state().grid.image.data().to_vec();
    let s = h.state_mut();
    let pack = s.project.pack_list().next().unwrap().0.clone();
    let mut win = MapWindow::new(&pack.pack_id, &pack.maps[0].map_id);
    let link = |win: &mut MapWindow, project: &Project| {
        let mut tools = selection_tools::Tools::default();
        tools.reload_groups(project);
        win.in_step.refresh(&tools, project, &pack, &pack.maps[0]);
    };

    // Not ticked: the map window writes its own map at once, as it always did.
    save_group(&s.project, &pack, &[0, 1], false);
    link(&mut win, &s.project);
    table_edit::run(&pack.maps[0], &mut win, &mut s.grid, Op::Add(5.0));
    assert_eq!(s.grid.image.data()[0x100], 15);
    assert_eq!(&s.grid.image.data()[0x200..0x204], &before[0x200..0x204]);
    s.grid.undo();

    // Ticked: the same key press now waits for the group.
    save_group(&s.project, &pack, &[0, 1], true);
    link(&mut win, &s.project);
    table_edit::run(&pack.maps[0], &mut win, &mut s.grid, Op::Add(5.0));
    assert!(win.pending.is_some());
    assert_eq!(s.grid.image.data(), &before);

    // An edit of several maps, the hex view and any other proposal are not copied.
    s.maps.selection_tools = Default::default();
    h.run();
    h.get_by_label("Torque bank 1").click();
    h.run();
    h.get_by_label("Torque bank 3").click_modifiers(egui::Modifiers::CTRL);
    h.run();
    h.get_by_label("Edit selected maps (2)…").click();
    h.run();
    h.get_by_label("Value").click();
    h.run();
    h.get_by_label("Value").type_text("2");
    h.run();
    h.get_by_label("Preview changes").click();
    h.run();
    h.get_by_label("Apply selected").click();
    h.run();
    let s = h.state_mut();
    assert_eq!(&s.grid.image.data()[0x100..0x104], &[12, 22, 32, 42]);
    s.grid.select_ranges(vec![0x100..0x101, 0x101..0x102]);
    s.grid.run_op(Op::SetRaw(7), le_core::edit::Source::Current);
    let other = Proposal::bytes(&s.grid.image, 0x103, &[99], "as a plugin or an import proposes").unwrap();
    s.grid.commit(other);
    h.run();
    assert_eq!(&h.state().grid.image.data()[0x100..0x104], &[7, 7, 32, 99]);
    assert_eq!(&h.state().grid.image.data()[0x200..0x204], &before[0x200..0x204], "the other member is left alone");
    h.get_by_label_contains("Bank groups · 1 warning");
}
