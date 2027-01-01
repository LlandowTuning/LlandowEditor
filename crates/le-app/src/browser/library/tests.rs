use super::*;
use crate::services::extensions::tests::TempDir;
use le_core::maps::{MapDef, Origin, Pack};
use le_core::project::{Project, VersionProps, receipts::Receipt};
use std::fs;
use std::path::Path;

fn fixture(dir: &Path) -> (Project, String) {
    let mut p = Project::create(&dir.join("a.ltproj"), "A", vec![1; 64]).unwrap();
    let mut pack = Pack::new("Known", Origin::User);
    let mut map = MapDef::new("Target", &p.manifest().elements[0].element_id, 8, 2, 1, le_core::DataMode::U8);
    map.symbol = "Requested".into();
    map.factor = 2.;
    map.unit = "kPa".into();
    pack.maps.push(map);
    p.save_pack(pack).unwrap();
    let mut data = vec![1; 64];
    data[9] = 5;
    let changed = p.import_version(&p.root_version_id().to_string(), 0, data, VersionProps::named("Changed")).unwrap();
    (p, changed)
}
/// Run the export job to its end and give its line for each file.
pub(super) fn write(plan: batch::Plan) -> Result<Vec<String>, String> {
    let ctx = egui::Context::default();
    batch::write(&ctx, plan)?;
    Ok(runner::tests::finished_text(&ctx).lines().skip(1).map(str::to_owned).collect())
}
fn versions(p: &Project) -> Vec<Hit> {
    search::search(vec![p.root().to_path_buf()], Query::default(), None, None, &Default::default()).unwrap().hits
}
#[test]
fn map_and_byte_search_find_saved_changes_while_the_editor_keeps_its_lock() {
    let dir = TempDir::new("library-maps");
    let (p, id) = fixture(&dir.0);
    let query = Query {
        mode: Mode::Maps,
        text: "request".into(),
        changed: true,
        min: "10".into(),
        max: "10".into(),
        unit: "kPa".into(),
        ..Default::default()
    };
    let run = |q| search::search(vec![p.root().to_path_buf()], q, None, None, &Default::default()).unwrap().hits;
    let hits = run(query.clone());
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].version_id, id);
    assert!(hits[0].reason.contains("Requested") && hits[0].reason.contains("10 kPa"));
    assert!(run(Query { unit: "bar".into(), ..query }).is_empty());
    let bytes = run(Query { mode: Mode::Bytes, text: "01 05 ??".into(), ..Default::default() });
    assert_eq!(bytes.len(), 1);
    assert_eq!(bytes[0].reason, "Hex match at 0x8");
    assert!(p.is_writable());
}
#[test]
fn exact_images_group_separately_from_equal_partial_ranges() {
    let dir = TempDir::new("library-exact");
    let (p, _) = fixture(&dir.0);
    let b = Project::create(&dir.0.join("b.ltproj"), "B", vec![1; 64]).unwrap();
    let paths = vec![p.root().to_path_buf(), b.root().to_path_buf()];
    let q = Query { mode: Mode::Duplicates, ..Default::default() };
    let dup = search::search(paths.clone(), q, None, None, &Default::default()).unwrap();
    assert_eq!(dup.hits.len(), 2);
    assert!(dup.hits.iter().all(|h| h.reason.contains("2 identical")));
    let q = Query { mode: Mode::Similar, start: "10".into(), end: "20".into(), ..Default::default() };
    let sim = search::search(paths, q, Some((p.root().to_path_buf(), None)), None, &Default::default()).unwrap();
    assert_eq!(sim.hits.len(), 2);
    assert!(sim.hits[0].exact);
    assert!(!sim.hits[1].exact);
    assert_eq!(sim.hits[1].score, 1.);
}
#[test]
fn batch_preview_detects_duplicates_collisions_and_late_output_changes() {
    let dir = TempDir::new("library-batch");
    let (p, _) = fixture(&dir.0);
    let output = dir.0.join("files");
    fs::create_dir(&output).unwrap();
    let mut hits = versions(&p);
    hits.push(hits[0].clone());
    let progress = Progress::default();
    let blocked = batch::preview(hits.clone(), &output, "{project}", &progress).unwrap();
    assert!(!blocked.ready());
    assert!(blocked.items[0].duplicate && blocked.items[2].duplicate);
    assert!(write(blocked).is_err());
    assert!(batch::preview(hits.clone(), &output, "../escape", &progress).is_err());
    assert!(batch::preview(hits.clone(), p.root(), "{n}", &progress).is_err());
    assert_eq!(fs::read_dir(&output).unwrap().count(), 0);
    let plan = batch::preview(hits.clone(), &output, "{n} - {version}", &progress).unwrap();
    assert!(plan.ready());
    let first = plan.items[0].output.clone();
    let second = plan.items[1].output.clone();
    let receipt = plan.items[1].receipt.clone();
    let third = plan.items[2].receipt.clone();
    let third_binary = plan.items[2].output.clone();
    fs::write(&first, b"preserve").unwrap();
    fs::write(&third, b"existing").unwrap();
    let report = write(plan).unwrap();
    assert!(report[0].contains("Failed") && report[1].contains("Saved") && report[2].contains("Failed"), "{report:?}");
    assert_eq!(fs::read(first).unwrap(), b"preserve");
    assert_eq!(fs::read(third).unwrap(), b"existing");
    assert!(!third_binary.exists());
    let r: Receipt = serde_json::from_slice(&fs::read(receipt).unwrap()).unwrap();
    assert_eq!(r.version_id, hits[1].version_id);
    assert_eq!(r.file_sha256, le_core::project::fsio::sha256_hex(&fs::read(second).unwrap()));
    assert_eq!(r.checksums, "not checked");
    assert!(p.receipts().unwrap().is_empty());
    assert!(!batch::preview(hits, &output, "{n} - {version}", &progress).unwrap().ready());
}
#[test]
fn batch_refuses_a_disappearing_saved_version() {
    let dir = TempDir::new("batch-gone");
    let (mut p, id) = fixture(&dir.0);
    let progress = Progress::default();
    let hits = versions(&p).into_iter().filter(|h| h.version_id == id).collect();
    let plan = batch::preview(hits, &dir.0, "{hash}", &progress).unwrap();
    let output = plan.items[0].output.clone();
    p.delete_version(&id).unwrap();
    let report = write(plan).unwrap();
    assert!(report[0].contains("Failed"));
    assert!(!output.exists());
}

#[test]
fn library_opens_the_matching_saved_version_in_a_workspace() {
    use crate::tests::{settled, wait_until};
    use egui_kittest::{Harness, kittest::Queryable};
    let dir = TempDir::new("browser-open-match");
    let (p, id) = fixture(&dir.0);
    let root = p.root().to_path_buf();
    drop(p);
    let mut b = Browser::new(Some(dir.0.clone()), None, super::super::default_columns(), None, false);
    b.wait_for_refresh();
    b.workspace = true;
    let mut h = Harness::builder().with_size([1480., 900.]).with_max_steps(64).with_context_setup(crate::theme::apply).build_ui_state(
        |ui, (b, opened): &mut (Browser, Option<(PathBuf, String)>)| {
            if let Action::OpenVersionElement(path, id, _, Some(_)) = b.show(ui, false) {
                *opened = Some((path, id));
            }
        },
        (b, None),
    );
    settled(&mut h);
    h.get_by_label("Search versions…").click();
    settled(&mut h);
    h.get_by_label("Changed from Original").click();
    settled(&mut h);
    h.get_by_label("Search saved versions").click();
    settled(&mut h);
    wait_until(&mut h, "the search to finish", |h| h.state().0.library.as_ref().is_some_and(|l| l.searched));
    h.get_by_label("A · Changed");
    h.get_by_label("Open match").click();
    settled(&mut h);
    assert_eq!(h.state().1, Some((root, id)));
}

#[test]
fn a_result_is_compared_with_the_selected_version_or_used_as_a_donor() {
    use crate::tests::{settled, wait_until};
    use crate::windows::pairing::{Purpose, Request, SavedVersion};
    use egui_kittest::{Harness, kittest::Queryable};
    let dir = TempDir::new("browser-pair");
    let (p, id) = fixture(&dir.0);
    let root = p.root().to_path_buf();
    let base = p.root_version_id().to_string();
    let element = p.manifest().elements[0].element_id.clone();
    drop(p);
    let mut b = Browser::new(Some(dir.0.clone()), None, super::super::default_columns(), None, false);
    b.wait_for_refresh();
    b.workspace = true;
    let mut h = Harness::builder().with_size([1480., 900.]).with_max_steps(64).with_context_setup(crate::theme::apply).build_ui_state(
        |ui, (b, asked): &mut (Browser, Vec<Request>)| {
            if let Action::PairVersions(request) = b.show(ui, false) {
                asked.push(*request);
            }
        },
        (b, Vec::new()),
    );
    let search = |h: &mut Harness<'static, (Browser, Vec<Request>)>| {
        settled(h);
        h.get_by_label("Search versions…").click();
        settled(h);
        h.get_by_label("Changed from Original").click();
        settled(h);
        h.get_by_label("Search saved versions").click();
        settled(h);
        wait_until(h, "the search to finish", |h| h.state().0.library.as_ref().is_some_and(|l| l.searched));
    };
    // No version is selected and no editor is open: there is nothing to pair with.
    search(&mut h);
    h.get_by_label("Compare with this").click();
    h.get_by_label("Use as donor").click();
    settled(&mut h);
    assert!(h.state().1.is_empty());
    let b = &mut h.state_mut().0;
    b.library = None;
    b.selected = Some("a.ltproj".into());
    b.open_editors = vec![crate::workspace::OpenEditor::default()];
    search(&mut h);
    h.get_by_label("Compare with this").click();
    settled(&mut h);
    h.get_by_label("Use as donor").click();
    settled(&mut h);
    let result = SavedVersion { root: root.clone(), version: id.clone(), element: Some(element) };
    let with = SavedVersion { root, version: base, element: None };
    assert_eq!(
        h.state().1,
        [
            Request { result: result.clone(), with: Some(with), purpose: Purpose::Compare },
            Request { result, with: None, purpose: Purpose::Donor },
        ]
    );
    // The reference itself is not offered for comparison.
    let b = &mut h.state_mut().0;
    b.library = None;
    b.at_version = Some(id);
    search(&mut h);
    h.get_by_label("Compare with this").click();
    settled(&mut h);
    assert_eq!(h.state().1.len(), 2);
}

#[test]
fn identical_elements_keep_independent_evidence_blocks_and_receipts() {
    use crate::services::online::stock_original;
    use le_core::checksum::{Algorithm, Block, ChecksumsFile, Complement, Order, Storage, SumSpec};
    use le_core::project::{MANIFEST, VERSIONS, checksums};
    let dir = TempDir::new("library-elements");
    let root = dir.0.join("dual.ltproj");
    let mut bytes = vec![1; 64];
    bytes[4] = 4;
    let p = Project::create(&root, "Dual", bytes.clone()).unwrap();
    let mut manifest = p.manifest().clone();
    let mut versions_file = p.versions().clone();
    drop(p);
    let mut second = manifest.elements[0].clone();
    let first = second.element_id.clone();
    let id = le_core::maps::new_id();
    second.element_id = id.clone();
    second.name = "EEPROM".into();
    second.regions[0].region_id = le_core::maps::new_id();
    manifest.elements.push(second);
    let version = &mut versions_file.versions[0];
    version.elements.insert(id.clone(), version.elements[&first].clone());
    fs::write(root.join("elements").join(format!("{id}.bin")), &bytes).unwrap();
    fs::write(root.join(VERSIONS), serde_json::to_vec(&versions_file).unwrap()).unwrap();
    fs::write(root.join(MANIFEST), serde_json::to_vec(&manifest).unwrap()).unwrap();
    let mut p = Project::open(&root).unwrap();
    let mut config = ChecksumsFile::new();
    config.blocks.push(Block::new(
        "primary",
        Algorithm::Sum(SumSpec::new(1, 8, Complement::None, Order::Big)),
        std::iter::once(0..4).collect(),
        Storage { offset: 4, order: Order::Big, with_complement: false },
    ));
    checksums::save(&root, &config).unwrap();
    let source = dir.0.join("original.bin");
    fs::write(&source, &bytes).unwrap();
    crate::checksum_ui::declare_read_in_ui(&p, &source, true);
    assert!(stock_original(&p).is_ok());
    assert!(p.set_active_index(1));
    assert!(stock_original(&p).is_err());
    crate::checksum_ui::declare_read_in_ui(&p, &source, true);
    assert!(stock_original(&p).is_ok());
    let config = checksums::load(&root).unwrap();
    assert!(config.evidence_in(&first, &first).is_some());
    assert!(config.evidence_in(&id, &first).is_some());
    let hits = versions(&p);
    assert_eq!(hits.len(), 2);
    let progress = Progress::default();
    let plan = batch::preview(hits, &dir.0, "{element}", &progress).unwrap();
    let primary = plan.items[0].receipt.clone();
    let other = plan.items[1].receipt.clone();
    assert!(plan.ready());
    let report = write(plan).unwrap();
    assert!(report.iter().all(|r| r.contains("Saved")), "{report:?}");
    let primary: Receipt = serde_json::from_slice(&fs::read(primary).unwrap()).unwrap();
    let other: Receipt = serde_json::from_slice(&fs::read(other).unwrap()).unwrap();
    assert_eq!(primary.element_id, first);
    assert_eq!(primary.checksums, "verified");
    assert_eq!(other.element_id, id);
    assert_eq!(other.checksums, "not checked");
}

#[test]
fn batch_preflight_distinguishes_bad_definitions_missing_methods_and_clean_images() {
    use le_core::checksum::{Algorithm, Block, ChecksumsFile, Complement, Order, Storage, SumSpec};
    use le_core::preflight::Finding;
    use le_core::project::{checksums, receipts::checksum_summary};
    let dir = TempDir::new("batch-preflight");
    let mut hits = Vec::new();
    for name in ["bad", "missing", "clean"] {
        let mut data = vec![1; 64];
        data[4] = 4;
        let mut p = Project::create(&dir.0.join(format!("{name}.ltproj")), name, data.clone()).unwrap();
        let mut settings = ChecksumsFile::new();
        let method = if name == "missing" {
            Algorithm::Routine { id: "absent".into(), params: serde_json::Value::Null }
        } else {
            Algorithm::Sum(SumSpec::new(1, 8, Complement::None, Order::Big))
        };
        settings.blocks.push(Block::new(
            "sum",
            method,
            std::iter::once(0..4).collect(),
            Storage { offset: 4, order: Order::Big, with_complement: false },
        ));
        checksums::save(p.root(), &settings).unwrap();
        let id = if name == "bad" {
            let mut pack = Pack::new("Known", Origin::User);
            let mut map = MapDef::new("Bad", &p.manifest().elements[0].element_id, 8, 1, 1, le_core::DataMode::U8);
            map.bounds.max = Some(2.);
            pack.maps.push(map);
            p.save_pack(pack).unwrap();
            data[8] = 3;
            p.import_version(&p.root_version_id().to_string(), 0, data, VersionProps::named("Edited")).unwrap()
        } else {
            p.root_version_id().to_string()
        };
        hits.extend(versions(&p).into_iter().filter(|h| h.version_id == id));
    }
    let progress = Progress::default();
    let mut plan = batch::preview(hits, &dir.0, "{project}", &progress).unwrap();
    assert!(plan.items[0].inspection.as_ref().unwrap().report.findings.contains_key(&Finding::OutsideBounds));
    assert_eq!(checksum_summary(&plan.items[1].inspection.as_ref().unwrap().methods), "not checked");
    assert!(plan.items[2].clean());
    plan.select_clean();
    assert_eq!(plan.count(), 1);
    let report = write(plan).unwrap();
    assert_eq!(report.len(), 1);
    assert!(report[0].contains("Saved"));
    assert!(dir.0.join("clean.bin").is_file());
    assert!(!dir.0.join("bad.bin").exists());
    assert!(!dir.0.join("missing.bin").exists());
}

#[test]
fn batch_refuses_a_changed_preflight_even_when_image_identity_still_matches() {
    let dir = TempDir::new("batch-stale-preflight");
    let (mut p, _) = fixture(&dir.0);
    let progress = Progress::default();
    let plan = batch::preview(versions(&p), &dir.0, "{n}", &progress).unwrap();
    let mut pack = Pack::new("Addition", Origin::User);
    pack.maps.push(MapDef::new("Coverage", &p.manifest().elements[0].element_id, 0, 3, 1, le_core::DataMode::U8));
    p.save_pack(pack).unwrap();
    let report = write(plan).unwrap();
    assert!(report.iter().all(|line| line.contains("Preview again.")), "{report:?}");
    assert!(!dir.0.join("0001.bin").exists());
}

pub(crate) fn two_memories(dir: &Path) -> Project {
    fn fixture(source: &Path, dest: &Path) {
        fs::create_dir_all(dest).unwrap();
        for entry in fs::read_dir(source).unwrap() {
            let entry = entry.unwrap();
            let to = dest.join(entry.file_name());
            if entry.file_type().unwrap().is_dir() {
                fixture(&entry.path(), &to);
            } else {
                fs::copy(entry.path(), to).unwrap();
            }
        }
    }
    let root = dir.join("two.ltproj");
    fixture(&Path::new(env!("CARGO_MANIFEST_DIR")).join("../le-core/tests/fixtures/two-elements.ltproj"), &root);
    Project::open(&root).unwrap()
}

#[test]
fn batch_review_rebuilds_mirror_partners_from_the_selected_version() {
    use le_core::preflight::{
        Finding,
        mirrors::{End, Rule, Rules},
    };
    let dir = TempDir::new("saved-mirrors");
    let mut p = two_memories(&dir.0);
    let first = p.working(0).unwrap()[0];
    let mut second = p.working(1).unwrap().to_vec();
    let base = p.root_version_id().to_string();
    let end = |i: usize| End { element: p.manifest().elements[i].element_id.clone(), offset: 0 };
    let rules = Rules { schema_version: 1, rules: vec![Rule { name: "Pair".into(), from: end(0), to: end(1), length: 1 }] };
    rules.save(&p, &Rules::read(&p).unwrap()).unwrap();
    second[0] = first;
    let same = p.import_version(&base, 1, second.clone(), VersionProps::named("Same")).unwrap();
    second[0] = first ^ 1;
    let diff = p.import_version(&base, 1, second, VersionProps::named("Diff")).unwrap();
    for (working, saved, expected) in [(first, diff, true), (first ^ 1, same, false)] {
        p.write(1, 0, &[working]).unwrap();
        p.flush().unwrap();
        let hit = versions(&p).into_iter().find(|h| h.version_id == saved && h.element_index == 0).unwrap();
        let plan = batch::preview(vec![hit], &dir.0, "{n}", &Progress::default()).unwrap();
        assert_eq!(plan.items[0].inspection.as_ref().unwrap().report.findings.contains_key(&Finding::MirrorDivergence), expected);
    }
}
