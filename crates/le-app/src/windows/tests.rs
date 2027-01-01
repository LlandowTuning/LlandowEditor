use super::*;
use egui_kittest::Harness;
use le_core::edit::{Patch, Proposal};

fn noise(len: usize, seed: u64) -> Vec<u8> {
    let mut x = seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1;
    (0..len)
        .map(|_| {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            (x >> 24) as u8
        })
        .collect()
}

const SHIFT: usize = 0x300;

/// Two projects: "First" (16 KiB), and "Second", which is 0x300 other
/// bytes followed by First's with four bytes changed at First's 0x2000.
fn two_projects(dir: &Path) -> (PathBuf, PathBuf) {
    std::fs::create_dir_all(dir).unwrap();
    let a = noise(0x4000, 1);
    let mut b = noise(SHIFT, 2);
    b.extend_from_slice(&a);
    for x in &mut b[SHIFT + 0x2000..SHIFT + 0x2004] {
        *x = x.wrapping_add(0x11);
    }
    let (ra, rb) = (dir.join("First.ltproj"), dir.join("Second.ltproj"));
    drop(Project::create(&ra, "First", a).unwrap());
    drop(Project::create(&rb, "Second", b).unwrap());
    (ra, rb)
}

fn harness(first: &Path) -> Harness<'static, Windows> {
    let ctx = egui::Context::default();
    let mut app = crate::tests::app(&ctx);
    app.screen = crate::Screen::Start;
    app.session.pending_project = Some(ProjectTarget::Open(first.to_path_buf()));
    let mut h = Harness::builder()
        .with_size([1500.0, 1000.0])
        .with_max_steps(32)
        .with_context_setup(crate::theme::apply)
        .build_ui_state(|ui, w: &mut Windows| w.frame(ui, None), Windows::new(app));
    h.run();
    h.run();
    h
}

#[test]
fn secondary_windows_share_live_preferences_and_recent_projects_but_do_not_change_the_launch_target() {
    let dir = crate::services::extensions::tests::TempDir::new("shared-settings");
    let (a, b) = two_projects(&dir.0);
    let mut h = harness(&a);
    let ctx = h.ctx.clone();
    let id = h.state_mut().open_window(&ctx, Some(b.clone()));
    // Change a default after the second window was built, before its first paint.
    h.state_mut().first.settings.new_width = 2;
    h.state_mut().first.grid.move_cursor(17, false);
    h.state_mut().first.settings.last_cursor = 17;
    h.state_mut().first.settings.map_ids = true;
    h.run();
    h.run();
    let w = h.state_mut();
    assert_eq!(w.app(id).unwrap().grid.view.mode.width(), 2);
    assert_eq!(w.first.settings.recent, vec![b, a.clone()]);
    assert_eq!(w.first.settings.last_project, Some(a));
    assert_eq!(w.first.settings.last_cursor, 17);
    assert!(w.first.settings.map_ids, "idle windows must not overwrite shared defaults");
}

#[test]
fn replacing_a_linked_document_ends_the_old_comparison_before_any_copy() {
    let dir = crate::services::extensions::tests::TempDir::new("link-replace");
    let (a, b) = two_projects(&dir.0);
    let next = dir.0.join("next.ltproj");
    drop(Project::create(&next, "Next", vec![5; 4096]).unwrap());
    let mut h = harness(&a);
    h.state_mut().first.asks.push(Ask::LinkWith(b));
    for _ in 0..4 {
        h.run();
    }
    assert!(h.state().link.is_some());
    assert_eq!(h.state().first.settings.last_project.as_ref(), Some(&a));
    h.state_mut().first.open_recent(next.clone());
    h.run();
    let w = h.state();
    assert!(w.link.is_none() && w.tools.is_none() && w.compare_window.is_none());
    assert_eq!(w.first.project.as_ref().unwrap().root(), next);
    assert!(w.first.grid.image.data().iter().all(|&b| b == 5));
    assert!(w.others[0].app.link.is_none());
}

#[test]
fn the_compare_window_shows_both_and_sends_edits_to_their_windows() {
    let dir = std::env::temp_dir().join(format!("lt-windows-cw-{}-{}", std::process::id(), le_core::maps::new_id()));
    let (ra, rb) = two_projects(&dir);
    let mut h = harness(&ra);
    h.state_mut().first.asks.push(Ask::LinkWith(rb));
    for _ in 0..4 {
        h.run();
    }
    let w = h.state_mut();
    let second = w.others[0].id;
    let first_bytes = w.first.grid.image.data().to_vec();
    let second_bytes = w.app(second).unwrap().grid.image.data().to_vec();
    let cw = w.compare_window.as_mut().expect("linking opens the compare window");
    assert!(cw.open);
    assert_eq!(cw.grid(0).image.data(), &first_bytes[..], "the top is the first window's file");
    assert_eq!(cw.grid(1).image.data(), &second_bytes[..], "the bottom is the second's");
    assert!(cw.grid(1).cell_tint.is_some(), "coloured against the other file");

    // An edit in the bottom pane lands in the second window, as an undo step there.
    let before = second_bytes[0x10];
    let g = cw.grid(1);
    g.commit(Proposal {
        label: "set".into(),
        patches: vec![Patch { offset: 0x10, before: vec![before], after: vec![before ^ 0xFF] }],
        cells: 1,
        clamped: 0,
        merge_key: None,
    });
    h.run();
    h.run();
    let w = h.state_mut();
    let other = w.app(second).unwrap();
    assert_eq!(other.grid.image.data()[0x10], before ^ 0xFF);
    assert_eq!(other.project.as_ref().unwrap().working(0).unwrap()[0x10], before ^ 0xFF, "saved by that window");
    assert!(other.grid.changes.undo_label().is_some_and(|l| l.contains("compare window")));
    // Undone there, the compare window shows it undone.
    other.grid.undo();
    h.run();
    h.run();
    let w = h.state_mut();
    assert_eq!(w.compare_window.as_mut().unwrap().grid(1).image.data()[0x10], before);

    // Closed, it comes back from the link bar; unlinking drops it.
    w.compare_window.as_mut().unwrap().open = false;
    w.first.asks.push(Ask::Link(crate::compare::link::Cmd::CompareWindow));
    h.run();
    assert!(h.state().compare_window.as_ref().unwrap().open);
    h.state_mut().first.asks.push(Ask::Link(crate::compare::link::Cmd::Unlink));
    h.run();
    assert!(h.state().compare_window.is_none());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn each_side_of_two_linked_windows_is_measured_against_the_reference_chosen_in_the_compare_window() {
    use crate::compare::link_window::Ask as WindowAsk;
    use crate::compare::side::Reference;
    use le_core::project::VersionProps;
    let dir = std::env::temp_dir().join(format!("lt-windows-ref-{}-{}", std::process::id(), le_core::maps::new_id()));
    let (ra, rb) = two_projects(&dir);
    // First has a saved Stage 1, and a working copy that has moved on from it.
    let (original, stage, stage_id) = {
        let mut p = Project::open(&ra).unwrap();
        let original = p.original(0).unwrap().to_vec();
        p.write(0, 0x40, &[original[0x40] ^ 0xFF]).unwrap();
        let id = p.save_version(VersionProps::named("Stage 1")).unwrap();
        let stage = p.working(0).unwrap().to_vec();
        p.write(0, 0x50, &[original[0x50] ^ 0xFF]).unwrap();
        (original, stage, id)
    };
    let mut h = harness(&ra);
    h.state_mut().first.asks.push(Ask::LinkWith(rb));
    for _ in 0..4 {
        h.run();
    }
    let w = h.state_mut();
    let second = w.others[0].id;
    let second_original = w.app(second).unwrap().grid.image.baseline().to_vec();
    assert_eq!(w.first.grid.image.baseline(), &original[..], "a window starts measured against its Original");
    let choice = w.compare_window.as_ref().unwrap().reference(0).expect("side A offers its versions").clone();
    assert_eq!(choice.current, Reference::Original);
    let names: Vec<&str> = choice.options.iter().map(|(_, name)| name.as_str()).collect();
    assert!(names.contains(&"Stage 1") && names.contains(&"none") && names.contains(&"the other side"), "{names:?}");

    // Chosen in the compare window, it reaches the window and the pane.
    w.apply_compare_window_asks(vec![WindowAsk::Reference(0, Reference::Version(stage_id.clone()))], &egui::Context::default());
    h.run();
    h.run();
    let w = h.state_mut();
    assert_eq!(w.first.grid.image.baseline(), &stage[..], "{:?}", w.link.as_ref().and_then(|l| l.note.clone()));
    assert_eq!(w.compare_window.as_mut().unwrap().grid(0).image.baseline(), &stage[..]);
    assert_eq!(w.app(second).unwrap().grid.image.baseline(), &second_original[..], "the other side keeps its own");
    assert_eq!(w.compare_window.as_ref().unwrap().reference(0).unwrap().current, Reference::Version(stage_id));

    // Back to Original, and the same after the comparison ends.
    w.apply_compare_window_asks(vec![WindowAsk::Reference(0, Reference::Original)], &egui::Context::default());
    h.run();
    h.run();
    assert_eq!(h.state().first.grid.image.baseline(), &original[..]);
    let w = h.state_mut();
    w.apply_compare_window_asks(vec![WindowAsk::Reference(0, Reference::None)], &egui::Context::default());
    h.run();
    h.state_mut().first.asks.push(Ask::Link(crate::compare::link::Cmd::Unlink));
    h.run();
    h.run();
    assert_eq!(h.state().first.grid.image.baseline(), &original[..], "unlinked, it measures against its Original again");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_saved_version_shows_its_own_map_locations_on_first_open_and_when_switching_projects() {
    use crate::compare::side::{CompareSide, Effect};
    use le_core::maps::{MapDef, Origin, Pack};

    let dir = crate::services::extensions::tests::TempDir::new("compare-version-maps");
    let (ra, rb) = two_projects(&dir.0);
    let add_map = |path: &Path, name: &str, at: usize| {
        let mut p = Project::open(path).unwrap();
        let mut pack = Pack::new("Maps", Origin::User);
        pack.maps.push(MapDef::new(name, &p.manifest().elements[0].element_id, at as u64, 8, 4, le_core::DataMode::U8));
        p.save_pack(pack).unwrap();
        p.versions().original_version_id.clone()
    };
    let original_a = add_map(&ra, "Torque", 0x2000);
    let original_b = add_map(&rb, "Boost", SHIFT + 0x2000);
    let mut h = harness(&ra);
    let app = &mut h.state_mut().first;
    let side = CompareSide::other_version(&rb, &original_b).unwrap();
    assert!(matches!(app.compare.set_side_b(side, app.grid.image.len()), Some(Effect::Open)));
    app.open_workspace();
    for _ in 0..4 {
        h.run();
    }
    let cw = h.state_mut().compare_window.as_mut().unwrap();
    assert!(cw.grid(0).map_at(0x2000).unwrap().text.starts_with("Torque"));
    assert!(cw.grid(1).map_at(SHIFT + 0x2000).unwrap().text.starts_with("Boost"));
    assert!(cw.grid(1).map_at(0x2000).is_none());

    h.state_mut().first.compare_with_version(&original_a);
    for _ in 0..4 {
        h.run();
    }
    let cw = h.state_mut().compare_window.as_mut().unwrap();
    assert!(cw.grid(1).map_at(0x2000).unwrap().text.starts_with("Torque"));
    assert!(cw.grid(1).map_at(SHIFT + 0x2000).is_none());
}

#[test]
fn a_version_of_the_same_project_is_compared_in_the_compare_window() {
    let dir = std::env::temp_dir().join(format!("lt-windows-ver-{}-{}", std::process::id(), le_core::maps::new_id()));
    let (ra, _rb) = two_projects(&dir);
    let mut h = harness(&ra);
    let w = h.state_mut();
    let before = w.first.grid.image.data()[0x10];
    w.first.grid.commit(Proposal {
        label: "set".into(),
        patches: vec![Patch { offset: 0x10, before: vec![before], after: vec![before ^ 0xFF] }],
        cells: 1,
        clamped: 0,
        merge_key: None,
    });
    h.run();
    let w = h.state_mut();
    let original = w.first.project.as_ref().unwrap().versions().original_version_id.clone();
    w.first.compare_with_version(&original);
    for _ in 0..4 {
        h.run();
    }
    let w = h.state_mut();
    assert!(w.others.is_empty(), "a version needs no window of its own");
    assert!(w.link.is_some(), "the window is compared with the version");
    assert_eq!(w.first.link.as_ref().map(|v| v.differences), Some(1), "the main window has the connect bar too");
    let cw = w.compare_window.as_mut().expect("it is shown in the compare window");
    assert!(cw.open);
    assert_eq!(cw.grid(0).image.data()[0x10], before ^ 0xFF, "A is the working copy");
    assert_eq!(cw.grid(1).image.data()[0x10], before, "B is the Original");
    // A saved version never changes: an edit to side B is taken back.
    let b20 = w.first.project.as_ref().unwrap().original(0).unwrap()[0x20];
    let edit = Proposal::bytes(&cw.grid(1).image, 0x20, &[b20 ^ 1], "set").unwrap();
    cw.grid(1).commit(edit);
    h.run();
    h.run();
    let w = h.state_mut();
    assert_eq!(w.compare_window.as_mut().unwrap().grid(1).image.data()[0x20], b20);
    assert!(w.link.as_ref().unwrap().note.as_deref().is_some_and(|n| n.contains("read-only")), "{:?}", w.link.as_ref().unwrap().note);
    // The copy of B's byte into A goes through, as one undo step in the main window.
    w.first.grid.jump(0x10);
    h.run();
    h.state_mut().first.asks.push(Ask::Link(crate::compare::link::Cmd::Copy(crate::compare::link::CopyWhat::Difference, 0)));
    h.run();
    h.run();
    assert_eq!(h.state().first.grid.image.data()[0x10], before, "{:?}", h.state().link.as_ref().unwrap().note);
    // Stopping ends it everywhere.
    h.state_mut().first.asks.push(Ask::Link(crate::compare::link::Cmd::Unlink));
    h.run();
    h.run();
    let w = h.state();
    assert!(w.link.is_none() && w.compare_window.is_none());
    assert!(w.first.compare.side_b.is_none() && w.first.link.is_none());
    drop(h);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_maps_text_and_the_notes_are_copied_into_the_other_project() {
    use le_core::maps::{MapDef, Origin, Pack};
    use le_core::notes::{NoteKind, Notes};
    let dir = std::env::temp_dir().join(format!("lt-windows-kept-{}-{}", std::process::id(), le_core::maps::new_id()));
    let (ra, rb) = two_projects(&dir);
    // First: two named maps and a note. Second: one unnamed map where the first of them is.
    {
        let mut p = Project::open(&ra).unwrap();
        let e = p.manifest().elements[0].element_id.clone();
        let mut pack = Pack::new("Mine", Origin::User);
        let mut boost = MapDef::new("Boost limit", &e, 0x2000, 8, 4, le_core::DataMode::U8);
        boost.description = "Limit of boost over engine speed".into();
        boost.unit = "hPa".into();
        boost.factor = 10.0;
        boost.x_axis.name = "Engine speed".into();
        pack.maps.push(boost);
        pack.maps.push(MapDef::new("Torque limit", &e, 0x2100, 4, 4, le_core::DataMode::U8));
        p.save_pack(pack).unwrap();
        let mut notes = Notes::load(&mut p).unwrap();
        notes.add(&e, 0x2004..0x2006, "raised for stage 1", NoteKind::Note);
        notes.add(&e, 0x3000..0x3001, "elsewhere", NoteKind::Note);
        notes.save(&mut p).unwrap();
        let mut p = Project::open(&rb).unwrap();
        let e = p.manifest().elements[0].element_id.clone();
        let mut pack = Pack::new("Theirs", Origin::User);
        pack.maps.push(MapDef::new("Map 1", &e, (SHIFT + 0x2000) as u64, 8, 4, le_core::DataMode::U8));
        p.save_pack(pack).unwrap();
    }
    let mut h = harness(&ra);
    h.state_mut().first.asks.push(Ask::LinkWith(rb.clone()));
    for _ in 0..3 {
        h.run();
    }
    let ask = |h: &mut Harness<'static, Windows>, cmd: crate::compare::link::Cmd| {
        h.state_mut().first.asks.push(Ask::Link(cmd));
        h.run();
        h.run();
    };
    ask(&mut h, crate::compare::link::Cmd::Offset(SHIFT as i64));
    let second = h.state().others[0].id;
    let maps = |h: &mut Harness<'static, Windows>| -> Vec<MapDef> {
        h.state_mut().app(second).unwrap().project.as_ref().unwrap().pack_list().flat_map(|(p, _)| p.maps.clone()).collect()
    };
    // The text goes onto the map at the same place.
    h.state_mut().first.grid.jump(0x2003);
    h.run();
    ask(&mut h, crate::compare::link::Cmd::Copy(crate::compare::link::CopyWhat::MapInfo, 1));
    let note = h.state().link.as_ref().unwrap().note.clone();
    let now = maps(&mut h);
    assert_eq!(now.len(), 1, "{note:?}");
    assert_eq!(
        (now[0].name.as_str(), now[0].description.as_str(), now[0].unit.as_str(), now[0].factor, now[0].x_axis.name.as_str()),
        ("Boost limit", "Limit of boost over engine speed", "hPa", 10.0, "Engine speed"),
        "{note:?}"
    );
    assert_eq!(now[0].address as usize, SHIFT + 0x2000, "where it is stays its own");
    assert!(note.as_deref().unwrap().contains("onto Map 1"), "{note:?}");
    // Where the other file has no map, it gets the definition, at the offset.
    h.state_mut().first.grid.jump(0x2101);
    h.run();
    ask(&mut h, crate::compare::link::Cmd::Copy(crate::compare::link::CopyWhat::MapInfo, 1));
    let now = maps(&mut h);
    let torque = now.iter().find(|m| m.name == "Torque limit").expect("the map was copied");
    assert_eq!((torque.address as usize, torque.columns, torque.rows), (SHIFT + 0x2100, 4, 4));
    // Again: nothing more to do.
    ask(&mut h, crate::compare::link::Cmd::Copy(crate::compare::link::CopyWhat::MapInfo, 1));
    assert_eq!(maps(&mut h).len(), 2);
    assert!(
        h.state().link.as_ref().unwrap().note.as_deref().unwrap().contains("already has"),
        "{:?}",
        h.state().link.as_ref().unwrap().note
    );
    // The notes on the map under the cursor, moved by the offset.
    h.state_mut().first.grid.jump(0x2003);
    h.run();
    ask(&mut h, crate::compare::link::Cmd::Copy(crate::compare::link::CopyWhat::Notes, 1));
    let note = h.state().link.as_ref().unwrap().note.clone();
    let read = |h: &mut Harness<'static, Windows>| -> Vec<(usize, String)> {
        let p = h.state_mut().app(second).unwrap().project.as_mut().unwrap();
        Notes::load(p).unwrap().all().iter().map(|n| (n.offset as usize, n.text.clone())).collect()
    };
    assert_eq!(read(&mut h), vec![(SHIFT + 0x2004, "raised for stage 1".to_string())], "{note:?}");
    // With nothing under the cursor, all of them; the one already there is not added twice.
    h.state_mut().first.grid.jump(0x10);
    h.run();
    ask(&mut h, crate::compare::link::Cmd::Copy(crate::compare::link::CopyWhat::Notes, 1));
    let note = h.state().link.as_ref().unwrap().note.clone();
    assert_eq!(read(&mut h).len(), 2, "{note:?}");
    assert!(note.as_deref().unwrap().contains("1 note copied; 1 already there"), "{note:?}");
    drop(h);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_map_transfer_makes_the_definition_in_the_other_project_when_asked_and_writes_the_values() {
    use crate::compare::link::{Cmd, TransferSettings};
    use le_core::maps::{MapDef, Origin, Pack};
    let dir = std::env::temp_dir().join(format!("lt-windows-structure-{}-{}", std::process::id(), le_core::maps::new_id()));
    let (ra, rb) = two_projects(&dir);
    {
        let mut p = Project::open(&ra).unwrap();
        let e = p.manifest().elements[0].element_id.clone();
        let mut pack = Pack::new("Mine", Origin::User);
        for (name, at) in [("Boost limit", 0x2000), ("Torque limit", 0x2100)] {
            let mut map = MapDef::new(name, &e, at, 8, 4, le_core::DataMode::U8);
            map.unit = "hPa".into();
            map.folder = "Engine".into();
            pack.maps.push(map);
        }
        p.save_pack(pack).unwrap();
    }
    let mut h = harness(&ra);
    h.state_mut().first.asks.push(Ask::LinkWith(rb.clone()));
    for _ in 0..3 {
        h.run();
    }
    let ask = |h: &mut Harness<'static, Windows>, cmd: Cmd| {
        h.state_mut().first.asks.push(Ask::Link(cmd));
        h.run();
        h.run();
    };
    ask(&mut h, Cmd::Offset(SHIFT as i64));
    let second = h.state().others[0].id;
    let maps = |h: &mut Harness<'static, Windows>| -> Vec<MapDef> {
        h.state_mut().app(second).unwrap().project.as_ref().unwrap().pack_list().flat_map(|(p, _)| p.maps.clone()).collect()
    };
    let bytes = |h: &mut Harness<'static, Windows>, at: usize| h.state_mut().app(second).unwrap().grid.image.data()[at..at + 32].to_vec();
    h.state_mut().first.grid.jump(0x2003);
    h.run();
    // The click opens the box, in the window it was made in, and writes nothing.
    ask(&mut h, Cmd::TransferValues(1));
    let link = h.state().link.as_ref().unwrap();
    assert!(link.dialog.as_ref().is_some_and(|d| d.can_structure), "{:?}", link.note);
    assert_eq!(link.dialog_at, Some(0));
    assert!(h.state().first.link.as_ref().unwrap().dialog.is_some(), "the window that asked shows it");
    assert!(h.state().others[0].app.link.as_ref().unwrap().dialog.is_none());
    ask(&mut h, Cmd::TransferCancel);
    assert!(h.state().link.as_ref().unwrap().dialog.is_none());
    assert!(maps(&mut h).is_empty());
    assert!(h.state_mut().app(second).unwrap().grid.changes.is_empty());
    // Without the structure, the other project has no map to take the values: nothing is made.
    let values = TransferSettings::default();
    ask(&mut h, Cmd::TransferValues(1));
    ask(&mut h, Cmd::TransferApply(1, values.clone()));
    assert!(maps(&mut h).is_empty());
    // With it, the definition is made there and the values follow.
    let before = bytes(&mut h, SHIFT + 0x2000);
    ask(&mut h, Cmd::TransferValues(1));
    ask(&mut h, Cmd::TransferApply(1, TransferSettings { structure: true, ..values.clone() }));
    let note = h.state().link.as_ref().unwrap().note.clone().unwrap();
    let now = maps(&mut h);
    assert_eq!(now.len(), 1, "{note}");
    assert_eq!((now[0].name.as_str(), now[0].address as usize, now[0].folder.as_str()), ("Boost limit", SHIFT + 0x2000, "Engine"));
    assert!(note.starts_with("Map created in") && note.contains("values copied"), "{note}");
    let a_bytes = h.state().first.grid.image.data()[0x2000..0x2020].to_vec();
    assert_eq!(bytes(&mut h, SHIFT + 0x2000), a_bytes);
    assert_ne!(before, a_bytes);
    // Structure alone, without the folder, for another map; the values are left.
    h.state_mut().first.grid.jump(0x2101);
    h.run();
    let before = bytes(&mut h, SHIFT + 0x2100);
    ask(&mut h, Cmd::TransferValues(1));
    ask(&mut h, Cmd::TransferApply(1, TransferSettings { values: false, structure: true, folder: false, ..values }));
    let now = maps(&mut h);
    let torque = now.iter().find(|m| m.name == "Torque limit").expect("the definition was made");
    assert!(torque.folder.is_empty());
    assert_eq!(bytes(&mut h, SHIFT + 0x2100), before);
    drop(h);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_cell_is_shown_in_the_other_window_from_the_right_click_menu() {
    let dir = std::env::temp_dir().join(format!("lt-windows-goto-{}-{}", std::process::id(), le_core::maps::new_id()));
    let (ra, rb) = two_projects(&dir);
    let mut h = harness(&ra);
    assert!(h.state().first.grid.goto_other.is_none(), "nothing to show it in until a comparison is on");
    h.state_mut().first.asks.push(Ask::LinkWith(rb.clone()));
    for _ in 0..3 {
        h.run();
    }
    // The project window's menu offers the compare window, and the cell goes there.
    assert_eq!(h.state().first.grid.goto_other.as_deref(), Some("Show {} in the compare window"));
    h.state_mut().first.grid.goto_other_at = Some(0x1230);
    h.run();
    h.run();
    let w = h.state_mut();
    let cw = w.compare_window.as_mut().unwrap();
    assert_eq!(cw.grid(0).cursor, 0x1230);
    // And back: a cell of the compare window is shown in its project's window.
    assert_eq!(cw.grid(1).goto_other.as_deref(), Some("Show {} in the project window"));
    cw.grid(1).goto_other_at = Some(0x2468);
    h.run();
    h.run();
    let w = h.state_mut();
    let second = w.others[0].id;
    assert_eq!(w.app(second).unwrap().grid.cursor, 0x2468);
    // The comparison over, the line goes from the menu.
    w.first.asks.push(Ask::Link(crate::compare::link::Cmd::Unlink));
    h.run();
    h.run();
    assert!(h.state().first.grid.goto_other.is_none());
    drop(h);
    let _ = std::fs::remove_dir_all(&dir);
}

/// Run frames until the search a click started has been answered.
fn searched(h: &mut Harness<'static, Windows>) {
    let started = std::time::Instant::now();
    h.run();
    while h.state().link.as_ref().is_some_and(|l| l.busy()) {
        assert!(started.elapsed() < std::time::Duration::from_secs(120), "the search never finished");
        std::thread::sleep(std::time::Duration::from_millis(2));
        h.run();
    }
}

#[test]
fn a_second_project_opens_in_its_own_window_and_links() {
    let dir = std::env::temp_dir().join(format!("lt-windows-{}-{}", std::process::id(), le_core::maps::new_id()));
    let (ra, rb) = two_projects(&dir);
    let mut h = harness(&ra);
    assert_eq!(h.state().count(), 1);

    // "Compare with" another project opens it in a window of its own.
    h.state_mut().first.asks.push(Ask::LinkWith(rb.clone()));
    h.run();
    h.run();
    h.run();
    let w = h.state_mut();
    assert_eq!(w.count(), 2);
    let second = w.others[0].id;
    assert_eq!(w.app(second).unwrap().project.as_ref().map(|p| p.manifest().name.clone()).as_deref(), Some("Second"));
    assert!(w.app(second).unwrap().project.as_ref().unwrap().is_writable(), "a full editor, not a read-only side");
    assert_eq!(w.link.as_ref().map(|l| l.windows), Some([0, second]));
    // Both windows show the other file over their own, and say what with.
    assert!(w.first.grid.cell_tint.is_some() && w.first.grid.extra_ticks.is_some() && w.first.plot.other.is_some());
    assert!(w.app(second).unwrap().grid.cell_tint.is_some());
    assert_eq!(w.first.link.as_ref().map(|v| v.other.as_str()), Some("Second"));
    assert_eq!(w.app(second).unwrap().link.as_ref().map(|v| v.other.as_str()), Some("First"));
    // The same project again: no third window.
    w.first.asks.push(Ask::NewWindow(Some(rb.clone())));
    h.run();
    assert_eq!(h.state().count(), 2);

    // Find, from the first window, lines the files up at +300.
    h.state_mut().first.grid.jump(0x1000);
    h.state_mut().first.asks.push(Ask::Link(crate::compare::link::Cmd::Search(crate::compare::link::What::Cursor, 1)));
    searched(&mut h);
    h.run();
    let w = h.state_mut();
    assert_eq!(w.link.as_ref().unwrap().offset, SHIFT as i64);
    assert_eq!(w.first.link.as_ref().unwrap().offset_text, "+300");
    assert_eq!(w.app(second).unwrap().link.as_ref().unwrap().offset_text, "-300", "the second window sees it the other way");
    assert_eq!(w.app(second).unwrap().grid.cursor, 0x1000 + SHIFT, "its cursor followed");
    assert_eq!(w.first.link.as_ref().unwrap().differences, 1);

    // Moving in the second window leads the first.
    w.app(second).unwrap().grid.jump(0x2000 + SHIFT);
    h.run();
    h.run();
    assert_eq!(h.state().first.grid.cursor, 0x2000);

    // The difference under the cursor goes to the second project: one
    // undo step in its own history, saved to its own project.
    let mine = h.state().first.grid.image.data()[0x2000..0x2004].to_vec();
    h.state_mut().first.asks.push(Ask::Link(crate::compare::link::Cmd::Copy(crate::compare::link::CopyWhat::Auto, 1)));
    h.run();
    h.run();
    let w = h.state_mut();
    let other = w.app(second).unwrap();
    assert_eq!(&other.grid.image.data()[0x2000 + SHIFT..0x2004 + SHIFT], &mine[..]);
    assert_eq!(other.project.as_ref().unwrap().working(0).map(|b| b[0x2000 + SHIFT..0x2004 + SHIFT].to_vec()), Some(mine.clone()));
    assert_eq!(w.first.link.as_ref().unwrap().differences, 0);
    w.app(second).unwrap().grid.undo();
    h.run();
    h.run();
    let w = h.state_mut();
    assert_ne!(&w.app(second).unwrap().grid.image.data()[0x2000 + SHIFT..0x2004 + SHIFT], &mine[..]);
    assert_eq!(w.first.link.as_ref().unwrap().differences, 1);

    // And back the other way: the first window takes the second's bytes.
    let theirs = w.app(second).unwrap().grid.image.data()[0x2000 + SHIFT..0x2004 + SHIFT].to_vec();
    w.first.asks.push(Ask::Link(crate::compare::link::Cmd::Copy(crate::compare::link::CopyWhat::Auto, 0)));
    h.run();
    h.run();
    assert_eq!(&h.state().first.grid.image.data()[0x2000..0x2004], &theirs[..]);

    // Stop comparing: both stay open, the colours go.
    h.state_mut().first.asks.push(Ask::Link(crate::compare::link::Cmd::Unlink));
    h.run();
    let w = h.state_mut();
    assert!(w.link.is_none() && w.count() == 2);
    assert!(w.first.grid.cell_tint.is_none() && w.first.link.is_none() && w.first.plot.other.is_none());
    assert!(w.app(second).unwrap().grid.cell_tint.is_none());
    drop(h);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn the_link_bar_and_the_picker_drive_the_link() {
    let dir = std::env::temp_dir().join(format!("lt-windows-bar-{}-{}", std::process::id(), le_core::maps::new_id()));
    let (ra, rb) = two_projects(&dir);
    let mut h = harness(&ra);
    // A second window, not linked: "Compare with" lists it as open.
    h.state_mut().first.asks.push(Ask::NewWindow(Some(rb.clone())));
    h.run();
    h.run();
    assert!(h.state().link.is_none());
    assert_eq!(
        h.state().first.compare.open_projects.iter().map(|(_, n, linked)| (n.as_str(), *linked)).collect::<Vec<_>>(),
        vec![("Second", false)]
    );
    h.state_mut().first.compare.link_requested = Some(rb.clone());
    h.run();
    h.run();
    h.run();
    assert!(h.state().link.is_some());
    assert!(h.state().first.compare.open_projects[0].2, "shown as the one compared with");
    // The window with the second project closes: the link goes with it.
    h.state_mut().others[0].closing = true;
    h.run();
    h.run();
    let w = h.state();
    assert!(w.count() == 1 && w.link.is_none() && w.first.link.is_none() && w.first.grid.cell_tint.is_none());
    drop(h);
    let _ = std::fs::remove_dir_all(&dir);
}

/// The maps view and Import changes belong to the link: the window that
/// asks lists its maps, the other project is written to as itself.
#[test]
fn compare_maps_and_import_changes_work_across_linked_windows() {
    use le_core::DataMode;
    use le_core::maps::{MapDef, Origin, Pack};
    let dir = std::env::temp_dir().join(format!("lt-windows-maps-{}-{}", std::process::id(), le_core::maps::new_id()));
    std::fs::create_dir_all(&dir).unwrap();
    // The donor: a map at 0x2000, tuned in the working copy. The
    // recipient: the donor's stock file 0x300 further on, with no maps.
    let stock = noise(0x4000, 1);
    let mut other = noise(SHIFT, 2);
    other.extend_from_slice(&stock);
    let (ra, rb) = (dir.join("Donor.ltproj"), dir.join("Recipient.ltproj"));
    let tuned: Vec<u8> = stock[0x2000..0x2008].iter().map(|b| b.wrapping_add(0x11)).collect();
    {
        let mut p = Project::create(&ra, "Donor", stock.clone()).unwrap();
        let mut pack = Pack::new("maps", Origin::User);
        let mut torque = MapDef::new("Torque", &p.manifest().elements[0].element_id, 0x2000, 4, 2, DataMode::U8);
        // This is the no-review path. Missing units require a separate decision.
        torque.unit = "Nm".into();
        pack.maps = vec![torque];
        p.save_pack(pack).unwrap();
        p.write(0, 0x2000, &tuned).unwrap();
    }
    drop(Project::create(&rb, "Recipient", other).unwrap());
    let mut h = harness(&ra);
    h.state_mut().first.asks.push(Ask::LinkWith(rb));
    h.run();
    h.run();
    h.state_mut().first.grid.jump(0x1000);
    h.state_mut().first.asks.push(Ask::Link(crate::compare::link::Cmd::Search(crate::compare::link::What::Cursor, 1)));
    searched(&mut h);
    assert_eq!(h.state().link.as_ref().unwrap().offset, SHIFT as i64);
    let second = h.state().others[0].id;
    let there = 0x2000 + SHIFT..0x2008 + SHIFT;

    // "Maps…" in the donor's window: its map, found in the recipient.
    h.state_mut().first.asks.push(Ask::Link(crate::compare::link::Cmd::Maps));
    h.run();
    for _ in 0..200 {
        if h.state().tools.as_ref().is_some_and(|t| !t.maps.is_computing() && !t.maps.rows().is_empty()) {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
        h.run();
    }
    h.state_mut().tools.as_mut().unwrap().maps.match_fixture();
    let tools = h.state().tools.as_ref().expect("the maps view opened");
    assert_eq!(tools.home, 0);
    let row = &tools.maps.rows()[0];
    assert!(row.comparable(), "found with the same structure: {:?}", row.row.how);
    assert_eq!(row.row.b.map(|b| b.address), Some(there.start as u64));
    assert_eq!(tools.maps.sides().b.title, "Recipient");
    assert!(!tools.maps.sides().b.read_only, "the recipient is its own open project");

    // "Copy to other" with the cursor in the map takes the whole map.
    h.state_mut().first.grid.jump(0x2005);
    h.state_mut().first.asks.push(Ask::Link(crate::compare::link::Cmd::Copy(crate::compare::link::CopyWhat::Auto, 1)));
    h.run();
    h.run();
    let w = h.state_mut();
    assert_eq!(&w.app(second).unwrap().grid.image.data()[there.clone()], &tuned[..]);
    assert!(w.link.as_ref().unwrap().note.as_deref().is_some_and(|n| n.contains("map Torque")), "{:?}", w.link.as_ref().unwrap().note);
    w.app(second).unwrap().grid.undo();
    h.run();
    h.run();
    assert_eq!(&h.state_mut().app(second).unwrap().grid.image.data()[there.clone()], &stock[0x2000..0x2008]);

    // Import changes: the ticked map goes into the recipient as one undo
    // step in its own history, saved to its own project.
    let steps = h.state_mut().app(second).unwrap().grid.changes.len();
    let tools = h.state_mut().tools.as_mut().unwrap();
    tools.maps.set_ticked(0, true);
    tools.maps.send_to_import();
    h.run();
    h.run();
    h.run();
    assert!(h.state().tools.as_ref().unwrap().import.open);
    h.state_mut().tools.as_mut().unwrap().import.apply();
    h.run();
    h.run();
    h.run();
    let w = h.state_mut();
    let app = w.app(second).unwrap();
    assert_eq!(&app.grid.image.data()[there.clone()], &tuned[..]);
    assert_eq!(app.grid.changes.len(), steps + 1, "one undo step");
    assert_eq!(app.project.as_ref().unwrap().working(0).map(|b| b[there.clone()].to_vec()), Some(tuned.clone()));
    assert_eq!(w.first.grid.image.data()[0x2000..0x2008], tuned[..], "the donor is untouched");

    // The link ends: the maps view goes with it.
    w.first.asks.push(Ask::Link(crate::compare::link::Cmd::Unlink));
    h.run();
    assert!(h.state().tools.is_none());
    drop(h);
    let _ = std::fs::remove_dir_all(&dir);
}

/// Checksum blocks for the project at `root` that cover its first bytes only,
/// so that a copy anywhere else needs the coverage review.
fn cover_first_bytes(root: &Path) {
    use le_core::checksum::{Algorithm, Block, ChecksumsFile, Order, Storage};
    let mut file = ChecksumsFile::new();
    file.blocks.push(Block::new(
        "Header",
        Algorithm::MULTIPOINT,
        std::iter::once(0..8).collect(),
        Storage { offset: 8, order: Order::Little, with_complement: false },
    ));
    le_core::project::checksums::save(root, &file).unwrap();
}

/// Tick the coverage warning in the second window.
fn warn_outside_coverage(h: &mut Harness<'static, Windows>) {
    use egui_kittest::kittest::Queryable;
    h.state_mut().others[0].app.tools.checksums.open = true;
    h.run();
    h.get_by_label("Warn before editing outside checksum coverage").click_accesskit();
    h.run();
    h.state_mut().others[0].app.tools.checksums.open = false;
    h.run();
}

#[test]
fn a_copy_that_waits_for_the_coverage_review_is_not_called_a_failure() {
    use crate::compare::link::{Cmd, CopyWhat};
    use egui_kittest::kittest::Queryable;
    let dir = std::env::temp_dir().join(format!("lt-windows-held-{}-{}", std::process::id(), le_core::maps::new_id()));
    let (ra, rb) = two_projects(&dir);
    cover_first_bytes(&rb);
    let mut h = harness(&ra);
    h.state_mut().first.asks.push(Ask::LinkWith(rb));
    h.run();
    h.run();
    h.run();
    warn_outside_coverage(&mut h);
    h.state_mut().first.asks.push(Ask::Link(Cmd::Offset(SHIFT as i64)));
    h.run();
    h.state_mut().first.grid.jump(0x2000);
    h.run();
    let there = 0x2000 + SHIFT..0x2004 + SHIFT;
    let mine = h.state().first.grid.image.data()[0x2000..0x2004].to_vec();
    let theirs = h.state().others[0].app.grid.image.data()[there.clone()].to_vec();
    let note = |h: &Harness<'static, Windows>| h.state().link.as_ref().unwrap().note.clone().unwrap_or_default();
    let now = |h: &Harness<'static, Windows>| h.state().others[0].app.grid.image.data()[there.clone()].to_vec();
    let from_bar = |h: &mut Harness<'static, Windows>| {
        h.state_mut().first.asks.push(Ask::Link(Cmd::Copy(CopyWhat::Difference, 1)));
    };
    // The same copy in the compare window goes through the project window.
    let from_compare = |h: &mut Harness<'static, Windows>| {
        let mine = mine.clone();
        let grid = h.state_mut().compare_window.as_mut().expect("the compare window is open").grid(1);
        let p = Proposal::bytes(&grid.image, there.start, &mine, "copy").unwrap();
        grid.commit(p);
    };
    for copy in [&from_bar as &dyn Fn(&mut Harness<'static, Windows>), &from_compare] {
        // Cancelled: said to wait, then said to be cancelled.
        copy(&mut h);
        h.run();
        assert_eq!(now(&h), theirs);
        assert!(note(&h).contains("Waiting for the checksum coverage review in the window of Second"), "{}", note(&h));
        assert!(!note(&h).contains("othing was copied") && !note(&h).contains("stopped"), "{}", note(&h));
        h.get_by_label("Cancel edit").click_accesskit();
        h.run();
        h.run();
        assert_eq!(now(&h), theirs);
        assert!(note(&h).contains("Second: nothing was copied. Edit cancelled."), "{}", note(&h));
        // Approved: it lands, and the bar says so.
        copy(&mut h);
        h.run();
        h.get_by_label("Apply once").click_accesskit();
        h.run();
        h.run();
        assert_eq!(now(&h), mine);
        assert!(note(&h).starts_with("Second: copy"), "{}", note(&h));
        h.state_mut().others[0].app.grid.undo();
        h.run();
        assert_eq!(now(&h), theirs);
    }
    // Another copy while one waits is refused: that one does not wait.
    from_bar(&mut h);
    h.run();
    from_bar(&mut h);
    h.run();
    assert!(note(&h).contains("Finish the pending checksum coverage review"), "{}", note(&h));
    drop(h);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_map_transfer_and_an_import_wait_for_the_coverage_review() {
    use crate::compare::link::{Cmd, TransferSettings};
    use egui_kittest::kittest::Queryable;
    use le_core::maps::{MapDef, Origin, Pack};
    let dir = std::env::temp_dir().join(format!("lt-windows-held-map-{}-{}", std::process::id(), le_core::maps::new_id()));
    let (ra, rb) = two_projects(&dir);
    cover_first_bytes(&rb);
    {
        let mut p = Project::open(&ra).unwrap();
        let mut pack = Pack::new("maps", Origin::User);
        let mut map = MapDef::new("Torque when stopped", &p.manifest().elements[0].element_id, 0x2000, 4, 2, le_core::DataMode::U8);
        map.unit = "Nm".into();
        pack.maps = vec![map];
        p.save_pack(pack).unwrap();
    }
    let mut h = harness(&ra);
    h.state_mut().first.asks.push(Ask::LinkWith(rb));
    h.run();
    h.run();
    h.run();
    warn_outside_coverage(&mut h);
    h.state_mut().first.asks.push(Ask::Link(Cmd::Offset(SHIFT as i64)));
    h.run();
    h.state_mut().first.grid.jump(0x2000);
    h.run();
    let there = 0x2000 + SHIFT..0x2008 + SHIFT;
    let mine = h.state().first.grid.image.data()[0x2000..0x2008].to_vec();
    let theirs = h.state().others[0].app.grid.image.data()[there.clone()].to_vec();
    let note = |h: &Harness<'static, Windows>| h.state().link.as_ref().unwrap().note.clone().unwrap_or_default();
    let now = |h: &Harness<'static, Windows>| h.state().others[0].app.grid.image.data()[there.clone()].to_vec();
    // The Transfer values box, with the map's definition.
    h.state_mut().first.asks.push(Ask::Link(Cmd::TransferValues(1)));
    h.run();
    h.state_mut().first.asks.push(Ask::Link(Cmd::TransferApply(1, TransferSettings { structure: true, ..Default::default() })));
    h.run();
    assert!(note(&h).starts_with("Map created in Second. Waiting for the checksum coverage review"), "{}", note(&h));
    h.get_by_label("Apply once").click_accesskit();
    h.run();
    h.run();
    assert_eq!(now(&h), mine);
    assert!(note(&h).starts_with("Map created in Second. Second: Copy map Torque"), "{}", note(&h));
    h.state_mut().others[0].app.grid.undo();
    h.run();
    h.run();
    assert_eq!(now(&h), theirs);

    // Import changes: not refused, and the report is there once it is written.
    // It carries over what was changed in First.
    let mine: Vec<u8> = mine.iter().map(|x| x.wrapping_add(7)).collect();
    let grid = &mut h.state_mut().first.grid;
    let edit = Proposal::bytes(&grid.image, 0x2000, &mine, "edit").unwrap();
    grid.commit(edit);
    h.run();
    h.state_mut().first.asks.push(Ask::Link(Cmd::Maps));
    h.run();
    h.run();
    let tools = h.state_mut().tools.as_mut().expect("the maps view opened");
    tools.maps.match_fixture();
    h.run();
    let import = |h: &mut Harness<'static, Windows>, answer: &str| {
        let tools = h.state_mut().tools.as_mut().unwrap();
        tools.maps.set_ticked(0, true);
        tools.maps.send_to_import();
        h.run();
        h.run();
        let import = &mut h.state_mut().tools.as_mut().unwrap().import;
        import.set_all_modes(le_core::transfer::Mode::Absolute);
        import.apply();
        h.run();
        let import = &h.state().tools.as_ref().unwrap().import;
        assert_eq!(import.refused, None);
        assert!(import.note.as_deref().is_some_and(|n| n.contains("Waiting for the checksum coverage review")), "{:?}", import.note);
        assert!(import.report.is_none(), "nothing is written yet");
        h.get_by_label(answer).click_accesskit();
        h.run();
        h.run();
    };
    import(&mut h, "Cancel edit");
    let state = &h.state().tools.as_ref().unwrap().import;
    assert!(state.refused.as_deref().is_some_and(|n| n.contains("nothing was copied")), "{:?}", state.refused);
    assert!(state.report.is_none());
    assert_eq!(now(&h), theirs);
    import(&mut h, "Apply once");
    assert_eq!(now(&h), mine);
    let state = &h.state().tools.as_ref().unwrap().import;
    assert_eq!(state.refused, None);
    let report = state.report.as_ref().expect("the report of the import");
    let hash = le_core::project::fsio::sha256_hex(h.state().others[0].app.grid.image.data());
    assert!(report.text.contains(&format!("Recipient after import: SHA-256 {hash}")), "{}", report.text);

    // Other maps are sent while an import waits: its answer is not about them.
    h.state_mut().others[0].app.grid.undo();
    h.run();
    h.run();
    let send = |h: &mut Harness<'static, Windows>| {
        let tools = h.state_mut().tools.as_mut().unwrap();
        tools.maps.set_ticked(0, true);
        tools.maps.send_to_import();
        h.run();
        h.run();
    };
    send(&mut h);
    let state = &mut h.state_mut().tools.as_mut().unwrap().import;
    state.set_all_modes(le_core::transfer::Mode::Absolute);
    state.apply();
    h.run();
    send(&mut h);
    h.get_by_label("Cancel edit").click_accesskit();
    h.run();
    h.run();
    let state = &h.state().tools.as_ref().unwrap().import;
    assert_eq!((state.refused.as_deref(), state.note.as_deref()), (None, None), "the new preview is not refused");
    assert!(state.report.is_none());
    assert!(note(&h).contains("Second: nothing was copied. Edit cancelled."), "{}", note(&h));
    drop(h);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn an_edit_typed_in_the_compare_window_waits_for_the_coverage_review() {
    use egui_kittest::kittest::Queryable;
    let dir = crate::services::extensions::tests::TempDir::new("held-typed");
    let (ra, rb) = two_projects(&dir.0);
    cover_first_bytes(&rb);
    let mut h = harness(&ra);
    h.state_mut().first.asks.push(Ask::LinkWith(rb));
    h.run();
    h.run();
    h.run();
    warn_outside_coverage(&mut h);
    let at = 0x2000 + SHIFT;
    let before = h.state().others[0].app.grid.image.data()[at];
    let digit = (before >> 4) ^ 5;
    let typed = digit << 4 | before & 15;
    let note = |h: &Harness<'static, Windows>| h.state().link.as_ref().unwrap().note.clone().unwrap_or_default();
    // The byte in the project window, and as the compare window shows it.
    let bytes = |h: &mut Harness<'static, Windows>| {
        let w = h.state_mut();
        [w.others[0].app.grid.image.data()[at], w.compare_window.as_mut().unwrap().grid(1).image.data()[at]]
    };
    for (answer, after) in [("Cancel edit", before), ("Apply once", typed)] {
        let grid = h.state_mut().compare_window.as_mut().expect("the compare window is open").grid(1);
        grid.jump(at);
        assert!(grid.type_nibble(digit));
        h.run();
        assert_eq!(bytes(&mut h), [before; 2], "nothing is written, and none is shown as written");
        assert!(note(&h).starts_with("Waiting for the checksum coverage review in the window of Second"), "{}", note(&h));
        h.get_by_label(answer).click_accesskit();
        h.run();
        h.run();
        assert_eq!(bytes(&mut h), [after; 2], "{answer}: {}", note(&h));
    }
    assert!(note(&h).starts_with("Second: ") && !note(&h).contains("othing"), "{}", note(&h));
}

#[test]
fn a_search_of_the_compare_window_ends_when_it_is_closed_for_an_import() {
    let dir = crate::services::extensions::tests::TempDir::new("search-closed");
    let (ra, rb) = two_projects(&dir.0);
    let mut h = harness(&ra);
    h.state_mut().first.asks.push(Ask::LinkWith(rb));
    h.run();
    h.run();
    h.run();
    assert!(h.state().compare_window.as_ref().is_some_and(|w| w.open));
    let _reply = h.state_mut().link.as_mut().unwrap().search_waiting(crate::compare::link::CopyView::Compare);
    h.run_steps(2);
    assert!(h.state().link.as_ref().unwrap().busy(), "it runs while the window is open");
    let ctx = h.ctx.clone();
    let windows = h.state().link.as_ref().unwrap().windows;
    h.state_mut().start_import(&ctx, windows);
    h.run_steps(3);
    assert!(!h.state().compare_window.as_ref().unwrap().open);
    assert!(!h.state().link.as_ref().unwrap().busy(), "nothing is left to take its answer");
}

/// Draws two linked project windows to a PNG in `LT_RENDER_DIR` (the temp
/// folder otherwise). Without native windows the second one is drawn
/// inside the first.
#[cfg(feature = "render-tests")]
#[test]
fn render_two_linked_windows() {
    let dir = std::env::temp_dir().join(format!("lt-windows-render-{}-{}", std::process::id(), le_core::maps::new_id()));
    let (ra, rb) = two_projects(&dir);
    let mut h = harness(&ra);
    h.state_mut().first.asks.push(Ask::LinkWith(rb));
    h.run();
    h.run();
    h.state_mut().first.grid.jump(0x2000);
    h.state_mut().first.asks.push(Ask::Link(crate::compare::link::Cmd::Search(crate::compare::link::What::Cursor, 1)));
    searched(&mut h);
    h.run();
    h.run();
    let out = std::env::var_os("LT_RENDER_DIR").map(PathBuf::from).unwrap_or_else(std::env::temp_dir);
    h.render().expect("a graphics adapter").save(out.join("linked-windows.png")).unwrap();
    // The compare window again with the files side by side: the bar is a column.
    h.state_mut().compare_window.as_mut().unwrap().layout.side_by_side = true;
    h.run();
    h.run();
    h.render().expect("a graphics adapter").save(out.join("linked-windows-side-by-side.png")).unwrap();
    drop(h);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn switching_memory_flushes_pending_edits_and_resets_stale_editor_targets() {
    fn fixture(source: &Path, dest: &Path) {
        std::fs::create_dir_all(dest).unwrap();
        for entry in std::fs::read_dir(source).unwrap() {
            let entry = entry.unwrap();
            let to = dest.join(entry.file_name());
            if entry.file_type().unwrap().is_dir() {
                fixture(&entry.path(), &to);
            } else {
                std::fs::copy(entry.path(), to).unwrap();
            }
        }
    }
    let dir = crate::services::extensions::tests::TempDir::new("memory-switch");
    let root = dir.0.join("two.ltproj");
    fixture(&Path::new(env!("CARGO_MANIFEST_DIR")).join("../le-core/tests/fixtures/two-elements.ltproj"), &root);
    let mut h = harness(&root);
    let first = h.state().first.grid.image.data()[0];
    let second = h.state().first.project.as_ref().unwrap().working(1).unwrap()[0];
    for (before, index) in [(first, 1), (second, 0)] {
        let editor = &mut h.state_mut().first;
        let session = editor.grid.session;
        let proposal = Proposal::bytes(&editor.grid.image, 0, &[before ^ 1], "pending before memory change").unwrap();
        editor.grid.commit(proposal);
        assert!(editor.switch_element(index), "{:?}", editor.project_problem);
        assert_ne!(editor.grid.session, session);
        assert_eq!(editor.grid.element_index, index);
        assert!(!editor.grid.changes.can_undo());
        h.run();
    }
    let app = &h.state().first;
    let p = app.project.as_ref().unwrap();
    assert_eq!(app.grid.image.data()[0], first ^ 1);
    assert_eq!(p.working(0).unwrap()[0], first ^ 1);
    assert_eq!(p.working(1).unwrap()[0], second ^ 1);
    assert_eq!(p.original(0).unwrap()[0], first);
    assert_eq!(p.original(1).unwrap()[0], second);
}

// --- transferring several selected maps between two separate projects ------------------------

/// "Mine" (A): every byte 10, with three four-cell maps at 0x2000, 0x2100 and 0x2200.
/// "Theirs" (B): 0x300 other bytes, then A's file with its own values at the first two
/// maps' places (100 under "Boost B", 50 under "Torque B"), 32 everywhere else; it has
/// no map at A's third place. Its own maps are named differently on purpose: a partner
/// is found by address, not by name.
fn selection_projects(dir: &Path) -> (PathBuf, PathBuf) {
    use le_core::DataMode;
    use le_core::maps::{MapDef, Origin, Pack};
    std::fs::create_dir_all(dir).unwrap();
    let (ra, rb) = (dir.join("Mine.ltproj"), dir.join("Theirs.ltproj"));
    drop(Project::create(&ra, "Mine", vec![10; 0x4000]).unwrap());
    let mut b = vec![32u8; SHIFT + 0x4000];
    b[SHIFT + 0x2000..SHIFT + 0x2004].fill(100);
    b[SHIFT + 0x2100..SHIFT + 0x2104].fill(50);
    drop(Project::create(&rb, "Theirs", b).unwrap());
    for (root, maps) in [
        (&ra, vec![("Boost limit", 0x2000), ("Torque limit", 0x2100), ("Rev limit", 0x2200)]),
        (&rb, vec![("Boost B", SHIFT + 0x2000), ("Torque B", SHIFT + 0x2100)]),
    ] {
        let mut p = Project::open(root).unwrap();
        let e = p.manifest().elements[0].element_id.clone();
        let mut pack = Pack::new("Maps", Origin::User);
        for (name, at) in maps {
            let mut map = MapDef::new(name, &e, at as u64, 4, 1, DataMode::U8);
            map.folder = "Engine".into();
            // A transfer between maps asks for units that agree.
            map.unit = "Nm".into();
            pack.maps.push(map);
        }
        p.save_pack(pack).unwrap();
    }
    (ra, rb)
}

/// Mine's three maps, edited: Boost limit 12,10,15,10; Torque limit 20,10,10,5;
/// Rev limit 11,12,13,14 (the originals are 10 everywhere).
const EDITS: [(usize, [u8; 4]); 3] = [(0x2000, [12, 10, 15, 10]), (0x2100, [20, 10, 10, 5]), (0x2200, [11, 12, 13, 14])];

/// Link the two, edit Mine, and ask for a transfer of its three maps into Theirs.
/// Returns the harness, Theirs' window and the note.
fn transfer_selected(
    dir: &Path,
    how: crate::compare::link::Transfer,
    settings: crate::compare::link::TransferSettings,
    read_only: bool,
) -> (Harness<'static, Windows>, u64, String, Vec<le_core::maps::MapDef>) {
    let (ra, rb) = selection_projects(dir);
    transfer_linked(&ra, &rb, how, settings, read_only)
}

/// [`transfer_selected`] for two selection projects already on disk.
fn transfer_linked(
    ra: &Path,
    rb: &Path,
    how: crate::compare::link::Transfer,
    settings: crate::compare::link::TransferSettings,
    read_only: bool,
) -> (Harness<'static, Windows>, u64, String, Vec<le_core::maps::MapDef>) {
    use crate::compare::link::Cmd;
    let mut h = harness(ra);
    h.state_mut().first.asks.push(Ask::LinkWith(rb.to_path_buf()));
    for _ in 0..3 {
        h.run();
    }
    let ask = |h: &mut Harness<'static, Windows>, cmd: Cmd| {
        h.state_mut().first.asks.push(Ask::Link(cmd));
        h.run();
        h.run();
    };
    ask(&mut h, Cmd::Offset(SHIFT as i64));
    ask(&mut h, Cmd::Transfer(how));
    let second = h.state().others[0].id;
    for (at, cells) in EDITS {
        let g = &mut h.state_mut().first.grid;
        let before = g.image.data()[at..at + 4].to_vec();
        g.commit(Proposal {
            label: "edit".into(),
            patches: vec![Patch { offset: at, before, after: cells.to_vec() }],
            cells: 4,
            clamped: 0,
            merge_key: None,
        });
    }
    h.run();
    if read_only {
        let p = Project::open_read_only(rb).unwrap();
        h.state_mut().app(second).unwrap().project = None;
        h.state_mut().app(second).unwrap().project = Some(p);
        h.run();
    }
    let before = theirs_maps(&mut h, second);
    let picks: Vec<(String, String)> = h
        .state()
        .first
        .project
        .as_ref()
        .unwrap()
        .pack_list()
        .flat_map(|(p, _)| p.maps.iter().map(|m| (m.map_id.clone(), m.name.clone())))
        .collect();
    let w = h.state_mut();
    let link = w.link.as_mut().unwrap();
    link.bind_copy([w.first.project.as_ref().unwrap(), w.others[0].app.project.as_ref().unwrap()], true);
    let panes = Windows::panes(&mut w.first, false, &mut w.others, None, link.windows).unwrap();
    link.open_transfer_maps(1, picks, &panes);
    ask(&mut h, Cmd::TransferApply(1, settings));
    let note = h.state().link.as_ref().unwrap().note.clone().unwrap_or_default();
    (h, second, note, before)
}

fn theirs(h: &mut Harness<'static, Windows>, second: u64, at: usize) -> [u8; 4] {
    h.state_mut().app(second).unwrap().grid.image.data()[SHIFT + at..SHIFT + at + 4].try_into().unwrap()
}

fn theirs_maps(h: &mut Harness<'static, Windows>, second: u64) -> Vec<le_core::maps::MapDef> {
    h.state_mut().app(second).unwrap().project.as_ref().unwrap().pack_list().flat_map(|(p, _)| p.maps.clone()).collect()
}

#[test]
fn several_selected_maps_are_written_exactly_in_each_mode_as_one_undo_step() {
    use crate::compare::link::{Transfer, TransferSettings};
    let structure = TransferSettings { structure: true, ..Default::default() };
    // (mode, the values of Boost B, Torque B and the new Rev limit), worked by hand:
    // Absolute copies Mine's cells; Difference adds Mine's change (current - 10) to Theirs' Original
    // (100, 50, 32); Percent multiplies Theirs' Original by Mine's ratio (current / 10).
    let cases = [
        (Transfer::Absolute, [12, 10, 15, 10], [20, 10, 10, 5], [11, 12, 13, 14]),
        (Transfer::Difference, [102, 100, 105, 100], [60, 50, 50, 45], [33, 34, 35, 36]),
        (Transfer::Percent, [120, 100, 150, 100], [100, 50, 50, 25], [35, 38, 42, 45]),
    ];
    for (how, boost, torque, rev) in cases {
        let dir = crate::services::extensions::tests::TempDir::new("select-transfer");
        let (mut h, second, note, _) = transfer_selected(&dir.0, how, structure.clone(), false);
        assert_eq!(theirs(&mut h, second, 0x2000), boost, "{how:?}: {note}");
        assert_eq!(theirs(&mut h, second, 0x2100), torque, "{how:?}: {note}");
        assert_eq!(theirs(&mut h, second, 0x2200), rev, "{how:?}: {note}");
        // Nothing around the maps was touched.
        assert_eq!(theirs(&mut h, second, 0x2004), [32; 4], "{how:?}");
        assert!(note.contains("1 map created in Theirs"), "{note}");
        // The values are one undo step of the receiving window, the new definition another
        // under it: one undo puts all three maps' values back and keeps the definition.
        let w = h.state_mut().app(second).unwrap();
        assert_eq!(w.grid.changes.len(), 2, "{how:?}: definition, then values");
        assert_eq!(w.grid.changes.undo_label().map(|l| l.starts_with("Copy 3 maps")), Some(true), "{:?}", w.grid.changes.undo_label());
        w.grid.undo();
        assert_eq!(theirs(&mut h, second, 0x2000), [100; 4]);
        assert_eq!(theirs(&mut h, second, 0x2100), [50; 4]);
        assert_eq!(theirs(&mut h, second, 0x2200), [32; 4]);
        assert_eq!(theirs_maps(&mut h, second).len(), 3, "undoing the values leaves the definition");
        drop(h);
    }
}

#[test]
fn definitions_are_made_only_when_structure_is_ticked_and_existing_ones_are_left_alone() {
    use crate::compare::link::{Transfer, TransferSettings};
    // Without the structure: the map Theirs lacks is skipped, counted and named, and nothing is made.
    let dir = crate::services::extensions::tests::TempDir::new("select-no-structure");
    let (mut h, second, note, before) = transfer_selected(&dir.0, Transfer::Absolute, TransferSettings::default(), false);
    assert_eq!(theirs_maps(&mut h, second), before, "no definition was made or changed");
    assert_eq!(before.len(), 2, "no definition was made");
    assert_eq!(theirs(&mut h, second, 0x2000), [12, 10, 15, 10], "{note}");
    assert_eq!(theirs(&mut h, second, 0x2100), [20, 10, 10, 5]);
    assert_eq!(theirs(&mut h, second, 0x2200), [32; 4], "no map there, so no values");
    assert!(note.contains("1 skipped") && note.contains("Skipped 1: Rev limit (no map there; tick Transfer map structure)"), "{note}");
    assert_eq!(h.state_mut().app(second).unwrap().grid.changes.len(), 1, "only the values, one undo step");
    drop(h);

    // With it: the third definition is made at the shifted place, the two that existed are unchanged.
    let dir = crate::services::extensions::tests::TempDir::new("select-structure");
    let structure = TransferSettings { structure: true, ..Default::default() };
    let (mut h, second, note, originals) = transfer_selected(&dir.0, Transfer::Absolute, structure, false);
    let now = theirs_maps(&mut h, second);
    assert_eq!(now.len(), 3, "{note}");
    for old in &originals {
        assert!(now.iter().any(|m| m == old), "the existing definition {} is untouched", old.name);
    }
    let made = now.iter().find(|m| m.name == "Rev limit").expect("made");
    assert_eq!((made.address as usize, made.folder.as_str(), made.columns, made.rows), (SHIFT + 0x2200, "Engine", 4, 1));
    assert!(!note.contains("Skipped"), "{note}");
    // Making the definitions is its own undo step in the receiving window; the values are one more.
    assert_eq!(h.state_mut().app(second).unwrap().grid.changes.len(), 2);
}

#[test]
fn a_read_only_target_refuses_the_whole_transfer() {
    use crate::compare::link::{Transfer, TransferSettings};
    let dir = crate::services::extensions::tests::TempDir::new("select-read-only");
    let structure = TransferSettings { structure: true, ..Default::default() };
    let (mut h, second, note, _) = transfer_selected(&dir.0, Transfer::Absolute, structure, true);
    assert!(note.contains("read-only"), "{note}");
    assert_eq!(theirs(&mut h, second, 0x2000), [100; 4]);
    assert_eq!(theirs_maps(&mut h, second).len(), 2, "no definition was made either");
    assert!(h.state_mut().app(second).unwrap().grid.changes.is_empty());
}

/// Draw the independent Compare panes and process their requests against
/// parked Workspace projects, just as the native window loop does.
fn workspace_compare_pair(dir: &Path) -> (Harness<'static, Windows>, u64, u64) {
    let (ra, rb) = selection_projects(dir);
    let ctx = egui::Context::default();
    let mut w = Windows::with_workspace(crate::tests::app(&ctx));
    let a = w.open_window(&ctx, Some(ra));
    let b = w.open_window(&ctx, Some(rb));
    for id in [a, b] {
        assert!(w.acquire(id));
        let app = w.app(id).unwrap();
        crate::maps_ui::set_map_bands(app.project.as_ref(), &mut app.grid, false);
        assert!(!app.grid.map_labels.is_empty());
        w.park(id);
    }
    w.link_editors(a, b);
    w.link.as_mut().unwrap().offset = SHIFT as i64;
    w.compare_window.as_mut().unwrap().layout.side_by_side = true;
    w.app(a).unwrap().grid.jump(0x2000);
    let mut h = Harness::builder().with_size([1520., 930.]).with_max_steps(45).with_context_setup(crate::theme::apply).build_ui_state(
        |ui, w: &mut Windows| {
            let ctx = ui.ctx().clone();
            let colours = &theme::Colours::LIGHT;
            w.before_link(colours);
            let link = w.link.as_mut().unwrap();
            let [a, b] = link.windows.map(|id| project_of(&w.projects, &w.first, &w.others, None, id).unwrap());
            link.bind_copy([a, b], true);
            let panes = Windows::panes(&mut w.first, false, &mut w.others, None, link.windows).unwrap();
            let asks = w.compare_window.as_mut().unwrap().show(ui, link, panes, colours);
            w.apply_compare_window_asks(asks, &ctx);
            w.after_link(&ctx);
            w.run_asks(&ctx);
        },
        w,
    );
    h.run();
    h.run();
    (h, a, b)
}

#[test]
fn review_compare_dialog_click_writes_only_the_displayed_map_and_undo_restores_it() {
    use egui_kittest::kittest::Queryable;
    let d = crate::services::extensions::tests::TempDir::new("review-click");
    let (mut h, a, b) = workspace_compare_pair(&d.0);
    h.state_mut().compare_window.as_mut().unwrap().grid(0).jump(0x2100);
    h.run();
    h.run();
    assert_eq!(h.state_mut().app(a).unwrap().grid.cursor, 0x2000);
    assert_eq!(h.state_mut().compare_window.as_mut().unwrap().grid(0).cursor, 0x2100);
    h.get_by_label("Copy map to B").click();
    h.run();
    h.run();
    let dialog = h.state().link.as_ref().unwrap().dialog.as_ref().unwrap();
    assert!(dialog.maps[0].contains("Torque"));
    assert_eq!(dialog.picks.len(), 1);
    // Neither cursor is the source of truth once the box is open.
    h.state_mut().compare_window.as_mut().unwrap().grid(0).jump(0x2200);
    h.get_by_label("OK").click();
    h.run();
    h.run();
    let after = (theirs(&mut h, b, 0x2000), theirs(&mut h, b, 0x2100));
    assert_eq!(after, ([100; 4], [10; 4]));
    assert_eq!(h.state_mut().app(a).unwrap().grid.cursor, 0x2000);
    assert_eq!(h.state_mut().app(b).unwrap().grid.changes.len(), 1);
    h.state_mut().app(b).unwrap().grid.undo();
    assert_eq!(theirs(&mut h, b, 0x2100), [50; 4]);
}

#[test]
fn review_compare_shift_click_uses_the_visible_reverse_direction_and_offset() {
    use egui_kittest::kittest::Queryable;
    let d = crate::services::extensions::tests::TempDir::new("compare-shift");
    let (mut h, a, b) = workspace_compare_pair(&d.0);
    h.state_mut().app(b).unwrap().grid.jump(0x800);
    h.state_mut().compare_window.as_mut().unwrap().grid(1).jump(0x2100 + SHIFT);
    h.run();
    h.get_by_label("Copy map to A").click_modifiers(egui::Modifiers::SHIFT);
    h.run();
    assert!(h.state().link.as_ref().unwrap().dialog.is_none());
    let grid = &h.state_mut().app(a).unwrap().grid;
    assert_eq!(&grid.image.data()[0x2100..0x2104], &[50; 4]);
    assert_eq!(&grid.image.data()[0x2000..0x2004], &[10; 4]);
    assert_eq!(grid.changes.len(), 1);
}

#[test]
fn review_compare_refuses_changed_alignment_edits_or_definitions_while_the_dialog_is_open() {
    use egui_kittest::kittest::Queryable;
    let d = crate::services::extensions::tests::TempDir::new("compare-stale");
    let (mut h, a, b) = workspace_compare_pair(&d.0);
    for change in 0..4 {
        h.state_mut().link.as_mut().unwrap().offset = SHIFT as i64;
        h.state_mut().compare_window.as_mut().unwrap().grid(0).jump(0x2100);
        h.run();
        h.get_by_label("Copy map to B").click();
        h.run();
        if change == 0 {
            h.state_mut().link.as_mut().unwrap().offset -= 0x100;
        } else if change == 3 {
            let w = h.state_mut();
            assert!(w.acquire(b));
            let p = w.app(b).unwrap().project.as_mut().unwrap();
            let mut pack = p.pack_list().next().unwrap().0.clone();
            pack.maps[0].name = "Revised definition".into();
            p.save_pack(pack).unwrap();
            w.park(b);
        } else {
            let g = &mut h.state_mut().app(if change == 1 { a } else { b }).unwrap().grid;
            g.commit(Proposal::bytes(&g.image, 10, &[0x70], "intervening edit").unwrap());
        }
        h.get_by_label("OK").click();
        h.run();
        let note = h.state().link.as_ref().unwrap().note.as_deref().unwrap_or_default();
        assert!(note.contains("Transfer stopped"), "{note}");
        assert_eq!((theirs(&mut h, b, 0x2000), theirs(&mut h, b, 0x2100)), ([100; 4], [50; 4]));
    }
}

#[test]
fn review_compare_structure_and_values_use_the_same_displayed_map() {
    use egui_kittest::kittest::Queryable;
    let d = crate::services::extensions::tests::TempDir::new("compare-structure");
    let (mut h, _, b) = workspace_compare_pair(&d.0);
    h.state_mut().compare_window.as_mut().unwrap().grid(0).jump(0x2200);
    h.run();
    h.get_by_label("Copy map to B").click();
    h.run();
    h.get_by_label("Transfer map structure").click();
    h.run();
    h.get_by_label("OK").click();
    h.run();
    assert_eq!(theirs(&mut h, b, 0x2000), [100; 4]);
    assert_eq!(theirs(&mut h, b, 0x2200), [10; 4]);
    let w = h.state_mut();
    assert!(w.acquire(b));
    let p = w.app(b).unwrap().project.as_ref().unwrap();
    assert!(p.pack_list().flat_map(|(pack, _)| &pack.maps).any(|m| m.name == "Rev limit" && m.address == (SHIFT + 0x2200) as u64));
    w.park(b);
}

#[test]
fn review_compare_following_a_cursor_does_not_extend_a_selection_or_copy_back() {
    use egui_kittest::kittest::Queryable;
    let d = crate::services::extensions::tests::TempDir::new("compare-follow");
    let (mut h, a, b) = workspace_compare_pair(&d.0);
    let follower = h.state_mut().compare_window.as_mut().unwrap().grid(1);
    follower.move_cursor((0x2000 + SHIFT) as i64, false);
    follower.move_cursor((0x2003 + SHIFT) as i64, true);
    h.run();
    h.get_by_label("Copy a selection as it is made").click();
    h.run();
    h.state_mut().compare_window.as_mut().unwrap().grid(0).jump(0x2100);
    h.run();
    h.run();
    let follower = h.state_mut().compare_window.as_mut().unwrap().grid(1);
    assert_eq!(follower.cursor, 0x2100 + SHIFT);
    assert_eq!(follower.selected_cells(), 4);
    for id in [a, b] {
        assert!(h.state_mut().app(id).unwrap().grid.changes.is_empty());
    }
}

#[test]
fn review_compare_auto_copy_only_writes_new_selections_in_the_view_that_enabled_it() {
    use egui_kittest::kittest::Queryable;
    let d = crate::services::extensions::tests::TempDir::new("review-auto");
    let (mut h, a, b) = workspace_compare_pair(&d.0);
    let g = &mut h.state_mut().app(a).unwrap().grid;
    g.move_cursor(0x2000, false);
    g.move_cursor(0x2003, true);
    h.run();
    h.run();
    assert!(h.state_mut().app(a).unwrap().grid.has_selection());
    assert!(!h.state_mut().compare_window.as_mut().unwrap().grid(0).has_selection());
    assert_eq!(theirs(&mut h, b, 0x2000), [100; 4]);
    h.get_by_label("Copy a selection as it is made").click();
    h.run();
    h.run();
    assert!(h.state().link.as_ref().unwrap().copying_in(crate::compare::link::CopyView::Compare));
    assert_eq!(theirs(&mut h, b, 0x2000), [100; 4]);
    let project = &mut h.state_mut().app(a).unwrap().grid;
    project.move_cursor(0x2100, false);
    project.move_cursor(0x2103, true);
    h.run();
    assert_eq!(theirs(&mut h, b, 0x2100), [50; 4]);
    let compare = h.state_mut().compare_window.as_mut().unwrap().grid(0);
    compare.move_cursor(0x2000, false);
    compare.move_cursor(0x2003, true);
    h.run();
    h.run();
    assert_eq!(theirs(&mut h, b, 0x2000), [10; 4]);
    assert_eq!(h.state_mut().app(b).unwrap().grid.changes.len(), 1);
    h.state_mut().app(b).unwrap().grid.undo();
    h.run();
    assert_eq!(theirs(&mut h, b, 0x2000), [100; 4]);
    let g = &mut h.state_mut().app(a).unwrap().grid;
    g.reload(g.image.original().to_vec(), g.image.data().to_vec());
    h.run();
    assert!(!h.state().link.as_ref().unwrap().copying_in(crate::compare::link::CopyView::Compare));
}

#[test]
fn copied_maps_go_into_a_map_pack_that_is_switched_on() {
    use crate::compare::link::{Cmd, CopyWhat, TransferSettings};
    use le_core::maps::{MapDef, Origin, Pack};
    let dir = crate::services::extensions::tests::TempDir::new("copy-into-switched-on");
    let (ra, rb) = two_projects(&dir.0);
    // Second's only user pack is switched off. It holds a map where First's "Spark" goes.
    let hidden = {
        let mut p = Project::open(&ra).unwrap();
        let e = p.manifest().elements[0].element_id.clone();
        let mut pack = Pack::new("Mine", Origin::User);
        for (name, at) in [("Boost limit", 0x2000), ("Torque limit", 0x2100), ("Spark", 0x2200)] {
            let mut map = MapDef::new(name, &e, at, 8, 4, le_core::DataMode::U8);
            map.unit = "hPa".into();
            pack.maps.push(map);
        }
        p.save_pack(pack).unwrap();
        let mut p = Project::open(&rb).unwrap();
        let e = p.manifest().elements[0].element_id.clone();
        let mut pack = Pack::new("Switched off", Origin::User);
        pack.maps.push(MapDef::new("Old spark", &e, (SHIFT + 0x2200) as u64, 8, 4, le_core::DataMode::U8));
        let id = pack.pack_id.clone();
        p.save_pack(pack.clone()).unwrap();
        p.set_pack_enabled(&id, false).unwrap();
        pack
    };
    let mut h = harness(&ra);
    h.state_mut().first.asks.push(Ask::LinkWith(rb.clone()));
    for _ in 0..3 {
        h.run();
    }
    let ask = |h: &mut Harness<'static, Windows>, cmd: Cmd| {
        h.state_mut().first.asks.push(Ask::Link(cmd));
        h.run();
        h.run();
    };
    ask(&mut h, Cmd::Offset(SHIFT as i64));
    let second = h.state().others[0].id;
    // Every map of Second with whether its pack is switched on.
    let maps = |h: &mut Harness<'static, Windows>| -> Vec<(String, bool)> {
        let project = h.state_mut().app(second).unwrap().project.as_ref().unwrap();
        project.pack_list().flat_map(|(p, on)| p.maps.iter().map(move |m| (m.name.clone(), on))).collect()
    };
    // A transfer with the structure: the definition is visible and takes the values.
    h.state_mut().first.grid.jump(0x2003);
    h.run();
    ask(&mut h, Cmd::TransferValues(1));
    ask(&mut h, Cmd::TransferApply(1, TransferSettings { structure: true, ..Default::default() }));
    let note = h.state().link.as_ref().unwrap().note.clone();
    assert!(maps(&mut h).contains(&("Boost limit".to_string(), true)), "{note:?} {:?}", maps(&mut h));
    let want = h.state().first.grid.image.data()[0x2000..0x2020].to_vec();
    let got = h.state_mut().app(second).unwrap().grid.image.data()[SHIFT + 0x2000..SHIFT + 0x2020].to_vec();
    assert_eq!(got, want, "{note:?}");
    // Copy map text, where there is no map: the same.
    h.state_mut().first.grid.jump(0x2101);
    h.run();
    ask(&mut h, Cmd::Copy(CopyWhat::MapInfo, 1));
    assert!(maps(&mut h).contains(&("Torque limit".to_string(), true)), "{:?}", maps(&mut h));
    // And where only the switched-off pack has one: that one is not written to.
    h.state_mut().first.grid.jump(0x2201);
    h.run();
    ask(&mut h, Cmd::Copy(CopyWhat::MapInfo, 1));
    let now = maps(&mut h);
    assert!(now.contains(&("Spark".to_string(), true)), "{now:?}");
    let project = h.state_mut().app(second).unwrap().project.as_ref().unwrap();
    assert_eq!(project.pack(&hidden.pack_id), Some(&hidden));
}

#[test]
fn selected_maps_are_copied_into_a_map_pack_that_is_switched_on() {
    use crate::compare::link::{Transfer, TransferSettings};
    let dir = crate::services::extensions::tests::TempDir::new("select-switched-off");
    let (mut h, second, note, _) = {
        // "Theirs" has only one user pack, and it is switched off.
        let (ra, rb) = selection_projects(&dir.0);
        let mut p = Project::open(&rb).unwrap();
        let ids: Vec<String> = p.pack_list().map(|(p, _)| p.pack_id.clone()).collect();
        for id in ids {
            p.set_pack_enabled(&id, false).unwrap();
        }
        drop(p);
        transfer_linked(&ra, &rb, Transfer::Absolute, TransferSettings { structure: true, ..Default::default() }, false)
    };
    // Boost B and Torque B are in the switched-off pack and are left alone; Rev limit is new.
    assert_eq!(theirs(&mut h, second, 0x2200), [11, 12, 13, 14], "{note}");
    let project = h.state_mut().app(second).unwrap().project.as_ref().unwrap();
    assert!(project.pack_list().any(|(p, on)| on && p.maps.iter().any(|m| m.name == "Rev limit")), "{note}");
}
