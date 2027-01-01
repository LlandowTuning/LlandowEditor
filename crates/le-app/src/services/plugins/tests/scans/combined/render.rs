//! Full editor snapshots using generated data and the fake account only.
use super::*;
use crate::services::extensions::tests::TempDir;

#[test]
fn render_map_recognition() {
    let dir = TempDir::new("render-map-recognition");
    let out = std::env::var_os("LT_RENDER_DIR").map(PathBuf::from).unwrap_or_else(std::env::temp_dir);
    std::fs::create_dir_all(&out).unwrap();
    let mut image = vec![0xff; 65536];
    image[..12].copy_from_slice(&[0x02, 0x00, 0x32, 0x30, 0x02, 0x01, 0x20, 0x00, 0x03, 0x00, 0x01, 0xff]);
    image[0x78..0x80].copy_from_slice(&[5, 6, 3, 0x52, 3, 0x5c, 3, 0x48]);
    image[0x400..0x420].fill(0);
    plant_table(&mut image);
    let project = Project::create(&dir.0.join("Example.ltproj"), "Example", image.clone()).unwrap();
    let element = project.active_element().element_id.clone();
    let mut app = crate::tests::app(&egui::Context::default());
    app.session.managed = true;
    app.session.secondary = true;
    app.session.saw_account = true;
    app.install_draft(project, std::time::Instant::now(), None, None, false);
    let mut registry = ServiceRegistry::new();
    registry.add_detector(extension("structural-test", "Structure scan"), Arc::new(Structure)).unwrap();
    registry.add_detector(extension(ID, "Combined public lookup"), Arc::new(PublicLookup)).unwrap();
    let (additional, calls) = FakeDetector::new(answer(vec![ProposedMap::new("Fuel correction", 0x3000, 6, 2, Storage::U16HiLo)]));
    registry.add_detector(extension("additional", "Additional detector"), additional).unwrap();
    app.plugins.provide_for_test(registry);
    let mut fake = FakeServices::new();
    fake.identification_detector = Some(ID);
    let (fake, services) = fake.shared();
    for (i, (id, names)) in [("named", ["Torque limiter", "Boost target", "Torque to IQ"]), ("shape", ["Table 1", "Table 2", "Table 3"])]
        .into_iter()
        .enumerate()
    {
        let maps = names
            .into_iter()
            .enumerate()
            .map(|(j, name)| {
                let address = (0x1000 + 0x1000 * i + 0x200 * j) as u64;
                let mut map = ProposedMap::new(name, address, 8, 4, Storage::U16HiLo);
                map.folder = if i == 0 { "Confirmed".into() } else { "Potential".into() };
                map
            })
            .collect();
        fake.identification_offers.lock().unwrap().insert(id.to_owned(), answer(maps).unwrap());
    }
    fake.identifications.lock().unwrap().push(Outcome::Matched {
        identity: Default::default(),
        raw: json!({
            "sha256": le_core::project::fsio::sha256_hex(&image),
            "elementId": element,
            "ecu": {"manufacturer": "Example", "type": "Q1"},
            "mapSetStates":{"identified":"ready","possible":"ready","tables":"ready"},
            "tables":{"state":"ready","maps":[],"dtcs":[{"code":"P0101","group":"Sample","state":"enabled"}]},
            "mapOffers":[{"kind":"confirmed","id":"named","count":3},{"kind":"potential","id":"shape","count":3}]
        }),
    });
    let account = TestAccount { state: Arc::new(Mutex::new(ProviderState::Ready)), services };
    app.application.attach(Guarded::new(Box::new(account)), &app.ctx);
    let mut h = crate::test_harness()
        .with_size([1280., 800.])
        .with_context_setup(crate::theme::apply)
        .build_ui_state(|ui, app: &mut crate::EditorWindow| app.frame(ui, None), app);
    h.input_mut().viewports.get_mut(&egui::ViewportId::ROOT).unwrap().native_pixels_per_point = Some(1.5);
    let capture = |h: &mut Harness<'_, crate::EditorWindow>, name: &str| {
        for _ in 0..8 {
            h.step();
        }
        let frame = h.render().expect("a graphics adapter");
        assert_eq!(frame.dimensions(), (1920, 1200));
        frame.save(out.join(name)).unwrap();
    };
    capture(&mut h, "maps-empty.png");
    assert_eq!(fake.count("identify_with_maps"), 0);
    h.get_by_label("Quick find maps").click();
    for _ in 0..250 {
        h.step();
        if h.query_by_label("Sync map packs").is_some() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(4));
    }
    h.get_by_label("7 maps");
    h.get_by_label("Detector results");
    assert_eq!(calls.lock().unwrap().calls, 1);
    capture(&mut h, "maps-recognition.png");
    h.get_by_label("Sync map packs").click();
    capture(&mut h, "maps-populated.png");
    assert_eq!(h.state().project.as_ref().unwrap().pack_list().count(), 3);
    h.get_by_label("Saved DTC table").click();
    for _ in 0..5 {
        h.step();
    }
    h.get_by_label("P0101");
    h.key_press(egui::Key::Escape);
    h.step();
    h.step();
    assert!(h.query_by_label("P0101").is_none());
    h.get_by_role_and_label(egui::Role::Tab, "Maps").click();
    h.step();
    h.step();
    h.get_by_label("Structural scan…").click();
    capture(&mut h, "maps-structural.png");
    h.get_by_label("Advanced settings").click();
    capture(&mut h, "maps-advanced.png");
    h.get_by_label("Cancel").click();
    h.step();
    h.step();
    assert_eq!(fake.count("identify_with_maps"), 1);
    assert_eq!(calls.lock().unwrap().calls, 1);
}
