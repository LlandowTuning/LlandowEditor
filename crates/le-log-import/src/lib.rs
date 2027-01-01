//! Read-only import of recorded telemetry. All column and row indices are zero-based.
//! Profile settings can be serialised as JSON independently of a recording.
#![forbid(unsafe_code)]
mod companions;
mod detect;
mod mdf;
mod mlg;
mod text;

use detect::detect;
use le_telemetry::Channel;
use le_telemetry::Log;
use serde::{Deserialize, Serialize};
use std::path::Path;
use std::{fs::File, io::Read, path::PathBuf};

/// Offline run export with optional channel and manifest companions.
const DYNO_CSV: &str = "Dynamometer CSV";

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Options {
    pub delimiter: Option<u8>,
    pub decimal_comma: Option<bool>,
    pub header_row: Option<usize>,
    pub time_column: Option<usize>,
    pub time_unit: TimeUnit,
    pub layout: Layout,
    pub channel_column: Option<usize>,
    pub value_column: Option<usize>,
    pub unit_column: Option<usize>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum TimeUnit {
    #[default]
    Auto,
    Seconds,
    Milliseconds,
    Microseconds,
    Nanoseconds,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Layout {
    #[default]
    Auto,
    Wide,
    Long,
}

#[derive(Clone, Debug, Default)]
pub struct Preview {
    pub headers: Vec<String>,
    pub rows: Vec<Vec<String>>,
    pub format: String,
    pub header_row: usize,
    pub delimiter: u8,
    pub decimal_comma: bool,
    pub time_column: usize,
    pub time_unit: TimeUnit,
    pub layout: Layout,
}

// Sample carries optional status text and raw values. Bound expansion of sparse
// inputs as well as file bytes, and never return a truncated log as complete.
const MAX_FILE: usize = 256 * 1024 * 1024;
const MAX_COLUMNS: usize = 4096;
const MAX_VALUES: usize = 5_000_000;

pub fn preview(path: &Path, options: &Options) -> Result<Preview, String> {
    let bytes = read(path, 512 * 1024, true)?;
    let content = decode(&bytes)?.0;
    Ok(detect(path, &content, options)?.info)
}

/// Open a recording with matching companion files in its own directory.
pub fn load(path: &Path, options: &Options) -> Result<Log, String> {
    import(path, None, options)
}

/// Only resolve companions explicitly provided by the caller, even if the
/// original logging directory contains a newer continuation or metadata file.
pub fn load_bundle(path: &Path, sidecars: &[PathBuf], options: &Options) -> Result<Log, String> {
    import(path, Some(sidecars), options)
}

fn read(path: &Path, max: usize, prefix: bool) -> Result<Vec<u8>, String> {
    let io = |e: std::io::Error| format!("{}: {e}", path.display());
    let file = File::open(path).map_err(io)?;
    let meta = file.metadata().map_err(io)?;
    if !meta.is_file() {
        return Err("Select a regular recording file".into());
    }
    let mut bytes = Vec::new();
    file.take(max as u64 + u64::from(!prefix)).read_to_end(&mut bytes).map_err(io)?;
    if bytes.len() > max {
        return Err(format!("{} exceeds the {} MiB import limit", path.display(), max / 1024 / 1024));
    }
    Ok(bytes)
}

fn decode(bytes: &[u8]) -> Result<(std::borrow::Cow<'_, str>, bool), String> {
    if bytes.starts_with(b"PK\x03\x04") {
        return Err("Extract the CSV files from the ZIP package first".into());
    }
    if let Some((encoding, offset)) = encoding_rs::Encoding::for_bom(bytes) {
        let (s, errors) = encoding.decode_without_bom_handling(&bytes[offset..]);
        if errors {
            return Err("Invalid text encoding in recording".into());
        }
        return Ok((s, false));
    }
    if bytes.contains(&0) {
        return Err("Unrecognised binary recording. Export a delimited log in the source tool.".into());
    }
    if let Ok(s) = std::str::from_utf8(bytes) {
        return Ok((s.into(), false));
    }
    Ok((encoding_rs::WINDOWS_1252.decode(bytes).0, true))
}

#[derive(Default)]
struct Import {
    log: Log,
    count: usize,
    skipped: usize,
    bad: usize,
    earliest: Option<f64>,
    absolute: bool,
    run_id: Option<String>,
}

impl Import {
    fn channel(&mut self, c: Channel) -> Result<usize, String> {
        if self.log.channels.len() >= MAX_COLUMNS {
            return Err("Recording exceeds 4,096 channels".into());
        }
        let idx = self.log.channels.len();
        self.log.channels.push(c);
        Ok(idx)
    }
    fn add(&mut self, idx: usize, s: le_telemetry::Sample) -> Result<(), String> {
        if self.count >= MAX_VALUES {
            return Err("Recording exceeds five million channel samples. Export a shorter time range or fewer channels.".into());
        }
        self.count += 1;
        self.earliest = Some(self.earliest.map_or(s.t, |t| t.min(s.t)));
        self.log.channels[idx].samples.push(s);
        Ok(())
    }
    fn finish(mut self) -> Result<Log, String> {
        let Some(first) = self.earliest else {
            return Err("No timed samples found. Check the time column, delimiter, decimal separator and file type.".into());
        };
        if self.skipped > 0 {
            self.log.warnings.push(format!("Skipped {} incomplete, untimed or malformed rows.", self.skipped))
        }
        if self.bad > 0 {
            self.log.warnings.push(format!("{} readings were invalid or marked as poor quality.", self.bad))
        }
        let log = &mut self.log;
        let base = if self.absolute {
            let start = log.marks.iter().map(|m| m.t).chain(log.start_utc).chain(log.gaps.iter().map(|g| g.start)).fold(first, f64::min);
            log.start_utc = Some(start);
            start
        } else if matches!(log.format.as_str(), DYNO_CSV | "Llandow CSV") {
            first.min(0.)
        } else {
            first
        };
        for c in &mut log.channels {
            for sample in &mut c.samples {
                sample.t -= base;
            }
        }
        for m in &mut log.marks {
            m.t -= base
        }
        for gap in &mut log.gaps {
            gap.start -= base;
            gap.end -= base
        }
        log.normalize();
        Ok(self.log)
    }
}

fn import(path: &Path, sidecars: Option<&[PathBuf]>, options: &Options) -> Result<Log, String> {
    let files = companions::Files::new(path, sidecars);
    let primary = files.primary(path)?;
    // Detect MDF by signature before attempting text decoding, even for .dat exports.
    if primary.extension().is_some_and(|s| s.eq_ignore_ascii_case("mdf") || s.eq_ignore_ascii_case("mf4"))
        || read(&primary, 8, true)?.starts_with(b"MDF ")
    {
        return mdf::load(&primary);
    }
    let mut import = Import::default();
    import.log.name = primary.file_name().unwrap_or_default().to_string_lossy().into_owned();
    let bytes = read(&primary, MAX_FILE, false)?;
    if bytes.starts_with(b"MLVLG\0") {
        mlg::parse(&mut import, &bytes)?;
        return import.finish();
    }
    let (content, legacy) = decode(&bytes)?;
    if legacy {
        import.log.warnings.push("Read non-UTF text as Windows-1252.".into());
    }
    let plan = detect(&primary, &content, options)?;
    import.log.format = plan.info.format.clone();
    match plan.info.format.as_str() {
        "LT Nexus" => files.nexus(&mut import, &primary, &content, &plan, options)?,
        DYNO_CSV => files.dyno(&mut import, &primary, &content, &plan, options)?,
        _ => {
            text::parse(&mut import, &plan, &content, options, false)?;
        }
    }
    import.finish()
}

#[cfg(test)]
mod tests;
