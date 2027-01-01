//! Versioned newline-delimited JSON. A newline commits a record. A crash
//! can lose the buffered tail but cannot invalidate earlier complete lines.
use std::{
    collections::HashMap,
    fs::File,
    io::{self, BufRead, BufReader, BufWriter, Read, Write},
    path::Path,
    sync::{
        Arc, OnceLock,
        atomic::{AtomicUsize, Ordering},
        mpsc,
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

use le_telemetry::{Channel, Log, Mark, Quality, Sample};
use serde::{Deserialize, Serialize};
use time::{OffsetDateTime, format_description::well_known::Rfc3339};

const VERSION: u8 = 2;
pub(crate) const INCOMPLETE: &str = "Recording ended unexpectedly. Recovered complete records only.";
const QUEUE_CAPACITY: usize = 4096;
// Accommodate the opening snapshot of every connected source, even when
// each catalogue advertises the maximum number of channels.
const MAX_SOURCES: usize = 16;
const QUEUE_WEIGHT: usize = QUEUE_CAPACITY + MAX_SOURCES * 1024;
const MAX_LINE: u64 = 1 << 20;
const MAX_SAMPLES: usize = 5_000_000;
const MAX_CHANNELS: usize = 4096;
const MAX_MARKS: usize = 100_000;

#[derive(Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum Entry {
    Header { version: u8, origin: Option<f64>, session_utc: Option<f64> },
    Rejected { t: f64, source: String, data: le_ltn::Sample },
    Catalog { t: f64, source: String, run: String, name: String, channels: Vec<le_ltn::Channel> },
    Sample { t: f64, source: String, data: le_ltn::Sample },
    Mark { t: f64, label: String },
    Loss { t: f64, source: String, count: u64 },
    Disconnected { t: f64, source: String },
    End,
}

impl Entry {
    fn weight(&self) -> usize {
        match self {
            Self::Catalog { channels, .. } => channels.len().max(1),
            Self::End => 0,
            _ => 1,
        }
    }
}

pub struct Recorder {
    origin: Option<f64>,
    tx: mpsc::SyncSender<Entry>,
    worker: JoinHandle<()>,
    failure: Arc<OnceLock<String>>,
    pending: Arc<AtomicUsize>,
}

impl Recorder {
    #[allow(dead_code)] // Also used by capture-only clients with no session clock.
    pub fn start(path: &Path) -> Result<Self, String> {
        Self::open(path, None, None)
    }

    pub fn start_at(path: &Path, session_utc: Option<f64>, t: f64) -> Result<Self, String> {
        Self::open(path, session_utc, Some(t))
    }

    fn open(path: &Path, session_utc: Option<f64>, origin: Option<f64>) -> Result<Self, String> {
        let file = File::create_new(path).map_err(|e| format!("Could not create capture: {e}"))?;
        let mut out = BufWriter::new(file);
        write_entry(&mut out, &Entry::Header { version: VERSION, session_utc, origin })
            .and_then(|_| out.flush())
            .map_err(|e| format!("Could not start capture: {e}"))?;
        let (tx, rx) = mpsc::sync_channel(QUEUE_CAPACITY);
        let failure = Arc::new(OnceLock::new());
        let pending = Arc::new(AtomicUsize::new(0));
        let error = failure.clone();
        let slots = pending.clone();
        let worker = thread::Builder::new()
            .name("LTN recorder".into())
            .spawn(move || {
                if let Err(e) = record(&mut out, rx, &slots) {
                    let _ = error.set(format!("Recording stopped: {e}"));
                }
            })
            .map_err(|e| format!("Could not start recorder: {e}"))?;
        Ok(Self { origin, tx, worker, failure, pending })
    }

    fn queue(&self, entry: Entry) {
        if self.failure.get().is_some() {
            return;
        }
        // A catalogue of 1024 channels takes 1024 slots. A burst of resets
        // cannot fill the queue with thousands of large catalogue objects.
        let n = entry.weight();
        if self.pending.fetch_add(n, Ordering::Relaxed) + n > QUEUE_WEIGHT || self.tx.try_send(entry).is_err() {
            self.pending.fetch_sub(n, Ordering::Relaxed);
            // Fail closed. A missing catalogue would make later readings ambiguous.
            let _ = self.failure.set("Recording stopped. The writer could not keep up. Earlier data can be reopened.".into());
        }
    }

    pub fn catalog(&mut self, source: &str, run: &str, name: &str, channels: &[le_ltn::Channel], t: f64) {
        if !source.is_empty() && !run.is_empty() {
            self.queue(Entry::Catalog { t, source: source.into(), run: run.into(), name: name.into(), channels: channels.to_vec() });
        }
    }
    pub fn sample(&mut self, source: &str, s: &le_ltn::Sample, t: f64) {
        if self.origin.is_some_and(|start| t < start) {
            self.rejected(source, s, t);
        } else {
            self.queue(Entry::Sample { t, source: source.into(), data: s.clone() });
        }
    }
    pub fn rejected(&mut self, source: &str, s: &le_ltn::Sample, t: f64) {
        self.queue(Entry::Rejected { t, source: source.into(), data: s.clone() });
    }
    pub fn mark(&mut self, t: f64, label: &str) {
        if !self.origin.is_some_and(|start| t < start) {
            self.queue(Entry::Mark { t, label: label.into() });
        }
    }
    pub fn loss(&mut self, source: &str, t: f64, count: u64) {
        self.queue(Entry::Loss { t, source: source.into(), count });
    }
    pub fn disconnected(&mut self, source: &str, t: f64) {
        if !source.is_empty() {
            self.queue(Entry::Disconnected { t, source: source.into() });
        }
    }
    pub fn issue(&self) -> Option<String> {
        self.failure.get().cloned()
    }
    pub fn finish(self) -> Result<(), String> {
        if self.failure.get().is_none() {
            let _ = self.tx.send(Entry::End);
        }
        drop(self.tx);
        self.worker.join().map_err(|_| "Recorder worker stopped unexpectedly")?;
        match self.failure.get() {
            Some(e) => Err(e.clone()),
            None => Ok(()),
        }
    }
}

fn write_entry(out: &mut BufWriter<File>, entry: &Entry) -> io::Result<()> {
    serde_json::to_writer(&mut *out, entry)?;
    out.write_all(b"\n")
}

fn record(out: &mut BufWriter<File>, rx: mpsc::Receiver<Entry>, pending: &AtomicUsize) -> io::Result<()> {
    let mut samples = 0;
    let mut marks = 0;
    let mut last = Instant::now();
    let interval = Duration::from_millis(250);
    loop {
        match rx.recv_timeout(interval.saturating_sub(last.elapsed())) {
            Ok(entry) => {
                pending.fetch_sub(entry.weight(), Ordering::Relaxed);
                match &entry {
                    Entry::Sample { .. } | Entry::Rejected { .. } => samples += 1,
                    Entry::Mark { .. } => marks += 1,
                    _ => (),
                }
                if samples > MAX_SAMPLES || marks > MAX_MARKS {
                    out.flush()?;
                    return Err(io::Error::other("Capture limit reached. Start a new recording."));
                }
                write_entry(out, &entry)?;
                if matches!(entry, Entry::End) {
                    break;
                }
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => break,
            Err(mpsc::RecvTimeoutError::Timeout) => (),
        }
        if last.elapsed() >= interval {
            out.flush()?;
            last = Instant::now();
        }
    }
    out.flush()?;
    out.get_ref().sync_all()
}

/// Stream one bounded record at a time. Reject corrupt committed data and
/// unsupported versions. Only an uncommitted final line may be ignored.
pub fn load(path: &Path) -> Result<Log, String> {
    let file = File::open(path).map_err(|e| e.to_string())?;
    let mut input = BufReader::new(file);
    let mut replay = Replay::default();
    replay.log.name = path.file_stem().unwrap_or_default().to_string_lossy().into_owned();
    replay.log.format = "LTN capture".into();
    let mut bytes = Vec::new();
    let mut line = 0usize;
    let mut complete = false;
    loop {
        bytes.clear();
        let n = input.by_ref().take(MAX_LINE + 1).read_until(b'\n', &mut bytes).map_err(|e| e.to_string())?;
        if n == 0 {
            break;
        }
        line += 1;
        if complete {
            return Err("Data after end of capture".into());
        }
        if n as u64 > MAX_LINE {
            return Err(format!("Capture line {line} exceeds 1 MiB"));
        }
        if !bytes.ends_with(b"\n") {
            if line == 1 {
                return Err("Missing capture header".into());
            }
            break;
        }
        let row: Entry = serde_json::from_slice(&bytes).map_err(|e| format!("Invalid capture line {line}: {e}"))?;
        match row {
            Entry::Header { version, .. } if line == 1 && version < VERSION => {
                return Err(format!(
                    "This recording is format version {version}, from an older analyser. This one reads version {VERSION} and no longer reads older ones"
                ));
            }
            Entry::Header { version: VERSION, session_utc, origin } if line == 1 => {
                replay.log.start_utc = session_utc;
                replay.origin = origin;
            }
            _ if line == 1 => return Err("Unknown capture format or version".into()),
            Entry::End => complete = true,
            _ => replay.add(row).map_err(|e| format!("Capture line {line}: {e}"))?,
        }
    }
    if line == 0 {
        return Err("Empty capture".into());
    }
    if !complete {
        replay.log.warnings.push(INCOMPLETE.into());
    }
    // The live clock starts on connection. A capture can begin much later.
    // Preserve the session clock on disk and show recording-relative time.
    if let Some(start) = replay.origin.or(replay.first_catalog) {
        for channel in &mut replay.log.channels {
            for sample in &mut channel.samples {
                sample.t = (sample.t - start).max(0.);
            }
        }
        for mark in &mut replay.log.marks {
            mark.t = (mark.t - start).max(0.);
        }
        replay.log.start_utc = replay.log.start_utc.map(|utc| utc + start);
    }
    replay.log.channels.sort_by_key(|c| c.priority.unwrap_or(u16::MAX));
    replay.log.normalize();
    Ok(replay.log)
}

#[derive(Default)]
struct Replay {
    log: Log,
    first_catalog: Option<f64>,
    origin: Option<f64>,
    // Old captures could contain two simultaneous publisher runs in their opening snapshot.
    runs: HashMap<String, (String, f64, bool)>,
    // Index the current catalogue independently for each publisher.
    slots: HashMap<String, HashMap<String, Slot>>,
    samples: usize,
}

struct Slot {
    definition: le_ltn::Channel,
    index: Option<usize>,
}

impl Slot {
    // Every catalogue is captured, even when the operator selects only two
    // of its 1024 channels. Only recorded channels consume the replay budget.
    fn channel<'a>(&mut self, channels: &'a mut Vec<Channel>, source: &str) -> Result<&'a mut Channel, String> {
        let index = if let Some(index) = self.index {
            index
        } else {
            let c = &self.definition;
            let i = if let Some(i) = channels.iter().position(|v| v.source == source && v.id == c.id && v.unit == c.unit) {
                i
            } else {
                if channels.len() >= MAX_CHANNELS {
                    return Err("Capture exceeds 4096 channels".into());
                }
                channels.push(Channel { source: source.into(), id: c.id.clone(), unit: c.unit.clone(), ..Default::default() });
                channels.len() - 1
            };
            channels[i].name = c.name.clone();
            channels[i].priority = c.priority;
            channels[i].rate_hz = c.rate_hz;
            self.index = Some(i);
            i
        };
        Ok(&mut channels[index])
    }
}

fn invalidate(channel: &mut Channel, t: f64) {
    if let Some(prev) = channel.samples.last()
        && prev.quality == Quality::Good
    {
        channel.samples.push(Sample { t: t.max(prev.t), quality: Quality::Unavailable, ..Default::default() });
    }
}

impl Replay {
    fn interrupt(&mut self, source: &str, t: f64) {
        if let Some(slots) = self.slots.get(source) {
            // Mark only the affected source. Other devices on the common
            // timeline continue recording while this one reconnects.
            for i in slots.values().filter_map(|slot| slot.index) {
                invalidate(&mut self.log.channels[i], t);
            }
        }
    }
    fn add(&mut self, row: Entry) -> Result<(), String> {
        match row {
            Entry::Catalog { t, source, channels, run, .. } => {
                self.first_catalog.get_or_insert(t);
                if source.is_empty()
                    || source.len() > 256
                    || channels.len() > 1024
                    || self.slots.len() >= MAX_SOURCES && !self.slots.contains_key(&source)
                {
                    return Err("Invalid source or catalogue size".into());
                }
                if let Some((owner, opened, conflict)) = self.runs.get_mut(&source)
                    && *opened == t
                    && *owner != run
                {
                    if !*conflict {
                        self.log.warnings.push(format!("Overlapping runs from {source}. Kept only samples identifiable as the first run."));
                    }
                    *conflict = true;
                    return Ok(());
                }
                self.runs.insert(source.clone(), (run, t, false));
                self.interrupt(&source, t);
                let mut slots = HashMap::new();
                for c in channels {
                    if c.id.is_empty() || c.id.len() > 256 || c.name.len() > 1024 || c.unit.len() > 128 {
                        return Err("Invalid channel in catalogue".into());
                    }
                    let id = c.id.clone();
                    if slots.insert(id, Slot { definition: c, index: None }).is_some() {
                        return Err("Duplicate channel in catalogue".into());
                    }
                }
                self.slots.insert(source, slots);
            }
            Entry::Sample { source, t, data } => {
                if self.samples >= MAX_SAMPLES {
                    return Err("Capture exceeds five million readings".into());
                }
                self.samples += 1;
                if self.runs.get(&source).is_some_and(|(run, _, conflict)| *conflict && data.origin_run != *run) {
                    self.log.dropped = self.log.dropped.saturating_add(1);
                    return Ok(());
                }
                let slot = self.slots.get_mut(&source).and_then(|s| s.get_mut(&data.id)).ok_or("Sample has no matching catalogue entry")?;
                let numeric = slot.definition.numeric;
                let quality = match data.quality.as_str() {
                    "good" if data.value.is_some() == numeric && data.text.is_some() != numeric => Quality::Good,
                    "error" if data.value.is_none() && data.text.is_none() => Quality::Error,
                    "unavailable" if data.value.is_none() && data.text.is_none() => Quality::Unavailable,
                    _ => return Err("Invalid sample quality or type".into()),
                };
                if self.log.start_utc.is_none()
                    && let Some(stamp) = [data.sampled_utc.as_deref(), Some(&data.received_utc)]
                        .into_iter()
                        .flatten()
                        .find_map(|s| OffsetDateTime::parse(s, &Rfc3339).ok())
                {
                    self.log.start_utc = Some(stamp.unix_timestamp_nanos() as f64 * 1e-9 - t);
                }
                let ch = slot.channel(&mut self.log.channels, &source)?;
                if ch.samples.last().is_some_and(|prev| prev.t > t) {
                    self.log.dropped = self.log.dropped.saturating_add(1).saturating_add(data.missing);
                    return Ok(());
                }
                // Older triggered files stamped the opening catalogue at receipt,
                // after their first samples. Retain that inter-sample spacing.
                if let Some(start) = &mut self.first_catalog {
                    *start = start.min(t);
                }
                if data.missing > 0 {
                    self.log.dropped = self.log.dropped.saturating_add(data.missing);
                    if let Some(last) = ch.samples.last() {
                        let gap = last.t + 0.000001_f64.min((t - last.t) * 0.5);
                        invalidate(ch, gap);
                    }
                }
                ch.samples.push(Sample { t, value: data.value, text: data.text, quality, raw: None });
            }
            Entry::Rejected { data, source, t } => {
                self.samples += 1;
                if self.samples > MAX_SAMPLES {
                    return Err("Capture exceeds five million readings".into());
                }
                self.log.dropped = self.log.dropped.saturating_add(1).saturating_add(data.missing);
                if data.missing > 0
                    && let Some(index) = self.slots.get(&source).and_then(|s| s.get(&data.id)).and_then(|slot| slot.index)
                {
                    invalidate(&mut self.log.channels[index], t);
                }
            }
            Entry::Loss { t, source, count } => {
                self.interrupt(&source, t);
                self.log.dropped = self.log.dropped.saturating_add(count);
            }
            Entry::Disconnected { t, source } => {
                self.interrupt(&source, t);
                self.slots.remove(&source);
                self.runs.remove(&source);
            }
            Entry::Mark { t, label } => {
                if self.log.marks.len() >= MAX_MARKS {
                    return Err("Too many event marks".into());
                }
                self.log.marks.push(Mark { t, label });
            }
            _ => return Err("Unexpected capture metadata".into()),
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        fs,
        path::PathBuf,
        time::{SystemTime, UNIX_EPOCH},
    };

    fn path(tag: &str) -> PathBuf {
        let stamp = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
        std::env::temp_dir().join(format!("le-{tag}-{}-{stamp}.ltcapture", std::process::id()))
    }

    fn fixture() -> ([le_ltn::Channel; 1], le_ltn::Sample) {
        let channels = [le_ltn::Channel {
            id: "rpm".into(),
            name: "Engine speed".into(),
            unit: "rpm".into(),
            group: "Engine".into(),
            numeric: true,
            rate_hz: Some(10.),
            priority: Some(1),
        }];
        let s = le_ltn::Sample {
            id: "rpm".into(),
            value: Some(1500.),
            text: None,
            quality: "good".into(),
            sampled_utc: Some("2026-01-01T00:00:00.123Z".into()),
            received_utc: "2026-01-01T00:00:00.125Z".into(),
            sequence: 2,
            origin_source: "origin".into(),
            origin_run: "origin-run".into(),
            origin_channel: "speed".into(),
            missing: 0,
        };
        (channels, s)
    }

    #[test]
    fn a_delayed_trigger_preserves_sample_time_and_utc_and_excludes_late_packets() {
        for explicit in [false, true] {
            let path = path("trigger-origin");
            let (channels, mut s) = fixture();
            let epoch = 1767225600.;
            let mut r = if explicit { Recorder::start_at(&path, Some(epoch), 9.91) } else { Recorder::start(&path) }.unwrap();
            r.catalog("ecu", "run", "ECU", &channels, if explicit { 9.91 } else { 10. });
            s.received_utc = "2026-01-01T00:00:10.000Z".into();
            for (t, batch) in [(9.91, "09.910"), (9.95, "09.950"), (10.01, "10.010")] {
                s.sequence += 1;
                s.sampled_utc = Some(format!("2026-01-01T00:00:{batch}Z"));
                r.sample("ecu", &s, t);
            }
            r.mark(9.95, "mid");
            s.value = Some(55.);
            r.rejected("ecu", &s, 9.8);
            r.finish().unwrap();
            let log = load(&path).unwrap();
            assert!(fs::read_to_string(&path).unwrap().contains("rejected"));
            fs::remove_file(path).unwrap();
            assert_eq!(log.dropped, 1);
            assert!((log.start_utc.unwrap() - epoch - 9.91).abs() < 1e-6);
            assert!((log.marks[0].t - 0.04).abs() < 1e-8);
            assert_eq!(log.channels[0].samples.len(), 3);
            for (sample, t) in log.channels[0].samples.iter().zip([0., 0.04, 0.10]) {
                assert!((sample.t - t).abs() < 1e-8);
                assert_eq!(sample.value, Some(1500.));
            }
        }
    }
    #[test]
    fn duplicate_opening_catalogues_do_not_mix_rpm_or_invalidate_the_owner() {
        let path = path("duplicate");
        let mut r = Recorder::start(&path).unwrap();
        let (channels, mut s) = fixture();
        for run in ["one", "two"] {
            r.catalog("ecu", run, "ECU", &channels, 10.);
        }
        for (t, run, rpm) in [(10.01, "one", 1250.), (10.05, "two", 4200.), (10.11, "one", 1270.)] {
            s.origin_run = run.into();
            s.value = Some(rpm);
            r.sample("ecu", &s, t);
        }
        r.finish().unwrap();
        let log = load(&path).unwrap();
        fs::remove_file(path).unwrap();
        assert_eq!(log.channels.len(), 1);
        assert_eq!(log.channels[0].samples.iter().map(|s| s.value.unwrap()).collect::<Vec<_>>(), [1250., 1270.]);
        assert_eq!(log.warnings.len(), 1);
    }

    fn synthetic(path: &Path) {
        let mut r = Recorder::start(path).unwrap();
        assert!(Recorder::start(path).is_err());
        let (channels, mut s) = fixture();
        for id in ["ecu", "dyno"] {
            r.catalog(id, "first", id, &channels, 90.);
            r.sample(id, &s, 90.125);
        }
        r.disconnected("ecu", 90.15);
        r.catalog("ecu", "next", "ECU", &channels, 90.2);
        s.sequence = 8;
        s.missing = 5;
        r.sample("ecu", &s, 90.25);
        r.loss("dyno", 90.30, 7);
        r.mark(90.31, "Reference");
        s.quality = "error".into();
        s.value = None;
        s.missing = 0;
        r.sample("ecu", &s, 90.35);
        assert!(r.issue().is_none());
        r.finish().unwrap();
    }

    #[test]
    fn capture_preserves_origin_clocks_marks_and_per_source_loss() {
        let path = path("roundtrip");
        synthetic(&path);
        let log = load(&path).unwrap();
        let raw = fs::read_to_string(&path).unwrap();
        fs::remove_file(path).unwrap();
        assert!(raw.contains("origin-run") && raw.contains("2026-01-01T00:00:00.123Z"));
        assert_eq!(log.dropped, 12);
        assert_eq!(log.marks.len(), 1);
        assert!((log.marks[0].t - 0.31).abs() < 1e-8);
        assert_eq!(log.channels[0].samples[0].t, 0.125);
        assert_eq!(log.channels.len(), 2);
        assert_eq!(log.channels[0].source, "ecu");
        assert_eq!(log.channels[0].priority, Some(1));
        assert_eq!(log.channels[0].at(0.18, &log.gaps), None);
        assert_eq!(log.channels[1].at(0.18, &log.gaps), Some(1500.));
        assert_eq!(log.channels[1].at(0.32, &log.gaps), None);
        assert_eq!(log.channels[0].samples.last().unwrap().quality, Quality::Error);
        assert!(log.warnings.is_empty());
    }

    #[test]
    fn unrecorded_channels_do_not_consume_the_sampled_channel_budget() {
        let mut replay = Replay::default();
        for source in 0..5 {
            let channels = (0..1024)
                .map(|i| le_ltn::Channel {
                    id: i.to_string(),
                    name: "Aux".into(),
                    unit: String::new(),
                    group: String::new(),
                    numeric: true,
                    rate_hz: None,
                    priority: None,
                })
                .collect();
            replay.add(Entry::Catalog { t: 0., source: source.to_string(), run: "run".into(), name: "Bench".into(), channels }).unwrap();
        }
        assert!(replay.log.channels.is_empty());
    }

    #[test]
    fn interrupted_tail_is_recovered_but_a_corrupt_committed_line_is_rejected() {
        let path = path("interrupted");
        synthetic(&path);
        let recording = crate::read_default(&path, None).unwrap();
        let native = le_telemetry::native::encode(&recording).unwrap();
        assert_eq!(le_telemetry::native::decode(&native).unwrap(), recording);
        let bytes = fs::read(&path).unwrap();
        fs::write(&path, &bytes[..bytes.len() - 4]).unwrap();
        assert!(crate::read_default(&path, None).unwrap_err().contains("end record"));
        let log = load(&path).unwrap();
        assert_eq!(log.warnings.len(), 1);
        assert_eq!(log.marks.len(), 1);
        fs::OpenOptions::new().append(true).open(&path).unwrap().write_all(b"\n").unwrap();
        assert!(load(&path).is_err());
        fs::remove_file(path).unwrap();
    }

    #[test]
    fn an_older_recording_is_refused_and_says_so() {
        let path = path("v1");
        synthetic(&path);
        let raw = fs::read_to_string(&path).unwrap();
        let (_, tail) = raw.split_once('\n').unwrap();
        let load_as = |version: u8| {
            fs::write(&path, format!("{{\"type\":\"header\",\"version\":{version}}}\n{tail}")).unwrap();
            load(&path)
        };
        let e = load_as(1).unwrap_err();
        assert!(e.contains("format version 1, from an older analyser"), "{e}");
        assert!(load_as(VERSION + 1).unwrap_err().contains("Unknown capture format or version"));
        assert_eq!(load_as(VERSION).unwrap().channels.len(), 2);
        fs::remove_file(path).unwrap();
    }
}
