//! Both transports use the reference 1.1 codec. Its convenience subscriber
//! has a static filter and treats an empty filter as all channels, so manage
//! the catalogue and the changing set of visible channels here.
use std::{
    collections::{HashMap, HashSet},
    io::{self, Error, ErrorKind},
    time::Duration,
};

use ltn_protocol::wire;
use serde_json::{Value, json};
use tokio::{
    sync::{mpsc, watch},
    time::{self, Instant},
};
use uuid::Uuid;

use crate::{
    Channel, Event, Sample, Selection,
    transport::{Endpoint, Writer},
};

pub(crate) async fn run(endpoint: Endpoint, expected: Option<Uuid>, events: mpsc::Sender<Event>, selection: watch::Receiver<Selection>) {
    let mut worker = Worker { events, selection, expected, catalog_number: 0, dropped: 0 };
    while !worker.events.is_closed() {
        worker.emit(Event::Status("Connecting to LTN source…".into())).await;
        if let Err(err) = worker.listen(&endpoint).await {
            worker.emit(Event::Disconnected(format!("{err}. Retrying…"))).await;
        }
        time::sleep(Duration::from_secs(1)).await;
    }
}

struct Worker {
    events: mpsc::Sender<Event>,
    selection: watch::Receiver<Selection>,
    expected: Option<Uuid>,
    catalog_number: u64,
    dropped: u64,
}

impl Worker {
    // Lifecycle events must stay in order and cannot be dropped. Only the
    // worker waits for a full queue, and cancellation interrupts any wait.
    async fn emit(&mut self, event: Event) {
        if self.dropped > 0 {
            let _ = self.events.send(Event::Dropped(self.dropped)).await;
            self.dropped = 0;
        }
        let _ = self.events.send(event).await;
    }

    fn deliver(&mut self, samples: Vec<Sample>) {
        let count = samples.len() as u64;
        if count > 0 && (self.dropped > 0 || self.events.try_send(Event::Samples(samples)).is_err()) {
            self.dropped = self.dropped.saturating_add(count);
        }
    }

    async fn listen(&mut self, endpoint: &Endpoint) -> io::Result<()> {
        let (mut reader, mut writer) = endpoint.open().await?;
        let mut catalog = self.catalog(reader.read().await?, None, &mut writer).await?;
        let mut heartbeat = time::interval_at(Instant::now() + wire::HEARTBEAT, wire::HEARTBEAT);
        heartbeat.set_missed_tick_behavior(time::MissedTickBehavior::Skip);
        loop {
            // Never cancel a partial TCP read when the user selects a channel
            // or the client heartbeat falls due.
            let next = reader.read();
            tokio::pin!(next);
            let message = loop {
                tokio::select! {
                    result = &mut next => break result?,
                    _ = heartbeat.tick() => {
                        writer.send(json!({"type":"heartbeat","sentUtc":wire::now()})).await?;
                    }
                    _ = self.events.send(Event::Dropped(self.dropped)), if self.dropped > 0 => {
                        self.dropped = 0;
                    }
                    result = self.selection.changed() => {
                        if result.is_err() { return Ok(()); }
                        let (number, ids) = self.selection.borrow_and_update().clone();
                        if number == self.catalog_number {
                            catalog.subscribe(&ids, &mut writer).await?;
                        }
                    }
                }
            };
            match message["type"].as_str() {
                Some("catalog") => {
                    catalog = self.catalog(message, Some(&catalog), &mut writer).await?;
                }
                Some("samples") => self.deliver(catalog.samples(&message)?),
                Some("heartbeat") => (),
                _ => return Err(invalid("Unexpected LTN message from publisher")),
            }
        }
    }

    async fn catalog(&mut self, msg: Value, previous: Option<&Catalog>, writer: &mut Writer) -> io::Result<Catalog> {
        if msg["type"] != "catalog" {
            return Err(invalid("Expected an LTN catalogue first"));
        }
        let source = uuid(&msg["sourceId"])?;
        let instance = uuid(&msg["instanceId"])?;
        let run = uuid(&msg["runId"])?;
        if self.expected.is_some_and(|id| id != source) {
            return Err(invalid("LTN source ID changed"));
        }
        if previous.is_some_and(|prev| prev.instance != instance || prev.run == run) {
            return Err(invalid("Invalid replacement LTN catalogue"));
        }
        self.expected = Some(source);
        let mut catalog = Catalog { instance, run, channels: HashMap::new(), sequences: HashMap::new() };
        let mut channels = Vec::new();
        for c in msg["channels"].as_array().unwrap() {
            let channel = Channel {
                id: string(&c["id"]),
                name: string(&c["name"]),
                unit: string(&c["unit"]),
                group: string(&c["group"]),
                numeric: c["valueType"] == "number",
                rate_hz: c["nominalRateHz"].as_f64(),
                priority: c["priority"].as_u64().map(|p| p as u16),
            };
            catalog.channels.insert(
                channel.id.clone(),
                Input {
                    numeric: channel.numeric,
                    source: uuid(&c["originSourceId"])?,
                    channel: string(&c["originChannelId"]),
                    direct: c["relayHop"] == 0,
                    selected: false,
                    previously_selected: false,
                },
            );
            channels.push(channel);
        }
        // Meet the initial handshake deadline even if the user will spend
        // several minutes choosing axes. Never request the whole catalogue.
        catalog.subscribe(&[], writer).await?;
        self.catalog_number += 1;
        self.emit(Event::Catalog { source_id: source.to_string(), run_id: run.to_string(), name: string(&msg["name"]), channels }).await;
        Ok(catalog)
    }
}

struct Input {
    numeric: bool,
    source: Uuid,
    channel: String,
    direct: bool,
    selected: bool,
    previously_selected: bool,
}

struct Catalog {
    instance: Uuid,
    run: Uuid,
    channels: HashMap<String, Input>,
    sequences: HashMap<(Uuid, Uuid, String), (u64, bool)>,
}

impl Catalog {
    async fn subscribe(&mut self, ids: &[String], writer: &mut Writer) -> io::Result<()> {
        let mut selected = Vec::new();
        let mut unique = HashSet::new();
        for id in ids {
            if self.channels.contains_key(id) && unique.insert(id) {
                selected.push(id);
            }
        }
        writer.send(json!({"type":"subscribe", "runId":self.run.to_string(), "channelIds":selected})).await?;
        for (id, input) in &mut self.channels {
            input.previously_selected |= input.selected;
            input.selected = unique.contains(id);
        }
        // Keep duplicate suppression across a selection change, but do not
        // report deliberate periods of non-subscription as packet loss.
        let active: HashSet<_> = self.channels.values().filter(|c| c.selected).map(|c| (c.source, c.channel.as_str())).collect();
        for ((source, _, id), (_, continuous)) in &mut self.sequences {
            *continuous &= active.contains(&(*source, id.as_str()));
        }
        Ok(())
    }

    fn samples(&mut self, msg: &Value) -> io::Result<Vec<Sample>> {
        if uuid(&msg["runId"])? != self.run {
            return Err(invalid("Stale LTN sample run"));
        }
        // The protocol helper rounds to milliseconds. A sample received just
        // after a live extrema reset could otherwise appear older than the reset.
        // This local timestamp is never transmitted to the publisher.
        let received = utc_nanos(::time::OffsetDateTime::now_utc());
        let mut samples = Vec::new();
        for item in msg["samples"].as_array().unwrap() {
            let id = string(&item["channelId"]);
            let channel = self.channels.get(&id).ok_or_else(|| invalid("Unknown LTN channel"))?;
            let source = uuid(&item["originSourceId"])?;
            let run = uuid(&item["originRunId"])?;
            let origin = string(&item["originChannelId"]);
            if channel.source != source
                || channel.channel != origin
                || channel.direct != (item["relayHop"] == 0)
                || (channel.direct && run != self.run)
            {
                return Err(invalid("Unexpected LTN sample origin"));
            }
            let value = item["numberValue"].as_f64();
            if item["quality"] == "good" && channel.numeric != value.is_some() {
                return Err(invalid("LTN sample type differs from catalogue"));
            }
            if !channel.selected {
                // In-flight readings can arrive just after deselection.
                if channel.previously_selected {
                    continue;
                }
                return Err(invalid("Unsubscribed LTN channel"));
            }
            let sequence = item["sequence"].as_u64().unwrap();
            let key = (source, run, origin.clone());
            let previous = self.sequences.get(&key).copied();
            if previous.is_some_and(|(p, _)| sequence <= p) {
                continue;
            }
            // A faulty relay must not grow the origin table without limit.
            if previous.is_none() && self.sequences.len() >= 4096 {
                return Err(invalid("Too many LTN sample origins"));
            }
            self.sequences.insert(key, (sequence, true));
            samples.push(Sample {
                id,
                value,
                text: item["textValue"].as_str().map(str::to_owned),
                quality: string(&item["quality"]),
                sampled_utc: item["sampledUtc"].as_str().map(str::to_owned),
                received_utc: received.clone(),
                sequence,
                origin_source: source.to_string(),
                origin_run: run.to_string(),
                origin_channel: origin,
                missing: match previous {
                    Some((p, true)) => sequence - p - 1,
                    _ => 0,
                },
            });
        }
        Ok(samples)
    }
}

fn invalid(reason: &'static str) -> Error {
    Error::new(ErrorKind::InvalidData, reason)
}

// The reference wire codec has already validated all fields and types.
fn string(value: &Value) -> String {
    value.as_str().unwrap_or_default().to_owned()
}
fn uuid(value: &Value) -> io::Result<Uuid> {
    Uuid::parse_str(value.as_str().unwrap_or_default()).map_err(Error::other)
}

/// RFC 3339 in UTC with nine fractional digits, as `2026-01-02T03:04:05.000000006Z`.
fn utc_nanos(t: ::time::OffsetDateTime) -> String {
    format!(
        "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}.{:09}Z",
        t.year(),
        u8::from(t.month()),
        t.day(),
        t.hour(),
        t.minute(),
        t.second(),
        t.nanosecond()
    )
}

#[cfg(test)]
mod utc_tests {
    #[test]
    fn the_receipt_time_keeps_nine_fractional_digits_and_sorts_as_text() {
        let t = ::time::OffsetDateTime::from_unix_timestamp_nanos(1_767_323_045_000_000_006).unwrap();
        assert_eq!(super::utc_nanos(t), "2026-01-02T03:04:05.000000006Z");
        assert!(super::utc_nanos(t) < super::utc_nanos(t + ::time::Duration::nanoseconds(1)));
    }
}
