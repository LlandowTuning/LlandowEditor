use super::*;

#[test]
fn non_native_definitions_need_a_ready_converter_and_per_file_consent() {
    let mut h = harness();
    let s = h.state_mut();
    let (fake, services) = le_services::testing::FakeServices::new().shared();
    s.maps.hosted = Some(services);
    for ext in ["csv", "kp", "a2l", "xml", "btp", "xdf"] {
        let path = s.dir.join(format!("test.{ext}"));
        std::fs::write(&path, b"definition").unwrap();
        s.maps.import_file(&path, Some(&s.project), false);
        assert!(s.maps.problem.as_ref().unwrap().contains("No ready map converter"));
        assert!(!s.maps.definition_job.busy());
        s.maps.import_file(&path, Some(&s.project), true);
        assert!(s.maps.definition_job.busy());
        s.maps.definition_job = Default::default();
        assert_eq!(fake.count("ltdef"), 0);
        assert_eq!(fake.count("convert"), 0);
    }
    assert_eq!(s.project.pack_list().count(), 0);
}

#[test]
fn csv_reaches_one_signed_conversion_and_an_undoable_native_preview() {
    let mut h = harness();
    let s = h.state_mut();
    let csv = write_csv(&s.dir);
    let selected = std::fs::read(&csv).unwrap();
    let mut pack = Pack::new("Gateway", Origin::Imported);
    pack.maps.push(MapDef::new("Curve", "e", 0x10, 4, 1, DataMode::U8));
    let target = le_core::ltdef::target_of(s.project.manifest(), &element_of(&s.project), None).unwrap();
    let output = le_core::ltdef::write(&pack, None, target, None).into_bytes();
    let (fake, service) = le_services::testing::FakeServices::new().shared();
    fake.definitions.lock().unwrap().push(Ok(output));
    s.maps.hosted = Some(service);
    s.maps.import_file(&csv, Some(&s.project), true);
    h.run();
    assert_eq!(fake.count("ltdef"), 0);
    assert!(h.query_by_label_contains("send and retain").is_none());
    h.get_by_label("Convert").click();
    // The spinner requests another frame until the worker replies. Waiting
    // for a settled UI here fails if conversion lasts more than four frames.
    for _ in 0..400 {
        h.step();
        if h.state().maps.importing.is_some() || h.state().maps.problem.is_some() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    assert_eq!(fake.count("ltdef csv"), 1);
    assert!(h.state().maps.importing.is_some(), "{:?}", h.state().maps.problem);
    assert_eq!(h.state().project.pack_list().count(), 0);
    std::fs::write(&csv, b"changed after upload").unwrap();
    h.run();
    h.get_by_label("Import").click();
    h.run();
    let s = h.state_mut();
    settle(s);
    let imported = s.project.pack_list().next().unwrap().0;
    assert!(imported.is_source() && imported.origin == Origin::Imported);
    assert_eq!(imported.maps[0].element_id, element_of(&s.project));
    let source = imported.source.as_ref().unwrap();
    assert_eq!(source.format, "WinOLS CSV");
    assert_eq!(source.file_name, "list.csv");
    let provider = source.converter.as_ref().unwrap();
    assert_eq!(provider.source, le_core::provenance::EXTENSION);
    assert_eq!(provider.id, "account-service");
    assert_eq!(provider.version, "definitions.ltdef v1");
    let reopened = Project::open_read_only(s.project.root()).unwrap();
    assert_eq!(import_ui::imported_label(reopened.pack(&imported.pack_id).unwrap()), "list.csv · Llandow Tuning");
    let kept = s.project.attachments().unwrap();
    assert_eq!(std::fs::read(s.project.attachment_path(&kept[0]).unwrap()).unwrap(), selected);
    assert!(s.grid.changes.undo_label().is_some_and(|l| l.starts_with("import")));
    assert_eq!(fake.count("ltdef"), 1);
}

#[test]
fn historical_imports_use_the_saved_filename_or_pack_title_without_guessing_a_provider() {
    let mut pack = Pack::new("Supplier maps", Origin::Imported);
    assert_eq!(import_ui::imported_label(&pack), "Supplier maps");
    le_core::ltdef::record_source(&mut pack, "XDF", "", &[], &[]);
    assert_eq!(import_ui::imported_label(&pack), "Supplier maps · XDF");
    pack.source.as_mut().unwrap().file_name = "folder/boost.xdf".into();
    assert_eq!(import_ui::imported_label(&pack), "boost.xdf");
}

#[test]
fn an_import_follows_only_the_selected_file_and_memory_even_if_all_ids_match() {
    use crate::services::hosted_import::{Output, Reply, Source};
    let review_native = |maps: &mut MapsUi, p: &Project, path: &std::path::Path| {
        let source = Source::new(p, path, 0).unwrap();
        maps.review_result(p, Reply { source, output: Output::Local });
    };

    let mut h = harness();
    let s = h.state_mut();
    s.project = two_elements(&s.dir.join("flash.ltproj"), s.grid.image.data());
    let path = write_native(&s.dir);
    review_native(&mut s.maps, &s.project, &path);
    let first = s.maps.importing.take().unwrap().got.pack;
    s.project.save_pack(first.clone()).unwrap();

    // A second directory contains the same basename, embedded pack ID and maps.
    let dir = s.dir.join("different");
    std::fs::create_dir(&dir).unwrap();
    let copy = dir.join(path.file_name().unwrap());
    std::fs::write(&copy, std::fs::read(&path).unwrap()).unwrap();
    review_native(&mut s.maps, &s.project, &copy);
    let second = s.maps.importing.take().unwrap();
    assert!(second.update.is_none());
    assert_ne!(second.got.pack.owner, first.owner);
    assert_ne!(second.got.pack.pack_id, first.pack_id);
    assert_ne!(second.got.pack.maps[0].map_id, first.maps[0].map_id);
    s.project.save_pack(second.got.pack).unwrap();

    // Even identical images on two separate memories require separate packs.
    let source = Source::new(&s.project, &path, 1).unwrap();
    let output = Output::Local;
    s.maps.review_result(&s.project, Reply { source, output });
    let memory = s.maps.importing.take().unwrap();
    assert!(memory.update.is_none());
    assert_eq!(memory.got.pack.maps[0].element_id, "second");
    assert_ne!(memory.got.pack.owner, first.owner);
    s.project.save_pack(memory.got.pack).unwrap();

    review_native(&mut s.maps, &s.project, &path);
    assert_eq!(s.maps.importing.as_ref().unwrap().update.as_ref(), Some(&first.pack_id));
    h.run();
    h.run();
    h.get_by_label("Cancel").click();
    h.run();
    let s = h.state();
    assert!(s.maps.importing.is_none());
    assert_eq!(s.project.pack_list().count(), 3);
    assert_eq!(s.project.pack(&first.pack_id), Some(&first));
    assert!(s.project.attachments().unwrap().is_empty());
}

#[test]
fn stale_or_ambiguous_source_cannot_replace_a_pack() {
    let mut h = harness();
    let s = h.state_mut();
    let path = write_native(&s.dir);
    review_native(&mut s.maps, &s.project, &path);
    let first = s.maps.importing.as_ref().unwrap().got.pack.clone();
    s.project.save_pack(first.clone()).unwrap();
    h.run();
    let s = h.state_mut();
    assert!(s.maps.importing.is_none());
    assert!(s.project.attachments().unwrap().is_empty());

    let mut duplicate = first.clone();
    duplicate.pack_id = maps::new_id();
    duplicate.maps[0].map_id = maps::new_id();
    s.project.save_pack(duplicate.clone()).unwrap();
    review_native(&mut s.maps, &s.project, &path);
    assert!(s.maps.importing.is_none());
    assert!(s.maps.problem.as_deref().unwrap().contains("unique imported pack"));
    assert_eq!(s.project.pack(&first.pack_id), Some(&first));
    assert_eq!(s.project.pack(&duplicate.pack_id), Some(&duplicate));
    assert!(s.project.attachments().unwrap().is_empty());
}

#[test]
fn sign_out_cancels_a_pending_account_preview() {
    use crate::services::hosted_import::{Output, Reply, Source};
    let mut h = harness();
    let s = h.state_mut();
    let source = Source::new(&s.project, &write_csv(&s.dir), 0).unwrap();
    let output = Output::Native(std::fs::read(write_native(&s.dir)).unwrap());
    s.maps.hosted = Some(le_services::testing::FakeServices::new().shared().1);
    s.maps.review_result(&s.project, Reply { source, output });
    assert!(s.maps.importing.is_some());
    s.maps.hosted = None;
    h.run();
    assert!(h.state().maps.importing.is_none());
    assert_eq!(h.state().project.pack_list().count(), 0);
}

#[test]
fn choose_a_registered_converter_instead_of_an_available_account_for_the_same_file() {
    let mut h = harness();
    let s = h.state_mut();
    let (fake, service) = le_services::testing::FakeServices::new().shared();
    s.maps.hosted = Some(service);
    let path = write_csv(&s.dir);
    let mut pack = Pack::new("CSV", Origin::User);
    pack.maps.push(MapDef::new("Alternative", &element_of(&s.project), 0x10, 2, 1, DataMode::U8));
    let text = le_core::ltdef::export(s.project.manifest(), None, &pack, None).unwrap();
    for name in ["Unavailable", "One", "Two"] {
        let mut converter = le_services::testing::FakeMapConverter::new(&["csv"], true);
        if name == "Two" {
            converter.text = text.clone();
        }
        let info = crate::flow_tests::extension(name, name);
        s.maps.map_registry.add_map_converter(info, std::sync::Arc::new(converter)).unwrap();
    }
    s.maps.map_registry.set_state("Unavailable", le_services::ProviderState::NeedsSignIn { message: "Sign in first.".into() });
    s.maps.import_file(&path, Some(&s.project), true);
    for _ in 0..100 {
        h.step();
        if h.query_by_label("extension Two 1.5").is_some() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    h.run();
    h.get_by_label("Llandow Tuning");
    h.get_by_label("extension One 1.5");
    assert!(h.query_by_label("extension Unavailable 1.5").is_none());
    h.get_by_label("extension Two 1.5").click();
    h.run();
    h.get_by_label("Convert").click();
    for _ in 0..100 {
        h.step();
        if h.state().maps.importing.is_some() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    h.state_mut().maps.cancel_hosted();
    h.run();
    h.get_by_label("Import").click();
    h.run();
    let p = &h.state().project;
    assert_eq!(p.pack_list().count(), 1);
    let pack = p.pack_list().next().unwrap().0;
    assert_eq!(pack.source.as_ref().unwrap().converter.as_ref().unwrap().id, "Two");
    assert_eq!(pack.maps[0].name, "Alternative");
    assert_eq!(fake.count("ltdef"), 0);
}

#[test]
fn local_ltdef_can_target_a_second_original_with_identical_bytes() {
    let mut h = harness();
    let s = h.state_mut();
    s.project = two_elements(&s.dir.join("multi.ltproj"), s.grid.image.data());
    let path = write_native(&s.dir);
    s.maps.import_file(&path, Some(&s.project), false);
    s.maps.cancel_hosted();
    h.run();
    h.get_by_label("Original memory element").click();
    h.run();
    h.get_by_label("EEPROM · 4096 bytes").click();
    h.run();
    h.get_by_label("Review maps").click();
    h.run();
    let imp = h.state().maps.importing.as_ref().unwrap();
    assert_eq!(imp.got.pack.maps[0].element_id, "second");
    assert!(imp.got.pack.source.as_ref().unwrap().converter.is_none());
    accept_placement(&mut h);
    h.get_by_label("Import").click();
    h.run();
    assert_eq!(h.state().project.pack_list().next().unwrap().0.maps[0].element_id, "second");
}
