use super::*;
use crate::{checksum_ui::ChecksumWindow, grid::HexGrid};
use le_core::maps::{AxisSource, MapDef, Origin, Pack};
use le_core::{DataMode, Image};
use le_services::{identify::Outcome, queue::Queue};

#[test]
fn moving_only_an_axis_and_renaming_a_map_invalidates_the_comparison() {
    let mut h = harness();
    let s = h.state_mut();
    // The only changed bytes are 16..19. The cell addresses never move.
    let id = s.project.save_version(VersionProps::named("Changed")).unwrap();
    let element = &s.project.manifest().elements[0].element_id;
    let mut pack = Pack::new("Test", Origin::User);
    let mut map = MapDef::new("First name", element, 128, 3, 2, DataMode::U8);
    let source = |address| AxisSource::Memory { address, storage: DataMode::U8, signed: false, factor: 1., offset: 0., formula: None };
    map.x_axis.source = source(32);
    pack.maps.push(map);
    s.project.save_pack(pack.clone()).unwrap();
    assert!(s.ui.comparison(&s.project, &id).result.as_ref().unwrap().is_empty());
    pack.maps[0].x_axis.source = source(16);
    s.project.save_pack(pack.clone()).unwrap();
    assert_eq!(s.ui.comparison(&s.project, &id).result.as_ref().unwrap()[0].name, "First name");
    pack.maps[0].name = "New name".into();
    s.project.save_pack(pack.clone()).unwrap();
    assert_eq!(s.ui.comparison(&s.project, &id).result.as_ref().unwrap()[0].name, "New name");
    s.project.set_pack_enabled(&pack.pack_id, false).unwrap();
    assert!(s.ui.comparison(&s.project, &id).result.as_ref().unwrap().is_empty());
    s.project.set_pack_enabled(&pack.pack_id, true).unwrap();
    assert_eq!(s.ui.comparison(&s.project, &id).result.as_ref().unwrap().len(), 1);
    pack.maps[0].x_axis.source = source(32);
    s.project.save_pack(pack).unwrap();
    assert!(s.ui.comparison(&s.project, &id).result.as_ref().unwrap().is_empty());
}

#[test]
fn filtering_tracks_changes_to_existing_rows_and_the_original_import_source() {
    let mut h = with_import(egui::vec2(800., 600.));
    let s = h.state_mut();
    s.ui.filter = Filter::Imported;
    assert_eq!(s.ui.shown_names(&s.project), ["Road test"]);
    let id = s.ui.selected.clone().unwrap();
    s.project.set_version_properties(&id, VersionProps::named("Renamed")).unwrap();
    assert_eq!(s.ui.shown_names(&s.project), ["Renamed"]);
    s.project.set_property(le_core::index::keys::IMPORT_SOURCE, "original.bin").unwrap();
    assert_eq!(s.ui.shown_names(&s.project), ["Original", "Renamed"]);
    s.ui.search = "original.bin".to_owned();
    assert_eq!(s.ui.shown_names(&s.project), ["Original"]);
}

pub(super) fn matched(hardware: &str) -> Outcome {
    Outcome::from_saved(&serde_json::json!({"status":"matched", "identity":{"maker":"Synthetic", "hardware":hardware}})).unwrap()
}

#[test]
fn an_import_shows_its_pending_request_and_the_returned_ecu_mismatch() {
    let mut h = with_import(egui::vec2(1140., 760.));
    let s = h.state_mut();
    let id = s.ui.selected.clone().unwrap();
    let mut queue = Queue::load(None);
    let grid = HexGrid::new(Image::new(vec![0; 4096]));
    let checks = ChecksumWindow::default();
    crate::services::ident::apply(&mut s.project, &matched("AA123")).unwrap();
    crate::services::ident::queue_version(&mut queue, &s.project, &id);
    s.ui.observe(Some(&s.project), &queue, &grid, &checks);
    h.run();
    h.get_by_label("Identification pending");
    let s = h.state_mut();
    let key = queue.entries()[0].key();
    queue.cancel(&key);
    crate::services::ident::apply_version(&mut s.project, &id, &matched("BB987")).unwrap();
    s.ui.refresh();
    s.ui.observe(Some(&s.project), &queue, &grid, &checks);
    h.run();
    assert!(h.query_by_label("Identification pending").is_none());
    h.get_by_label_contains("different ECU");
    h.get_by_label_contains("ECU identified");
    let s = h.state_mut();
    s.ui.select(s.project.root_version_id());
    h.run();
    h.get_by_label_contains("AA123");
    assert!(h.query_by_label_contains("different ECU").is_none());
}

#[test]
fn an_export_with_edits_is_not_a_report_for_the_saved_version() {
    use le_core::project::receipts::{ChecksumMethodUse, ExportDone};
    let mut h = harness();
    let s = h.state_mut();
    let out = s._dir.join("check.bin");
    let methods = [ChecksumMethodUse {
        block: "Block 1".to_owned(),
        method_id: "test".to_owned(),
        method_version: "1".to_owned(),
        state: "wrong".to_owned(),
        provider: None,
    }];
    let record = |p: &mut Project, image: &[u8]| {
        std::fs::write(&out, image).unwrap();
        p.record_export(ExportDone {
            file: &out,
            format: "Binary",
            base_address: 0,
            element: 0,
            image,
            confirmed: true,
            user: "",
            checksum_methods: &methods,
        })
        .unwrap();
    };
    let image = s.project.working(0).unwrap().to_owned();
    let root = s.project.root_version_id().to_owned();
    record(&mut s.project, &image);
    let side = Side::read(&s.project);
    let element = s.project.manifest().elements[0].element_id.clone();
    assert!(side.recorded_checks(s.project.version(&root).unwrap(), &element).is_none());
    let id = s.project.save_version(VersionProps::named("Saved")).unwrap();
    record(&mut s.project, &image);
    s.ui.open = true;
    s.ui.select(&id);
    h.run();
    h.run();
    h.get_by_label("Export report");
    h.get_by_label_contains("Checks at export").click();
    h.run();
    h.get_by_label_contains("Block 1 · wrong");
    h.state_mut().ui.select(&root);
    h.run();
    assert!(h.query_by_label("Export report").is_none());
}

#[test]
fn a_live_verification_is_bound_to_the_selected_bytes_and_expires_on_edit() {
    use le_core::checksum::{Algorithm, Block, ChecksumsFile, Complement, Order, Storage, SumSpec};
    use le_core::edit::{Op, Source};
    let mut h = harness();
    let s = h.state_mut();
    let mut file = ChecksumsFile::new();
    file.blocks.push(Block::new(
        "Synthetic",
        Algorithm::Sum(SumSpec::new(1, 8, Complement::None, Order::Big)),
        vec![0..8],
        Storage { offset: 8, order: Order::Big, with_complement: false },
    ));
    le_core::project::checksums::save(s.project.root(), &file).unwrap();
    let mut checks = ChecksumWindow::default();
    checks.load(Some(&s.project));
    let mut grid = HexGrid::new(Image::new(vec![0; 4096]));
    let queue = Queue::load(None);
    let other = s.project.save_version(VersionProps::named("With changes")).unwrap();
    let root = s.project.root_version_id().to_owned();
    let registry = le_services::ServiceRegistry::default();
    let names = BTreeMap::new();
    checks.verify(&egui::Context::default(), &grid, Some(&s.project), crate::services::providers::Providers::new(&registry, &names));
    s.ui.open = true;
    s.ui.select(&root);
    s.ui.observe(Some(&s.project), &queue, &grid, &checks);
    h.run();
    h.run();
    h.get_by_label("1 of 1 verified");
    h.state_mut().ui.select(&other);
    h.run();
    h.get_by_label("No results");
    let s = h.state_mut();
    s.ui.select(&root);
    grid.run_op(Op::Set(1.), Source::Current);
    s.ui.observe(Some(&s.project), &queue, &grid, &checks);
    h.run();
    h.get_by_label("No results");
}

#[test]
fn version_integrity_tracks_memory_even_when_original_hashes_are_identical() {
    use le_core::checksum::{Algorithm, Block, ChecksumsFile, Complement, Order, Storage, SumSpec};
    use le_core::project::receipts::{ChecksumMethodUse, ExportDone};
    use le_core::project::{MANIFEST, VERSIONS, checksums};
    use std::fs;

    let mut h = harness();
    let s = h.state_mut();
    let path = s._dir.join("memories.ltproj");
    let image = vec![0u8; 4096];
    let p = Project::create(&path, "Memories", image.clone()).unwrap();
    let mut manifest = p.manifest().clone();
    let mut versions = p.versions().clone();
    drop(p);
    let mut second = manifest.elements[0].clone();
    let primary = second.element_id.clone();
    second.element_id = "second".into();
    second.name = "EEPROM".into();
    second.regions[0].region_id = le_core::maps::new_id();
    let elements = &mut versions.versions[0].elements;
    elements.insert(second.element_id.clone(), elements[&primary].clone());
    manifest.elements.push(second);
    fs::write(path.join("elements/second.bin"), &image).unwrap();
    fs::write(path.join(VERSIONS), serde_json::to_vec(&versions).unwrap()).unwrap();
    fs::write(path.join(MANIFEST), serde_json::to_vec(&manifest).unwrap()).unwrap();
    s.project = Project::open(&path).unwrap();
    let mut pack = Pack::new("Tables", Origin::User);
    pack.maps.push(MapDef::new("Flash table", &primary, 16, 3, 2, DataMode::U8));
    pack.maps.push(MapDef::new("EEPROM table", "second", 16, 3, 2, DataMode::U8));
    s.project.save_pack(pack).unwrap();

    // Only Flash has a verified block for the bytes shared by both Originals.
    let mut config = ChecksumsFile::new();
    config.blocks.push(Block::new(
        "Flash sum",
        Algorithm::Sum(SumSpec::new(1, 8, Complement::None, Order::Big)),
        std::iter::once(0..8).collect(),
        Storage { offset: 8, order: Order::Big, with_complement: false },
    ));
    checksums::save(&path, &config).unwrap();
    let mut checks = ChecksumWindow::default();
    checks.load(Some(&s.project));
    let grid = HexGrid::new(Image::new(image));
    let registry = le_services::ServiceRegistry::default();
    checks.verify(
        &egui::Context::default(),
        &grid,
        Some(&s.project),
        crate::services::providers::Providers::new(&registry, &Default::default()),
    );
    s.ui.observe(Some(&s.project), &Queue::load(None), &grid, &checks);
    let root = s.project.root_version_id().to_owned();
    s.ui.open = true;
    s.ui.select(&root);
    h.run();
    h.run();
    h.get_by_label("1 of 1 verified");
    assert!(h.state_mut().project.set_active_index(1));
    h.run();
    h.get_by_label("Memory · EEPROM");
    h.get_by_label("No results");

    // Same version, same offsets, different hashes, sums, maps and reports.
    let s = h.state_mut();
    s.project.write(1, 16, &[7]).unwrap();
    let changed = s.project.save_version(VersionProps::named("Changed EEPROM")).unwrap();
    let bytes = s.project.working(1).unwrap().to_vec();
    let out = s._dir.join("eeprom.bin");
    fs::write(&out, &bytes).unwrap();
    let r = s
        .project
        .record_export(ExportDone {
            file: &out,
            format: "Binary",
            base_address: 0,
            element: 1,
            image: &bytes,
            confirmed: true,
            user: "",
            checksum_methods: &[ChecksumMethodUse {
                block: "EEPROM sum".into(),
                method_id: "test".into(),
                method_version: "1".into(),
                provider: None,
                state: "wrong".into(),
            }],
        })
        .unwrap();
    s.ui.refresh();
    s.ui.select(&changed);
    let second = s.ui.comparison(&s.project, &changed);
    assert_eq!(second.sum.as_ref().unwrap().sum, 7);
    assert_eq!(second.result.as_ref().unwrap()[0].name, "EEPROM table");
    h.run();
    h.get_by_label(short_hash(&r.image_sha256));
    h.get_by_label("Export report");
    let s = h.state_mut();
    assert!(s.project.set_active_index(0));
    let first = s.ui.comparison(&s.project, &changed);
    assert_eq!(first.sum.as_ref().unwrap().sum, 0);
    assert!(first.result.as_ref().unwrap().is_empty());
    h.run();
    assert!(h.query_by_label("Export report").is_none());
}
