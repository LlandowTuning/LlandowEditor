use super::*;
use crate::manifest::Kind;
use le_core::DataMode;

fn command(pack: Option<&str>) -> Command {
    Command {
        id: "detect".into(),
        title: "Detect".into(),
        kind: Kind::Detector,
        description: String::new(),
        params: Vec::new(),
        pack: pack.map(Into::into),
    }
}

fn map(name: &str, address: u64) -> MapDef {
    let mut m = MapDef::new(name, "e1", address, 4, 2, DataMode::U16LoHi);
    m.potential = true;
    m
}

#[test]
fn a_layout_disagreement_needs_explicit_review_and_keeps_the_saved_definition() {
    let mut pack = Pack::new("My renamed pack", Origin::Scan);
    let mut saved = map("My confirmed map", 0x20);
    saved.potential = false;
    saved.factor = 0.25;
    pack.maps.push(saved.clone());
    let mut found = map("New label", 0x20);
    found.rows_reversed = true;
    let mut u = update(&pack, &[found.clone(), found.clone()], "e1", Gone::Keep);
    assert_eq!((u.added, u.kept, u.row_conflicts.len()), (0, 0, 1));
    assert_eq!(u.apply_row_orders(&BTreeSet::new(), 256).unwrap(), 0);
    assert_eq!(u.after, pack);
    assert_eq!(u.apply_row_orders(&BTreeSet::from([saved.map_id.clone()]), 256).unwrap(), 1);
    saved.rows_reversed = true;
    assert_eq!(u.after.maps, vec![saved]);
    assert!(update(&u.after, &[found], "e1", Gone::Keep).row_conflicts.is_empty());
}

#[test]
fn the_owned_pack_is_found_by_owner_not_by_name() {
    let c = command(Some("Found maps"));
    let first = owned_pack("some-detector", "Found maps", &c, []);
    assert_eq!(first.name, "Found potential maps");
    assert_eq!(first.owner.as_deref(), Some("some-detector:Found maps"));
    assert_eq!(first.origin, Origin::Scan);

    // Renamed by the user: still found.
    let mut renamed = first.clone();
    renamed.name = "My finds".into();
    let mine = Pack::new("Found potential maps", Origin::User);
    let again = owned_pack("some-detector", "Found maps", &c, [&mine, &renamed]);
    assert_eq!(again.pack_id, renamed.pack_id);
    assert_eq!(again.name, "My finds");
    assert_eq!(again.owner, first.owner);

    // A user pack with the same name is never taken over.
    let other = owned_pack("some-detector", "Found maps", &c, [&mine]);
    assert_ne!(other.pack_id, mine.pack_id);
    // Nor a pack another plugin owns.
    let mut theirs = Pack::new("Found potential maps", Origin::Scan);
    theirs.owner = Some("someone-else:Found maps".into());
    assert_ne!(owned_pack("some-detector", "Found maps", &c, [&theirs]).pack_id, theirs.pack_id);
}

#[test]
fn original_detector_owners_reuse_legacy_packs_and_keep_renamed_packs() {
    for (id, raw, display) in [
        ("example", "Example maps", "Example potential maps"),
        ("example-secondary", "Example Secondary maps", "Example Secondary potential maps"),
    ] {
        let mut old = Pack::new(raw, Origin::Scan);
        old.owner = Some(format!("{id}:{raw}"));
        let mut saved = map("Reviewed", 0x40);
        saved.potential = false;
        old.maps.push(saved.clone());
        let command = command(Some(raw));
        let pack = owned_pack(id, "Detector", &command, [&old]);
        let mut imported = update(&pack, &[map("Existing", 0x40), map("New", 0x80)], "e1", Gone::Keep).after;
        assert_eq!(imported.pack_id, old.pack_id);
        assert_eq!(imported.owner, old.owner);
        assert_eq!(imported.name, display);
        assert_eq!(imported.maps.len(), 2);
        assert_eq!(imported.maps[0], saved);

        imported.name = "My reviewed maps".into();
        assert_eq!(owned_pack(id, "Detector", &command, [&imported]), imported);
    }
}

#[test]
fn a_pack_without_an_owner_is_never_taken_over() {
    let unowned = Pack::new("Find 0xFF runs (plugin)", Origin::Scan);
    for pack in [None, Some("Find 0xFF runs (plugin)")] {
        let made = owned_pack("ff-runs", "Find 0xFF runs", &command(pack), [&unowned]);
        assert_ne!(made.pack_id, unowned.pack_id);
        assert!(made.maps.is_empty() && made.owner.is_some());
    }
}

#[test]
fn a_rerun_keeps_what_it_finds_again_and_reports_what_is_gone() {
    let mut pack = Pack::new("Found maps", Origin::Scan);
    let mut kept = map("KF 4×2 @ 100", 0x100);
    kept.name = "Renamed by me".into();
    pack.maps.push(kept.clone());
    pack.maps.push(map("KF 4×2 @ 200", 0x200));
    let mut other_file = map("KF 4×2 @ 300", 0x300);
    other_file.element_id = "e2".into();
    pack.maps.push(other_file.clone());

    let proposed = vec![map("KF 4×2 @ 100", 0x100), map("KF 4×2 @ 400", 0x400), map("KF 4×2 @ 400", 0x400)];
    let u = update(&pack, &proposed, "e1", Gone::Remove);
    assert_eq!((u.added, u.kept, u.gone.clone()), (1, 1, vec!["KF 4×2 @ 200".to_string()]));
    assert_eq!(u.summary(), "1 new, 1 unchanged, 1 no longer found");
    let ids: Vec<&str> = u.after.maps.iter().map(|m| m.name.as_str()).collect();
    assert_eq!(ids, vec!["Renamed by me", "KF 4×2 @ 300", "KF 4×2 @ 400"]);
    assert_eq!(u.after.maps[0].map_id, kept.map_id, "a map found again keeps its id");
    assert_eq!(u.after.maps[1], other_file, "another file's maps are left alone");

    let keep = update(&pack, &proposed, "e1", Gone::Keep);
    assert_eq!(keep.after.maps.len(), 4);
    assert!(!keep.is_empty(Gone::Keep));

    let same = update(&u.after, &proposed, "e1", Gone::Remove);
    assert!(same.is_empty(Gone::Remove), "running again on the same file changes nothing");
}

#[test]
fn a_rerun_never_removes_a_confirmed_map_nor_brings_back_a_dismissed_one() {
    let mut pack = Pack::new("Found maps", Origin::Scan);
    let mut confirmed = map("KF 4×2 @ 100", 0x100);
    confirmed.potential = false;
    pack.maps.push(confirmed.clone());
    let dismissed = map("KF 4×2 @ 200", 0x200);
    pack.maps.push(dismissed.clone());
    let pack = pack.with_dismissed(std::slice::from_ref(&dismissed.map_id)).unwrap();

    // Neither is found by name; the confirmed one is not found at all.
    let u = update(&pack, &[map("again", 0x200), map("new", 0x300)], "e1", Gone::Remove);
    assert_eq!((u.added, u.kept, u.gone.len(), u.dismissed), (1, 0, 0, 1));
    assert_eq!(u.summary(), "1 new, 1 dismissed earlier, not shown");
    let names: Vec<&str> = u.after.maps.iter().map(|m| m.name.as_str()).collect();
    assert_eq!(names, vec!["KF 4×2 @ 100", "new"]);
    assert!(!u.after.maps[0].potential && u.after.maps[1].potential);
}

#[test]
fn proposed_axes_become_memory_axes_and_must_not_sit_in_the_values() {
    let mut m = NewMap {
        name: "KF".into(),
        address: 0x20,
        columns: 4,
        rows: 2,
        storage: DataMode::U16LoHi,
        rows_reversed: false,
        confidence: None,
        signed: false,
        factor: 1.0,
        offset: 0.0,
        unit: String::new(),
        symbol: String::new(),
        description: String::new(),
        folder: "/Tables/".into(),
        x_axis: Some(NewAxis {
            address: 0x14,
            storage: DataMode::U16LoHi,
            signed: false,
            factor: 0.25,
            offset: 0.0,
            name: "rpm".into(),
            unit: String::new(),
        }),
        y_axis: Some(NewAxis {
            address: 0x1C,
            storage: DataMode::U16LoHi,
            signed: false,
            factor: 1.0,
            offset: 0.0,
            name: String::new(),
            unit: String::new(),
        }),
        column_major: true,
    };
    let out = RunOutput { maps: vec![m.clone()], ..RunOutput::default() };
    let (good, bad) = definitions(&out, "e1", 0x100);
    assert!(bad.is_empty(), "{bad:?}");
    assert_eq!(good[0].folder, "Tables");
    assert_eq!(good[0].x_axis.name, "rpm");
    assert_eq!(
        good[0].x_axis.source,
        AxisSource::Memory { address: 0x14, storage: DataMode::U16LoHi, signed: false, factor: 0.25, offset: 0.0, formula: None }
    );
    assert!(matches!(good[0].y_axis.source, AxisSource::Memory { address: 0x1C, .. }));
    assert!(good[0].potential, "a proposed map is potential until confirmed");
    assert!(good[0].column_major);

    m.y_axis.as_mut().unwrap().address = 0x22;
    let (good, bad) = definitions(&RunOutput { maps: vec![m.clone()], ..RunOutput::default() }, "e1", 0x100);
    assert!(good.is_empty());
    assert!(bad[0].contains("Y axis") && bad[0].contains("own values"), "{bad:?}");

    m.y_axis.as_mut().unwrap().address = 0xFE;
    let (_, bad) = definitions(&RunOutput { maps: vec![m.clone()], ..RunOutput::default() }, "e1", 0x100);
    assert!(bad[0].contains("past the end"), "{bad:?}");

    m.y_axis = None;
    m.x_axis.as_mut().unwrap().factor = 0.0;
    let (_, bad) = definitions(&RunOutput { maps: vec![m], ..RunOutput::default() }, "e1", 0x100);
    assert!(bad[0].contains("X axis needs a factor"), "{bad:?}");
}

#[test]
fn values_for_a_map_with_a_formula_go_through_it_and_a_read_only_one_is_refused() {
    use le_core::maps::Formula;
    let image = Image::new(vec![0u8; 16]);
    let mut steady = MapDef::new("Steady", "e1", 0, 2, 1, DataMode::U8);
    steady.set_formula(Some(Formula::new("x * x / 10", None)));
    let refs = |m: &MapDef| vec![MapRef { pack_id: "p".into(), pack_name: "P".into(), def: m.clone() }];
    let out = RunOutput { values: vec![(0, vec![40.0, f64::NAN])], ..RunOutput::default() };
    // 20 * 20 / 10 = 40; the NaN cell is left alone.
    let p = edit_proposal(&out, &image, &refs(&steady), "plugin").unwrap();
    assert_eq!(p.patches.iter().flat_map(|x| x.after.clone()).collect::<Vec<u8>>(), [20]);
    // What the plugin reads is the shown value, through the formula.
    let read = Image::new(vec![10, 20, 0, 0]);
    assert_eq!(crate::host::map_values(&steady, &read), [10.0, 40.0]);
    // Dips and rises: no way back, so the proposal is refused with the reason.
    let mut dip = MapDef::new("Dip", "e1", 0, 2, 1, DataMode::U8);
    dip.set_formula(Some(Formula::new("(x - 100) * (x - 100)", None)));
    let e = edit_proposal(&out, &image, &refs(&dip), "plugin").unwrap_err();
    assert!(e.contains("Dip") && e.contains("read-only"), "{e}");
    // With a way back it is allowed.
    dip.set_formula(Some(Formula::new("(x - 100) * (x - 100)", Some("100 + sqrt(y)".into()))));
    let p = edit_proposal(&out, &image, &refs(&dip), "plugin").unwrap();
    assert_eq!(p.patches.iter().flat_map(|x| x.after.clone()).collect::<Vec<u8>>(), [106]);
}

fn plain_map(name: &str) -> NewMap {
    NewMap {
        name: name.into(),
        address: 0x20,
        columns: 2,
        rows: 1,
        storage: DataMode::U8,
        rows_reversed: false,
        confidence: None,
        signed: false,
        factor: 1.0,
        offset: 0.0,
        unit: String::new(),
        symbol: String::new(),
        description: String::new(),
        folder: String::new(),
        x_axis: None,
        y_axis: None,
        column_major: false,
    }
}

#[test]
fn a_run_proposes_at_most_the_core_limit_of_maps_and_says_how_many_were_left_out() {
    let max = le_core::limits::MAX_MAPS;
    let out = RunOutput { maps: vec![plain_map("M"); max + 3], ..RunOutput::default() };
    let (good, bad) = definitions(&out, "e1", 0x100);
    assert_eq!(good.len(), max);
    assert_eq!(bad.len(), 1);
    assert!(bad[0].starts_with("…and 3 more were left out") && bad[0].contains(&max.to_string()), "{bad:?}");
}

#[test]
fn texts_over_the_core_limits_are_left_out_with_the_reason() {
    let long = "x".repeat(le_core::limits::MAX_NAME_BYTES + 1);
    let mut by_name = plain_map(&long);
    let mut by_unit = plain_map("U");
    by_unit.unit = long.clone();
    let mut by_symbol = plain_map("S");
    by_symbol.symbol = long.clone();
    let mut by_description = plain_map("D");
    by_description.description = "d".repeat(le_core::limits::MAX_TEXT_BYTES + 1);
    let mut by_folder = plain_map("F");
    by_folder.folder = "f".repeat(le_core::limits::MAX_PATH_TEXT_BYTES + 1);
    let mut by_axis = plain_map("A");
    by_axis.x_axis = Some(NewAxis {
        address: 0x10,
        storage: DataMode::U8,
        signed: false,
        factor: 1.0,
        offset: 0.0,
        name: long.clone(),
        unit: String::new(),
    });
    by_name.description = "ok".into();
    let out = RunOutput {
        maps: vec![by_name, by_unit, by_symbol, by_description, by_folder, by_axis, plain_map("fine")],
        ..RunOutput::default()
    };
    let (good, bad) = definitions(&out, "e1", 0x100);
    assert_eq!(good.len(), 1);
    assert_eq!(bad.len(), 6, "{bad:?}");
    assert!(bad.iter().all(|b| b.contains("more than") || b.contains("longer than")), "{bad:?}");
    assert!(bad[0].len() < 200, "a long name is cut in the message");
}

#[test]
fn an_axis_at_the_top_of_the_address_space_is_refused_without_overflowing() {
    for address in [u64::MAX, u64::MAX - 1, u64::MAX / 2, 1 << 63] {
        let mut m = plain_map("Edge");
        m.x_axis = Some(NewAxis {
            address,
            storage: DataMode::U32HiLo,
            signed: false,
            factor: 1.0,
            offset: 0.0,
            name: String::new(),
            unit: String::new(),
        });
        m.y_axis = Some(NewAxis {
            address,
            storage: DataMode::U8,
            signed: false,
            factor: 1.0,
            offset: 0.0,
            name: String::new(),
            unit: String::new(),
        });
        let (good, bad) = definitions(&RunOutput { maps: vec![m], ..RunOutput::default() }, "e1", 0x100);
        assert!(good.is_empty() && bad.len() == 1, "{address:X}: {bad:?}");
    }
    let mut m = plain_map("Edge");
    m.address = u64::MAX;
    let (good, bad) = definitions(&RunOutput { maps: vec![m], ..RunOutput::default() }, "e1", 0x100);
    assert!(good.is_empty() && bad.len() == 1, "{bad:?}");
}

#[test]
fn more_edits_than_the_cap_are_refused_with_a_clear_message() {
    let n = crate::host::MAX_EDITS_PER_RUN + 1;
    let image = Image::new(vec![0u8; 16]);
    let out = RunOutput { bytes: vec![(0, vec![1]); n], ..RunOutput::default() };
    let e = edit_proposal(&out, &image, &[], "x").unwrap_err();
    assert!(e.contains("more than 100000"), "{e}");
    let out = RunOutput { values: vec![(0, vec![]); n], ..RunOutput::default() };
    assert!(edit_proposal(&out, &image, &[], "x").unwrap_err().contains("more than 100000"));
}
