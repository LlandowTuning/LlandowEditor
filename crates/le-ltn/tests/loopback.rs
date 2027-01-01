//! No hardware or network beyond local ephemeral loopback ports.
use futures_util::{SinkExt, StreamExt};
use le_ltn::{Client, Event, discover};
use ltn_protocol::wire;
use serde_json::{Value, json};
use std::{net::UdpSocket, time::Duration};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{TcpListener, TcpStream},
    time::{sleep, timeout},
};
use tokio_tungstenite::{accept_async, tungstenite::Message};
use uuid::Uuid;

const SOURCE: &str = "18d84102-1bf4-43d6-a463-d6bd10039e50";
const RUN: &str = "12b66455-6d61-4eb6-8221-8fde18421b81";
const INSTANCE: &str = "f26a7f8f-a816-4454-b060-8b3268bd65f5";
const WAIT: Duration = Duration::from_secs(4);

fn catalog() -> Value {
    let source = Uuid::parse_str(SOURCE).unwrap();
    json!({"type":"catalog","sourceId":SOURCE,"instanceId":INSTANCE,"runId":RUN,"name":"Datalog",
        "channels":[wire::with_priority(wire::channel(source,"rpm","Speed","number",Some("rpm"),Some(20.)),Some(1)),
        wire::channel(source,"mode","Mode","text",None,None)]})
}

fn sample(seq: u64) -> Value {
    json!({"channelId":"rpm","sequence":seq,"quality":"good","sampledUtc":"2026-01-01T12:00:00.1234567Z",
        "numberValue":2300,"textValue":null,"originSourceId":SOURCE,"originRunId":RUN,"originChannelId":"rpm","relayHop":0})
}

async fn event(client: &Client) -> Event {
    timeout(WAIT, async {
        loop {
            match client.poll() {
                Some(Event::Status(_)) | None => sleep(Duration::from_millis(2)).await,
                Some(msg) => return msg,
            }
        }
    })
    .await
    .expect("missing client event")
}

async fn tcp() -> (TcpListener, Client, TcpStream) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let client = Client::connect(listener.local_addr().unwrap().to_string(), None).unwrap();
    let (mut socket, _) = timeout(WAIT, listener.accept()).await.unwrap().unwrap();
    wire::write(&mut socket, &wire::encode(&catalog(), false).unwrap()).await.unwrap();
    assert_eq!(wire::read(&mut socket).await.unwrap()["channelIds"], json!([]));
    let Event::Catalog { source_id, channels, .. } = event(&client).await else { panic!("expected catalogue") };
    assert_eq!(source_id, SOURCE);
    assert_eq!(channels[0].priority, Some(1));
    assert_eq!(channels[1].priority, None);
    client.select(vec!["rpm".into(), "rpm".into(), "other".into()]);
    assert_eq!(wire::read(&mut socket).await.unwrap()["channelIds"], json!(["rpm"]));
    (listener, client, socket)
}

#[tokio::test]
async fn changing_selection_during_fragmented_read_and_replacing_catalogue() {
    let (_listener, client, mut socket) = tcp().await;
    let mut bad = sample(6);
    bad["quality"] = json!("unavailable");
    bad["numberValue"] = Value::Null;
    let data = wire::encode(&json!({"type":"samples","runId":RUN,"samples":[sample(3),sample(3),sample(1),bad]}), false).unwrap();
    socket.write_u32(data.len() as u32).await.unwrap();
    socket.write_all(&data[..10]).await.unwrap();
    client.select(vec!["rpm".into(), "mode".into()]);
    assert_eq!(wire::read(&mut socket).await.unwrap()["channelIds"], json!(["rpm", "mode"]));
    socket.write_all(&data[10..]).await.unwrap();
    let Event::Samples(values) = event(&client).await else { panic!("expected readings") };
    assert_eq!(values.len(), 2);
    assert_eq!(values[0].sampled_utc.as_deref(), Some("2026-01-01T12:00:00.1234567Z"));
    assert_eq!(values[1].missing, 2);
    assert_eq!(values[1].value, None);
    assert_eq!(values[1].quality, "unavailable");

    client.select(vec![]);
    assert_eq!(wire::read(&mut socket).await.unwrap()["channelIds"], json!([]));
    client.select(vec!["rpm".into()]);
    assert_eq!(wire::read(&mut socket).await.unwrap()["channelIds"], json!(["rpm"]));
    let after_pause = json!({"type":"samples","runId":RUN,"samples":[sample(4),sample(150)]});
    wire::write(&mut socket, &wire::encode(&after_pause, false).unwrap()).await.unwrap();
    let Event::Samples(values) = event(&client).await else { panic!("expected resumed readings") };
    assert_eq!(values.len(), 1);
    assert_eq!(values[0].sequence, 150);
    assert_eq!(values[0].missing, 0);

    let mut next = catalog();
    next["runId"] = json!(Uuid::new_v4().to_string());
    wire::write(&mut socket, &wire::encode(&next, false).unwrap()).await.unwrap();
    let sub = wire::read(&mut socket).await.unwrap();
    assert_eq!(sub["runId"], next["runId"]);
    assert_eq!(sub["channelIds"], json!([]));
    assert!(matches!(event(&client).await, Event::Catalog { .. }));
    wire::write(&mut socket, &data).await.unwrap();
    assert!(matches!(event(&client).await, Event::Disconnected(reason) if reason.contains("Stale")));
}

#[tokio::test]
async fn invalid_origin_disconnects_and_reconnect_pins_identity() {
    let (listener, client, mut socket) = tcp().await;
    let mut val = sample(1);
    val["originChannelId"] = json!("wrong");
    wire::write(&mut socket, &wire::encode(&json!({"type":"samples","runId":RUN,"samples":[val]}), false).unwrap()).await.unwrap();
    assert!(matches!(event(&client).await,Event::Disconnected(s) if s.contains("origin")));
    let (mut next, _) = timeout(WAIT, listener.accept()).await.unwrap().unwrap();
    let mut wrong = catalog();
    wrong["sourceId"] = json!(Uuid::new_v4().to_string());
    wrong["channels"] = json!([]);
    wire::write(&mut next, &wire::encode(&wrong, false).unwrap()).await.unwrap();
    assert!(matches!(event(&client).await,Event::Disconnected(s) if s.contains("source ID")));
}

#[tokio::test]
async fn websocket_text_readings_and_strict_field_checks() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let client = Client::connect(format!("ws://{}/ltnexus/live", listener.local_addr().unwrap()), Some(SOURCE.into())).unwrap();
    let (socket, _) = timeout(WAIT, listener.accept()).await.unwrap().unwrap();
    let mut ws = accept_async(socket).await.unwrap();
    ws.send(Message::text(catalog().to_string())).await.unwrap();
    assert!(matches!(event(&client).await, Event::Catalog { .. }));
    client.select(vec!["mode".into()]);
    for expected in [json!([]), json!(["mode"])] {
        let message = timeout(WAIT, ws.next()).await.unwrap().unwrap().unwrap();
        assert_eq!(wire::decode(message.into_data().as_ref(), false).unwrap()["channelIds"], expected);
    }
    let mut text = sample(0);
    text["channelId"] = json!("mode");
    text["originChannelId"] = json!("mode");
    text["numberValue"] = Value::Null;
    text["textValue"] = json!("idle");
    let msg = json!({"type":"samples","runId":RUN,"samples":[text]});
    ws.send(Message::text(msg.to_string())).await.unwrap();
    assert!(matches!(event(&client).await, Event::Samples(v) if v[0].text.as_deref()==Some("idle")));
    ws.send(Message::text(r#"{"type":"heartbeat","type":"heartbeat","sentUtc":"2026-01-01T00:00:00Z"}"#)).await.unwrap();
    assert!(matches!(event(&client).await,Event::Disconnected(s) if s.contains("duplicate")));
}

#[tokio::test]
async fn saturated_queue_reports_drops_before_disconnection() {
    let (_listener, client, mut socket) = tcp().await;
    for i in 0..100 {
        wire::write(&mut socket, &wire::encode(&json!({"type":"samples","runId":RUN,"samples":[sample(i)]}), false).unwrap())
            .await
            .unwrap();
    }
    socket.shutdown().await.unwrap();
    // The receiver closes the connection before posting its loss report.
    // Do not poll (or free queue space) until all frames have been processed.
    timeout(WAIT, socket.read_to_end(&mut Vec::new())).await.unwrap().unwrap();
    let mut received = 0;
    let mut dropped = 0;
    loop {
        match event(&client).await {
            Event::Samples(values) => received += values.len() as u64,
            Event::Dropped(n) => dropped += n,
            Event::Disconnected(_) => break,
            msg => panic!("unexpected event {msg:?}"),
        }
    }
    assert_eq!(received + dropped, 100);
    assert!(dropped > 0);
}

#[tokio::test]
async fn idle_client_sends_heartbeat_and_rejects_oversized_frame() {
    let (_listener, client, mut socket) = tcp().await;
    let message = timeout(wire::HEARTBEAT + WAIT, wire::read(&mut socket)).await.unwrap().unwrap();
    assert_eq!(message["type"], "heartbeat");
    socket.write_u32(wire::MAX_BYTES as u32 + 1).await.unwrap();
    assert!(matches!(event(&client).await, Event::Disconnected(s) if s.contains("frame length")));
}

#[tokio::test]
async fn dropping_handle_closes_idle_connection_without_waiting_for_heartbeat() {
    let (_listener, client, mut socket) = tcp().await;
    drop(client);
    let n = timeout(WAIT, socket.read(&mut [0; 1])).await.unwrap().unwrap();
    assert_eq!(n, 0);
}

#[test]
fn discovery_uses_sender_address_and_request_id() {
    let socket = UdpSocket::bind("127.0.0.1:0").unwrap();
    socket.set_read_timeout(Some(WAIT)).unwrap();
    let target = socket.local_addr().unwrap().to_string();
    let thread = std::thread::spawn(move || {
        let mut buffer = [0; wire::MAX_DATAGRAM];
        let (n, addr) = socket.recv_from(&mut buffer).unwrap();
        let request = wire::decode(&buffer[..n], true).unwrap();
        let mut reply = json!({"type":"source","sourceId":SOURCE,"instanceId":INSTANCE,"name":"Wrong",
            "requestId":RUN,"tcpPort":50500,"webSocketPort":50501});
        socket.send_to(&wire::encode(&reply, true).unwrap(), addr).unwrap();
        reply["requestId"] = request["requestId"].clone();
        reply["name"] = json!("Logger");
        socket.send_to(&wire::encode(&reply, true).unwrap(), addr).unwrap();
    });
    let entries = discover(target).unwrap();
    thread.join().unwrap();
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0].name, "Logger");
    assert_eq!(entries[0].tcp.as_deref(), Some("127.0.0.1:50500"));
    assert_eq!(entries[0].ws.as_deref(), Some("ws://127.0.0.1:50501/ltnexus/live"));
}

#[test]
fn invalid_authorities_are_refused_before_connect() {
    for bad in ["", "host:0", "ws://host/a", "ws://user@host", "https://localhost"] {
        assert!(Client::connect(bad.into(), None).is_err());
    }
}
