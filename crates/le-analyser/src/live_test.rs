//! Exercise the entire LTN → analyser → recording → import path without an ECU.
use std::{
    collections::HashSet,
    io::{ErrorKind, Read, Write},
    net::{TcpListener, TcpStream},
    sync::Arc,
    thread::sleep,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use eframe::egui;
use serde_json::{Value, json};

use super::{App, Preferences};

const SOURCE: &str = "79de80ec-e5a6-49fe-b073-d50de21a9f69";
const RUN: &str = "520c73bd-0cf1-4820-9c7d-c23830e8a2ad";
// Generous so that a loaded machine never fails a test; a real hang still does.
const WAIT: Duration = Duration::from_secs(30);

fn send(socket: &mut TcpStream, msg: Value) {
    let bytes = serde_json::to_vec(&msg).unwrap();
    socket.write_all(&(bytes.len() as u32).to_be_bytes()).unwrap();
    socket.write_all(&bytes).unwrap();
}

fn subscription(socket: &mut TcpStream) -> HashSet<String> {
    subscription_for(socket, RUN)
}

fn subscription_for(socket: &mut TcpStream, run: &str) -> HashSet<String> {
    let mut header = [0; 4];
    socket.read_exact(&mut header).unwrap();
    let len = u32::from_be_bytes(header) as usize;
    assert!((1..=262_144).contains(&len));
    let mut bytes = vec![0; len];
    socket.read_exact(&mut bytes).unwrap();
    let msg: Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(msg["type"], "subscribe");
    assert_eq!(msg["runId"], run);
    serde_json::from_value(msg["channelIds"].clone()).unwrap()
}

fn channel(id: &str, unit: Option<&str>) -> Value {
    json!({"id":id,"name":id,"unit":unit,"valueType":"number","group":"Engine",
           "description":null,"nominalRateHz":10.0,"minimum":null,"maximum":null,
           "originSourceId":SOURCE,"originChannelId":id,"relayHop":0})
}

fn reading(id: &str, sequence: u64, value: f64) -> Value {
    json!({"channelId":id,"sequence":sequence,"quality":"good","numberValue":value,
           "textValue":null,"sampledUtc":null,"originSourceId":SOURCE,
           "originRunId":RUN,"originChannelId":id,"relayHop":0})
}

fn until(app: &mut App, condition: impl Fn(&App) -> bool) {
    let deadline = Instant::now() + WAIT;
    let ctx = egui::Context::default();
    loop {
        app.tick(&ctx);
        if condition(app) {
            return;
        }
        assert!(Instant::now() < deadline, "Analyser timed out · {}", app.status);
        sleep(Duration::from_millis(2));
    }
}

fn connect(app: &mut App, source: &str) -> TcpStream {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    app.connect(listener.local_addr().unwrap().to_string(), Some(source.into()));
    let deadline = Instant::now() + WAIT;
    let publisher = loop {
        match listener.accept() {
            Ok((socket, _)) => break socket,
            Err(err) if err.kind() == ErrorKind::WouldBlock && Instant::now() < deadline => sleep(Duration::from_millis(2)),
            Err(err) => panic!("No connection from analyser: {err}"),
        }
    };
    publisher.set_nonblocking(false).unwrap();
    publisher.set_read_timeout(Some(WAIT)).unwrap();
    publisher.set_write_timeout(Some(WAIT)).unwrap();
    publisher
}

#[test]
fn independent_publishers_share_a_channel_name_and_survive_a_disconnect() {
    const OTHER: &str = "792abc56-9f41-41c1-806c-6ca54b565e8f";
    let mut app = App::isolated(None);
    let mut sockets = Vec::new();
    for (i, id) in [SOURCE, OTHER].into_iter().enumerate() {
        let mut socket = connect(&mut app, id);
        let mut ch = channel("rpm", Some("rpm"));
        ch["originSourceId"] = json!(id);
        send(
            &mut socket,
            json!({
                "type":"catalog", "sourceId":id, "runId":RUN, "name":"Test",
                "instanceId":id, "channels":[ch]
            }),
        );
        assert!(subscription(&mut socket).is_empty());
        until(&mut app, |a| a.log.channels.len() == i + 1);
        assert_eq!(subscription(&mut socket), HashSet::from(["rpm".into()]));
        sockets.push(socket);
    }
    let publish = |socket: &mut TcpStream, id: &str, sequence, value| {
        let mut s = reading("rpm", sequence, value);
        s["originSourceId"] = json!(id);
        send(socket, json!({"type":"samples","runId":RUN,"samples":[s]}));
    };
    publish(&mut sockets[0], SOURCE, 1, 1130.);
    publish(&mut sockets[1], OTHER, 1, 2240.);
    until(&mut app, |a| a.log.channels.iter().all(|ch| !ch.samples.is_empty()));
    assert_eq!(app.log.channels[0].samples[0].number(), Some(1130.));
    assert_eq!(app.log.channels[1].samples[0].number(), Some(2240.));
    drop(sockets.remove(0));
    publish(&mut sockets[0], OTHER, 2, 2300.);
    until(&mut app, |a| a.log.channels.iter().all(|ch| ch.samples.len() >= 2));
    assert_eq!(app.log.channels[0].samples.last().unwrap().quality, le_telemetry::Quality::Unavailable);
    assert_eq!(app.log.channels[1].samples.last().unwrap().number(), Some(2300.));
}

#[test]
fn live_subscription_mark_and_capture_roundtrip() {
    let mut app = App::isolated(None);
    let mut publisher = connect(&mut app, SOURCE);
    let mut rpm = channel("rpm", Some("rpm"));
    rpm["priority"] = json!(1);
    send(
        &mut publisher,
        json!({
            "type":"catalog", "sourceId":SOURCE,"runId":RUN,"name":"Datalog",
            "instanceId":"78ad2dba-9f44-4f12-9392-ba365b6fed87",
            "channels":[channel("load",Some("%")),rpm,channel("user.mark",None)]
        }),
    );
    assert!(subscription(&mut publisher).is_empty());
    until(&mut app, |a| a.log.channels.len() == 3);
    assert_eq!(app.log.channels[0].id, "rpm");
    assert_eq!(app.visible.len(), 2);
    assert_eq!(subscription(&mut publisher), HashSet::from(["rpm".into(), "load".into(), "user.mark".into()]));

    let stamp = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
    let path = std::env::temp_dir().join(format!("le-live-{}-{stamp}.ltcapture", std::process::id()));
    app.live.start_recording(&path, &app.log).unwrap();
    // Hiding a trace while recording must not silently unsubscribe from it.
    app.visible.clear();
    app.tick(&egui::Context::default());
    assert_eq!(app.live.sources[0].selected.len(), 3);
    send(
        &mut publisher,
        json!({
            "type":"samples","runId":RUN,"samples":[
                reading("rpm",1,2300.),reading("load",1,45.),
                reading("user.mark",1,2.),reading("user.mark",2,2.),reading("user.mark",3,0.)
            ]
        }),
    );
    until(&mut app, |a| !a.log.marks.is_empty());
    assert_eq!(app.log.channels[0].samples[0].number(), Some(2300.));
    assert_eq!(app.log.channels[1].samples[0].number(), Some(45.));
    let marks = app.log.marks.clone();
    assert_eq!(marks.len(), 1);
    assert!(marks[0].label.contains("Mark 2"));
    app.live.finish().unwrap();
    app.live.disconnect(0, Arc::make_mut(&mut app.log));
    app.open(path.clone(), None, false, Default::default());
    until(&mut app, |a| a.pending.is_none());
    std::fs::remove_file(path).unwrap();
    assert_eq!(app.log.format, "LTN capture", "{}", app.status);
    assert_eq!(app.log.channels.len(), 3);
    assert_eq!(app.log.channels[0].source, SOURCE);
    assert_eq!(app.log.channels[0].priority, Some(1));
    assert_eq!(app.log.channels[0].samples[0].number(), Some(2300.));
    assert_eq!(app.log.channels[1].samples[0].number(), Some(45.));
    assert_eq!(app.log.marks.len(), 1);
    assert_eq!(app.log.marks[0].label, marks[0].label);
    assert_eq!(app.log.dropped, 0);
    assert!(app.log.warnings.is_empty());
}

fn triggered_capture() -> (App, TcpStream, std::path::PathBuf) {
    let mut app = App::isolated(None);
    let mut publisher = connect(&mut app, SOURCE);
    // Staleness is judged on the real receipt clock, three nominal periods wide. A slow
    // nominal rate gives the 15 s maximum, so a busy machine cannot make a gap between
    // batches look like a lost signal; these tests are about edges, not about timing.
    let slow = |id, unit| {
        let mut ch = channel(id, unit);
        ch["nominalRateHz"] = json!(0.1);
        ch
    };
    send(
        &mut publisher,
        json!({
            "type":"catalog","sourceId":SOURCE,"runId":RUN,"name":"Test",
            "instanceId":SOURCE,"channels":[slow("state",None),slow("load",Some("%"))]
        }),
    );
    assert!(subscription(&mut publisher).is_empty());
    until(&mut app, |a| a.log.channels.len() == 2);
    assert_eq!(subscription(&mut publisher), HashSet::from(["state".into(), "load".into()]));
    let stamp = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
    static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let id = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let path = std::env::temp_dir().join(format!("le-trigger-{}-{stamp}-{id}.ltcapture", std::process::id()));
    app.live.arm(path.clone(), &app.log, 0, 0.5).unwrap();
    app.visible.retain(|i| *i != 0);
    app.tick(&egui::Context::default());
    assert!(app.live.sources[0].selected.contains("state"));
    assert!(!path.exists());
    (app, publisher, path)
}

#[test]
fn rising_and_falling_edges_record_once_and_resetting_extrema_preserves_the_log() {
    let (mut app, mut publisher, path) = triggered_capture();
    send(
        &mut publisher,
        json!({"type":"samples","runId":RUN,"samples":[
            reading("state",1,0.),reading("state",2,1.),reading("load",1,25.),reading("state",3,1.),reading("load",2,12.)
        ]}),
    );
    until(&mut app, |a| a.log.channels[1].samples.len() == 2);
    assert!(app.live.rec.is_some());
    let range = app.live.extrema[&1];
    assert_eq!((range.low, range.high), (12., 25.));
    assert_eq!(range.current(&app.log.channels[1], range.t + 20.), None);
    app.live.reset_extrema(Some(1));
    assert_eq!(app.live.extrema[&0].high, 1.);
    send(
        &mut publisher,
        json!({"type":"samples","runId":RUN,"samples":[
            reading("load",3,18.),reading("state",4,0.),reading("state",5,1.),reading("state",6,1.)
        ]}),
    );
    until(&mut app, |a| a.log.channels[0].samples.len() == 6);
    assert!(!app.live.armed() && app.live.rec.is_none());
    assert!(app.status.contains("Recording saved"));
    let r = app.live.extrema[&1];
    assert_eq!((r.low, r.last, r.high), (18., 18., 18.));
    app.live.reset_extrema(None);
    assert_eq!(app.log.channels[1].samples.len(), 3);
    let log = crate::capture::load(&path).unwrap();
    std::fs::remove_file(path).unwrap();
    let values = |id: &str| log.channels.iter().find(|c| c.id == id).unwrap().samples.iter().filter_map(|s| s.number()).collect::<Vec<_>>();
    assert_eq!(values("state"), [1., 1., 0.]);
    assert_eq!(values("load"), [25., 12., 18.]);
}

#[test]
fn trigger_needs_a_low_baseline_and_disarms_explicitly_on_connection_loss() {
    for recording in [false, true] {
        let (mut app, mut publisher, path) = triggered_capture();
        send(&mut publisher, json!({"type":"samples","runId":RUN,"samples":[reading("state",1,1.),reading("state",2,1.)]}));
        until(&mut app, |a| a.log.channels[0].samples.len() == 2);
        assert!(app.live.armed() && !path.exists());
        if recording {
            send(&mut publisher, json!({"type":"samples","runId":RUN,"samples":[reading("state",3,0.),reading("state",4,1.)]}));
            until(&mut app, |a| a.live.rec.is_some());
        }
        drop(publisher);
        until(&mut app, |a| !a.live.armed() && a.live.rec.is_none());
        assert!(app.status.contains("source disconnected"), "{}", app.status);
        if recording {
            assert!(crate::capture::load(&path).is_ok());
            std::fs::remove_file(path).unwrap();
        } else {
            assert!(!path.exists());
        }
    }
}

#[test]
fn saved_layout_subscribes_hidden_calculation_inputs_and_expires_the_live_result() {
    let mut app = App::isolated(None);
    let mut publisher = connect(&mut app, SOURCE);
    send(
        &mut publisher,
        json!({
            "type":"catalog","sourceId":SOURCE,"runId":RUN,"name":"Test","instanceId":SOURCE,
            "channels":[channel("b",Some("bar")),channel("unused",Some("rpm")),channel("c",Some("kPa")),channel("a",Some("kPa"))]
        }),
    );
    assert!(subscription(&mut publisher).is_empty());
    until(&mut app, |a| a.log.channels.len() == 4);
    assert_eq!(subscription(&mut publisher).len(), 3);
    let input = |id: &str, unit: &str| json!({"trace":{"source":SOURCE,"id":id,"unit":unit},"unit":"kPa"});
    let saved: Preferences = serde_json::from_value(json!({
        "calculations":{"Blend":{"unit":"kPa","expression":"(A+B)/2-C","inputs":[input("a","kPa"),input("b","bar"),input("c","kPa")]}},
        "layouts":{"Pressure":[{"source":"Calculated · saved","id":"Blend","unit":"kPa"}]}
    }))
    .unwrap();
    app.prefs.calculations = saved.calculations;
    app.prefs.layouts = saved.layouts;
    app.derived.restore(&app.prefs.layouts["Pressure"], &app.prefs, Arc::make_mut(&mut app.log));
    app.visible = vec![4];
    app.tick(&egui::Context::default());
    assert_eq!(subscription(&mut publisher), HashSet::from(["a".into(), "b".into(), "c".into()]));
    send(&mut publisher, json!({"type":"samples","runId":RUN,"samples":[reading("a",1,200.),reading("b",1,1.),reading("c",1,10.)]}));
    until(&mut app, |a| a.log.channels[4].samples.last().and_then(|s| s.number()) == Some(140.));
    until(&mut app, |a| a.log.channels[4].samples.last().is_some_and(|s| s.number().is_none()));
    assert!(app.log.channels[4].at(app.cursor, &app.log.gaps).is_none());
}

#[test]
fn duplicate_connection_and_late_reads_cannot_replace_or_stop_the_active_trigger() {
    let (mut app, mut publisher, path) = triggered_capture();
    let mut duplicate = connect(&mut app, SOURCE);
    let other_run = "792abc56-9f41-41c1-806c-6ca54b565e8f";
    send(
        &mut duplicate,
        json!({"type":"catalog","sourceId":SOURCE,"runId":other_run,"name":"Other",
        "instanceId":SOURCE,"channels":[channel("state",None),channel("load",Some("%"))]}),
    );
    assert!(subscription_for(&mut duplicate, other_run).is_empty());
    until(&mut app, |a| a.live.sources[1].status.starts_with("Duplicate"));
    assert!(app.live.sources[1].slots.is_empty());
    assert!(app.live.armed());
    app.live.disconnect(1, Arc::make_mut(&mut app.log));
    assert!(app.live.armed());
    let now = app.live.now();
    Arc::make_mut(&mut app.log).start_utc = Some(1767225600. + 10. - now - 0.005);
    let at = |id, sequence, value, stamp: &str| {
        let mut v = reading(id, sequence, value);
        v["sampledUtc"] = json!(format!("2026-01-01T00:00:{stamp}Z"));
        v
    };
    send(
        &mut publisher,
        json!({"type":"samples","runId":RUN,"samples":[
            at("state",1,0.,"10.000"),at("state",2,1.,"10.010"),at("load",1,22.,"10.020"),
            at("load",2,90.,"09.820"),at("state",3,0.,"10.090")
        ]}),
    );
    until(&mut app, |a| !a.live.armed() && a.live.rec.is_none());
    assert_eq!(app.log.channels[1].samples.len(), 1);
    assert_eq!(app.log.channels[1].samples[0].number(), Some(22.));
    let saved = crate::capture::load(&path).unwrap();
    std::fs::remove_file(path).unwrap();
    assert_eq!(saved.dropped, 1);
    let load = saved.channels.iter().find(|c| c.id == "load").unwrap();
    assert_eq!(load.samples.len(), 1);
    assert_eq!(load.at(0.05, &[]), Some(22.));
    assert!((saved.start_utc.unwrap() - 1767225610.01).abs() < 1e-5);
}
