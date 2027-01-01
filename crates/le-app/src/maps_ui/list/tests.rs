use super::*;
use le_core::DataMode;

#[test]
fn merging_personal_packs_never_relocates_by_id_or_automatically_replaces_a_definition() {
    let mut target = pack();
    target.maps[0].symbol = "A".into();
    let mut incoming = pack();
    incoming.maps.truncate(1);
    incoming.maps[0].symbol = "A".into();
    incoming.maps[0].address = 0x900;
    let plan = merge_plan(&target, &incoming);
    assert_eq!(plan[0].clash, Clash::Name);
    assert!(plan[0].target_id.is_none());
    incoming.maps[0].address = target.maps[0].address;
    incoming.maps[0].symbol.clear();
    let mut plan = merge_plan(&target, &incoming);
    assert_eq!(plan[0].choice, Choice::Skip);
    plan[0].choice = Choice::Replace;
    let merged = apply_merge(&target, &incoming, &plan);
    assert_eq!(merged.maps[0].map_id, target.maps[0].map_id);
    assert_eq!(merged.maps[0].symbol, "A");
}

#[test]
fn ambiguous_personal_pack_merges_offer_no_replacement() {
    let mut target = pack();
    target.maps[0].symbol = "A".into();
    let mut incoming = pack();
    incoming.maps.truncate(1);
    incoming.maps[0].symbol = "B".into();
    let review = |target: &Pack, incoming: &Pack| {
        for line in merge_plan(target, incoming) {
            assert_eq!(line.choice, Choice::Skip);
            assert!(matches!(line.clash, Clash::Review(_)));
            assert!(!choices(&line.clash).contains(&Choice::Replace));
            assert!(line.target_id.is_none());
        }
    };
    review(&target, &incoming);
    incoming.maps[0].symbol.clear();
    let mut extra = incoming.maps[0].clone();
    extra.map_id = maps::new_id();
    incoming.maps.push(extra.clone());
    review(&target, &incoming);
    incoming.maps.pop();
    target.maps.push(extra);
    review(&target, &incoming);
}

#[test]
fn source_maps_only_copy_out_and_get_independent_personal_ids() {
    let mut source = pack();
    source.origin = Origin::Scan;
    source.owner = Some("detector:pack".into());
    source.maps[0].potential = true;
    let map_id = &source.maps[0].map_id;
    let personal = Pack::new("My maps", Origin::User);
    assert!(copy_map(&source, map_id, &source, "").is_none());
    assert!(duplicate_map(&source, map_id).is_none());
    assert!(copy_to_next(&source, map_id).is_none());
    assert!(move_map(&source, map_id, &personal, "").is_empty());
    let (copy, new_id) = copy_map(&source, map_id, &personal, "").unwrap();
    assert_ne!(&new_id, map_id);
    assert!(!copy.is_source() && !copy.map(&new_id).unwrap().potential);
    assert!(source.map(map_id).unwrap().potential);
    assert!(copy_map(&copy, &new_id, &source, "").is_none());
    assert!(move_map(&copy, &new_id, &source, "").is_empty());
    let duplicated = duplicate_pack(&copy);
    assert!(!duplicated.is_source());
    assert_ne!(duplicated.pack_id, copy.pack_id);
    assert_ne!(duplicated.maps[0].map_id, new_id);
}

fn pack() -> Pack {
    let mut p = Pack::new("Mine", Origin::User);
    let mut a = MapDef::new("Ignition", "e", 0x100, 16, 12, DataMode::U8);
    a.folder = "Spark/Base".into();
    let mut b = MapDef::new("Fuel", "e", 0x300, 16, 12, DataMode::U8);
    b.folder = "".into();
    let c = MapDef::new("Limit", "e", 0x500, 8, 1, DataMode::U8);
    p.maps = vec![a, b, c];
    p.folders = vec!["Empty".into()];
    p
}

fn names(p: &Pack, rows: &[Row]) -> Vec<String> {
    rows.iter()
        .map(|r| match r {
            Row::Section { title, .. } => title.clone(),
            Row::Diagnostics { .. } => "DTC table".to_owned(),
            Row::Pack { .. } => format!("[{}]", p.name),
            Row::Folder { path, depth, .. } => format!("{}{}/", "  ".repeat(*depth), leaf(path)),
            Row::Map { mi, depth, .. } => format!("{}{}", "  ".repeat(*depth), p.maps[*mi].name),
            Row::Group { kind, count, .. } => format!("  {} ({count})", kind.label()),
        })
        .collect()
}

#[test]
fn by_item_type_groups_constants_flags_and_tables_by_address() {
    let mut p = Pack::new("X", le_core::maps::Origin::User);
    let mut flag = MapDef::new("VATS enable", "e", 0x14, 1, 1, le_core::DataMode::U8);
    flag.bits = Some(le_core::maps::BitField { offset: 3, width: 1 });
    let limit = MapDef::new("Spark limit", "e", 0x30, 1, 1, le_core::DataMode::U8);
    let low = MapDef::new("Low", "e", 0x10, 1, 1, le_core::DataMode::U8);
    let table = MapDef::new("Spark", "e", 0x100, 4, 4, le_core::DataMode::U8);
    p.maps = vec![flag, limit, table, low];
    let rows = rows_by_type(&[(&p, true)], &|_| true, &HashSet::new());
    assert_eq!(
        names(&p, &rows),
        ["[X]", "  Constants (2)", "    Low", "    Spark limit", "  Flags (1)", "    VATS enable", "  Tables (1)", "    Spark"]
    );
    let mut folded = HashSet::new();
    folded.insert(ItemKind::Flag.fold_key(&p.pack_id));
    let rows = rows_by_type(&[(&p, true)], &|(_, mi)| p.maps[mi].name != "Low", &folded);
    assert_eq!(names(&p, &rows), ["[X]", "  Constants (1)", "    Spark limit", "  Flags (1)", "  Tables (1)", "    Spark"]);
}

#[test]
fn the_tree_has_folders_before_maps_and_folds() {
    let p = pack();
    let all = |_| true;
    let rows = rows(&[(&p, true)], &all, false, &HashSet::new());
    assert_eq!(names(&p, &rows), ["[Mine]", "  Empty/", "  Spark/", "    Base/", "      Ignition", "  Fuel", "  Limit"]);
    let folded: HashSet<String> = [folder_key(&p.pack_id, "Spark")].into();
    let rows = super::rows(&[(&p, true)], &all, false, &folded);
    assert_eq!(names(&p, &rows), ["[Mine]", "  Empty/", "  Spark/", "  Fuel", "  Limit"]);
    // Filtering leaves out folders with nothing to show.
    let ign = |(_, mi): MapIndex| p.maps[mi].name == "Ignition";
    let rows = super::rows(&[(&p, true)], &ign, true, &HashSet::new());
    assert_eq!(names(&p, &rows), ["[Mine]", "  Spark/", "    Base/", "      Ignition"]);
    assert_eq!(rows[0], Row::Pack { pi: 0, enabled: true, count: 1 });
}

#[test]
fn folders_rename_delete_and_new() {
    let p = pack();
    let r = rename_folder(&p, "Spark", "Ignition maps").unwrap();
    assert_eq!(r.maps[0].folder, "Ignition maps/Base");
    assert!(rename_folder(&p, "Spark", "Empty").is_none(), "taken");
    assert!(rename_folder(&p, "Spark", "a/b").is_none());
    let d = delete_folder(&p, "Spark");
    assert_eq!(d.maps[0].folder, "", "its maps move up");
    assert!(!all_folders(&d).contains("Spark/Base"));
    let (n, path) = add_folder(&p, "Spark");
    assert_eq!(path, "Spark/New folder");
    let (_, again) = add_folder(&n, "Spark");
    assert_eq!(again, "Spark/New folder 2");
}

#[test]
fn maps_move_within_and_between_packs() {
    let p = pack();
    let id = p.maps[1].map_id.clone();
    let same = move_map(&p, &id, &p, "Empty");
    assert_eq!(same.len(), 1);
    assert_eq!(same[0].maps[1].folder, "Empty");
    let mut other = Pack::new("Other", Origin::User);
    other.maps.push(p.maps[1].clone()); // the same ID already there
    let both = move_map(&p, &id, &other, "");
    assert_eq!(both[0].maps.len(), 2);
    assert_eq!(both[1].maps.len(), 2);
    assert_ne!(both[1].maps[1].map_id, id, "a clashing ID is replaced");
    let (d, new_id) = duplicate_map(&p, &id).unwrap();
    assert_eq!(d.maps[2].name, "Fuel copy");
    assert_eq!(d.maps[2].map_id, new_id);
    let copy = duplicate_pack(&p);
    assert_ne!(copy.pack_id, p.pack_id);
    assert_eq!(copy.maps.len(), 3);
}

#[test]
fn merging_shows_clashes_and_follows_the_choices() {
    let target = pack(); // Ignition 0x100, Fuel 0x300, Limit 0x500
    let mut source = Pack::new("Theirs", Origin::User);
    let same = MapDef::new("Ign base", "e", 0x100, 16, 12, DataMode::U8);
    let name = MapDef::new("fuel", "e", 0x900, 4, 4, DataMode::U8);
    let over = MapDef::new("Part", "e", 0x310, 8, 1, DataMode::U8);
    let mut free = MapDef::new("Boost", "e", 0xA00, 8, 8, DataMode::U8);
    free.map_id = target.maps[2].map_id.clone(); // an ID clash only
    source.maps = vec![same, name, over, free];
    source.folders = vec!["Boost".into()];
    let mut plan = merge_plan(&target, &source);
    let clashes: Vec<Clash> = plan.iter().map(|i| i.clash.clone()).collect();
    assert_eq!(clashes, [Clash::Same("Ignition".into()), Clash::Name, Clash::Overlap("Fuel".into()), Clash::None]);
    let merged = apply_merge(&target, &source, &plan);
    let names: Vec<&str> = merged.maps.iter().map(|m| m.name.as_str()).collect();
    assert_eq!(
        names,
        ["Ignition", "Fuel", "Limit", "fuel (Theirs)", "Part", "Boost"],
        "defaults: skip the same map, rename the name clash"
    );
    assert!(merged.validate().is_ok(), "the clashing ID was replaced");
    assert!(merged.folders.contains(&"Boost".to_string()));
    // Replace takes the incoming map in the target's place and ID.
    plan[0].choice = Choice::Replace;
    let merged = apply_merge(&target, &source, &plan);
    assert_eq!(merged.maps[0].name, "Ign base");
    assert_eq!(merged.maps[0].map_id, target.maps[0].map_id);
}

#[test]
fn a_copy_gets_a_new_id_and_leaves_the_original() {
    let p = pack();
    let other = Pack::new("Other", Origin::User);
    let id = p.maps[0].map_id.clone();
    let (o, new) = copy_map(&p, &id, &other, "Spark").unwrap();
    assert_eq!((o.maps.len(), o.maps[0].name.as_str(), o.maps[0].folder.as_str()), (1, "Ignition", "Spark"));
    assert_ne!(new, id);
    let (same, _) = copy_map(&p, &id, &p, "").unwrap();
    assert_eq!(same.maps.len(), 4);
    assert_eq!(same.maps[3].name, "Ignition copy");
}

/// A pack whose first map names the value table "gear".
fn pack_with_table() -> Pack {
    let mut p = pack();
    p.value_tables.push(maps::ValueTable {
        entries: vec![maps::ValueEntry::new(0, Some(5), "Gear {value}")],
        ..maps::ValueTable::new("gear", "Gear")
    });
    p.value_tables.push(maps::ValueTable::new("unused", ""));
    p.maps[0].value_table = Some("gear".into());
    p
}

/// A pack whose first map names two symbols (one with a value table) as inputs, with an unused symbol and a fault table beside.
fn pack_with_symbols() -> Pack {
    use le_core::faults::{FaultColumn, FaultRole, FaultTable};
    use le_core::symbols::{Inputs, Symbol};
    let mut p = pack_with_table();
    let mut sel = Symbol::file("sel", "Selector", "e", 0x700, DataMode::U8);
    sel.value_table = Some("gear".into());
    p.symbols =
        vec![Symbol::ram("nmot", "Speed", 0xD000_0000, DataMode::U16HiLo), sel, Symbol::ram("spare", "Spare", 0xD000_0100, DataMode::U8)];
    p.maps[0].inputs = Inputs { x: Some("nmot".into()), y: Some("sel".into()), output: None };
    p.fault_tables =
        vec![FaultTable::new("f", "Faults", "e", 2, vec![FaultColumn::new("Code", FaultRole::Code, 0x800, DataMode::U16HiLo)])];
    p
}

#[test]
fn a_map_moved_or_copied_to_another_pack_takes_the_symbols_it_names_along() {
    let p = pack_with_symbols();
    let id = p.maps[0].map_id.clone();
    let other = Pack::new("Other", Origin::User);
    // Copy: the two symbols it names, and the value table of one of them; not the unused symbol or the fault table.
    let (o, new) = copy_map(&p, &id, &other, "").unwrap();
    assert_eq!(o.symbols.iter().map(|s| s.id.as_str()).collect::<Vec<_>>(), ["nmot", "sel"]);
    assert_eq!(o.value_tables.iter().map(|t| t.id.as_str()).collect::<Vec<_>>(), ["gear"]);
    assert_eq!(o.map(&new).unwrap().inputs, p.maps[0].inputs);
    assert!(o.fault_tables.is_empty());
    o.validate().unwrap();
    // The same pack: nothing is added.
    let (same, copy) = copy_map(&p, &id, &p, "").unwrap();
    assert_eq!(same.symbols, p.symbols);
    assert_eq!(same.map(&copy).unwrap().inputs, p.maps[0].inputs);
    // Move: the new pack has them, the old one keeps all of its own.
    let moved = move_map(&p, &id, &other, "");
    assert_eq!(moved[1].symbols.len(), 2);
    assert_eq!(moved[0].symbols, p.symbols);
    moved[0].validate().unwrap();
    moved[1].validate().unwrap();
    // A symbol of the same ID but other content there: the incoming one is added under a new ID and the map follows it.
    let mut clash = Pack::new("Clash", Origin::User);
    clash.symbols.push(le_core::symbols::Symbol::ram("nmot", "Something else", 0xD000_0200, DataMode::U8));
    let (c, new) = copy_map(&p, &id, &clash, "").unwrap();
    assert_eq!(c.symbols.len(), 3);
    assert_eq!(c.symbol("nmot").unwrap().name, "Something else");
    let moved_x = c.map(&new).unwrap().inputs.x.clone().unwrap();
    assert_ne!(moved_x, "nmot");
    assert_eq!(c.symbol(&moved_x).unwrap().name, "Speed");
    c.validate().unwrap();
}

#[test]
fn a_merge_brings_the_symbols_its_maps_name_and_adds_only_the_new_unreferenced_ones() {
    let source = pack_with_symbols();
    let mut target = Pack::new("Target", Origin::User);
    target.fault_tables = vec![le_core::faults::FaultTable { name: "Mine".into(), ..source.fault_tables[0].clone() }];
    let plan = merge_plan(&target, &source);
    let merged = apply_merge(&target, &source, &plan);
    // The maps' symbols, the unreferenced one that is new, no second copy of the fault table the target has.
    let mut ids: Vec<&str> = merged.symbols.iter().map(|s| s.id.as_str()).collect();
    ids.sort_unstable();
    assert_eq!(ids, ["nmot", "sel", "spare"]);
    assert_eq!((merged.fault_tables.len(), merged.fault_tables[0].name.as_str()), (1, "Mine"));
    merged.validate().unwrap();
    let e = extras(&target, &source);
    assert_eq!(e, Extras { symbols: 1, fault_tables: 0, fault_tables_kept: 1 });
    assert!(e.text().unwrap().contains("1 symbol no map uses") && e.text().unwrap().contains("left as it is"), "{:?}", e.text());
    // A map left out by the choices brings no symbols of its own.
    let skipping: Vec<Incoming> = plan
        .iter()
        .cloned()
        .map(|mut i| {
            i.choice = Choice::Skip;
            i
        })
        .collect();
    let merged = apply_merge(&target, &source, &skipping);
    assert_eq!(merged.symbols.iter().map(|s| s.id.as_str()).collect::<Vec<_>>(), ["spare"]);
    // A fault table the target lacks comes.
    let empty = Pack::new("Empty", Origin::User);
    assert_eq!(extras(&empty, &source), Extras { symbols: 1, fault_tables: 1, fault_tables_kept: 0 });
    assert_eq!(apply_merge(&empty, &source, &skipping).fault_tables.len(), 1);
}

#[test]
fn a_map_moved_or_copied_to_another_pack_takes_its_value_table_along() {
    let p = pack_with_table();
    let id = p.maps[0].map_id.clone();
    // Another pack without it: it gets exactly that table, not the unused one.
    let other = Pack::new("Other", Origin::User);
    let (o, new) = copy_map(&p, &id, &other, "").unwrap();
    assert_eq!(o.value_tables.iter().map(|t| t.id.as_str()).collect::<Vec<_>>(), ["gear"]);
    assert_eq!(o.map(&new).unwrap().value_table.as_deref(), Some("gear"));
    assert!(o.validate().is_ok());
    // Copied into the same pack nothing changes about the tables.
    let (same, copy) = copy_map(&p, &id, &p, "").unwrap();
    assert_eq!(same.value_tables, p.value_tables);
    assert_eq!(same.map(&copy).unwrap().value_table.as_deref(), Some("gear"));
    // Moving: the new pack has it, the old one keeps all of its own.
    let moved = move_map(&p, &id, &other, "Sub");
    assert_eq!((moved[0].maps.len(), moved[0].value_tables.len()), (2, 2));
    assert!(moved[1].validate().is_ok() && moved[1].map(&id).unwrap().value_table.as_deref() == Some("gear"));
    // A pack that has another table under the same ID: the copy gets a new ID and its own table.
    let mut clash = Pack::new("Clash", Origin::User);
    clash
        .value_tables
        .push(maps::ValueTable { entries: vec![maps::ValueEntry::new(0, None, "Mine")], ..maps::ValueTable::new("gear", "Their gear") });
    let (c, new) = copy_map(&p, &id, &clash, "").unwrap();
    assert_eq!(c.value_tables.len(), 2);
    let used = c.map(&new).unwrap().value_table.clone().unwrap();
    assert_ne!(used, "gear");
    assert_eq!(c.table(&used).unwrap().entries, p.value_tables[0].entries);
    assert_eq!(c.table("gear").unwrap().entries[0].text, "Mine");
    assert!(c.validate().is_ok());
    // A pack that already has the same table shares it.
    let (again, _) = copy_map(&p, &id, &o, "").unwrap();
    assert_eq!(again.value_tables.len(), 1);
    // Duplicating a pack keeps every table and every reference.
    let dup = duplicate_pack(&p);
    assert_eq!(dup.value_tables, p.value_tables);
    assert!(dup.validate().is_ok());
}

#[test]
fn a_merge_brings_the_tables_the_merged_maps_need_and_a_skipped_map_brings_none() {
    let source = pack_with_table();
    let mut target = Pack::new("Target", Origin::User);
    target.maps.push(MapDef::new("Other", "e", 0x900, 4, 1, DataMode::U8));
    let plan = merge_plan(&target, &source);
    let merged = apply_merge(&target, &source, &plan);
    assert_eq!(merged.maps.len(), 4);
    assert_eq!(
        merged.value_tables.iter().map(|t| t.id.as_str()).collect::<Vec<_>>(),
        ["gear"],
        "the table the Ignition map needs, not the unused one"
    );
    assert!(merged.validate().is_ok());
    // Skipping the map that needs it leaves the table behind.
    let mut skipping = plan.clone();
    for inc in &mut skipping {
        if inc.map.value_table.is_some() {
            inc.choice = Choice::Skip;
        }
    }
    let merged = apply_merge(&target, &source, &skipping);
    assert!(merged.value_tables.is_empty() && merged.validate().is_ok());
    // Explicit replacement keeps the existing table when the source's is equal.
    let target = merged_with(&source);
    let mut update = merge_plan(&target, &source);
    for line in &mut update {
        assert!(matches!(line.clash, Clash::Same(_)));
        line.choice = Choice::Replace;
    }
    let again = apply_merge(&target, &source, &update);
    assert_eq!(again.value_tables.len(), 1, "the equal table is shared, not added again");
    assert!(again.validate().is_ok());
}

/// The rows of the first algorithm and of the indexed one agree: for
/// several small packs, with and without a filter and folded folders.
#[test]
fn the_indexed_rows_equal_the_scanning_rows() {
    let mut shapes: Vec<Pack> = vec![pack(), Pack::new("Empty", Origin::User)];
    let mut odd = pack();
    for (i, folder) in ["/Spark/", "Spark//Base", "Spark/Base/Deep/Er", "Empty", "Other/Spark", "Spark", "x/y/z", "x/y"].iter().enumerate()
    {
        let mut m = MapDef::new(&format!("M{i}"), "e", 0x1000 + 0x40 * i as u64, 4, 2, DataMode::U8);
        m.folder = (*folder).into();
        odd.maps.push(m);
    }
    odd.folders = vec!["Empty".into(), "Z/A".into(), "Spark/Base".into(), "/lead/".into(), "Spark//".into()];
    shapes.push(odd);
    shapes.push(many_folders(60, 5));
    let packs: Vec<(&Pack, bool)> = shapes.iter().enumerate().map(|(i, p)| (p, i % 2 == 0)).collect();
    let keeps: [&dyn Fn(MapIndex) -> bool; 3] = [&|_| true, &|(pi, mi)| packs[pi].0.maps[mi].name.len().is_multiple_of(2), &|_| false];
    let mut folds = vec![HashSet::new()];
    for p in &shapes {
        let all = all_folders(p);
        let mut some: HashSet<String> = all.iter().step_by(3).map(|f| folder_key(&p.pack_id, f)).collect();
        some.insert(p.pack_id.clone());
        folds.push(some);
        folds.push(all.iter().map(|f| folder_key(&p.pack_id, f)).collect());
    }
    for keep in keeps {
        for filtering in [false, true] {
            for folded in &folds {
                assert_eq!(rows(&packs, keep, filtering, folded), rows_by_scanning(&packs, keep, filtering, folded));
            }
        }
    }
}

/// A pack of `n` folders in a tree `fan` wide, a map in every second one.
fn many_folders(n: usize, fan: usize) -> Pack {
    let mut p = Pack::new("Many", Origin::User);
    let mut paths: Vec<String> = Vec::new();
    for i in 0..n {
        let path = if i < fan { format!("f{i}") } else { format!("{}/f{i}", paths[(i - fan) / fan]) };
        paths.push(path);
    }
    for (i, path) in paths.iter().enumerate() {
        if i % 2 == 0 {
            let mut m = MapDef::new(&format!("M{i}"), "e", 0x100 + i as u64, 1, 1, DataMode::U8);
            m.folder = path.clone();
            p.maps.push(m);
        }
    }
    p.folders = paths;
    p
}

/// A pack with the most folders the format allows is laid out at once, not
/// in time that grows with the square of the folders.
#[test]
fn a_pack_with_a_hundred_thousand_folders_is_laid_out_quickly() {
    let p = many_folders(100_000, 10);
    let start = std::time::Instant::now();
    let rows = rows(&[(&p, true)], &|_| true, false, &HashSet::new());
    assert_eq!(rows.len(), 1 + 100_000 + 50_000);
    assert!(start.elapsed() < std::time::Duration::from_secs(20), "took {:?}", start.elapsed());
}

/// The source pack as a target would hold it after an earlier merge.
fn merged_with(source: &Pack) -> Pack {
    let mut t = Pack::new("Target", Origin::User);
    let plan = merge_plan(&t, source);
    t = apply_merge(&t, source, &plan);
    t
}
