//! One recording reader for the project window and the standalone analyser.
#![forbid(unsafe_code)]
pub mod capture;

use le_telemetry::Log;
use std::path::{Path, PathBuf};

/// A supplied list (even empty) confines companion lookup to checked files.
pub fn read_recording(path: &Path, sidecars: Option<&[PathBuf]>, opts: &le_log_import::Options) -> Result<Log, String> {
    let ext = |suffix: &str| path.extension().is_some_and(|e| e.eq_ignore_ascii_case(suffix));
    if ext("ltlog") {
        le_telemetry::native::load(path)
    } else if ext("ltcapture") {
        capture::load(path)
    } else if let Some(files) = sidecars {
        le_log_import::load_bundle(path, files, opts)
    } else {
        le_log_import::load(path, opts)
    }
}

/// A live or interrupted capture is replayable but is not a complete project log.
pub fn check_complete(log: &Log) -> Result<(), String> {
    if log.format == "LTN capture" && log.warnings.iter().any(|note| note == capture::INCOMPLETE) {
        return Err("This capture has no end record. Finish recording before saving a project log.".into());
    }
    if !log.channels.iter().any(|ch| !ch.samples.is_empty()) {
        return Err("This recording has no samples to save.".into());
    }
    Ok(())
}

pub fn read_default(path: &Path, sidecars: Option<&[PathBuf]>) -> Result<Log, String> {
    let log = read_recording(path, sidecars, &Default::default())?;
    check_complete(&log)?;
    Ok(log)
}
