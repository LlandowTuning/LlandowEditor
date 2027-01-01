//! A damaged .ltlog must come back as a recording or an error: no panic, no
//! hang and no allocation far larger than the input. Cases are generated from
//! a fixed seed; a failure prints the seed and the case number.

use flate2::{Compression, read::GzDecoder, write::GzEncoder};
use le_telemetry::{Channel, Gap, Log, Mark, Quality, Sample, native};
use sha2::{Digest, Sha256};
use std::{
    alloc::{GlobalAlloc, Layout, System},
    cell::{Cell, RefCell},
    collections::BTreeMap,
    io::{Read, Write},
    panic::{AssertUnwindSafe, catch_unwind},
    sync::Once,
    time::{Duration, Instant},
};

const SEED: u64 = 0x5EED_10C5_0000_0002;
/// The samples here are a few hundred bytes, so nothing needs one block this big.
const LARGEST_BLOCK: usize = 64 << 20;
const HEADER: usize = 40;

thread_local! {
    static BIGGEST: Cell<usize> = const { Cell::new(0) };
    static READING: Cell<bool> = const { Cell::new(false) };
    static PANIC: RefCell<String> = const { RefCell::new(String::new()) };
}

struct Watch;
impl Watch {
    fn note(size: usize) {
        let _ = BIGGEST.try_with(|b| b.set(b.get().max(size)));
    }
}
// SAFETY: every call is passed to the system allocator unchanged.
unsafe impl GlobalAlloc for Watch {
    unsafe fn alloc(&self, l: Layout) -> *mut u8 {
        Self::note(l.size());
        unsafe { System.alloc(l) }
    }
    unsafe fn alloc_zeroed(&self, l: Layout) -> *mut u8 {
        Self::note(l.size());
        unsafe { System.alloc_zeroed(l) }
    }
    unsafe fn realloc(&self, p: *mut u8, l: Layout, size: usize) -> *mut u8 {
        Self::note(size);
        unsafe { System.realloc(p, l, size) }
    }
    unsafe fn dealloc(&self, p: *mut u8, l: Layout) {
        unsafe { System.dealloc(p, l) }
    }
}
#[global_allocator]
static WATCH: Watch = Watch;

struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
    fn below(&mut self, n: usize) -> usize {
        if n == 0 { 0 } else { (self.next() % n as u64) as usize }
    }
}

fn extremes(len: usize) -> [u64; 8] {
    [0, 1, u64::MAX, u64::MAX - 1, len as u64 + 1, 5_000_000, i64::MAX as u64, 1 << 31]
}

fn put(data: &mut [u8], at: usize, width: usize, value: u64) {
    for (to, from) in data.iter_mut().skip(at).zip(&value.to_le_bytes()[..width]) {
        *to = *from;
    }
}

fn mutate(rng: &mut Rng, sample: &[u8], other: &[u8]) -> Vec<u8> {
    let mut d = sample.to_vec();
    for _ in 0..1 + rng.below(3) {
        if d.is_empty() {
            break;
        }
        let at = rng.below(d.len());
        let run = 1 + rng.below(64).min(d.len() - at - 1);
        match rng.below(7) {
            0 => {
                for _ in 0..1 + rng.below(8) {
                    let i = rng.below(d.len());
                    d[i] ^= 1 << rng.below(8);
                }
            }
            1 => d[at..at + run].fill(if rng.below(2) == 0 { 0 } else { 0xFF }),
            2 => d.truncate(at),
            3 => {
                let part = d[at..at + run].to_vec();
                for _ in 0..1 + rng.below(8) {
                    d.splice(at..at, part.iter().copied());
                }
            }
            4 => drop(d.drain(at..at + run)),
            5 => {
                d.truncate(at);
                d.extend_from_slice(&other[rng.below(other.len())..]);
            }
            _ => {
                let value = extremes(d.len())[rng.below(8)];
                put(&mut d, at, [1, 2, 4, 8][rng.below(4)], value);
            }
        }
    }
    d
}

/// Panics inside a case are collected; any other one, such as the final
/// report, still prints.
fn catch_panics() {
    static HOOK: Once = Once::new();
    HOOK.call_once(|| {
        let print = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |info| {
            if READING.get() {
                PANIC.with(|p| *p.borrow_mut() = info.to_string());
            } else {
                print(info);
            }
        }));
    });
}

#[derive(Default)]
struct Report {
    case: usize,
    /// First case that showed each distinct failure.
    failures: BTreeMap<String, usize>,
}
impl Report {
    fn read(&mut self, bytes: &[u8]) {
        BIGGEST.set(0);
        let start = Instant::now();
        catch_panics();
        READING.set(true);
        let ok = catch_unwind(AssertUnwindSafe(|| drop(native::decode(bytes)))).is_ok();
        READING.set(false);
        let biggest = BIGGEST.get();
        if !ok {
            let message = PANIC.with(|p| p.borrow().clone());
            self.failures.entry(message).or_insert(self.case);
        } else if biggest > LARGEST_BLOCK {
            self.failures.entry(format!("allocated {} MiB in one block", biggest >> 20)).or_insert(self.case);
        } else if start.elapsed() > Duration::from_secs(5) {
            self.failures.entry("took more than 5 s".into()).or_insert(self.case);
        }
        self.case += 1;
    }
}

/// The file header around a compressed payload, with a matching checksum so
/// the damage reaches the parser.
fn wrap(payload: &[u8]) -> Vec<u8> {
    let mut bytes = b"LTLOG\0\x01\0".to_vec();
    bytes.extend(Sha256::digest(payload));
    bytes.extend(payload);
    bytes
}

fn compressed(body: &[u8]) -> Vec<u8> {
    let mut writer = GzEncoder::new(Vec::new(), Compression::fast());
    writer.write_all(body).unwrap();
    wrap(&writer.finish().unwrap())
}

fn recordings() -> [Log; 2] {
    let sample = |t, value, raw, text: Option<&str>| Sample { t, value, raw, text: text.map(Into::into), quality: Quality::Good };
    let full = Log {
        name: "Bench".into(),
        format: "CSV".into(),
        dropped: 3,
        start_utc: Some(1_700_000_000.),
        marks: vec![Mark { t: 0.01, label: "Trigger".into() }],
        warnings: vec!["Recovered".into()],
        gaps: vec![Gap { start: 0.05, end: 0.1, reason: "Disconnected".into() }],
        channels: vec![
            Channel {
                source: "S".into(),
                id: "1".into(),
                name: "Engine".into(),
                unit: "rpm".into(),
                priority: Some(2),
                rate_hz: Some(50.),
                states: vec![(1., "Active".into())],
                samples: vec![sample(0., Some(1.), Some(2), Some("on")), sample(0.1, None, None, None)],
            },
            Channel { id: "2".into(), ..Channel::default() },
        ],
    };
    let plain = Log { channels: vec![Channel { samples: vec![sample(1., Some(2.), None, None)], ..Channel::default() }], ..Log::default() };
    [full, plain]
}

#[test]
fn a_recording_with_a_sample_count_beyond_its_data_is_refused() {
    let mut body = Vec::new();
    // Empty name and format, no start time, nothing dropped, no warnings,
    // marks or gaps, then one channel.
    body.extend([0; 4 + 4 + 1 + 8 + 4 + 4 + 4]);
    body.extend(1u32.to_le_bytes());
    // Four empty texts, no priority or rate and no states.
    body.extend([0; 4 * 4 + 1 + 1 + 4]);
    body.extend(5_000_000u32.to_le_bytes());
    let file = compressed(&body);
    BIGGEST.set(0);
    assert!(native::decode(&file).unwrap_err().contains("Cannot open native log"));
    assert!(BIGGEST.get() < LARGEST_BLOCK, "{} bytes in one block for a {} byte file", BIGGEST.get(), file.len());
}

#[test]
fn damaged_ltlog_recordings_are_read_or_refused() {
    let mut rng = Rng(SEED);
    let mut report = Report::default();
    let files: Vec<_> = recordings().iter().map(|log| native::encode(log).unwrap()).collect();
    let bodies: Vec<_> = files
        .iter()
        .map(|file| {
            let mut body = Vec::new();
            GzDecoder::new(&file[HEADER..]).read_to_end(&mut body).unwrap();
            native::decode(&compressed(&body)).unwrap();
            body
        })
        .collect();

    // The container: header, checksum and compressed stream.
    for file in &files {
        for n in 0..file.len() {
            report.read(&file[..n]);
            if n >= HEADER {
                report.read(&wrap(&file[HEADER..n]));
            }
        }
    }
    for i in 0..600 {
        let file = &files[i % files.len()];
        report.read(&mutate(&mut rng, file, &files[0]));
        report.read(&wrap(&mutate(&mut rng, &file[HEADER..], &files[0][HEADER..])));
    }
    // The body: every boundary, every length and count, then random damage.
    for body in &bodies {
        for n in 0..body.len() {
            report.read(&compressed(&body[..n]));
        }
        for at in 0..body.len() {
            for width in [4, 8] {
                for value in extremes(body.len()) {
                    let mut d = body.clone();
                    put(&mut d, at, width, value);
                    report.read(&compressed(&d));
                }
            }
        }
    }
    for i in 0..1500 {
        report.read(&compressed(&mutate(&mut rng, &bodies[i % bodies.len()], &bodies[0])));
    }
    eprintln!("ltlog: {} cases", report.case);
    assert!(report.failures.is_empty(), "seed {SEED:#x}, failure and first case: {:#?}", report.failures);
}
