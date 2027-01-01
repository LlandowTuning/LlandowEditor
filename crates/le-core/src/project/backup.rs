//! The backups a change to many files of a project makes first, and putting
//! the files back from one. A project resize (`super::resize`) uses them.
//!
//! 1. **Back up** every file the change will rewrite into a dated folder,
//!    `backups/resize-<UTC time>/files/…`, each copy written atomically.
//!    `backup.json` is written last, in state `applying`: a folder without it
//!    is a backup that never finished and the project was not touched.
//! 2. **Apply.** Every file is written atomically (temp file + rename),
//!    `project.json` last.
//! 3. **Finish.** `backup.json` is rewritten in state `done`.
//!
//! An interrupted change leaves a backup in state `applying`. The next open
//! that can write puts every backed-up file back exactly as it was (each copy
//! is checked against its recorded SHA-256 first), removes files the change
//! created and marks the backup `rolledBack`. A read-only open of such a
//! project is refused, since its files may be half old, half new.
//!
//! The backups are never deleted by LlandowEditor. They are not cache: they are the
//! user's way back to the project as it was before the change.

use std::fmt;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use super::fsio::{atomic_write, now_utc, sha256_hex};
use super::{CACHE_DIR, Error, SCHEMA_VERSION};

/// The folder backups are kept in, relative to the project folder.
pub const BACKUPS: &str = "backups";
/// The record in each backup folder.
pub const BACKUP_RECORD: &str = "backup.json";
/// The schema of `backup.json` itself: a backup lives inside the project
/// folder, so it carries the project's one format number.
pub const BACKUP_SCHEMA: u32 = SCHEMA_VERSION;

/// Names a backup may hold: relative, `/`-separated, inside the project, and not
/// in the cache or backup folders.
pub(super) fn check_name(name: &str) -> Result<(), String> {
    let parts: Vec<&str> = name.split('/').collect();
    let bad = name.is_empty()
        || name.contains('\\')
        || name.contains(':')
        || parts.iter().any(|p| p.is_empty() || *p == "." || *p == ".." || super::check_file_name(p).is_err())
        || parts[0] == CACHE_DIR
        || parts[0] == BACKUPS;
    if bad { Err(format!("\"{name}\" is not a project file a backup may hold")) } else { Ok(()) }
}

/// The most a change reads from one file of a project: an element
/// or a pack, whichever is larger.
const MAX_FILE_BYTES: u64 = crate::limits::MAX_DEFINITION_BYTES;

pub(super) fn read_if_exists(path: &Path) -> io::Result<Option<Vec<u8>>> {
    match super::fsio::read_bounded(path, MAX_FILE_BYTES) {
        Ok(b) => Ok(Some(b)),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e),
    }
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub(super) enum ChangeKind {
    Created,
    Changed,
    Removed,
}

/// `backup.json`, with `kind` saying what made it.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub(super) struct BackupRecord {
    pub(super) schema_version: u32,
    /// The build that made this backup. Information only.
    pub(super) written_by: super::WrittenBy,
    pub(super) kind: BackupKind,
    pub(super) from: u32,
    pub(super) to: u32,
    pub(super) started_at: String,
    pub(super) state: BackupState,
    pub(super) steps: Vec<String>,
    pub(super) files: Vec<BackupFile>,
    /// What a resize did: element, bytes added or cut, fill, lengths.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) resize: Option<serde_json::Value>,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub(super) enum BackupKind {
    Resize,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub(super) enum BackupState {
    /// Backed up; the project files are being changed.
    Applying,
    Done,
    /// Interrupted, then put back from this backup.
    RolledBack,
    /// Resize only: the files are being put back from this backup on request.
    Restoring,
    /// Resize only: put back from this backup on request.
    Restored,
}

impl BackupState {
    fn finished(self) -> bool {
        matches!(self, BackupState::Done | BackupState::RolledBack | BackupState::Restored)
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub(super) struct BackupFile {
    pub(super) file: String,
    pub(super) change: ChangeKind,
    /// SHA-256 of the file before the change; absent for a created file.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) sha256: Option<String>,
    #[serde(default)]
    pub(super) notes: Vec<String>,
    /// The file was marked read-only on disk (a first import); it is marked
    /// so again when put back.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub(super) read_only: bool,
    /// Resize only: SHA-256 of the file as the resize wrote it, so a restore
    /// can tell whether anything changed it since.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) new_sha256: Option<String>,
}

/// File writes, counted so a test can stop part-way as a crash would.
pub(super) struct Writes {
    done: usize,
    stop_after: Option<usize>,
}

/// The message of a test stop.
pub(super) const TEST_STOP: &str = "stopped part-way for a test";

impl Writes {
    pub(super) fn new(stop_after: Option<usize>) -> Self {
        Writes { done: 0, stop_after }
    }

    fn tick(&mut self) -> Result<(), Error> {
        if self.stop_after.is_some_and(|n| self.done >= n) {
            return Err(Error::Migration(TEST_STOP.into()));
        }
        self.done += 1;
        Ok(())
    }

    pub(super) fn write(&mut self, path: &Path, bytes: &[u8]) -> Result<(), Error> {
        self.write_file(path, bytes, false)
    }

    /// Write a file whole and rename it into place. A read-only file is made
    /// writable first (a rename cannot replace it on Windows), and the new
    /// file is marked read-only when `read_only` is set.
    pub(super) fn write_file(&mut self, path: &Path, bytes: &[u8], read_only: bool) -> Result<(), Error> {
        self.tick()?;
        let io_err = |source| Error::Io { path: path.to_path_buf(), source };
        if let Some(dir) = path.parent() {
            fs::create_dir_all(dir).map_err(io_err)?;
        }
        set_read_only(path, false).map_err(io_err)?;
        atomic_write(path, bytes).map_err(io_err)?;
        if read_only {
            set_read_only(path, true).map_err(io_err)?;
        }
        Ok(())
    }

    pub(super) fn remove(&mut self, path: &Path) -> Result<(), Error> {
        self.tick()?;
        match fs::remove_file(path) {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
            Err(source) => Err(Error::Io { path: path.to_path_buf(), source }),
        }
    }
}

/// Mark an existing file read-only or writable. A missing file is left alone.
fn set_read_only(path: &Path, read_only: bool) -> io::Result<()> {
    let mut perms = match fs::metadata(path) {
        Ok(m) => m.permissions(),
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(e),
    };
    if perms.readonly() == read_only {
        return Ok(());
    }
    #[allow(clippy::permissions_set_readonly_false)]
    perms.set_readonly(read_only);
    fs::set_permissions(path, perms)
}

pub(super) fn write_record(dir: &Path, record: &BackupRecord, writes: &mut Writes) -> Result<(), Error> {
    let path = dir.join(BACKUP_RECORD);
    let bytes = super::json_bytes(BACKUP_RECORD, record).map_err(|source| Error::Io { path: path.clone(), source })?;
    writes.write(&path, &bytes)
}

/// The current UTC time as a folder-name stamp: `20261210T140211Z`.
pub(super) fn stamp() -> String {
    now_utc().chars().filter(|c| c.is_ascii_alphanumeric()).collect()
}

/// `backups/<base>`, with ` (2)` and so on if taken.
pub(super) fn new_backup_dir_named(root: &Path, base: &str) -> PathBuf {
    let base = base.to_string();
    let mut n = 1;
    loop {
        let name = if n == 1 { base.clone() } else { format!("{base} ({n})") };
        let dir = root.join(BACKUPS).join(name);
        if !dir.exists() {
            return dir;
        }
        n += 1;
    }
}

pub(super) fn relative(root: &Path, path: &Path) -> String {
    path.strip_prefix(root).unwrap_or(path).to_string_lossy().replace('\\', "/")
}

/// Backup folders whose change started on the project and never finished,
/// oldest first: a resize being applied, or a backup being put back.
pub(super) fn unfinished_backups(root: &Path) -> Result<Vec<PathBuf>, Error> {
    let top = root.join(BACKUPS);
    let entries = match fs::read_dir(&top) {
        Ok(e) => e,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(source) => return Err(Error::Io { path: top, source }),
    };
    let mut out = Vec::new();
    for entry in entries.flatten() {
        if !entry.file_type().is_ok_and(|t| t.is_dir()) {
            continue;
        }
        let path = entry.path().join(BACKUP_RECORD);
        // No record: a backup that never finished, so the project was not touched.
        let Some(bytes) = read_if_exists(&path).map_err(|source| Error::Io { path: path.clone(), source })? else { continue };
        // A finished change needs nothing, whatever kind it was.
        let raw = checked_record(&path, &bytes)?;
        if BackupState::deserialize(&raw["state"]).is_ok_and(BackupState::finished) {
            continue;
        }
        out.push((typed_record(&path, raw)?.started_at, entry.path()));
    }
    out.sort();
    Ok(out.into_iter().map(|(_, p)| p).collect())
}

pub(super) fn parse_record(path: &Path, bytes: &[u8]) -> Result<BackupRecord, Error> {
    typed_record(path, checked_record(path, bytes)?)
}

fn unreadable(path: &Path, e: impl fmt::Display) -> Error {
    Error::Invalid { path: path.to_path_buf(), reason: format!("this backup record cannot be read ({e}); check the project by hand") }
}

/// The version first: a newer record may not have the shape this build knows.
fn checked_record(path: &Path, bytes: &[u8]) -> Result<serde_json::Value, Error> {
    let raw = serde_json::from_slice(bytes).map_err(|e| unreadable(path, e))?;
    super::schema::check(path, &raw)?;
    Ok(raw)
}

fn typed_record(path: &Path, raw: serde_json::Value) -> Result<BackupRecord, Error> {
    serde_json::from_value(raw).map_err(|e| unreadable(path, e))
}

/// Put every file a backup lists back as the backup has it, removing the
/// files the change created, then mark the record `state`. Every copy is
/// checked against its SHA-256 before anything is changed. Running it again
/// after an interruption gives the same result.
pub(super) fn put_back(root: &Path, dir: &Path, writes: &mut Writes, state: BackupState) -> Result<(), Error> {
    let record_path = dir.join(BACKUP_RECORD);
    let bytes = super::fsio::read_bounded(&record_path, crate::limits::MAX_PROJECT_JSON_BYTES)
        .map_err(|source| Error::Io { path: record_path.clone(), source })?;
    let mut record = parse_record(&record_path, &bytes)?;
    // Check every name before reading or changing anything: each is a plain
    // relative path of single names, and lies inside the project with no link
    // leading out of it.
    for f in &record.files {
        check_name(&f.file).map_err(|reason| Error::Invalid { path: record_path.clone(), reason })?;
        if !super::fsio::is_inside(root, &root.join(&f.file)) {
            return Err(Error::Invalid { path: record_path.clone(), reason: format!("\"{}\" leads out of the project folder", f.file) });
        }
    }
    // Check every copy before changing anything.
    let mut copies = Vec::with_capacity(record.files.len());
    for f in &record.files {
        let copy = match &f.sha256 {
            Some(sha) => {
                let path = dir.join("files").join(&f.file);
                let bytes = super::fsio::read_bounded(&path, MAX_FILE_BYTES).map_err(|source| Error::Io { path: path.clone(), source })?;
                if sha256_hex(&bytes) != *sha {
                    return Err(Error::Migration(format!(
                        "The project's files cannot be put back from the resize backup, because its copy of {} is damaged. Nothing was changed; the backup is in {}.",
                        f.file,
                        relative(root, dir)
                    )));
                }
                Some(bytes)
            }
            None => None,
        };
        copies.push(copy);
    }
    for (f, copy) in record.files.iter().zip(copies) {
        let path = root.join(&f.file);
        match copy {
            Some(bytes) => {
                if read_if_exists(&path).ok().flatten().as_deref() != Some(&bytes[..]) {
                    writes.write_file(&path, &bytes, f.read_only)?;
                } else if f.read_only {
                    set_read_only(&path, true).map_err(|source| Error::Io { path: path.clone(), source })?;
                }
            }
            None => writes.remove(&path)?,
        }
    }
    record.state = state;
    write_record(dir, &record, writes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn backed_up_file_names_stay_inside_the_project() {
        for ok in ["project.json", "versions/versions.json", "packs/abc.json", "working/journal"] {
            assert_eq!(check_name(ok), Ok(()), "{ok}");
        }
        for bad in ["", "/project.json", "../x", "a/../b", "a//b", "C:/x", "a\\b", ".lteditor/lock", "backups/x", "./a"] {
            assert!(check_name(bad).is_err(), "{bad:?}");
        }
    }
}
