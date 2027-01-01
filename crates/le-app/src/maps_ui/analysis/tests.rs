use super::*;
use egui_kittest::{Harness, kittest::Queryable};
use le_core::{DataMode, maps::Origin};

pub(super) fn fixture(dir: &Path) -> (Project, Pack, Image) {
    let bytes: Vec<_> = (0..24).collect();
    let mut p = Project::create(&dir.join("Map.ltproj"), "Map", bytes.clone()).unwrap();
    let mut pack = Pack::new("Test", Origin::User);
    let mut map = MapDef::new("Load", &p.manifest().elements[0].element_id, 0, 3, 2, DataMode::U8);
    map.unit = "kPa".into();
    map.y_axis.unit = "%".into();
    map.x_axis.name = "Speed".into();
    map.x_axis.unit = "rpm".into();
    map.x_axis.source = AxisSource::Fixed { values: vec![600., 1000., 2000.] };
    map.y_axis.source = AxisSource::Fixed { values: vec![100., 40.] };
    map.rows_reversed = true;
    map.factor = 2.;
    pack.maps.push(map);
    p.save_pack(pack.clone()).unwrap();
    (p, pack, Image::new(bytes))
}

#[test]
fn snapshot_uses_scaled_display_order_and_invalidates_on_breakpoint_and_cell_edits() {
    let dir = crate::services::extensions::tests::TempDir::new("snapshot");
    let (p, pack, image) = fixture(&dir.0);
    let mut map = pack.maps[0].clone();
    let first = snapshot(&p, &pack, &map, &image).unwrap();
    assert_eq!(first.values, [6., 8., 10., 0., 2., 4.]);
    assert_eq!(first.x.unit, "rpm");
    let point = first.locate(1500., 70.).unwrap();
    assert_eq!((point.col, point.row, point.value), (1.5, 0.5, 6.));
    assert!(first.locate(500., 70.).is_none());
    let changed = snapshot(&p, &pack, &map, &Image::new(vec![9; 24])).unwrap();
    assert_eq!(first.key, changed.key);
    assert_ne!(first.revision, changed.revision);
    map.y_axis.source = AxisSource::Fixed { values: vec![110., 40.] };
    assert_ne!(first.revision, snapshot(&p, &pack, &map, &image).unwrap().revision);
    map.y_axis.source = AxisSource::Fixed { values: vec![40., 40.] };
    assert!(snapshot(&p, &pack, &map, &image).is_err());
    map.rows = 1;
    assert_eq!(snapshot(&p, &pack, &map, &image).unwrap().y.values, [0.]);
}

#[test]
fn child_snapshot_points_to_its_parent_and_surface_fits_the_measured_height() {
    let dir = crate::services::extensions::tests::TempDir::new("binding-parent");
    let (mut p, pack, image) = fixture(&dir.0);
    let mut map = pack.maps[0].clone();
    map.x_axis.source_metadata = Some(Box::new(le_core::maps::SourceMetadata {
        source: "Simulator".into(),
        channel_id: "rpm".into(),
        symbol: "speed".into(),
        scales: vec![le_core::maps::SourceScale { expression: "never-sent".into(), ..Default::default() }],
        ..Default::default()
    }));
    let a = snapshot(&p, &pack, &map, &image).unwrap();
    assert_eq!(a.hints[0].as_ref().unwrap().channel_id, "rpm");
    assert!(!serde_json::to_string(&a).unwrap().contains("never-sent"));
    assert!(a.parent_key.is_none());
    let version = p.save_version(Default::default()).unwrap();
    p.switch_working_copy(&version).unwrap();
    let b = snapshot(&p, &pack, &map, &image).unwrap();
    assert_ne!(a.key, b.key);
    assert_eq!(b.parent_key.as_ref(), Some(&a.key));
    let trace = Trace::new(Overlay {
        point: Some(Point { value: 100., ..Default::default() }),
        measured: Some(Point { value: 110., ..Default::default() }),
        measured_trail: vec![Point { value: 80., ..Default::default() }],
        ..Default::default()
    });
    assert_eq!(trace.bounds((90., 100.)), (80., 110.));
    assert_eq!(trace.sample.signed_error(), Some(10.));
}

#[test]
fn analyser_transport_reflects_remote_playback_and_collapses_for_narrow_windows() {
    let mut maps = MapsUi::new();
    maps.receive(FromAnalyser::Position {
        seconds: 1.25,
        duration: 15.0,
        playing: false,
        live: true,
        following: false,
        name: "Run.csv".into(),
    });
    let controls = |ui: &mut egui::Ui, (maps, action): &mut (MapsUi, Option<Transport>)| {
        ui.horizontal(|ui| {
            if let Some(next) = maps.analyser.position.as_ref().unwrap().controls(ui) {
                *action = Some(next);
            }
        });
    };
    let mut h = Harness::builder().with_size([900., 300.]).build_ui_state(controls, (maps, None));
    h.run();
    h.get_by_label("Run.csv");
    h.get_by_label("1.250 / 15.00 s");
    for (button, command) in
        [("Play", Transport::Toggle), ("Prev mark", Transport::Previous), ("Next mark", Transport::Next), ("Go live", Transport::Live)]
    {
        h.get_by_label(button).click();
        h.run();
        assert_eq!(h.state_mut().1.take(), Some(command));
    }
    let mut maps = MapsUi::new();
    maps.receive(FromAnalyser::Position {
        seconds: 15.,
        duration: 15.,
        playing: false,
        live: true,
        following: true,
        name: "Test source".into(),
    });
    let mut h = Harness::builder().with_size([320., 300.]).build_ui_state(controls, (maps, None));
    h.run();
    h.get_by_label("Playback").click();
    h.run();
    h.get_by_label("Live");
    h.get_by_label("Pause").click();
    h.run();
    assert_eq!(h.state().1, Some(Transport::Toggle));
    h.state_mut().0.receive(FromAnalyser::Clear);
    assert!(h.state().0.analyser.position.is_none());
}

#[test]
fn focus_tracks_the_exact_snapshot_when_two_packs_reuse_a_map_id() {
    let dir = crate::services::extensions::tests::TempDir::new("pack-focus");
    let (p, pack, image) = fixture(&dir.0);
    let mut second = Pack::new("Other", Origin::User);
    second.maps.push(pack.maps[0].clone());
    second.maps[0].x_axis.source = AxisSource::Fixed { values: vec![500., 900., 1800.] };
    let mut maps = MapsUi::new();
    let mut snapshots = Vec::new();
    for source in [&pack, &second] {
        let map = &source.maps[0];
        maps.open_window(&source.pack_id, &map.map_id);
        let analysis = &mut maps.windows.last_mut().unwrap().analysis;
        snapshots.push(analysis.refresh(&p, source, map, &image, 1).unwrap());
    }
    assert_ne!(snapshots[0].x.values, snapshots[1].x.values);
    assert_ne!(snapshots[0].key, snapshots[1].key);
    for i in [1, 0, 1] {
        let source = [&pack, &second][i];
        maps.open_window(&source.pack_id, &source.maps[0].map_id);
        assert_eq!(Session::focused_key(&maps.windows, maps.focus), Some(&snapshots[i].key));
    }
}

#[test]
fn telemetry_is_read_only_and_rejects_stale_replies() {
    let dir = crate::services::extensions::tests::TempDir::new("telemetry");
    let (p, pack, image) = fixture(&dir.0);
    let map = &pack.maps[0];
    let mut maps = MapsUi::new();
    maps.open_window(&pack.pack_id, &map.map_id);
    let data = maps.windows[0].analysis.refresh(&p, &pack, map, &image, 1).unwrap();
    assert!(maps.windows[0].analysis.refresh(&p, &pack, map, &image, 1).is_none());
    let mut sample = Overlay {
        key: data.key.clone(),
        revision: "old".into(),
        point: data.locate(1500., 50.),
        status: "Playback".into(),
        dwell: vec![0.12, 0., 0., 0., 1., 0.],
        ..Overlay::default()
    };
    maps.receive(FromAnalyser::Overlay(sample.clone()));
    assert!(maps.windows[0].analysis.visible().is_none());
    sample.revision = data.revision;
    maps.receive(FromAnalyser::Overlay(sample.clone()));
    assert!(maps.windows[0].analysis.visible().is_some());
    let bytes = image.data().to_vec();
    let mut h = Harness::builder().with_size([1100., 800.]).with_context_setup(crate::theme::apply).build_ui_state(
        |ui, (maps, p, grid): &mut (MapsUi, Project, crate::HexGrid)| maps.windows(ui.ctx(), Some(p), grid),
        (maps, p, crate::HexGrid::new(image)),
    );
    h.run();
    h.get_by_label("Find visits").click();
    h.run();
    assert!(h.state().0.windows[0].analysis.visit);
    h.get_by_label("3D").click();
    h.run();
    assert_eq!(h.state().0.windows[0].cursor, (0, 0));
    assert_eq!(h.state().2.image.data(), bytes);
    assert!(!h.state().2.changes.can_undo());
    let (maps, project, _) = h.state_mut();
    let base = project.root_version_id().to_owned();
    let element = project.active_element().element_id.clone();
    let other = project.import_version(&base, 0, vec![7; 24], le_core::project::VersionProps::named("Other")).unwrap();
    let info = le_core::project::attachments::LogInfo {
        original_name: "Dyno.csv".into(),
        format: "CSV".into(),
        channels: 2,
        duration_ms: 400,
        start_utc_ms: None,
    };
    let log = project.attach_log_checked(&base, &element, &le_core::project::fsio::sha256_hex(&bytes), info, b"recording").unwrap();
    maps.test_link_recording(project, &log);
    assert!(maps.windows[0].analysis.visible().is_none());
    maps.receive(FromAnalyser::Overlay(sample));
    assert!(maps.windows[0].analysis.visible().is_some());
    maps.refresh_project_log(project);
    assert!(maps.windows[0].analysis.visible().is_some());
    project.reassign_log_checked(&log, &other, &element, &le_core::project::fsio::sha256_hex(&[7; 24])).unwrap();
    maps.refresh_project_log(project);
    assert!(maps.analyser.problem.as_deref().is_some_and(|s| s.contains("association changed")));
    assert!(maps.windows[0].analysis.visible().is_none());
    assert!(!maps.windows[0].analysis.linked());
}
