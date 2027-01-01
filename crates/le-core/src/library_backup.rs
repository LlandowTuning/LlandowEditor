//! Backup and restore of the whole projects folder (the library).
//!
//! A backup is a plain folder a person can read with the file manager
//! (`docs/BACKUP.md` has the layout):
//!
//! - `llandoweditor-backup.json`: the marker that says the folder is a backup
//!   made by this tool. Nothing is written or removed in a folder without it,
//!   except that an empty folder is given one.
//! - `current/`: a copy of the library as it was at the last run.
//! - `history/<run time>/`: the files a run replaced or found deleted, as they
//!   were before, under the same relative path.
//! - `manifest.json`: every file in `current/` with its size and SHA-256, and
//!   every file each history folder holds.
//! - `incoming/`: files being copied. Each is moved into `current/` whole.
//!
//! The rules the code keeps:
//!
//! - A file is copied to `incoming/` first, hashed on the way, and renamed into
//!   place, so no name in `current/` ever holds half a file.
//! - A project is copied as one unit: its folder is listed, the changed files
//!   are copied, and the folder is listed again. Only when both lists agree and
//!   no file changed while it was read is the copy put in place. Otherwise
//!   the project is tried again at the end of the run and, if it still cannot
//!   be copied, named in the report. The backup then keeps its previous copy.
//! - Nothing in the backup is overwritten: a file that is replaced, or that is
//!   gone from the library, is moved to this run's history folder.
//! - The only thing ever deleted is old history ([`prune`]): only files the
//!   manifest lists, only inside a folder with the marker, and a link is never
//!   followed.
//! - A link in the library is not followed either. It is named in the report.
//! - Restore ([`restore`]) never replaces or deletes anything where it writes.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::project::fsio::{self, atomic_write, hex};

mod check;
mod prune;
mod restore;
mod run;
pub mod schedule;
#[cfg(test)]
mod tests;

pub use check::{CheckReport, check};
pub use prune::{PruneReport, prune};
pub use restore::{Destination, RestoreReport, Selection, restore};
pub use run::{RunOptions, RunReport, run};

/// The marker file of a backup folder.
pub const MARKER: &str = "llandoweditor-backup.json";
/// The list of what the backup holds.
pub const MANIFEST: &str = "manifest.json";
/// The copy of the library.
pub const CURRENT: &str = "current";
/// What earlier runs replaced or found deleted.
pub const HISTORY: &str = "history";
/// Files on their way into `current/`.
pub const INCOMING: &str = "incoming";
/// Held while a run, a check or a restore uses the folder.
pub const LOCK: &str = "in-use.lock";
/// The format number of the marker and the manifest.
pub const BACKUP_SCHEMA: u32 = 1;

const KIND: &str = "LlandowEditor library backup";
const DAY: i64 = 86_400;
/// How deep folders may nest in the library before the walk gives up on one.
const MAX_DEPTH: usize = 64;
/// The most problems one report or the manifest keeps by name.
const MAX_LISTED: usize = 200;

#[derive(Debug)]
pub enum Error {
    /// Refused before anything was changed, in words for the user.
    Refused(String),
    Io {
        path: PathBuf,
        source: io::Error,
    },
    /// Stopped by the user. What was finished is kept.
    Cancelled,
    /// Nothing was changed: the run would take much of the backup for deleted
    /// and move it to history. Only the user can say that this is meant.
    Ask(String),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Refused(why) | Error::Ask(why) => f.write_str(why),
            Error::Io { path, source } => write!(f, "{}: {source}", path.display()),
            Error::Cancelled => f.write_str("Stopped."),
        }
    }
}

impl std::error::Error for Error {}

fn io_at(path: &Path) -> impl FnOnce(io::Error) -> Error + '_ {
    move |source| Error::Io { path: path.to_path_buf(), source }
}

fn refused(why: impl Into<String>) -> Error {
    Error::Refused(why.into())
}

/// How far a job has got, read by the window while the job runs, and the way
/// to stop it.
#[derive(Default)]
pub struct Progress {
    cancel: AtomicBool,
    files_done: AtomicU64,
    files_total: AtomicU64,
    bytes_done: AtomicU64,
    current: Mutex<String>,
}

/// One reading of a [`Progress`].
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ProgressNow {
    pub files_done: u64,
    pub files_total: u64,
    pub bytes_done: u64,
    /// The project or file being worked on.
    pub current: String,
}

impl Progress {
    /// Ask the job to stop. It stops between two files, or within one.
    pub fn cancel(&self) {
        self.cancel.store(true, Ordering::SeqCst);
    }

    pub fn cancelled(&self) -> bool {
        self.cancel.load(Ordering::SeqCst)
    }

    pub fn now(&self) -> ProgressNow {
        ProgressNow {
            files_done: self.files_done.load(Ordering::Relaxed),
            files_total: self.files_total.load(Ordering::Relaxed),
            bytes_done: self.bytes_done.load(Ordering::Relaxed),
            current: self.current.lock().map(|c| c.clone()).unwrap_or_default(),
        }
    }

    fn set_total(&self, files: usize) {
        self.files_total.store(files as u64, Ordering::Relaxed);
        self.files_done.store(0, Ordering::Relaxed);
    }

    fn file_done(&self) {
        self.files_done.fetch_add(1, Ordering::Relaxed);
    }

    fn add_bytes(&self, n: usize) {
        self.bytes_done.fetch_add(n as u64, Ordering::Relaxed);
    }

    fn working_on(&self, name: &str) {
        if let Ok(mut current) = self.current.lock()
            && *current != name
        {
            *current = name.to_owned();
        }
    }

    fn stop_if_cancelled(&self) -> Result<(), Error> {
        if self.cancelled() { Err(Error::Cancelled) } else { Ok(()) }
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
struct Marker {
    schema_version: u32,
    kind: String,
    backup_id: String,
    created_at: String,
}

/// A file's modification time: seconds since 1970 and nanoseconds.
pub type Stamp = (i64, u32);

/// One file in `current/`.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct FileRecord {
    pub size: u64,
    pub sha256: String,
    /// When the file in the library was last changed, as it was when copied.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub modified: Option<Stamp>,
    /// The file in the library was marked read-only. Restore marks it so again.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub read_only: bool,
}

/// Why a file is in a history folder.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum Was {
    /// The library held a newer one.
    Changed,
    /// The library no longer held it.
    Deleted,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct HistoryFile {
    /// Relative to the run's history folder, and the same as it was in `current/`.
    pub path: String,
    pub size: u64,
    /// Absent when the file was not in the manifest and was not read.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sha256: Option<String>,
    pub was: Was,
}

/// What one run moved to history.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct HistoryRun {
    /// The folder's name under `history/`.
    pub run: String,
    /// When the run started (UTC). Old history is cleared by this.
    pub at: String,
    pub files: Vec<HistoryFile>,
}

/// How the last run went, kept in the manifest for anyone reading the backup.
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq, Eq)]
#[serde(rename_all = "camelCase", default)]
pub struct RunRecord {
    pub started_at: String,
    pub finished_at: String,
    /// Nothing was left out and the run was not stopped.
    pub complete: bool,
    pub projects: usize,
    pub files: usize,
    pub bytes: u64,
    pub copied_files: usize,
    pub problems: Vec<String>,
}

/// How the last check of the whole backup went.
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq, Eq)]
#[serde(rename_all = "camelCase", default)]
pub struct CheckRecord {
    pub at: String,
    pub files: usize,
    pub damaged: usize,
    pub missing: usize,
}

/// `manifest.json`.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Manifest {
    pub schema_version: u32,
    /// The same id as the marker's: a manifest of another backup is not used.
    pub backup_id: String,
    /// The projects folder the last run copied. Information only.
    #[serde(default)]
    pub library: String,
    #[serde(default)]
    pub last_run: Option<RunRecord>,
    #[serde(default)]
    pub last_check: Option<CheckRecord>,
    /// Projects whose files were being put in place when this was written, or
    /// in which a check found a damaged or missing file. Their records are not
    /// trusted by the next run: it compares the bytes. A restore names them.
    #[serde(default)]
    pub unsettled: BTreeSet<String>,
    /// Every file in `current/` by its path, with `/` between names.
    #[serde(default)]
    pub files: BTreeMap<String, FileRecord>,
    #[serde(default)]
    pub history: Vec<HistoryRun>,
}

impl Manifest {
    fn new(backup_id: &str) -> Self {
        Manifest {
            schema_version: BACKUP_SCHEMA,
            backup_id: backup_id.to_owned(),
            library: String::new(),
            last_run: None,
            last_check: None,
            unsettled: BTreeSet::new(),
            files: BTreeMap::new(),
            history: Vec::new(),
        }
    }

    /// The projects the backup holds, with how many files and bytes each has.
    pub fn projects(&self) -> Vec<ProjectEntry> {
        let mut found: BTreeMap<&str, ProjectEntry> = BTreeMap::new();
        for (path, record) in &self.files {
            if let Some(project) = project_of(path) {
                let entry = found.entry(project).or_insert_with(|| ProjectEntry { path: project.to_owned(), files: 0, bytes: 0 });
                entry.files += 1;
                entry.bytes += record.size;
            }
        }
        found.into_values().collect()
    }

    fn total_bytes(&self) -> u64 {
        self.files.values().map(|f| f.size).fold(0, u64::saturating_add)
    }
}

/// A project in a backup.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProjectEntry {
    /// Its folder, relative to the library, with `/` between names.
    pub path: String,
    pub files: usize,
    pub bytes: u64,
}

/// What a backup folder holds, read from its manifest without touching anything.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Contents {
    pub backup_id: String,
    /// The projects folder it was made from.
    pub library: String,
    pub last_run: Option<RunRecord>,
    pub last_check: Option<CheckRecord>,
    pub projects: Vec<ProjectEntry>,
    /// Files that belong to no project (the client list, loose files).
    pub other_files: usize,
    pub files: usize,
    pub bytes: u64,
    /// How many runs have files in history.
    pub history_runs: usize,
    /// Projects and loose files whose copy is not whole: a backup of them was
    /// cut off while it replaced files, or a check found some damaged or missing.
    pub unsettled: Vec<String>,
}

/// Read what the backup in `backup` holds. Nothing is written, not even the lock.
pub fn contents(backup: &Path) -> Result<Contents, Error> {
    let marker = read_marker(backup)?.ok_or_else(|| not_a_backup(backup))?;
    let manifest = match load_manifest(backup, &marker)? {
        Loaded::Read(manifest) => manifest,
        Loaded::Missing => Manifest::new(&marker.backup_id),
        Loaded::Unreadable(_) => return Err(unreadable_manifest()),
    };
    let projects = manifest.projects();
    let in_projects: usize = projects.iter().map(|p| p.files).sum();
    Ok(Contents {
        backup_id: manifest.backup_id.clone(),
        library: manifest.library.clone(),
        other_files: manifest.files.len() - in_projects,
        files: manifest.files.len(),
        bytes: manifest.total_bytes(),
        history_runs: manifest.history.iter().filter(|run| !run.files.is_empty()).count(),
        unsettled: manifest.unsettled.iter().cloned().collect(),
        last_run: manifest.last_run,
        last_check: manifest.last_check,
        projects,
    })
}

fn not_a_backup(backup: &Path) -> Error {
    refused(format!("“{}” is not a LlandowEditor backup: it has no {MARKER}. Nothing was changed.", backup.display()))
}

fn unreadable_manifest() -> Error {
    refused(format!("The backup's list of files ({MANIFEST}) cannot be read, so nothing was changed. Back up again to make a new list."))
}

/// Refuse a backup folder that is the library, inside it, or around it. Links
/// on the way are followed first, so a junction cannot hide either case.
pub fn check_places(library: &Path, backup: &Path) -> Result<(), Error> {
    if fsio::is_inside(library, backup) {
        return Err(refused(
            "The backup folder cannot be the projects folder or a folder inside it. Choose a folder on another disk or a network share.",
        ));
    }
    if fsio::is_inside(backup, library) {
        return Err(refused("The projects folder is inside that folder. Choose a backup folder that does not hold your projects."));
    }
    Ok(())
}

fn other_files(backup: &Path) -> Error {
    refused(format!(
        "“{}” holds other files and is not a LlandowEditor backup. Choose an empty folder, or one that already holds a backup.",
        backup.display()
    ))
}

/// Whether `backup` can be the backup folder of `library`, before anything is
/// written: `Ok(true)` when it already holds a backup, `Ok(false)` when it is
/// empty or not there yet, and refused when it holds other files or lies in
/// the library.
pub fn folder_use(library: &Path, backup: &Path) -> Result<bool, Error> {
    check_places(library, backup)?;
    if read_marker(backup)?.is_some() {
        return Ok(true);
    }
    match fs::read_dir(backup) {
        Ok(mut entries) => entries.next().map_or(Ok(false), |_| Err(other_files(backup))),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(io_at(backup)(e)),
    }
}

/// The project folder `path` lies in: the path up to its first name that ends
/// in `.ltproj`. `None` for a file outside every project.
fn project_of(path: &str) -> Option<&str> {
    let mut end = 0;
    for part in path.split('/') {
        end += part.len();
        if is_project_name(part) {
            // A file with a project's name, not a folder: it has nothing below it.
            return (end < path.len()).then(|| &path[..end]);
        }
        end += 1;
    }
    None
}

fn is_project_name(name: &str) -> bool {
    let (name, ext) = (name.as_bytes(), crate::project::EXTENSION.as_bytes());
    name.len() > ext.len() + 1 && name[name.len() - ext.len()..].eq_ignore_ascii_case(ext) && name[name.len() - ext.len() - 1] == b'.'
}

/// A path as the manifest writes it: relative, single names with `/` between
/// them, and none that could lead anywhere else.
fn safe_rel(rel: &str) -> bool {
    !rel.is_empty() && rel.split('/').all(safe_name)
}

fn safe_name(part: &str) -> bool {
    !part.is_empty() && part != "." && part != ".." && !part.contains(['/', '\\', ':', '\0'])
}

fn join_rel(base: &Path, rel: &str) -> PathBuf {
    let mut path = base.to_path_buf();
    path.extend(rel.split('/'));
    path
}

fn parent_rel(rel: &str) -> &str {
    rel.rsplit_once('/').map_or("", |(parent, _)| parent)
}

/// What stands at a path itself. A link (a junction too) is never followed.
enum Kind {
    Missing,
    File(fs::Metadata),
    Dir,
    Link,
    Other,
}

fn kind_of(path: &Path) -> io::Result<Kind> {
    match fs::symlink_metadata(path) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(Kind::Missing),
        Err(e) => Err(e),
        Ok(meta) if meta.file_type().is_symlink() => Ok(Kind::Link),
        Ok(meta) if meta.is_dir() => Ok(Kind::Dir),
        Ok(meta) if meta.is_file() => Ok(Kind::File(meta)),
        Ok(_) => Ok(Kind::Other),
    }
}

/// `base/rel` as a chain of real folders, made where missing. Nothing is made
/// or reached through a link: that is an error naming the link.
fn real_dirs(base: &Path, rel: &str) -> Result<PathBuf, Error> {
    let mut path = base.to_path_buf();
    for part in rel.split('/').filter(|p| !p.is_empty()) {
        path.push(part);
        match kind_of(&path).map_err(io_at(&path))? {
            Kind::Dir => {}
            Kind::Missing => match fs::create_dir(&path) {
                Ok(()) => {}
                // Made by someone else in this instant: it must still be a real folder.
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists && matches!(kind_of(&path), Ok(Kind::Dir)) => {}
                Err(e) => return Err(io_at(&path)(e)),
            },
            _ => return Err(refused(format!("“{}” is a link or a file where a folder should be. It was left alone.", path.display()))),
        }
    }
    Ok(path)
}

/// The plain file at `base/rel`, reached through real folders only. `Ok(None)`
/// when there is none; an error in words when a link or a folder is in the way.
fn plain_file(base: &Path, rel: &str) -> Result<Option<(PathBuf, fs::Metadata)>, String> {
    if !safe_rel(rel) {
        return Err(format!("“{rel}” is not a path a backup may hold"));
    }
    let mut path = base.to_path_buf();
    let mut parts = rel.split('/').peekable();
    while let Some(part) = parts.next() {
        path.push(part);
        let kind = kind_of(&path).map_err(|e| format!("{}: {e}", path.display()))?;
        match (kind, parts.peek().is_some()) {
            (Kind::Missing, _) => return Ok(None),
            (Kind::Dir, true) => {}
            (Kind::File(meta), false) => return Ok(Some((path, meta))),
            _ => return Err(format!("“{}” is a link, or a folder where a file should be", path.display())),
        }
    }
    Ok(None)
}

fn stamp_of(meta: &fs::Metadata) -> Option<Stamp> {
    let time = meta.modified().ok()?;
    Some(match time.duration_since(std::time::UNIX_EPOCH) {
        Ok(after) => (after.as_secs() as i64, after.subsec_nanos()),
        Err(before) => (-(before.duration().as_secs() as i64), before.duration().subsec_nanos()),
    })
}

fn time_of(stamp: Stamp) -> Option<std::time::SystemTime> {
    let (secs, nanos) = stamp;
    let epoch = std::time::UNIX_EPOCH;
    if secs >= 0 {
        epoch.checked_add(std::time::Duration::new(secs as u64, nanos))
    } else {
        epoch.checked_sub(std::time::Duration::new(secs.unsigned_abs(), nanos))
    }
}

fn now_secs() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64)
}

/// Read `file` to its end, giving its length and SHA-256.
fn hash_file(mut file: File, buffer: &mut [u8], progress: &Progress) -> Result<(u64, String), HashStop> {
    let mut hash = Sha256::new();
    let mut len = 0u64;
    loop {
        if progress.cancelled() {
            return Err(HashStop::Cancelled);
        }
        let n = file.read(buffer).map_err(|_| HashStop::Unreadable)?;
        if n == 0 {
            return Ok((len, hex(&hash.finalize())));
        }
        hash.update(&buffer[..n]);
        len += n as u64;
        progress.add_bytes(n);
    }
}

/// Why a copy stopped, and on which side.
enum CopyStop {
    Cancelled,
    Read(io::Error),
    Write(io::Error),
}

fn copy_hashed(input: &mut File, output: &mut File, buffer: &mut [u8], progress: &Progress) -> Result<(u64, String), CopyStop> {
    let mut hash = Sha256::new();
    let mut len = 0u64;
    loop {
        if progress.cancelled() {
            return Err(CopyStop::Cancelled);
        }
        let n = input.read(buffer).map_err(CopyStop::Read)?;
        if n == 0 {
            return Ok((len, hex(&hash.finalize())));
        }
        hash.update(&buffer[..n]);
        output.write_all(&buffer[..n]).map_err(CopyStop::Write)?;
        len += n as u64;
        progress.add_bytes(n);
    }
}

/// Why a file was not read to its end.
enum HashStop {
    Cancelled,
    Unreadable,
}

/// `YYYY-MM-DDTHH:MM:SSZ` as seconds since 1970. An impossible date is refused.
pub fn parse_utc(text: &str) -> Option<i64> {
    let b = text.as_bytes();
    let digits = |r: std::ops::Range<usize>| text.get(r)?.parse::<i64>().ok();
    if b.len() != 20 || b[4] != b'-' || b[7] != b'-' || b[10] != b'T' || b[13] != b':' || b[16] != b':' || b[19] != b'Z' {
        return None;
    }
    let (y, m, d) = (digits(0..4)?, digits(5..7)?, digits(8..10)?);
    // Days since 1970-01-01 (H. Hinnant's algorithm), the inverse of fsio's.
    let year = y - i64::from(m <= 2);
    let (era, yoe) = (year.div_euclid(400), year.rem_euclid(400));
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + d - 1;
    let days = era * 146_097 + yoe * 365 + yoe / 4 - yoe / 100 + doy - 719_468;
    let secs = days * DAY + digits(11..13)? * 3600 + digits(14..16)? * 60 + digits(17..19)?;
    // Month 13, 30 February or 25:00 come back as another time.
    (fsio::format_utc(secs) == text).then_some(secs)
}

fn read_marker(backup: &Path) -> Result<Option<Marker>, Error> {
    let path = backup.join(MARKER);
    match kind_of(&path).map_err(io_at(&path))? {
        Kind::Missing => return Ok(None),
        Kind::File(_) => {}
        _ => return Err(refused(format!("“{}” must be a plain file. Nothing was changed.", path.display()))),
    }
    let bytes = fsio::read_bounded(&path, 1 << 16).map_err(io_at(&path))?;
    let marker: Marker = serde_json::from_slice(&bytes)
        .ok()
        .filter(|m: &Marker| m.kind == KIND && !m.backup_id.is_empty())
        .ok_or_else(|| refused(format!("“{}” cannot be read as a backup's marker. Nothing was changed.", path.display())))?;
    if marker.schema_version > BACKUP_SCHEMA {
        return Err(refused(format!(
            "This backup was made by a newer LlandowEditor (format {}; this build reads up to {BACKUP_SCHEMA}). Nothing was changed.",
            marker.schema_version
        )));
    }
    Ok(Some(marker))
}

enum Loaded {
    Read(Manifest),
    Missing,
    /// Not a manifest of this backup; the bytes, to keep a copy of.
    Unreadable(Vec<u8>),
}

fn load_manifest(backup: &Path, marker: &Marker) -> Result<Loaded, Error> {
    let path = backup.join(MANIFEST);
    let bytes = match fsio::read_bounded(&path, 1 << 31) {
        Ok(bytes) => bytes,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Loaded::Missing),
        Err(e) => return Err(io_at(&path)(e)),
    };
    match serde_json::from_slice::<Manifest>(&bytes) {
        Ok(manifest) if manifest.schema_version > BACKUP_SCHEMA => Err(refused(format!(
            "This backup's list of files was written by a newer LlandowEditor (format {}; this build reads up to {BACKUP_SCHEMA}). Nothing was changed.",
            manifest.schema_version
        ))),
        Ok(manifest) if manifest.backup_id == marker.backup_id => Ok(Loaded::Read(manifest)),
        _ => Ok(Loaded::Unreadable(bytes)),
    }
}

/// A backup folder in use: its lock is held until this is dropped.
struct Opened {
    root: PathBuf,
    manifest: Manifest,
    /// What the user should know about how the folder was found.
    notes: Vec<String>,
    _lock: File,
}

impl Opened {
    fn save(&self) -> Result<(), Error> {
        let path = self.root.join(MANIFEST);
        let bytes = serde_json::to_vec_pretty(&self.manifest).map_err(|e| io_at(&path)(io::Error::other(e)))?;
        atomic_write(&path, &bytes).map_err(io_at(&path))
    }
}

/// How a job may find the backup folder.
enum Use<'a> {
    /// A run: an empty or missing folder becomes a backup, unless `expect`
    /// names the backup that must be there.
    Run { expect: Option<&'a str> },
    /// A check, a clearing of history or a restore: the folder must be a backup.
    Existing,
}

fn open(backup: &Path, usage: Use<'_>) -> Result<Opened, Error> {
    let expected = matches!(usage, Use::Run { expect: Some(_) } | Use::Existing);
    let missing =
        || refused(format!("The backup folder “{}” was not found. If it is on another disk, connect it and try again.", backup.display()));
    match fs::metadata(backup) {
        Ok(meta) if meta.is_dir() => {}
        Ok(_) => return Err(refused(format!("“{}” is a file, not a folder.", backup.display()))),
        Err(e) if e.kind() == io::ErrorKind::NotFound && expected => return Err(missing()),
        Err(e) if e.kind() == io::ErrorKind::NotFound => fs::create_dir_all(backup).map_err(io_at(backup))?,
        Err(e) => return Err(io_at(backup)(e)),
    }
    let marker = match (read_marker(backup)?, &usage) {
        (Some(marker), Use::Run { expect: Some(id) }) if marker.backup_id != *id => {
            return Err(refused(format!(
                "“{}” holds another backup than the one used before. Nothing was changed. Choose the backup folder again in the settings to use this one.",
                backup.display()
            )));
        }
        (Some(marker), _) => marker,
        (None, Use::Run { expect: None }) => {
            let empty = fs::read_dir(backup).map_err(io_at(backup))?.next().is_none();
            if !empty {
                return Err(other_files(backup));
            }
            let marker = Marker {
                schema_version: BACKUP_SCHEMA,
                kind: KIND.to_owned(),
                backup_id: uuid::Uuid::new_v4().simple().to_string(),
                created_at: fsio::now_utc(),
            };
            let path = backup.join(MARKER);
            let bytes = serde_json::to_vec_pretty(&marker).map_err(|e| io_at(&path)(io::Error::other(e)))?;
            atomic_write(&path, &bytes).map_err(io_at(&path))?;
            marker
        }
        // The folder is there but the backup in it is not: most likely another disk has its letter.
        (None, Use::Run { expect: Some(_) }) => return Err(missing()),
        (None, Use::Existing) => return Err(not_a_backup(backup)),
    };
    let lock_path = backup.join(LOCK);
    let lock = fs::OpenOptions::new().create(true).truncate(false).write(true).open(&lock_path).map_err(io_at(&lock_path))?;
    match lock.try_lock() {
        Ok(()) => {}
        Err(fs::TryLockError::WouldBlock) => {
            return Err(refused("Another backup, check or restore is using this backup folder. Try again when it has finished."));
        }
        Err(fs::TryLockError::Error(e)) => return Err(io_at(&lock_path)(e)),
    }
    let mut notes = Vec::new();
    let manifest = match (load_manifest(backup, &marker)?, &usage) {
        (Loaded::Read(manifest), _) => manifest,
        (Loaded::Missing, _) => Manifest::new(&marker.backup_id),
        (Loaded::Unreadable(_), Use::Existing) => return Err(unreadable_manifest()),
        (Loaded::Unreadable(bytes), Use::Run { .. }) => {
            // Kept, never trusted: with no list, nothing in history is known to be this tool's, so none of it is cleared.
            let copy = backup.join(format!("{MANIFEST}.unreadable-{}.bak", &fsio::sha256_hex(&bytes)[..12]));
            if !copy.exists() {
                atomic_write(&copy, &bytes).map_err(io_at(&copy))?;
            }
            notes.push(format!(
                "The backup's list of files could not be read, so a new one was made by comparing every file. History folders made before now are no longer cleared automatically. The old list is kept as {}.",
                copy.file_name().unwrap_or_default().to_string_lossy()
            ));
            Manifest::new(&marker.backup_id)
        }
    };
    Ok(Opened { root: backup.to_path_buf(), manifest, notes, _lock: lock })
}

fn listed(lines: &mut Vec<String>, line: String) {
    if lines.len() < MAX_LISTED {
        lines.push(line);
    } else if lines.len() == MAX_LISTED {
        lines.push("More were left out of this list.".to_owned());
    }
}
