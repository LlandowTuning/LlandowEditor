use super::*;
use crate::services::extensions::tests::TempDir;
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;

fn rule(text: &str, folder: &str, note: &str) -> Rule {
    let mut d = FindDialog::default();
    d.set_text(text);
    d.rules.folder = folder.into();
    d.rules.note = note.into();
    let mut grid = HexGrid::new(le_core::Image::new(vec![0; 16]));
    grid.view.mode = DataMode::U8;
    Rule::capture(&d, &grid).unwrap()
}

/// A library as the release before folders and notes wrote it.
const EARLIER: &str = r#"{
  "Nibble": {
    "query": {
      "text": "A?", "kind": "Hex", "match_case": false, "tolerance_down": 0.0, "tolerance_up": 0.0,
      "monotonic": "Off", "aligned": false, "run_min": 0, "original": false
    },
    "replacement": "B?", "mode": "u8", "signed": false, "factor": 1.0, "offset": 0.0, "ignoreFactor": false,
    "unit": "", "selection": false, "range": ["0", "F0"], "code": "Everywhere", "elements": "All",
    "maps": "Inside", "shapes": { "value": true, "curve": true, "table": true }, "changes": "Changed", "onlyOpen": true
  }
}"#;

#[test]
fn masked_search_restores_mode_scope_and_replacement_without_writing() {
    let dir = TempDir::new("named-search");
    let path = dir.0.join("rules.json");
    let mut grid = HexGrid::new(le_core::Image::new(vec![0xaa, 0x10]));
    grid.view.mode = DataMode::U8;
    let mut d = FindDialog::default();
    d.set_text("A?");
    d.replace_text = "B?".into();
    d.map_where = MapWhere::Inside;
    d.only_open = true;
    d.changes = ChangeScope::Changed;
    d.element_scope = ElementScope::All;
    d.range_on = true;
    d.range_from = "0".into();
    d.range_to = "F0".into();
    let rule = Rule::capture(&d, &grid).unwrap();
    library::save(&path, "Nibble", rule.clone()).unwrap();
    assert!(library::save(&path, "Nibble", rule).is_err());
    let mut loaded = FindDialog::default();
    grid.view.mode = DataMode::U16HiLo;
    library::read(&path).unwrap()["Nibble"].load(&mut loaded, &mut grid).unwrap();
    assert_eq!(grid.view.mode, DataMode::U8);
    assert_eq!(loaded.text(), "A?");
    assert_eq!(loaded.replace_text, "B?");
    assert_eq!(loaded.map_where, MapWhere::Inside);
    assert_eq!(loaded.changes, ChangeScope::Changed);
    assert_eq!(loaded.element_scope, ElementScope::All);
    assert_eq!(loaded.range().unwrap(), Some(0..0xf1));
    assert!(loaded.only_open);
    assert_eq!(grid.image.data(), &[0xaa, 0x10]);
    assert_eq!(grid.changes.len(), 0);
}

#[test]
fn a_library_without_folders_and_notes_is_read_and_saved_with_them() {
    let dir = TempDir::new("earlier-searches");
    let path = dir.0.join("rules.json");
    std::fs::write(&path, EARLIER).unwrap();
    let earlier = library::read(&path).unwrap();
    assert_eq!(earlier["Nibble"].query.text, "A?");
    assert!(earlier["Nibble"].folder.is_empty() && earlier["Nibble"].note.is_empty());
    library::save(&path, "Plain", rule("01", "", "")).unwrap();
    let saved: serde_json::Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    for name in ["Nibble", "Plain"] {
        for field in ["across", "folder", "note"] {
            assert!(saved[name].get(field).is_some(), "{name}: {field}");
        }
    }
}

#[test]
fn an_exported_library_without_folders_and_notes_is_imported() {
    let dir = TempDir::new("earlier-export");
    let path = dir.0.join("rules.json");
    let file = format!(r#"{{ "format": "llandoweditor-saved-searches", "version": 1, "searches": {EARLIER} }}"#);
    let review = Review::of(file.as_bytes(), &Rules::default()).unwrap();
    let (rules, message) = review.apply(&path).unwrap();
    assert_eq!(rules["Nibble"].query.text, "A?");
    assert_eq!(message, "1 imported, 0 of them under a new name. 0 skipped.");
}

#[test]
fn an_unreadable_library_is_reported_and_never_written_over() {
    let dir = TempDir::new("broken-searches");
    let path = dir.0.join("rules.json");
    std::fs::write(&path, "{ \"A\": 1 }").unwrap();
    assert!(library::read(&path).is_err());
    assert!(library::save(&path, "New", rule("01", "", "")).is_err());
    assert!(library::describe(&path, "A", "x", "").is_err());
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "{ \"A\": 1 }");
}

#[test]
fn the_tree_follows_folders_and_the_filter_reads_every_text() {
    let rules = Rules::from([
        ("Limiter".to_owned(), rule("12 34", "Boost/Limits", "Stock value")),
        ("Pump".to_owned(), rule("56", "Boost", "")),
        ("Loose".to_owned(), rule("78", "", "")),
    ]);
    let all = library::tree(&rules, "");
    assert_eq!(all.searches[0].0, "Loose");
    assert_eq!(all.folders["Boost"].searches[0].0, "Pump");
    assert_eq!(all.folders["Boost"].folders["Limits"].searches[0].0, "Limiter");
    for filter in ["stock", "12 34", "LIMITER boost"] {
        let found = library::tree(&rules, filter);
        assert!(found.searches.is_empty() && found.folders["Boost"].searches.is_empty(), "{filter}");
        assert_eq!(found.folders["Boost"].folders["Limits"].searches.len(), 1, "{filter}");
    }
    assert!(library::tree(&rules, "nothing").folders.is_empty());
    assert_eq!(library::folders(&rules).into_iter().collect::<Vec<_>>(), ["Boost", "Boost/Limits"]);
    assert!(library::clean_folder(&"a/".repeat(9)).is_err());
}

#[test]
fn one_folder_exports_with_its_subfolders_and_imports_with_clashes_reviewed() {
    let dir = TempDir::new("search-exchange");
    let path = dir.0.join("rules.json");
    let source = Rules::from([
        ("A".to_owned(), rule("01", "Boost", "")),
        ("A (2)".to_owned(), rule("02", "Boost/Limits", "")),
        ("Same".to_owned(), rule("03", "Boost", "kept")),
        ("Other".to_owned(), rule("04", "Boosted", "")),
    ]);
    let file = library::export(&source, Some("Boost")).unwrap();
    library::save(&path, "A", rule("FF", "", "")).unwrap();
    let mine = library::save(&path, "Same", rule("03", "Boost", "kept")).unwrap();
    let mut review = Review::of(&file, &mine).unwrap();
    let clashes: Vec<_> = review.items.iter().map(|i| (i.name.as_str(), i.clash)).collect();
    assert_eq!(clashes, [("A", Clash::Taken), ("A (2)", Clash::New), ("Same", Clash::Same)]);

    let (skipped, _) = review.apply(&path).unwrap();
    assert_eq!(skipped.keys().collect::<Vec<_>>(), ["A", "A (2)", "Same"]);
    assert_eq!(skipped["A"].query.text, "FF", "the search already saved is never replaced");

    std::fs::remove_file(&path).unwrap();
    library::save(&path, "A", rule("FF", "", "")).unwrap();
    review.items[0].keep_both = true;
    let (both, message) = review.apply(&path).unwrap();
    assert_eq!(both.keys().collect::<Vec<_>>(), ["A", "A (2)", "A (3)", "Same"]);
    assert_eq!((both["A"].query.text.as_str(), both["A (3)"].query.text.as_str()), ("FF", "01"));
    assert_eq!(both["A (2)"].query.text, "02", "a name later in the file stays free");
    assert_eq!(message, "3 imported, 1 of them under a new name. 0 skipped.");
    assert!(library::read(&path).unwrap() == both);
    assert!(library::export(&source, Some("Nowhere")).is_err());
}

#[test]
fn hostile_import_files_are_refused_whole() {
    let none = Rules::default();
    let refused = |bytes: &[u8]| Review::of(bytes, &none).err().expect("refused");
    assert!(refused(b"\xff\x00").contains("not an exported"));
    assert!(refused(EARLIER.as_bytes()).contains("not an exported"));
    let good = String::from_utf8(library::export(&Rules::from([("A".into(), rule("01", "", ""))]), None).unwrap()).unwrap();
    assert!(Review::of(good.as_bytes(), &none).is_ok());
    assert!(refused(good.replace("\"version\": 1", "\"version\": 2").as_bytes()).contains("different version"));
    assert!(refused(good.replace("\"unit\"", "\"surprise\": 1, \"unit\"").as_bytes()).contains("cannot be read"));
    for (name, bad) in [
        ("n".repeat(257), rule("01", "", "")),
        ("line\nbreak".into(), rule("01", "", "")),
        ("deep".into(), rule("01", &"a/".repeat(5000), "")),
        ("note".into(), rule("01", "", &"x".repeat(5000))),
        ("long".into(), Rule { replacement: "0".repeat(70_000), ..rule("01", "", "") }),
        ("run".into(), Rule { query: Query { run_min: usize::MAX, ..Query::default() }, ..rule("01", "", "") }),
    ] {
        let file = library::export(&Rules::from([(name, bad)]), None).unwrap();
        assert!(refused(&file).contains("cannot be imported"));
    }
    let dir = TempDir::new("huge-search-file");
    let huge = dir.0.join("huge.json");
    std::fs::File::create(&huge).unwrap().set_len(le_core::limits::MAX_SMALL_FILE_BYTES + 1).unwrap();
    assert!(Review::open(&huge, &none).is_err());
}

#[test]
fn a_long_name_is_shortened_on_a_character_when_both_are_kept() {
    let dir = TempDir::new("long-search-name");
    let path = dir.0.join("rules.json");
    let name = "é".repeat(128);
    let mine = library::save(&path, &name, rule("FF", "", "")).unwrap();
    let file = library::export(&Rules::from([(name.clone(), rule("01", "", ""))]), None).unwrap();
    let mut review = Review::of(&file, &mine).unwrap();
    review.items[0].keep_both = true;
    let (rules, _) = review.apply(&path).unwrap();
    let new = rules.keys().find(|n| **n != name).unwrap();
    assert!(new.len() <= 256 && new.ends_with("é (2)"));
}

#[test]
fn the_find_window_loads_from_a_folder_and_imports_after_the_review() {
    let dir = TempDir::new("search-library-ui");
    let path = dir.0.join("rules.json");
    library::save(&path, "Limiter", Rule { replacement: "FF".into(), ..rule("12", "Boost", "Stock value") }).unwrap();
    library::save(&path, "Pump", rule("56", "", "")).unwrap();
    let file = dir.0.join("shared.json");
    let theirs = Rules::from([("Pump".to_owned(), rule("77", "Fuel", ""))]);
    std::fs::write(&file, library::export(&theirs, None).unwrap()).unwrap();

    let mut d = FindDialog::default();
    d.open();
    d.rules.path = Some(path.clone());
    let grid = HexGrid::new(le_core::Image::new(vec![0x12; 64]));
    let mut h = Harness::builder().with_size([1200., 1400.]).with_context_setup(crate::theme::apply).build_ui_state(
        |ui, (d, grid): &mut (FindDialog, HexGrid)| {
            d.show(ui.ctx(), grid, &[], &HashSet::new(), &[], None);
            grid.show(ui);
        },
        (d, grid),
    );
    h.run();
    h.run();
    h.get_by_label("Saved searches").click();
    h.run();
    h.run();
    h.get_by_label("Pump");
    assert!(h.query_by_label("Limiter").is_none(), "folders start closed");
    h.get_by_label("Boost").click();
    h.run();
    h.run();
    h.get_by_label("Limiter").click();
    h.run();
    let d = &h.state().0;
    assert_eq!((d.text(), d.replace_text.as_str()), ("12", "FF"));
    assert_eq!((d.rules.folder.as_str(), d.rules.note.as_str()), ("Boost", "Stock value"));

    h.state_mut().0.rules.note = "Checked".into();
    h.run();
    h.get_by_label("Update folder and note").click();
    h.run();
    assert_eq!(library::read(&path).unwrap()["Limiter"].note, "Checked");

    h.state_mut().0.rules.start_import(&file);
    h.run();
    h.run();
    h.get_by_label("Keep both").click();
    h.run();
    h.get_by_label("Import").click();
    h.run();
    let saved = library::read(&path).unwrap();
    assert_eq!((saved["Pump"].query.text.as_str(), saved["Pump (2)"].query.text.as_str()), ("56", "77"));
    assert!(h.state().0.rules.review.is_none());
}

#[test]
fn only_a_loaded_search_can_have_its_folder_and_note_updated() {
    let dir = TempDir::new("search-describe");
    let path = dir.0.join("rules.json");
    library::save(&path, "Limiter", rule("12", "Boost", "Stock value")).unwrap();
    let mut lib = Library { path: Some(path.clone()), ..Library::default() };
    lib.ready().unwrap();
    // The name typed over empty boxes: one click would have wiped the folder and note.
    lib.name = "Limiter".into();
    assert!(!lib.described());
    lib.loaded = Some("Limiter".into());
    (lib.folder, lib.note) = (" Boost/ ".into(), "  Stock value ".into());
    assert!(!lib.described(), "the same once tidied, as it would be saved");
    lib.note = "Checked".into();
    assert!(lib.described());
    lib.name = "Other".into();
    assert!(!lib.described(), "another name is not the loaded search");
    (lib.name, lib.folder) = ("Limiter".into(), "a/".repeat(40));
    assert!(lib.described(), "the button stays, to say why the folder cannot be saved");
}

#[test]
fn a_search_saved_by_another_window_appears_without_reopening() {
    let dir = TempDir::new("search-shared");
    let path = dir.0.join("rules.json");
    library::save(&path, "Mine", rule("12", "", "")).unwrap();
    let mut lib = Library { path: Some(path.clone()), ..Library::default() };
    lib.ready().unwrap();
    assert_eq!(lib.saved.as_ref().unwrap().len(), 1);
    // Another window's Find dialog writes to the same file.
    library::save(&path, "Theirs", rule("34 56", "Fuel", "from the other window")).unwrap();
    // The test may not depend on how long the save took on a busy machine.
    lib.looked = Some(Instant::now());
    lib.ready().unwrap();
    assert_eq!(lib.saved.as_ref().unwrap().len(), 1, "looked at about once a second, not every frame");
    lib.looked = None;
    lib.ready().unwrap();
    assert!(lib.saved.as_ref().unwrap().contains_key("Theirs"));
    // A file that can no longer be read keeps the list and says why.
    std::fs::write(&path, "{ \"A\": 1 }").unwrap();
    lib.looked = None;
    lib.ready().unwrap();
    assert_eq!(lib.saved.as_ref().unwrap().len(), 2);
    assert!(!lib.message.is_empty());
}

#[test]
fn a_search_in_chosen_maps_is_not_saved_and_a_loaded_search_drops_the_choice() {
    let mut grid = HexGrid::new(le_core::Image::new(vec![0; 16]));
    grid.view.mode = DataMode::U8;
    let mut d = FindDialog::default();
    d.set_text("01");
    d.map_where = MapWhere::Inside;
    d.only_chosen = true;
    let refused = Rule::capture(&d, &grid).err().unwrap();
    assert!(refused.starts_with("A search in chosen maps cannot be saved"), "{refused}");

    // The flag says nothing once another place is chosen.
    d.map_where = MapWhere::Anywhere;
    let anywhere = Rule::capture(&d, &grid).unwrap();
    d.map_where = MapWhere::Inside;
    anywhere.load(&mut d, &mut grid).unwrap();
    assert!(!d.only_chosen);
}
