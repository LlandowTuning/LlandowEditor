use super::*;
use le_core::index::keys;

#[test]
fn reviewed_properties_prefill_editable_fields_and_respect_clears_on_submit() {
    let mut form = NewProjectDialog::new("fixture.ols".into(), vec![0; 16], std::env::temp_dir(), None);
    form.details.values.insert(keys::MAKE, "Filename hint".into());
    form.reviewed_properties(
        BTreeMap::from([
            ("VehicleProducer".into(), "Reviewed make".into()),
            ("VehicleModel".into(), "Reviewed model".into()),
            ("EngineDisplacement".into(), "2.0L".into()),
            ("EcuBuild".into(), "EC01".into()),
            ("Other".into(), "Retained".into()),
        ]),
        true,
    );
    assert_eq!(form.name, "fixture");
    assert_eq!(form.details.get(keys::MAKE), "Reviewed make");
    assert_eq!(form.details.get(keys::MODEL), "Reviewed model");
    assert_eq!(form.details.get(keys::DISPLACEMENT), "2000");
    assert_eq!(form.details.get(keys::ECU_MODEL), "EC01");
    form.details.values.insert(keys::MAKE, "  My make  ".into());
    form.details.values.insert(keys::MODEL, String::new());
    form.details.values.insert(keys::NOTES, "Existing note".into());
    let mut properties = form.submitted_properties();
    assert_eq!(properties[keys::MAKE], "My make");
    assert_eq!(properties[keys::MODEL], "");
    assert_eq!(properties["source.VehicleProducer"], "Reviewed make");
    assert_eq!(properties["source.VehicleModel"], "Reviewed model");
    assert_eq!(properties["source.Other"], "Retained");
    assert!(properties[keys::NOTES].contains("Existing note"));
    assert!(properties[keys::NOTES].contains("fixture.ols"));
    properties.remove(keys::MODEL);
    keys::apply_source_properties(&mut properties);
    assert!(!properties.contains_key(keys::MODEL));
}

#[cfg(feature = "render-tests")]
#[test]
fn render_project_new() {
    let Some(dir) = std::env::var_os("LT_RENDER_DIR") else { return };
    let mut form = NewProjectDialog::new("golf-original.bin".into(), vec![0; 2_097_152], r"C:\Projects".into(), None);
    form.details.prefill(vec![
        (keys::MAKE, "Volkswagen".into()),
        (keys::MODEL, "Golf GTD".into()),
        (keys::SERIES, "Mk7".into()),
        (keys::BUILD_YEAR, "2015".into()),
        (keys::ENGINE_CODE, "CUNA".into()),
        (keys::VIN, "WVWZZZAUZFW000001".into()),
    ]);
    let mut h = egui_kittest::Harness::builder().with_size([900., 700.]).with_context_setup(crate::theme::apply).build_ui_state(
        |ui, form: &mut NewProjectDialog| {
            let _ = form.show(ui.ctx());
        },
        form,
    );
    h.run();
    h.render().unwrap().save(PathBuf::from(dir).join("project-new.png")).unwrap();
}

#[test]
fn the_name_follows_the_details_until_typed() {
    let root = std::env::temp_dir().join("lt-newproj-no-such-root");
    let mut d = NewProjectDialog::new(PathBuf::from("bins").join("boot read.bin"), vec![0; 16], root.clone(), None);
    assert_eq!(d.derived_name(), "boot read");
    *d.details.values.get_mut(keys::MAKE).unwrap() = "Volvo".into();
    *d.details.values.get_mut(keys::MODEL).unwrap() = "V70".into();
    *d.details.values.get_mut(keys::ECU_SOFTWARE).unwrap() = "1037359305".into();
    assert_eq!(d.derived_name(), "Volvo V70 1037359305");
    d.name = "Volvo V70 / boot".into();
    assert_eq!(d.folder(), root.join("Volvo V70 _ boot.ltproj"));
}

#[test]
fn opening_a_file_before_sign_in_identifies_it_once_without_hiding_the_form() {
    let ctx = egui::Context::default();
    let (fake, services) = le_services::testing::FakeServices::new().shared();
    let mut d = NewProjectDialog::from_file(
        "read_WVWZZZAUZFW000001.bin".into(),
        vec![0; 32],
        std::env::temp_dir(),
        Some(services.clone()),
        false,
        &ctx,
    );
    assert!(d.form && d.waiting_for_session && d.ident.is_none() && d.vin.is_none());
    d.details.values.insert(keys::MAKE, "Chosen".into());
    d.update_session(Some(services.clone()), false, &ctx);
    assert_eq!(fake.count(""), 0);
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    loop {
        d.update_session(Some(services.clone()), true, &ctx);
        d.poll();
        assert!(d.form);
        if d.outcome.is_some() && d.vin_answer.is_some() {
            break;
        }
        assert!(std::time::Instant::now() < deadline);
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    for online in [true, false, true] {
        d.update_session(Some(services.clone()), online, &ctx);
    }
    let dir = crate::services::extensions::tests::TempDir::new("ident-element");
    let created = le_core::project::Project::create_with_element(
        &dir.0.join("read.ltproj"),
        "read",
        d.bytes.clone(),
        None,
        BTreeMap::new(),
        d.element.clone(),
    )
    .unwrap();
    assert_eq!(fake.count(&format!("identify {}", created.active_element().element_id)), 1);
    assert_eq!(fake.count("lookup_vin"), 1);
    assert_eq!(d.details.get(keys::MAKE), "Chosen");
    assert!(!d.waiting_for_session && d.ident.is_none());
}

#[test]
fn delayed_sign_in_skips_a_changed_or_cleared_vin_hint() {
    let ctx = egui::Context::default();
    for value in ["WBA1T12000V000002", ""] {
        let (fake, services) = le_services::testing::FakeServices::new().shared();
        let mut d = NewProjectDialog::from_file(
            "read_WVWZZZAUZFW000001.bin".into(),
            vec![0; 32],
            std::env::temp_dir(),
            Some(services.clone()),
            false,
            &ctx,
        );
        assert_eq!(d.details.get(keys::VIN), "WVWZZZAUZFW000001");
        d.details.values.insert(keys::VIN, value.into());
        d.update_session(Some(services), true, &ctx);
        assert!(d.ident.is_some() && d.vin.is_none());
        assert_eq!(fake.count("lookup_vin"), 0);
    }
}

#[test]
fn a_late_vin_answer_does_not_fill_a_different_vehicle() {
    for value in ["WBA1T12000V000002", ""] {
        let (running, _ident) = Running::pending();
        let mut dialog = NewProjectDialog::new("read_WVWZZZAUZFW000001.bin".into(), vec![0; 16], std::env::temp_dir(), Some(running));
        let pending = dialog.vin_pending();
        dialog.show_form();
        dialog.details.values.insert(keys::VIN, value.into());
        pending
            .send(VinLookup::Found(le_services::vin::VinVehicle {
                vin: "WVWZZZAUZFW000001".into(),
                model: "Golf".into(),
                ..Default::default()
            }))
            .unwrap();
        dialog.poll();
        assert_eq!(dialog.details.get(keys::VIN), value);
        assert_eq!(dialog.details.get(keys::MODEL), "");
        assert!(matches!(dialog.vin_answer, Some(VinLookup::Unavailable { .. })));
    }
}

#[test]
fn it_waits_for_identification_then_fills_from_the_name_and_keeps_its_size() {
    use egui_kittest::kittest::Queryable;
    let root = std::env::temp_dir().join("lt-newproj-no-such-root");
    let bin = PathBuf::from(r"reads\CD34EFG\vag_continental_simos18.1_obd_virtualmaps_wvwzzzauzfw000001_20261126181047.bin");
    let (running, answer) = Running::pending();
    let mut d = NewProjectDialog::new(bin, vec![0; 64], root, Some(running));
    let vin = d.vin_pending();
    let mut h =
        egui_kittest::Harness::builder().with_size(egui::vec2(1400.0, 1000.0)).with_context_setup(crate::theme::apply).build_ui_state(
            |ui, d: &mut NewProjectDialog| {
                let _ = d.show(ui.ctx());
            },
            d,
        );
    h.step();
    h.step();
    h.get_by_label("Processing file…");
    assert!(h.query_by_label("Vehicle").is_none(), "no form before identification answers");
    answer.send(Outcome::Unknown { raw: serde_json::json!({ "status": "unknown" }) }).unwrap();
    h.step();
    h.step();
    h.get_by_label("Looking up VIN WVWZZZAUZFW000001…");
    assert!(h.query_by_label("Processing file…").is_none(), "identification answered");
    let car = le_services::vin::VinVehicle {
        vin: "WVWZZZAUZFW000001".into(),
        make: "Volkswagen".into(),
        model: "Golf".into(),
        model_series: "Mk7".into(),
        model_year: Some(2015),
        ..Default::default()
    };
    vin.send(VinLookup::Found(car)).unwrap();
    h.run();
    h.run();
    h.get_by_label_contains("Vehicle from the VIN: Volkswagen Golf Mk7 2015");
    assert_eq!(h.state().details.get(keys::MODEL), "Golf");
    assert_eq!(h.state().details.get(keys::BUILD_YEAR), "2015");
    let s = h.state();
    assert_eq!(s.details.get(keys::VIN), "WVWZZZAUZFW000001");
    assert_eq!(s.details.get(keys::MAKE), "Volkswagen");
    assert_eq!(s.details.get(keys::ECU_MAKER), "Continental");
    assert_eq!(s.details.get(keys::ECU_MODEL), "Simos 18.1");
    h.get_by_label_contains("From the file name: VIN WVWZZZAUZFW000001");
    let on_vehicle = h.get_by_label("Create").rect();
    h.get_by_label("Notes").click();
    h.run();
    h.run();
    let on_notes = h.get_by_label("Create").rect();
    assert_eq!(on_vehicle, on_notes, "the dialog does not change size between tabs");
}

#[test]
fn creating_a_project_keeps_reviewed_identification_fields_blank() {
    let dir = tempfile::tempdir().unwrap();
    let (running, reply) = Running::pending();
    let mut d = NewProjectDialog::new("read.bin".into(), vec![0; 64], dir.path().to_owned(), Some(running));
    reply
        .send(Outcome::Unknown { raw: serde_json::json!({"status":"unknown","evidence":[{"kind":"BoschSoftware","value":"1037359462"}]}) })
        .unwrap();
    d.poll();
    let detected = d.details.get(keys::ECU_SOFTWARE).to_string();
    d.details.values.insert(keys::ECU_SOFTWARE, String::new());
    let r = d.request(dir.path().join("x.ltproj"));
    let mut p = le_core::project::Project::create_with_element(&r.folder, &r.name, r.bytes, r.layout, r.properties, r.element).unwrap();
    let before = p.manifest().properties.get(keys::ECU_SOFTWARE).cloned();
    crate::services::ident::apply_reviewed(&mut p, r.outcome.as_ref().unwrap()).unwrap();

    assert_eq!(detected, "1037359462");
    assert!(before.is_none());
    assert!(!p.manifest().properties.contains_key(keys::ECU_SOFTWARE));
    assert!(p.identity().is_some());
}

#[test]
fn a_file_that_looks_badly_read_is_said_on_the_form() {
    use egui_kittest::kittest::{NodeT, Queryable};
    let form = NewProjectDialog::new("read.bin".into(), vec![0; 4096], std::env::temp_dir(), None);
    let mut h = egui_kittest::Harness::builder().with_size([900., 700.]).with_context_setup(crate::theme::apply).build_ui_state(
        |ui, form: &mut NewProjectDialog| {
            let _ = form.show(ui.ctx());
        },
        form,
    );
    crate::project::read_check::tests::run_until(&mut h, |form| form.read_check.done());
    assert!(h.query_by_label_contains("The whole file is the byte 00 (4 KiB).").is_some());
    assert!(!h.get_by_label("Create").accesskit_node().is_disabled(), "it only warns");
}
