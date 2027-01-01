//! Small file-system helpers for the project store: crash-safe writes,
//! content fingerprints, hex and UTC timestamps.

use std::fs;
use std::io;
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

use sha2::{Digest, Sha256};

/// Closing a dirty SMB handle can outlast the actual unlock by hundreds
/// of milliseconds. Never queue a live lock. A busy or unavailable worker
/// falls back to closing the handle here, with no unbounded backlog.
#[cfg(windows)]
pub(super) fn release_editor_lock(lock: fs::File) {
    use std::sync::{OnceLock, mpsc};

    static CLOSER: OnceLock<Option<mpsc::SyncSender<fs::File>>> = OnceLock::new();
    if lock.unlock().is_err() {
        return;
    }
    let worker = CLOSER.get_or_init(|| {
        let (tx, rx) = mpsc::sync_channel(1);
        std::thread::Builder::new()
            .name("lt-close-handle".into())
            .spawn(move || {
                for file in rx {
                    drop(file);
                }
            })
            .ok()?;
        Some(tx)
    });
    if let Some(tx) = worker {
        let _ = tx.try_send(lock);
    }
}

/// The crash-safe write (SPEC3 STO-1), hashing and hex live in `le-files`,
/// which the Analyser shares. Their paths here are kept for existing callers.
/// Temporary files are named `.<name>.tmp-<id>`; open removes leftovers when
/// it holds the writer lock.
pub use le_files::{atomic_write, hex, is_temp_name, sha256_hex, sync_dir, unhex};

pub(super) use le_files::StagedWrite;

/// Publish a disposable cache entry whole. A power loss can cost a cache
/// hit, never a project edit. Readers verify the length and SHA-256.
pub(super) fn write_cache(path: &Path, bytes: &[u8]) -> io::Result<()> {
    StagedWrite::prepare_cache(path, bytes)?.publish()
}

/// What a file held when we last read or wrote it, to notice when something
/// else has changed it since (SPEC3 STO-5).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Fingerprint {
    pub len: u64,
    pub sha256: String,
}

impl Fingerprint {
    pub fn of(bytes: &[u8]) -> Self {
        Self { len: bytes.len() as u64, sha256: sha256_hex(bytes) }
    }

    /// `None` when the file does not exist.
    pub fn of_file(path: &Path) -> io::Result<Option<Self>> {
        match read_bounded(path, crate::limits::MAX_DEFINITION_BYTES) {
            Ok(bytes) => Ok(Some(Self::of(&bytes))),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(e),
        }
    }
}

/// Whether `path` lies inside `root` once every link on the way is followed.
/// The deepest part of `path` that exists is resolved (so a link, a junction or
/// a `..` that leads out is seen), and what does not exist yet is judged by its
/// plain components, which the caller has already checked are single names.
/// `root` itself may be reached through a link: it is resolved too.
pub fn is_inside(root: &Path, path: &Path) -> bool {
    match (resolve_existing(root), resolve_existing(path)) {
        (Some(root), Some(path)) => path.starts_with(&root),
        _ => false,
    }
}

/// `path` with every link resolved as far as it exists, and what does not
/// exist yet put back on the end. `None` when what is missing holds `.` or `..`.
fn resolve_existing(path: &Path) -> Option<std::path::PathBuf> {
    let mut existing = path;
    let mut tail: Vec<&std::ffi::OsStr> = Vec::new();
    let mut resolved = loop {
        match fs::canonicalize(existing) {
            Ok(p) => break p,
            Err(_) => match (existing.parent(), existing.file_name()) {
                (Some(parent), Some(name)) => {
                    tail.push(name);
                    existing = parent;
                }
                _ => return None,
            },
        }
    };
    for part in tail.into_iter().rev() {
        if part == ".." || part == "." {
            return None;
        }
        resolved.push(part);
    }
    Some(resolved)
}

/// Read a whole file of at most `max` bytes: refused before allocating when it
/// is larger, and never reads more than `max` + 1 bytes.
pub fn read_bounded(path: &Path, max: u64) -> io::Result<Vec<u8>> {
    let file = fs::File::open(path)?;
    let len = file.metadata()?.len();
    read_open_bounded(file, len, max)
}

/// Read from the same handle used to obtain the length and modification time.
/// The second limit also covers growth between the metadata check and read.
pub(crate) fn read_open_bounded(file: fs::File, len: u64, max: u64) -> io::Result<Vec<u8>> {
    use std::io::Read;
    if len > max {
        return Err(io::Error::new(io::ErrorKind::InvalidData, format!("it is {len} bytes; the most read is {max}")));
    }
    let mut bytes = Vec::with_capacity(len as usize);
    file.take(max + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > max {
        return Err(io::Error::new(io::ErrorKind::InvalidData, format!("it grew past {max} bytes while it was read")));
    }
    Ok(bytes)
}

/// Read a file of a project folder that must be a regular file inside `root`
/// (not a link out of it), of at most `max` bytes, without reading more than
/// that. Refuses before allocating.
pub fn read_confined(root: &Path, path: &Path, max: u64) -> io::Result<Vec<u8>> {
    read_plain(path, max, || is_inside(root, path))
}

/// A delta walk has one resolved project folder. Still resolve each child
/// separately, including its version subfolder, before reading any bytes.
pub(super) fn read_under(resolved: &Path, path: &Path, max: u64) -> io::Result<Vec<u8>> {
    read_plain(path, max, || path.canonicalize().is_ok_and(|child| child.starts_with(resolved)))
}

fn read_plain(path: &Path, max: u64, inside: impl FnOnce() -> bool) -> io::Result<Vec<u8>> {
    let (file, len) = open_plain(path, max, inside)?;
    read_open_bounded(file, len, max)
}

/// Check a large retained source without allocating another copy alongside
/// the original import and its decoded images. Apply the same confinement
/// and growth checks as `read_confined`.
pub fn fingerprint_confined(root: &Path, path: &Path, max: u64) -> io::Result<Fingerprint> {
    use std::io::Read;
    let (file, _) = open_plain(path, max, || is_inside(root, path))?;
    let mut hash = Sha256::new();
    let len = io::copy(&mut file.take(max.saturating_add(1)), &mut hash)?;
    if len > max {
        return Err(io::Error::new(io::ErrorKind::InvalidData, format!("it grew past {max} bytes while it was read")));
    }
    Ok(Fingerprint { len, sha256: hex(&hash.finalize()) })
}

fn open_plain(path: &Path, max: u64, inside: impl FnOnce() -> bool) -> io::Result<(fs::File, u64)> {
    let meta = fs::symlink_metadata(path)?;
    if meta.file_type().is_symlink() || !meta.is_file() {
        return Err(io::Error::new(io::ErrorKind::InvalidData, "it is not a plain file (a link or a folder)"));
    }
    if meta.len() > max {
        return Err(io::Error::new(io::ErrorKind::InvalidData, format!("it is {} bytes; the most read is {max}", meta.len())));
    }
    if !inside() {
        return Err(io::Error::new(io::ErrorKind::InvalidData, "it leads out of the project folder"));
    }
    Ok((fs::File::open(path)?, meta.len()))
}

/// The current time as `YYYY-MM-DDTHH:MM:SSZ`.
pub fn now_utc() -> String {
    let secs = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0);
    format_utc(secs)
}

pub fn format_utc(secs: i64) -> String {
    let (days, sod) = (secs.div_euclid(86_400), secs.rem_euclid(86_400));
    let (y, m, d) = civil_from_days(days);
    format!("{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}Z", sod / 3600, sod % 3600 / 60, sod % 60)
}

/// Days since 1970-01-01 to a proleptic Gregorian date (H. Hinnant's algorithm).
fn civil_from_days(z: i64) -> (i64, u32, u32) {
    let z = z + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = (if mp < 10 { mp + 3 } else { mp - 9 }) as u32;
    let y = yoe + era * 400 + i64::from(m <= 2);
    (y, m, d)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn utc_dates() {
        assert_eq!(format_utc(0), "1970-01-01T00:00:00Z");
        assert_eq!(format_utc(951_782_400), "2000-02-29T00:00:00Z");
        assert_eq!(format_utc(1_796_821_445), "2026-12-09T13:04:05Z");
    }
}
