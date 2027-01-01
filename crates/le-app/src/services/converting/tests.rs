use super::*;
use le_core::maps::{MapDef, Origin, Pack};
use std::fs;

fn purpose(root: &Path) -> Purpose {
    Purpose::New { root: root.to_owned(), destination: None, chips: None }
}

#[test]
fn chip_conversion_takes_the_selected_buffers_without_reopening_either_path() {
    use le_core::formats::chips::{ChipLayout, Order};

    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    // Both paths are unavailable by the time the conversion starts.
    let data = [vec![0x13; 2048], vec![0x28; 2048]];
    let pointers = [data[0].as_ptr(), data[1].as_ptr()];
    let layout = ChipLayout { order: Order::HighEven, low_len: 2048, high_len: 2048 };
    let chips = Some(chips::Source { high: root.join("high.bin"), layout, data });
    let purpose = Purpose::New { root: root.to_owned(), destination: None, chips };
    let job = Incoming::files(vec![root.join("low.bin")], purpose, None).unwrap();
    assert_eq!(job.request.order, Some(Order::HighEven));
    for (index, format) in [Format::Low, Format::High].into_iter().enumerate() {
        assert_eq!(job.request.inputs[index].format, format);
        assert_eq!(job.request.inputs[index].bytes.as_ptr(), pointers[index]);
    }
    let Purpose::New { chips: Some(source), .. } = &job.purpose else { panic!() };
    assert!(source.data.iter().all(Vec::is_empty));
}

#[test]
fn chip_snapshots_still_reject_native_definitions_and_ols_projects() {
    use le_core::formats::chips::{ChipLayout, Order};

    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let definition = definition(String::new());
    for (name, bytes, reason) in [("high.bin", definition, "Choose raw chip data"), ("high.ols", vec![0x28; 2048], "Choose two chip dumps")]
    {
        let layout = ChipLayout { order: Order::LowEven, low_len: bytes.len(), high_len: bytes.len() };
        let chips = Some(chips::Source { high: root.join(name), layout, data: [vec![0x13; bytes.len()], bytes] });
        let purpose = Purpose::New { root: root.to_owned(), destination: None, chips };
        assert!(Incoming::files(vec![root.join("low.bin")], purpose, None).is_err_and(|e| e.contains(reason)));
    }
}

#[test]
fn detected_record_type_reaches_version_alignment_without_enabling_unknown_suffixes_online() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let hex = b":0400000001020304F2\n:00000001FF\n";
    let folder = root.join("test.ltproj");
    let project = Project::create(&folder, "Test", vec![0; hex.len()]).unwrap();
    let version = Purpose::Version {
        root: folder,
        project: project.manifest().project_id.clone(),
        parent: project.versions().original_version_id.clone(),
    };
    let input = root.join("version.bin");
    fs::write(&input, hex).unwrap();
    let job = Incoming::files(vec![input], version, Some(&project)).unwrap();
    assert!(job.account && job.readable);
    assert_eq!(job.request.inputs[0].format, Format::Hex);
    assert_eq!(job.request.inputs[0].bytes.as_slice(), hex);
    assert_eq!(job.request.inputs[1].format, Format::Parent);

    let input = root.join("other.txt");
    fs::write(&input, hex).unwrap();
    let job = Incoming::files(vec![input.clone()], purpose(root), None).unwrap();
    assert!(!job.account && job.readable);
    fs::write(&input, b"plugin-specific data").unwrap();
    let job = Incoming::files(vec![input], purpose(root), None).unwrap();
    assert!(!job.account && !job.readable);
}

fn definition(sha256: String) -> Vec<u8> {
    let mut pack = Pack::new("Fuel", Origin::User);
    pack.author = "Workshop".into();
    pack.maps.push(MapDef::new("Trim", "external", 8, 2, 1, le_core::DataMode::U8));
    ltdef::write(&pack, None, ltdef::Target { length: 32, sha256, ..Default::default() }, None).into_bytes()
}

#[test]
fn large_ols_uses_the_project_budget_for_new_version_and_maps_only() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let folder = root.join("sample.ltproj");
    let project = Project::create(&folder, "Sample", vec![0; 32]).unwrap();
    let path = root.join("large.OLS");
    let file = fs::File::create(&path).unwrap();
    file.set_len((128 << 20) + 1).unwrap();
    let job = Incoming::files(vec![path.clone()], purpose(root), None).unwrap();
    assert!(job.account);
    drop(job);
    let version = Purpose::Version {
        root: folder,
        project: project.manifest().project_id.clone(),
        parent: project.versions().original_version_id.clone(),
    };
    let job = Incoming::files(vec![path.clone()], version, Some(&project)).unwrap();
    assert!(job.account);
    assert_eq!(job.request.inputs[1].format, Format::Parent);
    drop(job);
    let source = hosted_import::Source::new(&project, &path, 0).unwrap();
    assert_eq!(source.bytes.len(), (128 << 20) + 1);
    drop(source);
    file.set_len(le_core::limits::MAX_OLS_BYTES + 1).unwrap();
    assert!(Incoming::files(vec![path.clone()], purpose(root), None).is_err());
    assert!(hosted_import::Source::new(&project, &path, 0).is_err());
    let regular = root.join("large.bin");
    fs::File::create(&regular).unwrap().set_len((64 << 20) + 1).unwrap();
    assert!(Incoming::files(vec![regular], purpose(root), None).is_err());
}

#[test]
fn project_import_reviews_history_and_requires_selected_parents() {
    use egui_kittest::kittest::{NodeT, Queryable};
    use le_services::project_import::{HistoryEntry, VersionDates};

    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("example.ols");
    let mut source = b"test".to_vec();
    let mut proposal = Proposal { element: "image".into(), ..Default::default() };
    proposal.project_comment = "Project overview".into();
    // The child precedes its parent in the source file.
    for (byte, name, comment, parent) in [(1, "Factory", "", None), (2, "Fine trim", "Follow-up", Some(2)), (3, "Stage", "", None)] {
        let bytes = vec![byte; 32];
        let offset = source.len();
        source.extend_from_slice(&bytes);
        proposal.images.push(Image {
            index: 0,
            offset: Some(offset),
            sha256: fsio::sha256_hex(&bytes),
            bytes,
            layout: None,
            placements: vec![],
        });
        proposal.history.push(HistoryEntry { offset, name: name.into(), comment: comment.into(), parent });
        proposal.version_dates.push(VersionDates { offset, created: 1_704_067_200 + u32::from(byte), changed: 1_704_067_209 });
    }
    proposal.definition = Some(definition(proposal.images[0].sha256.clone()));
    fs::write(&path, source).unwrap();
    let mut incoming = Incoming::files(vec![path], purpose(dir.path()), None).unwrap();
    incoming.request.retain_inputs = true;
    incoming.request.responsibility_accepted = true;
    proposal.check(&incoming.request).unwrap();
    incoming.running = Some(Background::finished(Ok(Converted { proposal, titles: vec![], chips: None })));

    let (_, services) = le_services::testing::FakeServices::new().shared();
    let registry = ServiceRegistry::new();
    let mut h = egui_kittest::Harness::builder().with_size([1080., 800.]).with_context_setup(crate::theme::apply).build_ui_state(
        move |ui, incoming: &mut Incoming| {
            assert!(!incoming.show(ui.ctx(), Some(services.clone()), None, &registry).unwrap());
        },
        incoming,
    );
    h.run();
    assert_eq!(h.state().selected, Some(0));
    assert_eq!(h.state().include, [false, true, true]);
    assert!(h.state().maps);
    assert!(h.get_by_label("Continue").accesskit_node().is_disabled());
    h.get_by_label("Include Fine trim under Stage");
    h.get_by_label("Created 2024-01-01 00:00:02 UTC · Changed 2024-01-01 00:00:09 UTC");
    assert!(h.query_by_label("Project overview").is_none());
    h.get_by_label("Project comment").click();
    h.run();
    h.get_by_label("Project overview");
    assert!(h.query_by_label("Follow-up").is_none());
    h.get_by_label("Comment for Fine trim").click();
    h.run();
    h.get_by_label("Follow-up");

    let review = "I reviewed the selections, omissions and warnings";
    h.get_by_label(review).click();
    h.run();
    assert!(!h.get_by_label("Continue").accesskit_node().is_disabled());
    assert!(h.query_by_label("Include Stage under Factory").is_none());
    h.get_by_label("Include Stage at top level").click();
    h.run();
    assert!(!h.state().reviewed);
    h.get_by_label(review).click();
    h.run();
    assert!(h.state().reviewed);
    assert!(h.get_by_label("Continue").accesskit_node().is_disabled());

    h.get_by_label_contains("Slot 2 at 0x24 · Fine trim").click();
    h.run();
    assert_eq!(h.state().selected, Some(1));
    assert_eq!(h.state().include, [false; 3]);
    assert!(!h.state().maps);
    assert!(h.query_by_label("Include Stage at top level").is_none());
    h.get_by_label(review).click();
    h.run();
    assert!(!h.get_by_label("Continue").accesskit_node().is_disabled());
    h.get_by_label_contains("Slot 1 at 0x4 · Factory").click();
    h.run();
    assert_eq!(h.state().include, [false, true, true]);
    assert!(h.state().maps && !h.state().reviewed);
}

#[test]
fn local_ltdef_stays_out_of_the_request_and_keeps_the_reviewed_source() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let bin = root.join("original.bin");
    let path = root.join("fuel.LTDEF");
    let image = vec![37u8; 32];
    let bytes = definition(fsio::sha256_hex(&image));
    fs::write(&path, &bytes).unwrap();
    fs::write(&bin, &image).unwrap();
    let mut incoming = Incoming::files(vec![path.clone(), bin.clone()], purpose(root), None).unwrap();
    assert_eq!(incoming.paths, [bin]);
    assert_eq!(incoming.request.inputs.len(), 1);
    assert_eq!(incoming.request.inputs[0].format, Format::Bin);
    assert_eq!(*incoming.request.inputs[0].bytes, image);
    incoming.select_original().unwrap();
    assert!(incoming.local_notes.iter().any(|s| s.contains("SHA-256")));
    let local = incoming.local.take().unwrap();
    let other = root.join("other.bin");
    fs::write(&other, [38; 32]).unwrap();
    let mut mismatch = Incoming::files(vec![path.clone(), other], purpose(root), None).unwrap();
    assert!(mismatch.select_original().is_err());
    assert!(mismatch.running.is_none());

    let folder = root.join("reviewed.ltproj");
    let mut project = Project::create(&folder, "Reviewed", image.clone()).unwrap();
    let owner = hosted_import::Source::new(&project, &path, 0).unwrap().owner();
    fs::write(&path, b"changed after review").unwrap();
    local.apply(&mut project, &image).unwrap();
    drop(project);
    let project = Project::open_read_only(&folder).unwrap();
    let pack = project.pack_list().next().unwrap().0;
    assert_eq!(pack.owner.as_ref(), Some(&owner));
    assert!(pack.is_source());
    assert_eq!(pack.origin, Origin::Imported);
    assert_eq!(pack.author, "Workshop");
    assert_eq!(pack.maps[0].element_id, project.active_element().element_id);
    let source = pack.source.as_ref().unwrap();
    assert_eq!(source.file_name, "fuel.LTDEF");
    assert!(source.converter.is_none());
    let file = project.attachments().unwrap().into_iter().find(|a| a.is_map_list()).unwrap();
    assert_eq!(fs::read(project.attachment_path(&file).unwrap()).unwrap(), bytes);
}

#[test]
fn project_companions_are_exclusive_and_only_real_csv_uses_online_conversion() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let bin = root.join("original.bin");
    let csv = root.join("fuel.csv");
    let path = root.join("fuel.ltdef");
    fs::write(&bin, [0u8; 32]).unwrap();
    fs::write(&csv, b"Name;Address\nFuel;10").unwrap();
    let bytes = definition(String::new());
    fs::write(&path, &bytes).unwrap();
    let incoming = Incoming::files(vec![csv.clone(), bin.clone()], purpose(root), None).unwrap();
    assert_eq!(incoming.request.inputs.last().unwrap().format, Format::Csv);
    assert!(incoming.local.is_none());
    assert!(Incoming::files(vec![path.clone()], purpose(root), None).is_err());
    assert!(Incoming::files(vec![bin.clone(), path.clone(), csv.clone()], purpose(root), None).is_err());
    fs::write(&csv, &bytes).unwrap();
    assert!(Incoming::files(vec![bin.clone(), path, csv.clone()], purpose(root), None).is_err());
    let incoming = Incoming::files(vec![csv, bin], purpose(root), None).unwrap();
    assert_eq!(incoming.request.inputs.len(), 1);
    let notes = incoming.local.as_ref().unwrap().review("image", &[0; 32]).unwrap();
    assert!(notes.iter().any(|s| s.contains("length only")));
}

#[test]
fn the_built_in_reader_names_the_release_it_was_built_as() {
    assert_eq!(providers::Registered::built_in().file.version, crate::BUILD);
}
