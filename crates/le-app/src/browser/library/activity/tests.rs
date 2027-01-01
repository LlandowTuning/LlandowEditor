use super::*;
use crate::services::extensions::tests::TempDir;
use le_core::project::receipts::ExportDone;

#[test]
fn activity_scopes_jobs_dates_and_selected_csv_without_counting_a_receipt_twice() {
    let dir = TempDir::new("job-activity");
    let root = dir.0.join("one.ltproj");
    let mut p = Project::create_with(
        &root,
        "One",
        vec![1; 32],
        BTreeMap::from([(keys::CLIENT_NAME.to_owned(), "=Acme, \"Ltd\"".to_owned()), (keys::CLIENT_NUMBER.to_owned(), "J-91".to_owned())]),
    )
    .unwrap();
    let other = dir.0.join("two.ltproj");
    Project::create(&other, "Two", vec![2; 32]).unwrap();
    let bytes = vec![1; 32];
    let file = dir.0.join("output.bin");
    fs::write(&file, &bytes).unwrap();
    let receipt = p
        .record_export(ExportDone {
            file: &file,
            format: "Binary",
            base_address: 0,
            element: 0,
            image: &bytes,
            confirmed: true,
            user: "Alice",
            checksum_methods: &[],
        })
        .unwrap();
    let mut sidecar = serde_json::to_value(&receipt).unwrap();
    sidecar["projectId"] = p.manifest().project_id.clone().into();
    fs::write(dir.0.join("output.bin.receipt.json"), serde_json::to_vec(&sidecar).unwrap()).unwrap();
    sidecar["receiptId"] = "another".into();
    sidecar["at"] = "2024-02-29T23:59:59Z".into();
    fs::write(dir.0.join("second.bin.receipt.json"), serde_json::to_vec(&sidecar).unwrap()).unwrap();
    let progress = Progress::default();
    // A receipt that does not say whose job it was, as older editors wrote.
    let old = dir.0.join("old.bin.receipt.json");
    sidecar["receiptId"] = "old".into();
    sidecar.as_object_mut().unwrap().remove("job");
    fs::write(&old, serde_json::to_vec(&sidecar).unwrap()).unwrap();
    let page = Activity::collect(vec![root.clone(), other.clone()], Some(dir.0.clone()), &progress).unwrap();
    assert_eq!((page.rows.len(), page.warnings.len()), (4, 1), "{:?}", page.warnings);
    assert!(page.warnings[0].contains("old.bin.receipt.json") && page.warnings[0].contains("job"), "{:?}", page.warnings);
    fs::remove_file(old).unwrap();
    let mut page = Activity::collect(vec![root, other], Some(dir.0.clone()), &progress).unwrap();
    assert!(page.warnings.is_empty(), "{:?}", page.warnings);
    assert_eq!(page.duplicates, 1);
    assert_eq!(page.rows.len(), 4);
    page.filter.client = "acme".into();
    page.filter.job = "j-91".into();
    page.filter.scope = Scope::Saves;
    assert_eq!(page.filter.visible(&page.rows).unwrap().len(), 1);
    page.filter.scope = Scope::Exports;
    assert_eq!(page.filter.visible(&page.rows).unwrap().len(), 2);
    page.filter.from = "2024-02-29".into();
    page.filter.through = "2024-02-29".into();
    let visible = page.filter.visible(&page.rows).unwrap();
    assert_eq!(visible.len(), 1);
    let path = dir.0.join("activity.csv");
    let rows = [page.rows[visible[0]].clone()];
    save_csv(&rows, &path, &progress).unwrap();
    let csv = fs::read_to_string(&path).unwrap();
    assert_eq!(csv.lines().count(), 2);
    assert!(csv.contains("\"Export\",\"'=Acme, \"\"Ltd\"\"\""), "{csv}");
    assert!(csv.contains("another") && !csv.contains(&receipt.receipt_id));
    assert!(save_csv(&rows, &path, &progress).is_err());
    assert_eq!(csv, fs::read_to_string(path).unwrap());
    page.filter.through = "2023-02-29".into();
    assert!(page.filter.visible(&page.rows).is_err());
}

#[test]
fn batch_sidecar_activity_is_scoped_to_selected_native_projects() {
    use super::super::{batch, search, tests::write};
    let dir = TempDir::new("batch-activity");
    let first = dir.0.join("a.ltproj");
    let second = dir.0.join("b.ltproj");
    Project::create(&first, "A", vec![1; 16]).unwrap();
    Project::create(&second, "B", vec![2; 16]).unwrap();
    let progress = Progress::default();
    let hits = search::search(vec![first.clone(), second], Default::default(), None, None, &progress).unwrap().hits;
    let plan = batch::preview(hits, &dir.0, "{project}", &progress).unwrap();
    assert!(write(plan).unwrap().iter().all(|line| line.contains("Saved")));
    let page = Activity::collect(vec![first], Some(dir.0.clone()), &progress).unwrap();
    assert_eq!(page.rows.len(), 2);
    assert!(page.rows.iter().all(|r| r.job.name == "A"));
    assert_eq!(page.rows.iter().filter(|r| r.receipt.is_some()).count(), 1);
}
