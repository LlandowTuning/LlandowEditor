use super::*;

fn view(name: &str, linked: bool) -> MapView {
    let key = if linked { name } else { "grid" };
    MapView::new(MapSnapshot { key: key.into(), name: name.into(), ..Default::default() }, linked, &Preferences::default())
}

fn process_editor(app: &mut App, ready: impl Fn(&App) -> bool) {
    let start = Instant::now();
    loop {
        app.editor();
        if ready(app) {
            return;
        }
        assert!(start.elapsed() < Duration::from_secs(5), "Editor message was not applied");
        std::thread::sleep(Duration::from_millis(2));
    }
}

#[test]
fn closing_linked_maps_preserves_selection_until_the_active_map_closes() {
    let (peer, child) = test_links().unwrap();
    let mut app = App::isolated(Some(child));
    app.maps = ["A", "B", "C", "D", "E"].into_iter().map(|key| view(key, true)).collect();
    app.active = 1;
    app.maps[1].selected = Some(12);
    for (close, expected) in [("A", "B"), ("E", "B"), ("B", "C")] {
        let remaining = app.maps.len() - 1;
        peer.send(ToAnalyser::CloseMap(close.into())).unwrap();
        process_editor(&mut app, |a| a.maps.len() == remaining);
        assert_eq!(app.maps[app.active].map.key, expected);
        if expected == "B" {
            assert_eq!(app.maps[app.active].selected, Some(12));
        }
    }
    // An explicit focus request must still take effect. Closing the last
    // selected row falls back to its predecessor.
    peer.send(ToAnalyser::Focus("D".into())).unwrap();
    process_editor(&mut app, |a| a.maps[a.active].map.key == "D");
    peer.send(ToAnalyser::CloseMap("D".into())).unwrap();
    process_editor(&mut app, |a| a.maps.len() == 1);
    assert_eq!(app.maps[app.active].map.key, "C");
    peer.send(ToAnalyser::CloseMap("C".into())).unwrap();
    process_editor(&mut app, |a| a.maps.is_empty());
    assert_eq!(app.active, 0);
}

#[test]
fn closing_editor_maps_and_disconnecting_keep_the_exact_local_grid() {
    let (peer, child) = test_links().unwrap();
    let mut app = App::isolated(Some(child));
    app.maps = vec![view("First", false), view("A", true), view("B", true), view("Second", false), view("C", true)];
    app.active = 3;
    peer.send(ToAnalyser::CloseMap("A".into())).unwrap();
    process_editor(&mut app, |a| a.maps.len() == 4);
    assert_eq!(app.maps[app.active].map.name, "Second");
    drop(peer);
    process_editor(&mut app, |a| a.link.is_none());
    assert_eq!(app.maps.len(), 2);
    assert_eq!(app.maps[app.active].map.name, "Second");
}

#[test]
fn replacing_a_log_keeps_the_linked_map_selected_when_local_grids_are_removed() {
    let mut app = App::isolated(None);
    app.maps = vec![view("Local", false), view("B", true), view("C", true)];
    app.active = 1;
    app.replace(Log::default());
    assert_eq!(app.maps.len(), 2);
    assert_eq!(app.maps[app.active].map.key, "B");
}

#[test]
fn parent_suggestions_require_verified_quantities_and_exact_source_ids() {
    let (mut log, mut map) = demo::example();
    let mut other = log.channels[0].clone();
    other.source = "Other logger".into();
    log.channels.push(other);
    let mut b = Bindings::default();
    b.demo(&log);
    b.verified = b.verify(&map, &log);
    let mut prefs = Preferences::default();
    prefs.bindings.insert(map.key.clone(), b);
    let prefs: Preferences = serde_json::from_str(&serde_json::to_string(&prefs).unwrap()).unwrap();
    map.parent_key = Some(map.key);
    map.key = "child".into();
    map.version = "child".into();
    assert_eq!(MapView::new(map.clone(), true, &prefs).bind, Bindings::default());
    log.channels.reverse();
    let candidate = Bindings::parent(&map, &prefs, &log).unwrap();
    assert_eq!(find(&log, &candidate.x).unwrap().source, "Simulator");
    let mut changed = map.clone();
    changed.quantity_ids[0] = Some("different quantity".into());
    assert!(Bindings::parent(&changed, &prefs, &log).is_none());
    changed = map.clone();
    changed.y.name = "Throttle".into();
    assert!(Bindings::parent(&changed, &prefs, &log).is_none());
    changed = map.clone();
    changed.x.unit = "1/min".into();
    assert!(Bindings::parent(&changed, &prefs, &log).is_none());
    changed = map.clone();
    changed.parent_key = Some("different".into());
    assert!(Bindings::parent(&changed, &prefs, &log).is_none());
    let exact = log.channels.pop().unwrap();
    assert!(Bindings::parent(&map, &prefs, &log).is_none(), "a same-name channel from another source cannot substitute");
    log.channels.push(exact.clone());
    log.channels.push(exact);
    assert!(Bindings::parent(&map, &prefs, &log).is_none(), "an ambiguous identity cannot be suggested");
}

#[test]
fn measured_z_and_signed_error_follow_table_units_delay_filters_and_gaps() {
    let (mut log, mut map) = demo::example();
    map.values.fill(100.);
    log.channels[2].unit = "bar".into();
    log.channels[3].unit = "psi".into();
    for s in &mut log.channels[2].samples {
        s.value = Some(if s.t < 6.09 { 0.9 } else { 1.1 });
    }
    let mut v = MapView::new(map, true, &Preferences::default());
    v.bind.demo(&log);
    assert!((v.overlay(&log, 6.).signed_error().unwrap() + 10.).abs() < 1e-6);
    v.bind.delay = 100.;
    let o = v.overlay(&log, 6.);
    assert!((o.point.unwrap().value - 100.).abs() < 1e-6);
    assert!((o.measured.unwrap().value - 110.).abs() < 1e-6);
    assert!((o.signed_error().unwrap() - 10.).abs() < 1e-6);
    assert!(o.status.contains("+10.000 kPa"));
    assert!(!o.measured_trail.is_empty());
    assert!(v.overlay(&log, 10.).measured.is_none());
    assert!(v.overlay(&log, 9.65).measured.is_none(), "delay crossed a gap");
    v.bind.filter = v.bind.x.clone();
    v.bind.high = 1.;
    let filtered = v.overlay(&log, 6.);
    assert!(filtered.point.is_none() && filtered.measured.is_none() && filtered.measured_trail.is_empty());
}

#[test]
fn all_filter_channels_are_saved_subscribed_and_resolved_by_unit() {
    let (mut log, map) = demo::example();
    let mut bind = Bindings::default();
    bind.demo(&log);
    bind.filter = bind.x.clone();
    bind.high = 10000.;
    for id in ["temp", "state"] {
        let ch = Channel { id: id.into(), source: "sim".into(), unit: "ratio".into(), ..Default::default() };
        bind.additional.push(FilterRow { channel: signal_id(&ch), low: 1., high: 1., step: 2., radius: 50., ..Default::default() });
        assert!(bind.required().any(|k| k == ch.key()));
        log.channels.push(ch);
    }
    let loaded: Bindings = serde_json::from_str(&serde_json::to_string(&bind).unwrap()).unwrap();
    let inputs = loaded.inputs(&map, &log).unwrap();
    assert_eq!(inputs.conditions.len(), 3);
    assert_eq!(inputs.conditions[1].radius, 0.05);
    log.channels.last_mut().unwrap().unit = "changed".into();
    assert!(loaded.inputs(&map, &log).is_err());
}

#[test]
fn unknown_measurement_or_target_suppresses_only_paired_statistics() {
    let (mut log, mut map) = demo::example();
    map.values.fill(100.);
    for i in [2, 3] {
        log.channels[i].unit.clear();
        for sample in &mut log.channels[i].samples {
            sample.value = Some(1.);
        }
    }
    let mut v = MapView::new(map, true, &Preferences::default());
    v.bind.demo(&log);
    let coverage = |view: &MapView| view.bind.inputs(&view.map, &log).unwrap().coverage(5., 6.);
    for field in ["measured", "target"] {
        let c = coverage(&v);
        assert!(c.cells.iter().any(|b| b.seconds > 0. && !b.visits.is_empty()));
        assert!(c.cells.iter().all(|b| b.mean().is_none() && b.spread().is_none() && b.observations == 0));
        if field == "measured" {
            assert!(v.overlay(&log, 6.).signed_error().is_none());
            v.bind.measured_unit = "bar".into();
        } else {
            v.bind.target_unit = "bar".into();
        }
    }
    assert!(coverage(&v).cells.iter().any(|b| b.mean() == Some(0.)));
    v.bind.target.clear();
    v.bind.measured_unit.clear();
    assert!(coverage(&v).cells.iter().all(|b| b.mean().is_none()));
    v.bind.measured_unit = "bar".into();
    assert!(coverage(&v).cells.iter().any(|b| b.mean().is_some_and(|v| v.abs() < 1e-8)));
    assert!(v.overlay(&log, 6.).signed_error().unwrap().abs() < 1e-8);
}

#[test]
fn worksheet_uses_signed_difference_in_table_units_and_rejects_unlabelled_inputs() {
    let (mut log, mut map) = demo::example();
    map.revision = "verified".into();
    log.channels[2].unit = "kPa".into();
    log.channels[3].unit = "bar".into();
    for sample in &mut log.channels[2].samples {
        sample.value = Some(110.);
    }
    for sample in &mut log.channels[3].samples {
        sample.value = Some(1.);
    }
    let mut v = MapView::new(map, true, &Preferences::default());
    v.bind.demo(&log);
    v.dirty = false;
    let c = v.bind.inputs(&v.map, &log).unwrap().coverage(5., 6.);
    let sheet = v.worksheet(&log, &c).unwrap();
    assert_eq!(sheet.revision, "verified");
    assert_eq!(sheet.review.recording.len(), 64);
    assert!(sheet.support.iter().flatten().any(|s| (s.measured - 110.).abs() < 1e-8 && s.seconds > 0.));
    assert!(sheet.review.settings.contains("delay"));
    assert!(sheet.evidence.iter().flatten().any(|(n, mean, sd)| *n > 0 && (mean - 10.).abs() < 1e-8 && *sd < 1e-8));
    v.map.unit.clear();
    assert!(v.worksheet(&log, &c).is_err());
}

#[test]
fn refreshed_map_preserves_selected_pull_and_invalidates_old_evidence() {
    let mut view = MapView::new(MapSnapshot::default(), true, &Preferences::default());
    view.window = Some((15., 20.));
    view.coverage = Some(Coverage::default());
    view.dirty = false;
    view.bind.measured = "pressure".into();
    view.refresh_snapshot(MapSnapshot { revision: "edited".into(), ..Default::default() });
    assert_eq!(view.window, Some((15., 20.)));
    assert_eq!(view.bind.measured, "pressure");
    assert!(view.busy() && view.coverage.is_none());
}
