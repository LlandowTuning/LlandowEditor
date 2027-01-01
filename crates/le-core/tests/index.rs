//! Acceptance (SPEC3 UX-10…12): the index lists every project under a
//! root, a changed project updates without re-reading the others, a deleted
//! index rebuilds, and listing plus type-ahead filtering stays well under a
//! second at 10,000 projects.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::Instant;

use le_core::index::{self, Column, Index, Tab, keys};
use le_core::project::{Project, SCHEMA_VERSION, Summary};

struct Temp(PathBuf);

impl Temp {
    fn new() -> Self {
        use std::time::{SystemTime, UNIX_EPOCH};
        // Tests run on several threads at once: the clock alone can repeat.
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let n = format!(
            "{}-{}",
            SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos(),
            NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        );
        let dir = std::env::temp_dir().join(format!("lt-index-test-{}-{n}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        Temp(dir)
    }
}

impl Drop for Temp {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

const MAKES: [&str; 6] = ["Volkswagen", "Audi", "BMW", "Ford", "Volvo", "Renault"];

/// A project folder holding only a summary: all the index ever reads.
fn fake_project(root: &Path, rel: &str, i: usize, modified_at: &str) {
    let dir = rel.split('/').fold(root.to_path_buf(), |p, s| p.join(s));
    fs::create_dir_all(&dir).unwrap();
    let mut properties = std::collections::BTreeMap::new();
    properties.insert(keys::MAKE.to_string(), MAKES[i % MAKES.len()].to_string());
    properties.insert(keys::LICENCE_PLATE.to_string(), format!("AB{:02} {:03}", i % 100, i % 1000));
    properties.insert(keys::OUTPUT_PS.to_string(), format!("{}", 90 + (i * 37) % 300));
    properties.insert(keys::ENGINE_CODE.to_string(), format!("C{:03X}", i % 4096));
    let summary = Summary {
        schema_version: SCHEMA_VERSION,
        project_id: format!("p{i}"),
        name: format!("Project {i}"),
        created_at: "2026-01-01T00:00:00Z".into(),
        modified_at: modified_at.into(),
        properties,
        elements: vec![],
        version_count: 1,
        original_version_id: "v".into(),
        versions: vec![],
    };
    fs::write(dir.join("summary.json"), serde_json::to_vec(&summary).unwrap()).unwrap();
}

#[test]
fn finds_projects_but_not_inside_them_or_in_hidden_folders() {
    let t = Temp::new();
    fake_project(&t.0, "A.ltproj", 0, "2026-12-01T00:00:00Z");
    fake_project(&t.0, "customers/smith/B.ltproj", 1, "2026-12-01T00:00:00Z");
    fake_project(&t.0, "A.ltproj/elements/C.ltproj", 2, "2026-12-01T00:00:00Z"); // inside a project
    fake_project(&t.0, ".trash/D.ltproj", 3, "2026-12-01T00:00:00Z"); // hidden
    fake_project(&t.0, "1/2/3/4/5/6/7/Deep.ltproj", 4, "2026-12-01T00:00:00Z"); // too deep
    fs::write(t.0.join("not-a-folder.ltproj"), b"").unwrap();
    assert_eq!(index::find_projects(&t.0), vec!["A.ltproj", "customers/smith/B.ltproj"]);
}

#[test]
fn refresh_reads_only_what_changed_and_heals() {
    let t = Temp::new();
    let root = &t.0;
    // Real projects, made the way the editor makes them.
    let mut golf = Project::create(&root.join("Golf.ltproj"), "Golf", vec![1; 64]).unwrap();
    drop(Project::create(&root.join("work/Passat.ltproj"), "Passat", vec![2; 64]).unwrap());
    let mut index = Index::empty(root);
    let stats = index.refresh(root);
    assert_eq!((stats.projects, stats.read, stats.removed), (2, 2, 0));
    assert_eq!(index.entries[0].name(), "Golf");
    assert_eq!(index.entries[0].summary.as_ref().unwrap().versions.len(), 1, "the version tree is in the summary");

    let stats = index.refresh(root);
    assert_eq!(stats.read, 0, "nothing changed, nothing read");

    // Change one project: only its summary is read again.
    std::thread::sleep(std::time::Duration::from_millis(20));
    golf.set_property(keys::LICENCE_PLATE, "CU12 ABC").unwrap();
    let stats = index.refresh(root);
    assert_eq!(stats.read, 1);
    assert_eq!(index.entries[0].property(keys::LICENCE_PLATE), "CU12 ABC");

    // ... or without any refresh, when the app knows which project it changed.
    golf.set_property(keys::MAKE, "Volkswagen").unwrap();
    assert!(index.update_one(root, golf.root()));
    assert_eq!(index.entries[0].property(keys::MAKE), "Volkswagen");
    assert!(!index.update_one(root, Path::new("C:/elsewhere/X.ltproj")));
    drop(golf);

    // A broken summary is listed with its problem, and heals once fixed.
    let summary = root.join("work/Passat.ltproj/summary.json");
    let good = fs::read(&summary).unwrap();
    fs::write(&summary, b"{ broken").unwrap();
    index.refresh(root);
    assert_eq!(index.entries[1].problem.as_deref(), Some("summary.json is unreadable"));
    assert_eq!(index::view(&index.entries, Tab::Problems, "", Column::Name, false, 0), vec![1]);
    fs::write(&summary, &good).unwrap();
    index.refresh(root);
    assert!(index.entries[1].problem.is_none());

    // A removed project leaves the index.
    fs::remove_dir_all(root.join("work")).unwrap();
    let stats = index.refresh(root);
    assert_eq!((stats.projects, stats.removed), (1, 1));
}

#[test]
fn a_deleted_or_foreign_index_rebuilds() {
    let t = Temp::new();
    let root = t.0.join("projects");
    for i in 0..5 {
        fake_project(&root, &format!("P{i}.ltproj"), i, "2026-12-01T00:00:00Z");
    }
    let file = t.0.join("cache/index.json");
    let mut index = Index::empty(&root);
    index.refresh(&root);
    index.save(&file).unwrap();

    let loaded = Index::load(&file, &root).unwrap();
    assert_eq!(loaded.entries.len(), 5);
    assert!(loaded.entries[0].haystack.contains("volkswagen"), "search text is rebuilt on load");
    assert!(Index::load(&file, &t.0.join("other")).is_none(), "an index for another root is not used");

    fs::write(&file, b"garbage").unwrap();
    assert!(Index::load(&file, &root).is_none());
    fs::remove_file(&file).unwrap();
    assert!(Index::load(&file, &root).is_none());
    let mut rebuilt = Index::empty(&root);
    rebuilt.refresh(&root);
    assert_eq!(rebuilt.entries, index.entries, "rebuilding from the summaries gives the same index");
}

#[test]
fn search_tabs_and_sorting() {
    let t = Temp::new();
    fake_project(&t.0, "a.ltproj", 0, "2026-12-09T08:00:00Z"); // VW, 90 PS
    fake_project(&t.0, "b.ltproj", 1, "2026-12-05T08:00:00Z"); // Audi, 127 PS
    fake_project(&t.0, "c.ltproj", 2, "2026-11-01T08:00:00Z"); // BMW, 164 PS
    fake_project(&t.0, "d.ltproj", 9, "2025-06-01T08:00:00Z"); // Ford, 423 -> 90 + 333 % 300 = 123 PS
    let mut index = Index::empty(&t.0);
    index.refresh(&t.0);
    let e = &index.entries;
    let now = 1_796_821_445; // 2026-12-09T13:04:05Z
    let names = |rows: Vec<usize>| rows.into_iter().map(|i| e[i].name().to_string()).collect::<Vec<_>>();

    assert_eq!(names(index::view(e, Tab::All, "audi", Column::Name, false, now)), ["Project 1"]);
    assert_eq!(names(index::view(e, Tab::All, "AB01 project", Column::Name, false, now)), ["Project 1"], "every word must match");
    assert_eq!(index::view(e, Tab::All, "audi bmw", Column::Name, false, now).len(), 0);
    assert_eq!(names(index::view(e, Tab::Today, "", Column::Name, false, now)), ["Project 0"]);
    assert_eq!(names(index::view(e, Tab::Week, "", Column::Name, false, now)), ["Project 0", "Project 1"]);
    assert_eq!(index::view(e, Tab::Month, "", Column::Name, false, now).len(), 2);

    // Output sorts by number, not text ("90" before "123").
    assert_eq!(names(index::view(e, Tab::All, "", Column::Output, false, now)), ["Project 0", "Project 9", "Project 1", "Project 2"]);
    assert_eq!(names(index::view(e, Tab::All, "", Column::Output, true, now)), ["Project 2", "Project 1", "Project 9", "Project 0"]);
    assert_eq!(Column::Output.text(&e[0]), "90 PS");
    assert_eq!(Column::Modified.text(&e[0]), "2026-12-09 08:00:00");
    // Empty cells sort last both ways.
    assert_eq!(names(index::view(e, Tab::All, "", Column::Torque, false, now)).len(), 4);
}

#[test]
fn version_tree_is_parent_first() {
    use le_core::project::SummaryVersion;
    let v = |id: &str, parent: Option<&str>, at: &str| SummaryVersion {
        version_id: id.into(),
        parent_id: parent.map(Into::into),
        name: id.into(),
        notes: String::new(),
        created_at: at.into(),
    };
    let mut s: Summary = serde_json::from_str(
        r#"{"schemaVersion":1,"projectId":"p","name":"n","createdAt":"","modifiedAt":"","properties":{},"elements":[],"versionCount":4,"originalVersionId":"o"}"#,
    )
    .unwrap();
    assert!(s.versions.is_empty(), "summaries written before versions were added still read");
    s.versions = vec![v("stage2", Some("stage1"), "3"), v("o", None, "1"), v("stage1", Some("o"), "2"), v("eco", Some("o"), "4")];
    let tree: Vec<(usize, &str)> = index::version_tree(&s).into_iter().map(|(d, v)| (d, v.name.as_str())).collect();
    assert_eq!(tree, [(0, "o"), (1, "stage1"), (2, "stage2"), (1, "eco")]);
}

/// 10,000 projects: the acceptance figure (UX-11). Ignored by default
/// because making 10,000 folders takes a while; run with
/// `cargo test --release -p le-core --test index -- --ignored --nocapture`.
#[test]
#[ignore]
fn ten_thousand_projects() {
    let t = Temp::new();
    let root = t.0.join("projects");
    let made = Instant::now();
    for i in 0..10_000 {
        fake_project(
            &root,
            &format!("customer{:03}/P{i:05}.ltproj", i % 400),
            i,
            &format!("2026-{:02}-{:02}T10:00:00Z", 1 + i % 12, 1 + i % 28),
        );
    }
    println!("made 10,000 project folders in {:.1} s", made.elapsed().as_secs_f64());
    let file = t.0.join("index.json");

    let start = Instant::now();
    let mut index = Index::empty(&root);
    let stats = index.refresh(&root);
    let build = start.elapsed();
    index.save(&file).unwrap();
    assert_eq!(stats.projects, 10_000);

    let start = Instant::now();
    let loaded = Index::load(&file, &root).unwrap();
    let load = start.elapsed();

    let start = Instant::now();
    let mut index = loaded;
    let stats = index.refresh(&root);
    let incremental = start.elapsed();
    assert_eq!(stats.read, 0);

    let now = 1_796_821_445;
    let start = Instant::now();
    let all = index::view(&index.entries, Tab::All, "", Column::Modified, true, now);
    let list = start.elapsed();
    // Type-ahead: one view per keystroke.
    let start = Instant::now();
    let mut last = 0;
    for q in ["v", "vo", "vol", "volk", "volks", "volks ab1", "volks ab12"] {
        last = index::view(&index.entries, Tab::All, q, Column::Name, false, now).len();
    }
    let typing = start.elapsed() / 7;
    println!(
        "full build {:.0} ms · load saved index {:.0} ms · incremental refresh {:.0} ms · list all {:.1} ms · per keystroke {:.1} ms ({last} hits)",
        build.as_secs_f64() * 1e3,
        load.as_secs_f64() * 1e3,
        incremental.as_secs_f64() * 1e3,
        list.as_secs_f64() * 1e3,
        typing.as_secs_f64() * 1e3
    );
    assert_eq!(all.len(), 10_000);
    assert!(load + list < std::time::Duration::from_secs(1), "open and list under 1 s");
    assert!(typing < std::time::Duration::from_millis(100), "filtering keeps up with typing");
}

#[test]
fn every_property_has_a_column_with_text_and_sorting() {
    use le_core::project::SummaryElement;
    let t = Temp::new();
    fake_project(&t.0, "a.ltproj", 0, "2026-12-09T08:00:00Z");
    fake_project(&t.0, "b.ltproj", 1, "2026-12-05T08:00:00Z");
    // Give b more: elements, versions, import facts and other properties.
    let path = t.0.join("b.ltproj").join("summary.json");
    let mut s: Summary = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    s.elements = vec![
        SummaryElement { element_id: "e1".into(), name: "Flash".into(), length: 0x20_0000 },
        SummaryElement { element_id: "e2".into(), name: "EEPROM".into(), length: 0x1000 },
    ];
    s.version_count = 3;
    s.created_at = "2026-02-01T09:30:00Z".into();
    s.properties.insert(keys::IMPORT_SOURCE.into(), "C:\\reads\\b-ori.bin".into());
    s.properties.insert(keys::IMPORTED_BY.into(), "alice".into());
    s.properties.insert(keys::TRANSMISSION.into(), "DSG".into());
    s.properties.insert(keys::NOTES.into(), "first line\nsecond".into());
    s.properties.insert(keys::DISPLACEMENT.into(), "1984".into());
    fs::write(&path, serde_json::to_vec(&s).unwrap()).unwrap();
    let mut index = Index::empty(&t.0);
    index.refresh(&t.0);
    let e = &index.entries;
    let (a, b) = (&e[0], &e[1]);

    // Every form field can be a column, and every column has a group.
    for (key, _) in keys::all() {
        let shown = Column::ALL.iter().any(|c| {
            let mut probe = b.clone();
            if let Some(s) = &mut probe.summary {
                s.properties.insert(key.to_string(), "PROBE-VALUE".into());
            }
            c.text(&probe).contains("PROBE-VALUE")
        });
        assert!(shown, "no column shows {key}");
    }
    for c in Column::ALL {
        assert!(index::COLUMN_GROUPS.contains(&c.group()), "{c:?}");
        assert!(!c.label().is_empty());
    }

    assert_eq!(Column::FlashSize.text(b), "2101248");
    assert_eq!(Column::FlashSize.display(b, false), "0x201000");
    assert_eq!(Column::FlashSize.display(b, true), "2101248");
    assert_eq!(Column::FlashSize.display_value("4096", false), "0x1000");
    assert_eq!(Column::Make.display_value("4096", false), "4096", "only sizes turn hex");
    assert_eq!(Column::FlashSize.text(a), "", "no elements, no size");
    assert_eq!(Column::Elements.text(b), "2");
    assert_eq!(Column::Versions.text(b), "3");
    assert_eq!(Column::Created.text(b), "2026-02-01 09:30:00");
    assert_eq!(Column::ImportedFrom.text(b), "b-ori.bin");
    assert_eq!(Column::ImportedBy.text(b), "alice");
    assert_eq!(Column::Transmission.text(b), "DSG");
    assert_eq!(Column::Notes.text(b), "first line second");
    assert_eq!(Column::Folder.text(b), "b.ltproj");

    let now = 1_796_821_445;
    let names = |rows: Vec<usize>| rows.into_iter().map(|i| e[i].name().to_string()).collect::<Vec<_>>();
    // Sizes sort by number with empty cells last both ways; Created by date.
    assert_eq!(names(index::view(e, Tab::All, "", Column::FlashSize, false, now)), ["Project 1", "Project 0"]);
    assert_eq!(names(index::view(e, Tab::All, "", Column::FlashSize, true, now)), ["Project 1", "Project 0"]);
    assert_eq!(names(index::view(e, Tab::All, "", Column::Created, false, now)), ["Project 0", "Project 1"]);
    assert_eq!(names(index::view(e, Tab::All, "", Column::Created, true, now)), ["Project 1", "Project 0"]);
    assert_eq!(names(index::view(e, Tab::All, "", Column::Displacement, false, now)), ["Project 1", "Project 0"]);
    assert_eq!(names(index::view(e, Tab::All, "", Column::Versions, true, now)), ["Project 1", "Project 0"]);
}

#[test]
fn column_filters_combine_with_tabs_and_search() {
    use le_core::index::ColumnFilter;
    let t = Temp::new();
    for i in 0..12 {
        fake_project(&t.0, &format!("p{i:02}.ltproj"), i, if i < 6 { "2026-12-09T08:00:00Z" } else { "2025-01-01T08:00:00Z" });
    }
    let mut index = Index::empty(&t.0);
    index.refresh(&t.0);
    let e = &index.entries;
    let now = 1_796_821_445;
    let names = |rows: Vec<usize>| rows.into_iter().map(|i| e[i].name().to_string()).collect::<Vec<_>>();

    // Ticked values: any of them.
    let mut make = ColumnFilter::new(Column::Make);
    make.values.insert("Audi".into());
    make.values.insert("BMW".into());
    assert_eq!(
        names(index::view_filtered(e, Tab::All, "", &[make.clone()], Column::Name, false, now)),
        ["Project 1", "Project 2", "Project 7", "Project 8"]
    );
    // Contains, ignoring case, together with another column's filter.
    let mut plate = ColumnFilter::new(Column::LicencePlate);
    plate.contains = "ab0".into();
    assert_eq!(
        names(index::view_filtered(e, Tab::All, "", &[make.clone(), plate.clone()], Column::Name, false, now)),
        ["Project 1", "Project 2", "Project 7", "Project 8"]
    );
    plate.contains = "AB07".into();
    assert_eq!(names(index::view_filtered(e, Tab::All, "", &[make.clone(), plate], Column::Name, false, now)), ["Project 7"]);
    // With a tab and the search box.
    assert_eq!(names(index::view_filtered(e, Tab::Today, "", &[make.clone()], Column::Name, false, now)), ["Project 1", "Project 2"]);
    assert_eq!(names(index::view_filtered(e, Tab::All, "bmw", &[make.clone()], Column::Name, false, now)), ["Project 2", "Project 8"]);
    // An empty filter lets everything through; the empty cell can be chosen.
    assert_eq!(index::view_filtered(e, Tab::All, "", &[ColumnFilter::new(Column::Make)], Column::Name, false, now).len(), 12);
    let mut no_vin = ColumnFilter::new(Column::Vin);
    no_vin.values.insert(String::new());
    assert_eq!(index::view_filtered(e, Tab::All, "", &[no_vin], Column::Name, false, now).len(), 12);

    // Distinct values with counts, for the filter window.
    let all: Vec<usize> = (0..e.len()).collect();
    let makes = index::distinct(e, &all, Column::Make);
    assert_eq!(makes.len(), 6);
    assert_eq!(makes[0], ("Audi".to_string(), 2));
    assert!(makes.iter().all(|(_, n)| *n == 2));
    let some = index::matching(e, Tab::All, "", &[make], now);
    assert_eq!(index::distinct(e, &some, Column::Make), [("Audi".to_string(), 2), ("BMW".to_string(), 2)]);

    // Saved filters read back.
    let mut f = ColumnFilter::new(Column::EngineCode);
    f.values.insert("C001".into());
    let json = serde_json::to_string(&f).unwrap();
    assert_eq!(serde_json::from_str::<ColumnFilter>(&json).unwrap(), f);
}
