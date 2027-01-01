//! Incremental refresh and optional timings on generated project summaries.

use super::*;
use std::time::{Duration, Instant};

const NOW: i64 = 1_800_000_000;

fn browser_entries(count: usize) -> Vec<Entry> {
    (0..count)
        .map(|i| {
            let mut entry = Entry::empty(format!("customer{:02}/P{i:05}.ltproj", i % 16));
            if i % 101 == 0 {
                entry.problem = Some("no summary".into());
            } else {
                entry.summary = Some(Summary {
                    schema_version: SCHEMA_VERSION,
                    project_id: format!("p{i}"),
                    name: format!("Project {i}"),
                    created_at: "2026-01-01T00:00:00Z".into(),
                    modified_at: crate::project::fsio::format_utc(NOW - (i % 40) as i64 * 86_400),
                    properties: [
                        (keys::MAKE.into(), if i % 2 == 0 { "Audi".into() } else { "BMW".into() }),
                        (keys::LICENCE_PLATE.into(), format!("AB{i:05}")),
                    ]
                    .into(),
                    elements: vec![],
                    version_count: 1,
                    original_version_id: "v".into(),
                    versions: vec![],
                });
            }
            entry.prepare();
            entry
        })
        .collect()
}

fn repeated_view(
    entries: &[Entry],
    tab: Tab,
    query: &str,
    filters: &[ColumnFilter],
    sort: Column,
    descending: bool,
) -> (Vec<usize>, [usize; 5]) {
    let rows = view_filtered(entries, tab, query, filters, sort, descending, NOW);
    let counts = Tab::ALL.map(|t| if t == tab { rows.len() } else { matching(entries, t, query, filters, NOW).len() });
    (rows, counts)
}

#[test]
#[ignore = "manual timing of the browser row and count calculation"]
fn profile_browser_rows() {
    let entries = browser_entries(10_000);
    for query in ["", "audi ab012"] {
        let mut times = Vec::new();
        let mut hits = 0;
        for _ in 0..11 {
            let start = Instant::now();
            let (rows, _) = std::hint::black_box(view_with_counts(&entries, Tab::All, query, &[], Column::Modified, true, NOW));
            times.push(start.elapsed());
            hits = rows.len();
        }
        times.sort();
        println!("{query:?}: {hits} rows, median of 11 {:.2?}", times[5]);
    }
}

#[test]
fn combined_counts_match_individual_tabs_and_filtered_order() {
    let entries = browser_entries(317);
    let mut make = ColumnFilter::new(Column::Make);
    make.contains = "AUd".into();
    for tab in Tab::ALL {
        for (query, filters, sort, descending) in [
            ("", &[][..], Column::Modified, true),
            ("project AB00", std::slice::from_ref(&make), Column::Name, false),
            ("absent", &[][..], Column::Make, false),
        ] {
            let expected = repeated_view(&entries, tab, query, filters, sort, descending);
            assert_eq!(view_with_counts(&entries, tab, query, filters, sort, descending, NOW), expected);
        }
    }
}

struct Fixture(PathBuf);

impl Fixture {
    fn new(projects: usize) -> Self {
        let dir = std::env::temp_dir().join(format!("lt-index-{}", uuid::Uuid::new_v4().simple()));
        fs::create_dir(&dir).unwrap();
        let fixture = Self(dir);
        for i in 0..projects {
            let path = fixture.project(i);
            fs::create_dir_all(&path).unwrap();
            let summary = serde_json::json!({
                "schemaVersion": crate::project::SCHEMA_VERSION, "projectId": format!("p{i}"), "name": format!("Project {i}"),
                "createdAt":"2026-01-01T00:00:00Z", "modifiedAt":"2026-12-01T00:00:00Z",
                "properties": {"make":"Volkswagen", "licencePlate":format!("AB{i}"), "engineCode":"C123", "outputPs":"120"},
                "elements":[{"elementId":"flash", "name":"Flash", "length":524288}],
                "versionCount":1, "originalVersionId":"v1",
                "versions":[{"versionId":"v1", "name":"Original", "createdAt":"2026-01-01T00:00:00Z"}]
            });
            fs::write(path.join(SUMMARY), serde_json::to_vec(&summary).unwrap()).unwrap();
        }
        fixture
    }

    fn project(&self, i: usize) -> PathBuf {
        self.0.join(format!("customer{:02}/P{i:05}.ltproj", i % 16))
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn source_properties_are_editable_defaults_with_original_metadata_intact() {
    use crate::project::Project;
    let fixture = Fixture::new(0);
    let folder = fixture.0.join("import.ltproj");
    let fields = [
        ("VehicleProducer", keys::MAKE, "Make A"),
        ("VehicleSeries", keys::SERIES, "Series B"),
        ("VehicleModel", keys::MODEL, "Model C"),
        ("VehicleModelyear", keys::BUILD_YEAR, "2012"),
        ("EngineType", keys::ENGINE_TYPE, "Diesel"),
        ("EngineDisplacement", keys::DISPLACEMENT, "3.0L"),
        ("EngineTransmission", keys::TRANSMISSION, "Manual"),
        ("OutputPS", keys::OUTPUT_PS, "152.0"),
        ("OutputKW", keys::OUTPUT_KW, "112.0"),
        ("EcuProducer", keys::ECU_MAKER, "Vendor"),
        ("EcuBuild", keys::ECU_MODEL, "EC001"),
        ("EcuProdNr", keys::ECU_VEHICLE_NUMBER, "00123"),
        ("EcuStgNr", keys::ECU_HARDWARE, "00456"),
        ("EcuSoftware", keys::ECU_SOFTWARE, "00789"),
    ];
    let properties = fields.iter().map(|(source, _, value)| (format!("source.{source}"), value.to_string())).collect();
    let mut project = Project::create_with(&folder, "Imported", vec![0; 64], properties).unwrap();
    for (source, key, value) in fields {
        assert_eq!(project.manifest().properties[&format!("source.{source}")], value);
        assert_eq!(project.manifest().properties[key], if key == keys::DISPLACEMENT { "3000" } else { value });
    }
    project.set_property(keys::MAKE, "Revised").unwrap();
    project.set_property(keys::MODEL, "").unwrap();
    drop(project);
    let reopened = Project::open_read_only(&folder).unwrap();
    let properties = &reopened.manifest().properties;
    assert_eq!(properties[keys::MAKE], "Revised");
    assert!(!properties.contains_key(keys::MODEL));
    assert_eq!(properties["source.VehicleModel"], "Model C");
    let mut index = Index::empty(&fixture.0);
    index.try_refresh(&fixture.0).unwrap();
    assert_eq!(index.entries[0].property(keys::MODEL), "");
    assert_eq!(index.entries[0].property(keys::MAKE), "Revised");
}

#[test]
fn a_project_shows_the_properties_it_holds_and_nothing_under_their_old_names() {
    use crate::project::{MANIFEST, Project};
    let fixture = Fixture::new(0);
    let folder = fixture.0.join("plain.ltproj");
    drop(Project::create(&folder, "Plain", vec![0; 64]).unwrap());
    let stored = serde_json::json!({
        "source.VehicleProducer": "Source",
        "source.EngineDisplacement": "1,9250 l",
        "ecu": "ME7.0",
        "software": "0001"
    });
    let before = [MANIFEST, SUMMARY].map(|file| {
        let path = folder.join(file);
        let mut json: serde_json::Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        json["properties"] = stored.clone();
        let bytes = serde_json::to_vec(&json).unwrap();
        fs::write(&path, &bytes).unwrap();
        (path, bytes)
    });
    // Imported fields are mapped when a project is made, not when it is opened.
    for p in [Project::open_read_only(&folder).unwrap(), Project::open(&folder).unwrap()] {
        assert_eq!(serde_json::to_value(&p.manifest().properties).unwrap(), stored);
    }
    for (path, expected) in before {
        assert_eq!(fs::read(path).unwrap(), expected);
    }
    let mut index = Index::empty(&fixture.0);
    index.try_refresh(&fixture.0).unwrap();
    let e = &index.entries[0];
    for column in [Column::Make, Column::Displacement, Column::Ecu, Column::EcuModel, Column::Software] {
        assert_eq!(column.text(e), "", "{column:?}");
    }
}

#[test]
fn source_properties_ignore_unrecognised_keys_and_do_not_guess_units() {
    use std::collections::BTreeMap;
    let mut fields = BTreeMap::from([("source.make".to_owned(), "Unrelated".to_owned())]);
    keys::apply_source_properties(&mut fields);
    assert_eq!(fields.len(), 1);
    for value in ["2000", "2.5", "2.50001L", "not known"] {
        let mut fields = BTreeMap::from([("source.EngineDisplacement".into(), value.to_owned())]);
        keys::apply_source_properties(&mut fields);
        assert_eq!(fields[keys::DISPLACEMENT], value);
    }
}

#[test]
fn an_unavailable_root_leaves_the_cached_list_untouched() {
    let fixture = Fixture::new(9);
    let mut index = Index::empty(&fixture.0);
    index.try_refresh(&fixture.0).unwrap();
    let before = index.clone();
    let absent = fixture.0.join("offline");
    assert_eq!(index.try_refresh(&absent).unwrap_err().kind(), io::ErrorKind::NotFound);
    assert_eq!(index, before);
    assert_eq!(index.refresh(&absent), RefreshStats { projects: 9, read: 0, removed: 0 });
    assert_eq!(index, before);
}

#[test]
fn a_failed_subtree_retains_only_its_own_rows_and_allows_other_updates() {
    let fixture = Fixture::new(3);
    let root = &fixture.0;
    let mut index = Index::empty(root);
    index.try_refresh(root).unwrap();
    let cached = index.entries[0].clone();
    // Remove a project in a readable folder and change another.
    fs::rename(fixture.project(1), root.join(".deleted")).unwrap();
    fs::write(fixture.project(2).join(SUMMARY), b"{").unwrap();
    let mut scan = Discovery::default();
    scan.visit(root, "", 0);
    // A directory disappears after its parent was listed. This failure is
    // reproducible without changing permissions or relying on a network.
    fs::rename(root.join("customer00"), root.join(".unavailable")).unwrap();
    for (dir, rel) in std::mem::take(&mut scan.children) {
        scan.visit(&dir, &rel, 1);
    }
    assert_eq!(scan.problem.as_ref().unwrap().kind(), io::ErrorKind::NotFound);
    assert!(scan.problem.as_ref().unwrap().to_string().contains("customer00"));
    let mut first = Index::empty(root);
    let first_scan = Discovery { projects: scan.projects.clone(), skipped: scan.skipped.clone(), ..Default::default() };
    assert_eq!(first.refresh_with(first_scan, |e| recheck(root, e)).projects, 1);
    let stats = index.refresh_with(scan, |entry| recheck(root, entry));
    assert_eq!(stats, RefreshStats { projects: 2, read: 1, removed: 1 });
    assert_eq!(index.entries[0], cached);
    assert_eq!(index.entries[1].problem.as_deref(), Some("summary.json is unreadable"));
    assert_eq!(index.entries[1], first.entries[0]);
}

#[test]
fn sibling_enumeration_keeps_path_order_depth_and_folder_boundaries() {
    let fixture = Fixture::new(0);
    let mut expected = Vec::new();
    for i in (0..128).rev() {
        let rel = format!("client{i}/a/b/c/d/P.LTPROJ");
        let dir = fixture.0.join(&rel);
        fs::create_dir_all(dir.join("nested.ltproj")).unwrap();
        expected.push(rel);
    }
    fs::create_dir_all(fixture.0.join("client1/a/b/c/d/e/too-deep.ltproj")).unwrap();
    fs::create_dir_all(fixture.0.join("client5/.hidden/X.ltproj")).unwrap();
    expected.sort();
    assert_eq!(find_projects(&fixture.0), expected);
}

#[test]
fn batched_refresh_preserves_order_counts_and_retries_broken_entries() {
    let fixture = Fixture::new(105);
    let root = &fixture.0;
    let mut index = Index::empty(root);
    assert_eq!(index.refresh(root), RefreshStats { projects: 105, read: 105, removed: 0 });
    assert_eq!(index.refresh(root).read, 0);

    let missing = fixture.project(12).join(SUMMARY);
    let broken = fixture.project(78).join(SUMMARY);
    let original = fs::read(&missing).unwrap();
    let other = fs::read(&broken).unwrap();
    fs::remove_file(&missing).unwrap();
    fs::write(&broken, b"{").unwrap();
    fs::rename(fixture.project(103), root.join(".removed")).unwrap();
    assert_eq!(index.refresh(root), RefreshStats { projects: 104, read: 2, removed: 1 });
    assert_eq!(index.entries.iter().filter(|e| e.problem.is_some() && e.summary.is_none()).count(), 2);
    assert_eq!(index.refresh(root).read, 2, "even an unchanged broken summary is retried");

    fs::write(&missing, original).unwrap();
    fs::write(&broken, other).unwrap();
    assert_eq!(index.refresh(root), RefreshStats { projects: 104, read: 2, removed: 0 });
    assert!(index.entries.iter().all(|e| e.summary.is_some() && e.problem.is_none() && e.stamp.is_some()));
    assert!(index.entries.windows(2).all(|pair| pair[0].rel_path < pair[1].rel_path));
    let mut rebuilt = Index::empty(root);
    rebuilt.refresh(root);
    assert_eq!(index, rebuilt, "a full rebuild and an incremental refresh agree");
}

#[test]
fn rejects_future_summaries_even_if_their_shape_changed() {
    let fixture = Fixture::new(1);
    let bytes = fs::read(fixture.project(0).join(SUMMARY)).unwrap();
    let mut summary = parse_summary(&bytes).unwrap();
    summary.schema_version = 0;
    assert!(parse_summary(&serde_json::to_vec(&summary).unwrap()).unwrap_err().contains("schemaVersion 0"));
    summary.schema_version = SCHEMA_VERSION + 1;
    let expected = format!("summary from a newer LlandowEditor (schema {})", summary.schema_version);
    assert_eq!(parse_summary(&serde_json::to_vec(&summary).unwrap()).unwrap_err(), expected);
    let changed = serde_json::json!({"schemaVersion":summary.schema_version, "newField":true});
    assert_eq!(parse_summary(&serde_json::to_vec(&changed).unwrap()).unwrap_err(), expected);
    assert_eq!(parse_summary(b"{}").unwrap_err(), "summary.json is unreadable");
}

/// Run with `cargo test --locked -p le-core --lib index::tests::profile_refresh -- --ignored --nocapture`.
/// Include directory traversal and summary checks. Exclude fixture setup and
/// index persistence. Each slow lookup sleeps exactly once, even on a cache hit.
#[test]
#[ignore = "manual timing on local files with and without simulated lookup latency"]
fn profile_refresh() {
    const PROJECTS: usize = 256;
    let fixture = Fixture::new(PROJECTS);
    for delay_ms in [0, 4] {
        let mut fresh = Vec::new();
        let mut cached = Vec::new();
        for _ in 0..3 {
            let mut index = Index::empty(&fixture.0);
            for (times, expected) in [(&mut fresh, PROJECTS), (&mut cached, 0)] {
                let start = Instant::now();
                let stats = index.refresh_with(discover(&fixture.0), |entry| {
                    if delay_ms > 0 {
                        std::thread::sleep(Duration::from_millis(delay_ms));
                    }
                    recheck(&fixture.0, entry)
                });
                times.push(start.elapsed());
                assert_eq!(stats, RefreshStats { projects: PROJECTS, read: expected, removed: 0 });
                assert!(index.entries.iter().all(|entry| entry.summary.is_some()));
            }
        }
        fresh.sort();
        cached.sort();
        println!("{PROJECTS} projects, {delay_ms} ms delay per lookup, median of 3: fresh {:.2?}, cached {:.2?}", fresh[1], cached[1]);
    }
}
