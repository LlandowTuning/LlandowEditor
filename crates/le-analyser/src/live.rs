mod trigger;
use trigger::Trigger;

use le_ltn::{Client, Event, Found};
use le_telemetry::*;
use std::{
    collections::{HashMap, HashSet},
    sync::mpsc,
    time::{Instant, SystemTime, UNIX_EPOCH},
};
use time::{OffsetDateTime, format_description::well_known::Rfc3339};

use crate::capture::Recorder;
pub struct Source {
    pub client: Client,
    pub endpoint: String,
    pub id: String,
    pub name: String,
    pub status: String,
    pub run: String,
    pub catalogue: Vec<le_ltn::Channel>,
    pub(crate) slots: HashMap<String, usize>,
    pub(crate) selected: HashSet<String>,
    last_mark: f64,
    stamp: Option<f64>,
}
#[derive(Default)]
pub struct Connections {
    pub endpoint: String,
    pub target: String,
    pub found: Vec<Found>,
    pub sources: Vec<Source>,
    pub probe: Option<mpsc::Receiver<Result<Vec<Found>, String>>>,
    pub rec: Option<Recorder>,
    trigger: Option<Trigger>,
    pub trigger_channel: Option<usize>,
    pub threshold: f64,
    pub notice: Option<String>,
    // Slots are append-only for a live session. A unit change gets a new slot.
    pub extrema: HashMap<usize, Extrema>,
    reset: HashMap<usize, f64>,
    reset_all: f64,
    pub frozen: HashSet<String>,
    start: Option<Instant>,
    pub labels: HashMap<String, String>,
    last_trim: f64,
    seen: HashMap<(String, String, String), u64>,
}
#[derive(Clone, Copy, Debug)]
pub struct Extrema {
    pub low: f64,
    pub high: f64,
    pub last: f64,
    pub t: f64,
}
impl Extrema {
    fn accept(map: &mut HashMap<usize, Self>, slot: usize, t: f64, value: f64) {
        let range = map.entry(slot).or_insert(Self { low: value, high: value, last: value, t });
        range.low = range.low.min(value);
        range.high = range.high.max(value);
        range.last = value;
        range.t = t;
    }
    pub fn current(&self, channel: &Channel, now: f64) -> Option<f64> {
        if now - self.t > channel.max_age() || channel.samples.last()?.number().is_none() { None } else { Some(self.last) }
    }
}

fn utc(s: &str) -> Option<f64> {
    Some(OffsetDateTime::parse(s, &Rfc3339).ok()?.unix_timestamp_nanos() as f64 * 1e-9)
}
fn invalidate(ch: &mut Channel, t: f64) {
    if let Some(s) = ch.samples.last()
        && s.quality == Quality::Good
    {
        ch.samples.push(Sample { t: t.max(s.t), quality: Quality::Unavailable, ..Default::default() });
    }
}
impl Source {
    pub fn connect(endpoint: String, expected: Option<String>) -> Result<Self, String> {
        Ok(Self {
            client: Client::connect(endpoint.clone(), expected)?,
            endpoint,
            id: String::new(),
            name: String::new(),
            status: "Connecting…".into(),
            run: String::new(),
            catalogue: Vec::new(),
            slots: HashMap::new(),
            selected: HashSet::new(),
            last_mark: 0.,
            stamp: None,
        })
    }
    pub fn clear(&self, log: &mut Log, t: f64) {
        for &i in self.slots.values() {
            invalidate(&mut log.channels[i], t);
        }
    }
}
impl Connections {
    pub fn new() -> Self {
        Self { endpoint: "127.0.0.1:50423".into(), target: "255.255.255.255:50421".into(), ..Default::default() }
    }
    pub fn begin(&mut self) -> Log {
        // Sample the two clocks together, before clearing the previous session.
        let start_utc = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_secs_f64();
        self.start = Some(Instant::now());
        self.labels.clear();
        self.extrema.clear();
        self.reset.clear();
        self.reset_all = 0.;
        self.trigger_channel = None;
        self.threshold = 0.5;
        self.trigger = None;
        self.notice = None;
        self.seen.clear();
        self.last_trim = 0.;
        Log { start_utc: Some(start_utc), name: "Live measurements".into(), format: "LTN".into(), ..Default::default() }
    }
    pub fn now(&self) -> f64 {
        self.start.map_or(0., |i| i.elapsed().as_secs_f64())
    }
    pub fn reset_extrema(&mut self, slot: Option<usize>) {
        let now = self.now();
        if let Some(slot) = slot {
            self.extrema.remove(&slot);
            self.reset.insert(slot, now);
        } else {
            self.extrema.clear();
            self.reset.clear();
            self.reset_all = now;
        }
    }

    pub fn since(&self, slot: usize) -> f64 {
        self.reset.get(&slot).copied().unwrap_or(self.reset_all)
    }

    fn observe(&mut self, slot: usize, t: f64, value: f64) {
        if t >= self.since(slot) {
            Extrema::accept(&mut self.extrema, slot, t, value);
        }
    }

    pub fn disconnect(&mut self, i: usize, log: &mut Log) {
        let s = self.sources.remove(i);
        let t = self.now();
        if let Some(r) = &mut self.rec {
            r.disconnected(&s.id, t);
        }
        s.clear(log, t);
        self.interrupt_trigger(&s.id, "source disconnected");
    }
    pub fn select(&mut self, log: &Log, visible: &[usize], required: &HashSet<String>) {
        for source in &mut self.sources {
            let wanted: HashSet<_> = source
                .slots
                .iter()
                .filter(|(id, i)| {
                    let key = log.channels[**i].key();
                    id.as_str() == "user.mark"
                        || visible.contains(*i)
                        || self.trigger.as_ref().is_some_and(|trigger| trigger.slot == **i)
                        || required.contains(&key)
                        || self.frozen.contains(&key)
                })
                .map(|(id, _)| id.clone())
                .collect();
            if source.selected != wanted {
                source.client.select(wanted.iter().cloned().collect());
                source.selected = wanted;
            }
        }
    }
    pub fn start_recording(&mut self, path: &std::path::Path, log: &Log) -> Result<(), String> {
        self.start_recording_at(path, log, self.now())
    }
    fn start_recording_at(&mut self, path: &std::path::Path, log: &Log, t: f64) -> Result<(), String> {
        let mut rec = Recorder::start_at(path, log.start_utc, t)?;
        self.frozen.clear();
        for s in &self.sources {
            rec.catalog(&s.id, &s.run, &s.name, &s.catalogue, t);
            for id in &s.selected {
                if let Some(&i) = s.slots.get(id) {
                    self.frozen.insert(log.channels[i].key());
                }
            }
        }
        self.rec = Some(rec);
        Ok(())
    }
    pub fn finish(&mut self) -> Result<(), String> {
        self.trigger = None;
        self.frozen.clear();
        if let Some(r) = self.rec.take() {
            r.finish()?;
        }
        Ok(())
    }
    /// Keep source observations on the common clock. An archived clock or a
    /// large host offset starts a segment anchored to its first receipt.
    pub fn poll(&mut self, log: &mut Log, visible: &mut Vec<usize>) -> bool {
        let now = self.now();
        let mut changed = false;
        // Reserve each publisher for exactly one connection, even while reconnecting.
        // A second endpoint must never share its slots, trigger or recording.
        let mut owners: HashMap<_, _> =
            self.sources.iter().enumerate().filter(|(_, s)| !s.id.is_empty()).map(|(i, s)| (s.id.clone(), i)).collect();
        for source_index in 0..self.sources.len() {
            for _ in 0..40 {
                let s = &mut self.sources[source_index];
                let Some(ev) = s.client.poll() else { break };
                match ev {
                    Event::Status(msg) => s.status = msg,
                    Event::Disconnected(msg) => {
                        s.status = msg;
                        s.clear(log, now);
                        if let Some(r) = &mut self.rec {
                            r.disconnected(&s.id, now);
                        }
                        s.stamp = None;
                        s.run.clear();
                        s.last_mark = 0.;
                        let id = s.id.clone();
                        self.interrupt_trigger(&id, "source disconnected");
                    }
                    Event::Dropped(_) if s.id.is_empty() => continue,
                    Event::Dropped(n) => {
                        log.dropped = log.dropped.saturating_add(n);
                        s.clear(log, now);
                        if let Some(r) = &mut self.rec {
                            r.loss(&s.id, now, n);
                        }
                        let id = s.id.clone();
                        self.interrupt_trigger(&id, "sample loss");
                    }
                    Event::Catalog { source_id, run_id, name, mut channels } => {
                        if *owners.entry(source_id.clone()).or_insert(source_index) != source_index {
                            s.status = "Duplicate source · disconnect this endpoint".into();
                            continue;
                        }
                        let id = s.id.clone();
                        self.interrupt_trigger(&id, "source catalogue changed");
                        let s = &mut self.sources[source_index];
                        s.clear(log, now);
                        s.slots.clear();
                        s.selected.clear();
                        s.last_mark = 0.;
                        s.stamp = None;
                        s.id = source_id;
                        s.name = name;
                        s.run = run_id;
                        self.labels.insert(s.id.clone(), s.name.clone());
                        channels.sort_by_key(|c| c.priority.unwrap_or(u16::MAX));
                        if let Some(r) = &mut self.rec {
                            r.catalog(&s.id, &s.run, &s.name, &channels, now);
                        }
                        let mut defaults = 0;
                        for ch in &channels {
                            let i =
                                if let Some(i) = log.channels.iter().position(|c| c.source == s.id && c.id == ch.id && c.unit == ch.unit) {
                                    i
                                } else {
                                    if log.channels.len() >= 4096 {
                                        s.status = "Session channel limit reached".into();
                                        continue;
                                    }
                                    log.channels.push(Channel {
                                        source: s.id.clone(),
                                        id: ch.id.clone(),
                                        name: ch.name.clone(),
                                        unit: ch.unit.clone(),
                                        priority: ch.priority,
                                        rate_hz: ch.rate_hz,
                                        ..Default::default()
                                    });
                                    let i = log.channels.len() - 1;
                                    if ch.numeric && ch.id != "user.mark" && defaults < 3 && visible.len() < 8 {
                                        visible.push(i);
                                        defaults += 1;
                                    }
                                    i
                                };
                            let c = &mut log.channels[i];
                            c.priority = ch.priority;
                            c.rate_hz = ch.rate_hz;
                            c.name = ch.name.clone();
                            s.slots.insert(ch.id.clone(), i);
                        }
                        s.status = format!("Connected · {} channels", channels.len());
                        s.catalogue = channels;
                        changed = true;
                    }
                    Event::Samples(batch) => {
                        if s.run.is_empty() {
                            continue;
                        }
                        for a in batch {
                            let s = &mut self.sources[source_index];
                            let Some(&i) = s.slots.get(&a.id) else {
                                continue;
                            };
                            let k = (a.origin_source.clone(), a.origin_run.clone(), a.origin_channel.clone());
                            if self.seen.get(&k).is_some_and(|last| *last >= a.sequence) {
                                continue;
                            }
                            self.seen.insert(k, a.sequence);
                            let sampled = a.sampled_utc.as_deref().and_then(utc).or_else(|| utc(&a.received_utc));
                            let t = if let Some(stamp) = sampled {
                                let epoch = *s.stamp.get_or_insert_with(|| {
                                    let start = log.start_utc.unwrap_or(stamp - now);
                                    if (stamp - start - now).abs() < 1. {
                                        start
                                    } else {
                                        log.warnings.push(format!("{} uses first-receipt alignment. Check clock offset.", s.name));
                                        stamp - now
                                    }
                                });
                                (stamp - epoch).max(0.)
                            } else {
                                now
                            };
                            let ch = &log.channels[i];
                            let older = ch.samples.last().is_some_and(|last| t < last.t);
                            let rejected = older || t < now - ch.max_age() || t > now + 2.;
                            let ch = &mut log.channels[i];
                            // Keep rejected packets in the diagnostic capture with their
                            // actual timestamp. Never retime them onto a newer observation.
                            if rejected {
                                if let Some(r) = &mut self.rec
                                    && self.frozen.contains(&ch.key())
                                {
                                    r.rejected(&s.id, &a, t);
                                }
                                if !older && (t - now).abs() > 2. {
                                    s.stamp = sampled.map(|v| v - now);
                                }
                                log.dropped = log.dropped.saturating_add(1).saturating_add(a.missing);
                                if a.missing > 0 {
                                    invalidate(ch, now);
                                    self.feed_trigger(log, i, t, None, true);
                                }
                                continue;
                            }
                            if a.missing > 0 {
                                log.dropped += a.missing;
                                if let Some(last) = ch.samples.last() {
                                    invalidate(ch, last.t + 0.000001_f64.min((t - last.t) * 0.5));
                                }
                            }
                            let quality = match a.quality.as_str() {
                                "good" => Quality::Good,
                                "error" => Quality::Error,
                                _ => Quality::Unavailable,
                            };
                            let valid = a.value.filter(|v| quality == Quality::Good && v.is_finite());
                            if let Some(value) = valid {
                                self.observe(i, t, value);
                            }
                            let stop = self.feed_trigger(log, i, t, valid, a.missing > 0);
                            let s = &mut self.sources[source_index];
                            let ch = &mut log.channels[i];
                            if let Some(r) = &mut self.rec
                                && self.frozen.contains(&ch.key())
                            {
                                r.sample(&s.id, &a, t);
                            }
                            if a.id == "user.mark"
                                && let Some(level) = valid
                            {
                                if level > 0. && level != s.last_mark {
                                    let label = format!("{} · Mark {level}", s.name);
                                    if let Some(r) = &mut self.rec {
                                        r.mark(t, &label)
                                    }
                                    // Different devices can deliver marks out of timestamp order.
                                    let at = log.marks.partition_point(|m| m.t <= t);
                                    log.marks.insert(at, Mark { t, label });
                                }
                                s.last_mark = level;
                            }
                            ch.samples.push(Sample { t, value: a.value, text: a.text, quality, raw: None });
                            if stop {
                                self.stop_trigger("signal fell below threshold");
                            }
                        }
                    }
                }
            }
        }
        self.check_trigger(log, now);
        // The on-disk recording is independent of this rolling display cache.
        if now - self.last_trim > 2. {
            self.last_trim = now;
            let n = log.channels.iter().filter(|c| !c.samples.is_empty()).count().max(1);
            let cap = 2_000_000 / n;
            for ch in &mut log.channels {
                let cut = ch.samples.partition_point(|s| s.t < now - 300.).max(ch.samples.len().saturating_sub(cap));
                if cut > 0 {
                    ch.samples.drain(..cut);
                }
            }
            log.marks.retain(|m| m.t >= now - 300.);
            if self.seen.len() > 16384 {
                self.seen.clear()
            }
        }
        changed
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn delayed_readings_before_reset_cannot_repopulate_a_range() {
        let mut live = Connections::new();
        live.start = Some(Instant::now() - std::time::Duration::from_secs(1));
        live.observe(0, 0.8, 10.);
        live.observe(1, 0.8, 20.);
        live.reset_extrema(Some(0));
        live.observe(0, 0.9, 999.);
        assert!(!live.extrema.contains_key(&0));
        assert_eq!(live.extrema[&1].high, 20.);
        live.observe(0, live.since(0) + 0.01, 30.);
        assert_eq!(live.extrema[&0].high, 30.);
        live.reset_extrema(None);
        live.observe(1, 0.98, 1.);
        assert!(live.extrema.is_empty());
    }
}
