//! Damaged recordings must come back as a log or an error: no panic, no hang
//! and no allocation far larger than the input. Cases are generated from a
//! fixed seed; a failure prints the seed and the case number. The last input
//! stays in cargo's scratch folder when the process itself is killed.

use falcon_mdf::{
    Conversion, Mf4Writer, SignalValues,
    blocks::{Expr, TableEntry},
};
use le_log_import::{Layout, Options, TimeUnit, load, preview};
use std::{
    alloc::{GlobalAlloc, System},
    cell::{Cell, RefCell},
    collections::{BTreeMap, HashMap},
    fs::File,
    io::{Seek, Write},
    panic::{AssertUnwindSafe, catch_unwind},
    path::PathBuf,
    sync::Once,
    time::{Duration, Instant},
};

const SEED: u64 = 0x5EED_10C5_0000_0001;
/// No sample here is larger than a few KiB, so nothing needs one block this big.
const LARGEST_BLOCK: usize = 64 << 20;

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
    unsafe fn alloc(&self, l: std::alloc::Layout) -> *mut u8 {
        Self::note(l.size());
        unsafe { System.alloc(l) }
    }
    unsafe fn alloc_zeroed(&self, l: std::alloc::Layout) -> *mut u8 {
        Self::note(l.size());
        unsafe { System.alloc_zeroed(l) }
    }
    unsafe fn realloc(&self, p: *mut u8, l: std::alloc::Layout, size: usize) -> *mut u8 {
        Self::note(size);
        unsafe { System.realloc(p, l, size) }
    }
    unsafe fn dealloc(&self, p: *mut u8, l: std::alloc::Layout) {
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
    [0, 1, u64::MAX, u64::MAX - 1, len as u64 + 1, i64::MAX as u64, 1 << 31, 1 << 27]
}

fn put(data: &mut [u8], at: usize, width: usize, value: u64, big: bool) {
    // `max` for a narrow field is all ones, which truncation already gives.
    let bytes = if big { value.to_be_bytes() } else { value.to_le_bytes() };
    let bytes = if big { &bytes[8 - width..] } else { &bytes[..width] };
    for (to, from) in data.iter_mut().skip(at).zip(bytes) {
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
                put(&mut d, at, [1, 2, 4, 8][rng.below(4)], value, rng.below(2) == 0);
            }
        }
    }
    d
}

/// Replace one field of a delimited text with a value a parser may trip over.
fn retoken(rng: &mut Rng, sample: &[u8]) -> Vec<u8> {
    const TOKENS: &[&str] = &[
        "",
        "0",
        "-1",
        "1e308",
        "-1e308",
        "inf",
        "NaN",
        "999999999999",
        "-999999999999",
        "18446744073709551616",
        "4294967295:59:59",
        "0:4294967295:0",
        ":",
        "::::",
        "9999-12-31T23:59:59Z",
        "0000-01-01T00:00:00-23:59",
        "Time",
        "STAMP",
        "marker",
        "MARK",
        "value",
        "channel_id",
        "()",
        "x (",
        "\"",
        ",",
        "\n",
        "é°µ",
    ];
    let cuts: Vec<usize> =
        std::iter::once(0).chain((0..sample.len()).filter(|&i| b",;\t|\n:".contains(&sample[i])).map(|i| i + 1)).collect();
    let mut d = sample.to_vec();
    for _ in 0..1 + rng.below(3) {
        let from = cuts[rng.below(cuts.len())].min(d.len());
        let to = d[from..].iter().position(|b| b",;\t|\n:".contains(b)).map_or(d.len(), |n| from + n);
        d.splice(from..to, TOKENS[rng.below(TOKENS.len())].bytes());
    }
    d
}

/// Recordings are recognised by their content, so most are named .bin: virus
/// scanners that check every .mlg or .csv as it changes make each case take
/// tens of milliseconds or more.
///
/// Each file is rewritten through one handle that stays open. A virus scanner
/// checks a file when it is closed after writing.
struct Folder {
    path: PathBuf,
    open: RefCell<HashMap<String, File>>,
}
impl Folder {
    fn new(label: &str) -> Self {
        let path = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("damaged-log-{label}-{}", std::process::id()));
        std::fs::create_dir_all(&path).unwrap();
        Self { path, open: Default::default() }
    }
    fn write(&self, name: &str, data: &[u8]) -> PathBuf {
        let path = self.path.join(name);
        let mut open = self.open.borrow_mut();
        let file = open.entry(name.into()).or_insert_with(|| File::create(&path).unwrap());
        file.rewind().unwrap();
        file.write_all(data).unwrap();
        file.set_len(data.len() as u64).unwrap();
        path
    }
}
impl Drop for Folder {
    fn drop(&mut self) {
        self.open.get_mut().clear();
        let _ = std::fs::remove_dir_all(&self.path);
    }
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
    fn run(&mut self, read: impl FnOnce()) {
        catch_panics();
        BIGGEST.set(0);
        let start = Instant::now();
        READING.set(true);
        let ok = catch_unwind(AssertUnwindSafe(read)).is_ok();
        READING.set(false);
        let biggest = BIGGEST.get();
        if !ok {
            let message = PANIC.with(|p| p.borrow().clone());
            self.failures.entry(message).or_insert(self.case);
        } else if biggest > LARGEST_BLOCK {
            self.failures.entry(format!("allocated {} MiB in one block", biggest >> 20)).or_insert(self.case);
        } else if start.elapsed() > Duration::from_secs(30) {
            self.failures.entry("took more than 30 s".into()).or_insert(self.case);
        }
        self.case += 1;
    }
    fn finish(self, label: &str) {
        eprintln!("{label}: {} cases", self.case);
        assert!(self.failures.is_empty(), "{label}, seed {SEED:#x}, failure and first case: {:#?}", self.failures);
    }
}

/// Every truncation, then random damage.
fn general(rng: &mut Rng, samples: &[Vec<u8>], random: usize, read: &mut dyn FnMut(&[u8])) {
    for sample in samples {
        let step = sample.len().div_ceil(600).max(1);
        for n in (0..sample.len()).step_by(step) {
            read(&sample[..n]);
        }
    }
    for i in 0..random {
        let other = &samples[rng.below(samples.len())];
        read(&mutate(rng, &samples[i % samples.len()], other));
    }
}

/// Set whatever starts at each step to the extreme values.
fn fields(sample: &[u8], upto: usize, step: usize, widths: &[usize], big: bool, read: &mut dyn FnMut(&[u8])) {
    for at in (0..upto.min(sample.len())).step_by(step) {
        for &width in widths {
            for value in extremes(sample.len()) {
                let mut d = sample.to_vec();
                put(&mut d, at, width, value, big);
                read(&d);
            }
        }
    }
}

/// Point each link at each block, which makes loops and blocks of the wrong
/// kind where the reader follows them.
fn relink(sample: &[u8], blocks: &[usize], step: usize, width: usize, read: &mut dyn FnMut(&[u8])) {
    for at in (64..sample.len().saturating_sub(width - 1)).step_by(step) {
        let mut held = [0; 8];
        held[..width].copy_from_slice(&sample[at..at + width]);
        let held = u64::from_le_bytes(held) as usize;
        if held != 0 && !blocks.contains(&held) {
            continue;
        }
        for &to in blocks {
            let mut d = sample.to_vec();
            put(&mut d, at, width, to as u64, false);
            read(&d);
        }
    }
}

fn check(label: &str, name: &str, samples: &[Vec<u8>], drive: impl FnOnce(&mut Rng, &mut dyn FnMut(&[u8]))) {
    let folder = Folder::new(label);
    let mut report = Report::default();
    for sample in samples {
        let path = folder.write(name, sample);
        load(&path, &Options::default()).unwrap_or_else(|e| panic!("{label}: the undamaged sample must open: {e}"));
    }
    let mut rng = Rng(SEED);
    drive(&mut rng, &mut |data| {
        let path = folder.write(name, data);
        report.run(|| drop(load(&path, &Options::default())));
    });
    report.finish(label);
}

fn mlg(version: u16) -> Vec<u8> {
    let (head, desc) = if version == 1 { (22, 55) } else { (24, 89) };
    let fields: [(u8, &[u8], &[u8], usize); 3] = [(2, b"Time", b"ms", 2), (3, b"RPM", b"rpm", 2), (7, b"Load", b"%", 4)];
    let data_at = head + desc * fields.len();
    let mut d = vec![0_u8; data_at];
    d[..6].copy_from_slice(b"MLVLG\0");
    d[6..8].copy_from_slice(&version.to_be_bytes());
    d[8..12].copy_from_slice(&1_700_000_000u32.to_be_bytes());
    d[head - 8..head - 4].copy_from_slice(&(data_at as u32).to_be_bytes());
    d[head - 4..head - 2].copy_from_slice(&8u16.to_be_bytes());
    d[head - 2..head].copy_from_slice(&(fields.len() as u16).to_be_bytes());
    for (i, (kind, name, unit, _)) in fields.iter().enumerate() {
        let at = head + desc * i;
        d[at] = *kind;
        d[at + 1..at + 1 + name.len()].copy_from_slice(name);
        d[at + 35..at + 35 + unit.len()].copy_from_slice(unit);
        d[at + 46..at + 50].copy_from_slice(&1.0_f32.to_be_bytes());
    }
    for n in 0..4u8 {
        let payload = [0, n * 10, 3, n, 0x42, 0x48, 0, n];
        d.extend_from_slice(&[0, n, 0, n]);
        d.extend_from_slice(&payload);
        d.push(payload.iter().fold(0u8, |a, v| a.wrapping_add(*v)));
        if n == 1 {
            d.extend_from_slice(&[1, 0, 0, 0]);
            let mut label = [0; 50];
            label[..4].copy_from_slice(b"note");
            d.extend_from_slice(&label);
        }
    }
    d
}

#[test]
fn damaged_mlg_recordings_are_read_or_refused() {
    let samples = [mlg(1), mlg(2)];
    check("mlg", "x.bin", &samples, |rng, read| {
        general(rng, &samples, 1200, read);
        for s in &samples {
            // The header and the descriptors' fixed-width fields.
            fields(s, 26, 1, &[1, 2, 4], true, read);
        }
    });
}

// The same small MDF 3.10 file as the reader's own tests use.
fn mdf3() -> Vec<u8> {
    let mut b = vec![0u8; 714];
    b[..12].copy_from_slice(b"MDF     3.10");
    b[28..30].copy_from_slice(&310u16.to_le_bytes());
    for (pos, block, size) in [(64, b"HD", 164u16), (228, b"DG", 24), (252, b"CG", 26), (278, b"CN", 218), (496, b"CN", 218)] {
        b[pos..pos + 2].copy_from_slice(block);
        b[pos + 2..pos + 4].copy_from_slice(&size.to_le_bytes());
    }
    for (pos, value) in [(68, 228u32), (236, 252), (244, 714), (260, 278), (274, 2), (282, 496)] {
        b[pos..pos + 4].copy_from_slice(&value.to_le_bytes());
    }
    b[80] = 1;
    b[248] = 1;
    b[270] = 2;
    b[272] = 10;
    b[302] = 1;
    b[304..308].copy_from_slice(b"time");
    b[466] = 64;
    b[468] = 3;
    b[522..525].copy_from_slice(b"rpm");
    b[682] = 64;
    b[684] = 16;
    for (t, v) in [(0.125f64, 800u16), (0.375, 850)] {
        b.extend_from_slice(&t.to_le_bytes());
        b.extend_from_slice(&v.to_le_bytes());
    }
    b
}

/// The same file with a conversion block of the given type on the speed channel.
fn mdf3_converted(kind: u16, count: u16, parameters: &[u8]) -> Vec<u8> {
    let mut b = mdf3();
    let at = b.len() as u32;
    let mut block = vec![0u8; 46];
    block[..2].copy_from_slice(b"CC");
    block[2..4].copy_from_slice(&((46 + parameters.len()) as u16).to_le_bytes());
    block[42..44].copy_from_slice(&kind.to_le_bytes());
    block[44..46].copy_from_slice(&count.to_le_bytes());
    block.extend_from_slice(parameters);
    b.extend(block);
    b[504..508].copy_from_slice(&at.to_le_bytes());
    b
}

#[test]
fn damaged_mdf3_recordings_are_read_or_refused() {
    let table: Vec<u8> = [800.0f64, 1.0, 850.0, 2.0].iter().flat_map(|v| v.to_le_bytes()).collect();
    let samples = [mdf3(), mdf3_converted(1, 2, &table), mdf3_converted(10, 0, b"2*(X+1)\0")];
    check("mdf3", "x.bin", &samples, |rng, read| {
        general(rng, &samples, 1500, read);
        fields(&samples[0], 714, 2, &[2, 4], false, read);
        relink(&samples[0], &[64, 228, 252, 278, 496], 2, 4, read);
        for s in &samples[1..] {
            // The conversion block follows the two records.
            fields(&s[734..], 46, 2, &[2], false, &mut |block| read(&[&s[..734], block].concat()));
        }
    });
}

fn mf4(compressed: bool) -> Vec<u8> {
    let mut file = Mf4Writer::with_start_time_ns(1_700_000_000_000_000_000);
    file.set_compression(compressed);
    let group = file.add_group(&[1.0, 1.1, 1.2]).unwrap();
    group
        .add_channel_typed_with(
            "Speed",
            "km/h",
            SignalValues::U16(vec![20, 40, 60]),
            Some(&[true, false, true]),
            Some(Conversion::Linear { factor: 0.5, offset: 2.0 }),
        )
        .unwrap();
    group.add_channel_typed("Mode", "", SignalValues::Str(vec!["idle".into(), "idle".into(), "run".into()])).unwrap();
    let other = file.add_group(&[1.25, 1.75]).unwrap();
    other.add_channel("Load", "%", &[10., 20.]).unwrap();
    let conversions = [
        Conversion::Algebraic { formula: "2*(X+1)".into(), expr: Expr::parse("2*(X+1)").unwrap() },
        Conversion::TableInterpolated { keys: vec![1., 2.], values: vec![3., 4.] },
        Conversion::ValueToText { keys: vec![1.], entries: vec![TableEntry::Text("on".into())], default: None },
    ];
    for (i, conversion) in conversions.into_iter().enumerate() {
        let name = format!("Converted {i}");
        other.add_channel_typed_with(&name, "", SignalValues::U16(vec![1, 2]), None, Some(conversion)).unwrap();
    }
    let mut bytes = Vec::new();
    file.write(&mut bytes).unwrap();
    bytes
}

#[test]
fn damaged_mf4_recordings_are_read_or_refused() {
    let samples = [mf4(false), mf4(true)];
    check("mf4", "x.bin", &samples, |rng, read| {
        general(rng, &samples, 1500, read);
        for s in &samples {
            let blocks: Vec<_> = (64..s.len() - 2).step_by(8).filter(|&at| s[at..].starts_with(b"##")).collect();
            relink(s, &blocks, 8, 8, read);
            // Links and counts are 64 bits wide on 8 byte boundaries.
            for _ in 0..800 {
                let mut d = s.clone();
                let at = 64 + rng.below((s.len() - 64) / 8) * 8;
                put(&mut d, at, 8, extremes(s.len())[rng.below(8)], false);
                read(&d);
            }
        }
    });
}

const NEXUS: &str = "timestamp_utc,channel_id,name,value,unit,quality,detail,raw\n";

fn texts() -> Vec<(&'static str, Vec<u8>)> {
    let utf16 = "\u{feff}Time (s)\tTemp [°C]\n1\t55\n2\t56".encode_utf16().flat_map(u16::to_le_bytes).collect();
    let mut all: Vec<(&str, Vec<u8>)> = [
        ("log.bin", "Time (msec);Speed (rpm);Pressure [bar]\n200;850;1,20\n450;0;\n500;NaN;2,11\n"),
        ("session.msl", "Firmware\nTime\tRPM\tThrottle\nsec\trpm\t%\n0\t1000\t5\n1\t1100\t10\nMARK note\n0\t1200\t1\n"),
        ("vcds.bin", "Session\n,TIME,Group A,TIME,Group B\nMarker,STAMP,RPM,STAMP,Pressure\n,,rpm,,kPa\n,1.0,1100,1.25,100\n1,2.0,1200,2.25,108\n"),
        ("scan.bin", "HP Tuners\n[Channel Information]\n0,1,2\nOffset,RPM,Load\ns,rpm,%\n\n[Channel Data]\n1.0,750,25\n1.5,800,26\n"),
        ("race.bin", "RaceChrono\nTimestamp,Fragment id,Speed\nunix time,,m/s\n,100: gps,200: obd\n1700000000.0,1,10\n1700000000.5,1,11\n"),
        ("nsp.bin", "%DataLog%\nChannel : Throttle\nID : 25\nType : Percentage\n01:25:30.000,2400\n01:25:30.500,2900\n"),
        ("long.bin", "ElapsedSeconds,Source,ChannelId,Name,Unit,Value,Raw,Text,Quality,StartUtcUnix\n0.2,ECU,rpm,Speed,rpm,1030,2060,,Good,1000\n0.3,Dyno,rpm,Speed,rpm,1040,,on,Error,1000\n"),
        ("clock.maxxlog", "Time\tRPM\n23:59:59.5\t1000\n00:00:00.5\t1100\n"),
    ]
    .into_iter()
    .map(|(name, text)| (name, text.as_bytes().to_vec()))
    .collect();
    all.push(("utf16.bin", utf16));
    all
}

fn options(rng: &mut Rng) -> Options {
    let pick = |rng: &mut Rng| [None, Some(0), Some(1), Some(2), Some(9), Some(usize::MAX)][rng.below(6)];
    Options {
        delimiter: [None, Some(b','), Some(b';'), Some(b'\t'), Some(b'a'), Some(0xFF)][rng.below(6)],
        decimal_comma: [None, Some(true), Some(false)][rng.below(3)],
        header_row: pick(rng),
        time_column: pick(rng),
        time_unit: [TimeUnit::Auto, TimeUnit::Milliseconds, TimeUnit::Nanoseconds][rng.below(3)],
        layout: [Layout::Auto, Layout::Wide, Layout::Long][rng.below(3)],
        channel_column: pick(rng),
        value_column: pick(rng),
        unit_column: pick(rng),
    }
}

#[test]
fn damaged_text_recordings_are_read_or_refused() {
    let folder = Folder::new("text");
    let mut report = Report::default();
    let mut rng = Rng(SEED);
    let all = texts();
    let samples: Vec<_> = all.iter().map(|(_, data)| data.clone()).collect();
    for (name, sample) in &all {
        let path = folder.write(name, sample);
        load(&path, &Options::default()).unwrap_or_else(|e| panic!("the undamaged {name} must open: {e}"));
        for n in 0..sample.len() {
            folder.write(name, &sample[..n]);
            report.run(|| drop(load(&path, &Options::default())));
        }
        for i in 0..300 {
            let other = &samples[rng.below(samples.len())];
            let data = if i % 3 == 0 { mutate(&mut rng, sample, other) } else { retoken(&mut rng, sample) };
            folder.write(name, &data);
            // One case in five also takes import settings a person could choose.
            let settings = if i % 5 == 4 { options(&mut rng) } else { Options::default() };
            report.run(|| {
                drop(preview(&path, &settings));
                drop(load(&path, &settings));
            });
        }
    }
    report.finish("text");
}

/// Damage one file of a set at a time and open the first one.
fn companions(label: &str, files: &[(&str, &str)]) {
    let folder = Folder::new(label);
    let mut report = Report::default();
    let mut rng = Rng(SEED);
    for (name, text) in files {
        folder.write(name, text.as_bytes());
    }
    let primary = folder.path.join(files[0].0);
    load(&primary, &Options::default()).unwrap_or_else(|e| panic!("{label}: the undamaged set must open: {e}"));
    for (name, text) in files {
        let sample = text.as_bytes();
        let mut read = |data: &[u8]| {
            folder.write(name, data);
            report.run(|| drop(load(&primary, &Options::default())));
        };
        for n in 0..sample.len() {
            read(&sample[..n]);
        }
        for i in 0..300 {
            let other = files[rng.below(files.len())].1.as_bytes();
            let data = if i % 3 == 0 { mutate(&mut rng, sample, other) } else { retoken(&mut rng, sample) };
            read(&data);
        }
        folder.write(name, sample);
    }
    report.finish(label);
}

#[test]
fn damaged_nexus_companions_are_read_or_refused() {
    let one = format!("{NEXUS}2026-01-01T00:00:01Z,mode,Mode,2,,Good,,128\n2026-01-01T00:00:02Z,mode,Mode,3,,Error,sensor,\n");
    let two = format!("{NEXUS}2026-01-01T00:00:05Z,mode,Mode,2,,Good,,128\n2026-01-01T00:00:06Z,user.mark,Mark,1,,Good,,\n");
    companions(
        "nexus",
        &[
            ("one.csv", &one),
            (
                "one.meta.json",
                r#"{"startedUtc":"2026-01-01T00:00:00Z","droppedSamples":3,"module":{"name":"ECU"},"sources":[{"name":"S","channels":["mode"]}],"channels":[{"id":"mode","name":"Mode","unit":"","states":[{"value":2,"label":"Auto"}]}],"interrupted":{"atUtc":"2026-01-01T00:00:02Z","detail":"cable"},"interruptions":[{"fromUtc":"2026-01-01T00:00:01.3Z","toUtc":"2026-01-01T00:00:01.5Z","detail":"USB"}],"marks":[{"atUtc":"2026-01-01T00:00:01Z","label":"Begin"}]}"#,
            ),
            ("two.csv", &two),
            ("two.meta.json", r#"{"continuesFrom":"one.csv"}"#),
        ],
    );
}

#[test]
fn damaged_dynamometer_companions_are_read_or_refused() {
    companions(
        "dyno",
        &[
            (
                "test.csv",
                "# Engine\nRunId,Sequence,TimestampUtc,ElapsedSeconds,Rpm,PowerKw\nA,1,2026-01-01T00:00:05Z,5.0,950,10.1\nA,2,2026-01-01T00:00:06Z,6.0,1250,20\n",
            ),
            ("test.manifest.csv", "RunId,ChannelKey,Name,Unit,ProviderId\nA,ext:rpm,Engine speed,rpm,tool\n"),
            (
                "test.channels.csv",
                "RunId,ChannelKey,Name,Unit,ProviderId,Sequence,ElapsedSeconds,EngineeringValue,RawValue,TextValue,Quality,MissingSequenceCount\nA,ext:rpm,Speed,rpm,tool,10,5.125,1080,42,,Good,2\n",
            ),
        ],
    );
}
