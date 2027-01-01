use super::DiagnosticSource;
use crate::project::{Error, Project, copy_tree, fsio::sha256_hex};
use serde_json::{Value, json};
use std::fs;
use std::path::{Path, PathBuf};

const IMAGE: [u8; 64] = [0x5a; 64];

struct Folder(PathBuf);

impl Folder {
    fn new() -> Self {
        Self(std::env::temp_dir().join(format!("diagnostics-{}.ltproj", uuid::Uuid::new_v4())))
    }

    fn file(&self) -> PathBuf {
        self.0.join("diagnostics.json")
    }

    fn create(&self) -> Project {
        Project::create(&self.0, "Diagnostics", IMAGE.to_vec()).unwrap()
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn table(code: &str) -> Value {
    json!({
        "state": "ready",
        "maps": [],
        "dtcs": [
            {"code": code, "state": "enabled", "source": "test", "group": "Bank A", "row": 2,
             "address": 63, "length": 1, "maskAddress": 62},
            {"code": "00069", "state": "disabled", "source": "test"}
        ]
    })
}

#[test]
fn tables_follow_exact_working_bytes_across_edits_replacement_and_reopen() {
    let dir = Folder::new();
    let mut project = dir.create();
    assert_eq!(project.diagnostic_table(&IMAGE).unwrap(), None);
    assert!(!dir.file().exists());
    project.save_diagnostic_table(&IMAGE, &table("P0101")).unwrap();

    project.write(0, 0, &[0x40]).unwrap();
    let edited = project.working(0).unwrap().to_vec();
    assert_eq!(project.diagnostic_table(&edited).unwrap(), None);
    project.save_diagnostic_table(&edited, &table("P0102")).unwrap();
    project.save_diagnostic_table(&edited, &table("P0103")).unwrap();
    drop(project);

    let mut reopened = Project::open(&dir.0).unwrap();
    assert_eq!(reopened.working(0).unwrap(), edited);
    assert_eq!(reopened.diagnostic_table(&edited).unwrap(), Some(table("P0103")));
    reopened.write(0, 0, &IMAGE[..1]).unwrap();
    assert_eq!(reopened.diagnostic_table(reopened.working(0).unwrap()).unwrap(), Some(table("P0101")));

    let file: Value = serde_json::from_slice(&fs::read(dir.file()).unwrap()).unwrap();
    assert_eq!(file["schemaVersion"], 1);
    let entries = file["entries"].as_array().unwrap();
    assert_eq!(entries.len(), 2);
    let first = entries.iter().find(|row| row["sha256"] == sha256_hex(&IMAGE)).unwrap();
    assert_eq!(first["elementId"], reopened.active_element().element_id);
    assert_eq!(first["length"], IMAGE.len());
    assert_eq!(first["tables"], table("P0101"));
}

#[test]
fn each_memory_keeps_its_own_table() {
    let dir = Folder::new();
    copy_tree(&Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/two-elements.ltproj"), &dir.0).unwrap();
    let mut project = Project::open(&dir.0).unwrap();
    for (index, code) in [(0, "P0101"), (1, "P0102")] {
        assert!(project.set_active_index(index));
        assert_eq!(project.diagnostic_source().unwrap(), None);
        let bytes = project.working(index).unwrap().to_vec();
        assert_eq!(project.diagnostic_table(&bytes).unwrap(), None);
        let provider = ["lookup-a", "second/public"][index];
        project.save_diagnostic_table_from(&bytes, &table(code), Some(provider)).unwrap();
    }
    drop(project);
    let mut reopened = Project::open_read_only(&dir.0).unwrap();
    for (index, code) in [(1, "P0102"), (0, "P0101")] {
        assert!(reopened.set_active_index(index));
        assert_eq!(reopened.diagnostic_provider().unwrap().as_deref(), Some(["lookup-a", "second/public"][index]));
        assert_eq!(reopened.diagnostic_table(reopened.working(index).unwrap()).unwrap(), Some(table(code)));
    }
}

#[test]
fn attribution_requires_consistent_reports_and_tracks_the_published_revision() {
    let dir = Folder::new();
    let mut project = dir.create();
    assert_eq!(project.diagnostic_revision(), None);
    assert_eq!(project.diagnostic_provider().unwrap(), None);
    let bytes = [0x31; 64];
    let codes = table("P0101");
    project.save_diagnostic_table_from(&IMAGE, &codes, Some("lookup-a")).unwrap();
    let first = project.diagnostic_revision().unwrap();
    assert_eq!(first, sha256_hex(&fs::read(dir.file()).unwrap()));
    assert_eq!(project.diagnostic_provider().unwrap().as_deref(), Some("lookup-a"));
    assert!(project.diagnostic_table(&bytes).unwrap().is_none());

    project.save_diagnostic_table(&bytes, &codes).unwrap();
    assert_ne!(project.diagnostic_revision().unwrap(), first);
    assert_eq!(project.diagnostic_source().unwrap(), Some(DiagnosticSource::Mixed));
    assert_eq!(project.diagnostic_provider().unwrap(), None);
    project.save_diagnostic_table_from(&bytes, &codes, Some("lookup-b")).unwrap();
    assert_eq!(project.diagnostic_source().unwrap(), Some(DiagnosticSource::Mixed));
    assert_eq!(project.diagnostic_provider().unwrap(), None);
    project.save_diagnostic_table_from(&bytes, &codes, Some("lookup-a")).unwrap();
    let revision = project.diagnostic_revision();
    drop(project);

    let project = Project::open_read_only(&dir.0).unwrap();
    assert_eq!(project.diagnostic_revision(), revision);
    assert_eq!(project.diagnostic_source().unwrap(), Some(DiagnosticSource::Provider("lookup-a".to_owned())));
    assert_eq!(project.diagnostic_provider().unwrap().as_deref(), Some("lookup-a"));
    assert_eq!(project.diagnostic_table(&IMAGE).unwrap(), Some(codes));
}

#[test]
fn legacy_requires_every_report_to_be_unattributed() {
    let dir = Folder::new();
    let mut project = dir.create();
    let codes = table("P0101");
    let second = [0x31; 64];
    project.save_diagnostic_table(&IMAGE, &codes).unwrap();
    project.save_diagnostic_table(&second, &codes).unwrap();
    assert_eq!(project.diagnostic_source().unwrap(), Some(DiagnosticSource::Legacy));
    project.save_diagnostic_table_from(&second, &codes, Some("lookup")).unwrap();
    assert_eq!(project.diagnostic_source().unwrap(), Some(DiagnosticSource::Mixed));
    project.save_diagnostic_table(&second, &codes).unwrap();
    assert_eq!(project.diagnostic_source().unwrap(), Some(DiagnosticSource::Legacy));
}

#[test]
fn an_invalid_provider_never_replaces_a_saved_table() {
    let dir = Folder::new();
    let mut project = dir.create();
    project.save_diagnostic_table(&IMAGE, &table("P0101")).unwrap();
    let before = fs::read(dir.file()).unwrap();
    for provider in ["", "../unrelated", "local:token", "name with spaces", "plugin/service/extra", "bad\nname"] {
        assert!(project.save_diagnostic_table_from(&IMAGE, &table("P0102"), Some(provider)).is_err());
    }
    assert_eq!(fs::read(dir.file()).unwrap(), before);
    let mut file: Value = serde_json::from_slice(&before).unwrap();
    assert!(file["entries"][0].get("providerId").is_none());
    file["entries"][0]["providerId"] = json!("bad/provider/id");
    fs::write(dir.file(), serde_json::to_vec(&file).unwrap()).unwrap();
    assert!(project.diagnostic_source().is_err());
    assert!(project.diagnostic_provider().is_err());
}

#[test]
fn empty_ready_result_survives_read_only_open_and_cannot_be_overwritten() {
    let dir = Folder::new();
    let empty = json!({"state": "ready", "dtcs": [], "maps": []});
    dir.create().save_diagnostic_table(&IMAGE, &empty).unwrap();
    let before = fs::read(dir.file()).unwrap();
    let mut project = Project::open_read_only(&dir.0).unwrap();
    assert_eq!(project.diagnostic_table(&IMAGE).unwrap(), Some(empty));
    assert!(matches!(project.save_diagnostic_table(&IMAGE, &table("P0101")), Err(Error::ReadOnly(_))));
    assert_eq!(fs::read(dir.file()).unwrap(), before);
}

#[test]
fn table_locations_are_saved_without_transient_service_fields() {
    let dir = Folder::new();
    let mut project = dir.create();
    let mut clean = table("P0101");
    clean["maps"] = json!([{
        "name": "DTC mask", "address": 60, "end": 64, "columns": 2, "rows": 1,
        "storage": "u16", "source": "test", "code": "P0101"
    }]);
    let mut supplied = clean.clone();
    supplied["inputId"] = json!("temporary-handle");
    supplied["mapOffers"] = json!([{"id":"temporary-offer"}]);
    project.save_diagnostic_table(&IMAGE, &supplied).unwrap();
    supplied["maps"][0]["end"] = json!(65);
    assert!(project.save_diagnostic_table(&IMAGE, &supplied).is_err());
    drop(project);
    assert_eq!(Project::open(&dir.0).unwrap().diagnostic_table(&IMAGE).unwrap(), Some(clean));
    assert!(!fs::read_to_string(dir.file()).unwrap().contains("temporary-"));
}

#[test]
fn a_matching_digest_for_another_element_is_not_a_match() {
    let dir = Folder::new();
    dir.create().save_diagnostic_table(&IMAGE, &table("P0101")).unwrap();
    let mut file: Value = serde_json::from_slice(&fs::read(dir.file()).unwrap()).unwrap();
    file["entries"][0]["elementId"] = json!("other-memory");
    fs::write(dir.file(), serde_json::to_vec(&file).unwrap()).unwrap();
    let mut project = Project::open(&dir.0).unwrap();
    assert_eq!(project.diagnostic_table(&IMAGE).unwrap(), None);
    assert_eq!(project.diagnostic_table(&IMAGE[..63]).unwrap(), None);
    assert!(project.save_diagnostic_table(&IMAGE[..63], &table("P0102")).is_err());
}

#[test]
fn bad_rows_and_unavailable_results_leave_a_usable_table_unchanged() {
    let dir = Folder::new();
    let mut project = dir.create();
    project.save_diagnostic_table(&IMAGE, &table("P0101")).unwrap();
    let before = fs::read(dir.file()).unwrap();
    for (key, value) in [
        ("address", json!(64)),
        ("address", json!(-1)),
        ("length", json!(0)),
        ("length", json!(2)),
        ("length", json!(u64::MAX)),
        ("maskAddress", json!(63)),
        ("code", json!(123)),
    ] {
        let mut bad = table("P0102");
        bad["dtcs"][0][key] = value;
        assert!(project.save_diagnostic_table(&IMAGE, &bad).is_err(), "accepted {bad}");
    }
    for bad in [
        json!({"state":"ready","maps":[], "dtcs":[null]}),
        json!({"state":"unavailable","maps":[], "dtcs":[]}),
        json!({"state":"not-built","maps":[], "dtcs":[]}),
    ] {
        assert!(project.save_diagnostic_table(&IMAGE, &bad).is_err(), "accepted {bad}");
    }
    assert_eq!(fs::read(dir.file()).unwrap(), before);
    assert_eq!(project.diagnostic_table(&IMAGE).unwrap(), Some(table("P0101")));
}

#[test]
fn duplicate_or_out_of_bounds_records_on_disk_are_refused_as_a_unit() {
    let dir = Folder::new();
    dir.create().save_diagnostic_table(&IMAGE, &table("P0101")).unwrap();
    let mut duplicate: Value = serde_json::from_slice(&fs::read(dir.file()).unwrap()).unwrap();
    let mut invalid = duplicate.clone();
    invalid["entries"][0]["tables"]["dtcs"][0]["address"] = json!(u64::MAX);
    let copy = duplicate["entries"][0].clone();
    duplicate["entries"].as_array_mut().unwrap().push(copy);
    for bad in [duplicate, invalid] {
        let original = serde_json::to_vec(&bad).unwrap();
        fs::write(dir.file(), &original).unwrap();
        let mut project = Project::open(&dir.0).unwrap();
        assert!(project.diagnostic_table(&IMAGE).is_err());
        assert!(project.save_diagnostic_table(&IMAGE, &table("P0102")).is_err());
        assert_eq!(fs::read(dir.file()).unwrap(), original);
    }
}

#[test]
fn optional_corrupt_or_newer_diagnostics_do_not_block_open_or_get_replaced() {
    let dir = Folder::new();
    drop(dir.create());
    for original in [r#"{"schemaVersion":99,"entries":[]}"#, r#"{"schemaVersion":1,"entries":"bad"}"#, "{"] {
        fs::write(dir.file(), original).unwrap();
        let mut project = Project::open(&dir.0).unwrap();
        assert!(project.diagnostic_table(&IMAGE).is_err());
        assert!(project.save_diagnostic_table(&IMAGE, &table("P0101")).is_err());
        assert_eq!(fs::read_to_string(dir.file()).unwrap(), original);
    }
}

#[test]
fn external_change_after_publication_is_preserved() {
    let dir = Folder::new();
    let mut project = dir.create();
    project.save_diagnostic_table(&IMAGE, &table("P0101")).unwrap();
    let other = r#"{"schemaVersion":1,"entries":[]}"#;
    fs::write(dir.file(), other).unwrap();
    assert!(matches!(project.save_diagnostic_table(&IMAGE, &table("P0102")), Err(Error::ExternalChange(_))));
    assert_eq!(fs::read_to_string(dir.file()).unwrap(), other);
}
