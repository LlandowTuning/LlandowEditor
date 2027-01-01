use super::*;
use crate::services::extensions::tests::TempDir;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use le_core::Image;
use le_services::ServiceRegistry;

/// A file with every checksum right, and its blocks: a multipoint table at
/// 0x10 that lists `0..0x10` and `0x30..0x40` with addresses from 80000h, and
/// a byte sum over `0x40..0x48` stored at 0x48.
fn file() -> (Vec<u8>, Vec<Block>) {
    let mut bytes: Vec<u8> = (0..0x50).collect();
    for (at, start, end) in [(0x10usize, 0x80000u32, 0x8000Fu32), (0x20, 0x80030, 0x8003F)] {
        bytes[at..at + 4].copy_from_slice(&start.to_le_bytes());
        bytes[at + 4..at + 8].copy_from_slice(&end.to_le_bytes());
    }
    let mut blocks = checksum::read_multipoint_table(&bytes, 0x10, 2, 0x80000).unwrap();
    blocks.push(Block::new(
        "sum",
        presets()[0].1.clone(),
        vec![0x40..0x48],
        Storage { offset: 0x48, order: Order::Big, with_complement: false },
    ));
    let corrected = checksum::correct_output(&blocks, &bytes, Original::default(), &Registry::empty());
    assert!(corrected.refused.is_empty());
    (corrected.bytes, blocks)
}

#[test]
fn a_saved_profile_sets_up_the_next_project_as_if_by_hand_and_one_step_takes_it_out() {
    let dir = TempDir::new("checksum-profiles");
    let store = dir.0.join("settings").join("checksum-profiles.json");
    let (bytes, blocks) = file();

    // The first project: its blocks, entered by hand, are saved as a profile.
    let mut first = Project::create(&dir.0.join("First.ltproj"), "First", bytes.clone()).unwrap();
    first.set_property(keys::ECU_MAKER, "Bosch").unwrap();
    first.set_property(keys::ECU_MODEL, "ME7.5").unwrap();
    let grid = crate::app::session::project_grid(&first, 1.);
    let mut win = ChecksumWindow::default();
    win.load(Some(&first));
    win.profiles.file = Some(store.clone());
    let element = win.element.clone();
    win.file.blocks = blocks.iter().map(|b| Block { element_id: element.clone(), ..b.clone() }).collect();
    assert_eq!(win.save_profile(" ME7 ", true, &grid, Some(&first)).unwrap(), "ME7");
    assert!(win.save_profile("ME7", false, &grid, Some(&first)).unwrap_err().contains("already a profile"));
    let saved = Profiles::read(&store).unwrap().profiles;
    assert_eq!(saved.len(), 1);
    assert_eq!(saved[0].made_for, MadeFor { ecu_maker: "Bosch".into(), ecu_model: "ME7.5".into(), file_size: 0x50 });
    assert_eq!(saved[0].tables().count(), 1);

    // The next project of the same ECU.
    let root = dir.0.join("Next.ltproj");
    let next = Project::create(&root, "Next", bytes.clone()).unwrap();
    let mut grid = crate::app::session::project_grid(&next, 1.);
    let mut win = ChecksumWindow::default();
    win.load(Some(&next));
    let before = project::checksums::load(&root).unwrap();
    let target = Target { bytes: grid.image.data(), untouched: next.original(0), original: Original::default(), existing: &[] };
    let plan = checksum::profiles::plan(&saved[0], &target, &Registry::empty());
    assert_eq!(plan.verdict(), Verdict::AllCorrect { blocks: 3 });
    assert!(win.add_profile_blocks(plan.blocks(), Some(&next)));
    // The same project data as entering the blocks by hand: only the ids,
    // which every new block gets, are its own.
    let on_disk = project::checksums::load(&root).unwrap();
    let by_hand: Vec<Block> = blocks
        .iter()
        .zip(&on_disk.blocks)
        .map(|(b, saved)| Block { id: saved.id.clone(), element_id: win.element.clone(), ..b.clone() })
        .collect();
    assert_eq!(on_disk, ChecksumsFile { blocks: by_hand, ..before.clone() });
    assert!(grid.image.data() == bytes && !grid.changes.can_undo(), "no byte was written");
    assert_eq!(win.status_text(&grid), "checksums unchecked");

    // One step takes them out again.
    assert_eq!(win.profiles.can_undo(&win.file), Some(3));
    win.undo_profile_blocks(&mut grid, Some(&next));
    assert_eq!(project::checksums::load(&root).unwrap(), before);
    assert_eq!(win.profiles.can_undo(&win.file), None);

    // A project that cannot be written is left as it is.
    next.close();
    let next = Project::open_read_only(&root).unwrap();
    assert!(!win.add_profile_blocks(plan.blocks(), Some(&next)));
    assert_eq!((win.file.clone(), project::checksums::load(&root).unwrap()), (before.clone(), before));

    // An exported profile is imported into another user's list, once.
    let (out, other) = (dir.0.join("out.json"), dir.0.join("other").join("checksum-profiles.json"));
    export(&saved[0], &out).unwrap();
    assert_eq!(import(&other, &out).unwrap(), (saved.clone(), "Imported 1 profile.".to_string()));
    assert_eq!(import(&other, &out).unwrap().1, "Imported 0 profiles. 1 already there.");
    std::fs::write(&out, "{\"schemaVersion\":9}").unwrap();
    assert!(import(&other, &out).unwrap_err().contains("newer version"));
    assert_eq!(Profiles::read(&other).unwrap().profiles, saved);
}

type State = (HexGrid, ChecksumWindow, ServiceRegistry, std::collections::BTreeMap<String, String>);

/// Let the check of the chosen profile finish and its preview be drawn.
fn checked(h: &mut Harness<'static, State>) {
    let done = |form: &ApplyForm| {
        form.job.is_none() && form.checked.is_some() && form.asked.as_ref().is_some_and(|asked| asked.profile == form.selected)
    };
    for _ in 0..600 {
        h.step();
        if matches!(&h.state().1.profiles.screen, Some(Screen::Apply(form)) if done(form)) {
            h.run_steps(4);
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    panic!("the check of the profile did not finish");
}

fn choose(h: &mut Harness<'static, State>, command: &str) {
    h.get_by_label("Profiles").click();
    h.run_steps(3);
    h.get_by_label(command).click();
    h.run_steps(3);
}

#[test]
fn the_profiles_menu_saves_and_applies_and_a_profile_with_no_right_checksum_needs_a_tick() {
    let dir = TempDir::new("checksum-profile-screens");
    let store = dir.0.join("checksum-profiles.json");
    let (bytes, blocks) = file();
    let mut win = ChecksumWindow { open: true, ..Default::default() };
    win.profiles.file = Some(store.clone());
    win.file.blocks = blocks;
    let grid = HexGrid::new(Image::new(bytes.clone()));
    let mut h = crate::test_harness().with_size([1000., 800.]).with_context_setup(crate::theme::apply).build_ui_state(
        |ui, (grid, win, registry, names): &mut State| win.show(ui.ctx(), grid, None, Providers::new(registry, names)),
        (grid, win, ServiceRegistry::default(), Default::default()),
    );
    h.run_steps(3);

    choose(&mut h, "Save as profile…");
    h.get_by_label("Read the multipoint table at 10h from each file");
    h.get_by_label("Profile name").click();
    h.run_steps(3);
    h.get_by_label("Profile name").type_text("Right");
    h.run_steps(3);
    h.get_by_label("Save profile").click();
    h.run_steps(3);
    assert!(h.state().1.profiles.screen.is_none());
    assert_eq!(Profiles::read(&store).unwrap().profiles[0].block_count(), 3);
    // A profile for another kind of file: where it looks, this file has no checksum.
    let other = BlockSetup {
        name: "other".into(),
        algorithm: presets()[0].1.clone(),
        ranges: vec![(0..8).into()],
        storage: Storage { offset: 0x4C, order: Order::Big, with_complement: false },
        needs_original: false,
    };
    let wrong = Profile { name: "Wrong".into(), made_for: MadeFor::default(), items: vec![Item::Block(other)] };
    Profiles::update(&store, |all| all.add(wrong)).unwrap();

    // A memory without blocks, as the next file starts.
    h.state_mut().1.file.blocks.clear();
    h.run_steps(2);
    choose(&mut h, "Apply profile…");
    checked(&mut h);
    h.get_by_label("same file size");
    h.get_by_label("All 3 checksums are correct in this file. This is very likely the right profile for this file.");
    h.get_by_label_contains("multipoint 2 · ");
    h.get_by_label("Wrong").click();
    checked(&mut h);
    h.get_by_label("The checksum is not correct in this file. This is very likely the wrong profile for this file.");
    assert!(h.get_by_label("Add blocks").accesskit_node().is_disabled());
    h.get_by_label_contains("Add them anyway").click();
    h.run_steps(3);
    assert!(!h.get_by_label("Add 1 block").accesskit_node().is_disabled());
    h.get_by_label("Right").click();
    checked(&mut h);
    h.get_by_label("Add 3 blocks").click();
    h.run_steps(4);
    let (grid, win, ..) = h.state();
    assert!(win.profiles.screen.is_none());
    assert_eq!(win.file.blocks.iter().map(|b| b.name.as_str()).collect::<Vec<_>>(), ["multipoint 1", "multipoint 2", "sum"]);
    assert!(grid.image.data() == bytes && !grid.changes.can_undo(), "no byte was written");
    assert_eq!(win.status_text(grid), "checksums unchecked");

    h.get_by_label("Undo applying the profile").click();
    h.run_steps(4);
    assert!(h.state().1.file.blocks.is_empty());
    assert!(h.query_by_label("Undo applying the profile").is_none());
}
