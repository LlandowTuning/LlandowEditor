//! One journal per working copy in `working/`, holding edits not yet saved as a version
//! (SPEC3 VER-4, STO-2).
//!
//! One line per entry, each `<json> <check>` where `<check>` is the first 16
//! hex digits of the SHA-256 of `<json>`. The first line is the header naming
//! the version the edits apply to. An edit is acknowledged once its line is
//! flushed to disk, so after a crash every acknowledged edit is still there.
//! A single torn line is dropped on the next open. A flush containing a
//! multi-range edit carries a temporary intent until all its lines are durable.

mod pending;

use std::fs::{File, OpenOptions};
use std::io::{self, BufRead, BufReader, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex, mpsc};
use std::thread::JoinHandle;

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use super::fsio::{StagedWrite, hex, sha256_hex};

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Header {
    pub schema_version: u32,
    pub base_version_id: String,
}

/// One replacement of bytes in place. `before` lets replay prove it is being
/// applied to the bytes it was made against.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Record {
    pub seq: u64,
    pub element_id: String,
    pub offset: u64,
    /// Hex.
    pub before: String,
    /// Hex.
    pub after: String,
}

/// What reading a journal found after the last good line.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tail {
    Clean,
    /// The last line was incomplete or failed its check: an append that never
    /// finished. It was never acknowledged, so dropping it loses nothing.
    Torn,
    /// A bad line with good lines after it (1-based line number). This is not
    /// a crash: something damaged the file.
    Damaged {
        line: usize,
    },
}

pub struct Contents {
    pub header: Header,
    pub records: Vec<Record>,
    /// Byte length of the good prefix, including any staged recovery lines.
    pub good_len: u64,
    pub tail: Tail,
    /// Why a line was skipped or an interrupted group was recovered.
    pub note: Option<String>,
}

fn line(json: &str) -> String {
    format!("{json} {}\n", &sha256_hex(json.as_bytes())[..16])
}

fn parse_line(text: &str) -> Option<&str> {
    let (json, check) = text.rsplit_once(' ')?;
    (check.len() == 16 && sha256_hex(json.as_bytes())[..16] == *check).then_some(json)
}

/// The source of the error [`read`] returns for a header written by a newer
/// build: see [`newer_header`].
#[derive(Debug)]
struct NewerHeader(u32);

impl std::fmt::Display for NewerHeader {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "journal was written by a newer LlandowEditor (schema {})", self.0)
    }
}

impl std::error::Error for NewerHeader {}

/// The schema number, when `e` (from [`read`]) says the journal was written by
/// a newer build.
pub fn newer_header(e: &io::Error) -> Option<u32> {
    e.get_ref()?.downcast_ref::<NewerHeader>().map(|n| n.0)
}

/// The source of the error [`read`] returns for a file of 0 bytes.
#[derive(Debug)]
struct EmptyFile;

impl std::fmt::Display for EmptyFile {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "journal is empty (0 bytes): it has no header, so any unsaved edits it held are gone")
    }
}

impl std::error::Error for EmptyFile {}

/// True when `e` (from [`read`]) says the file is 0 bytes long. The editor
/// never writes such a journal (it is written whole and renamed into place);
/// one found anyway means the file was cut to nothing, so unsaved edits may
/// have been lost with it. Opening carries on with an empty journal and says so
/// (`OpenReport::journal_note`) rather than refusing the project.
pub fn is_empty_file(e: &io::Error) -> bool {
    e.get_ref().is_some_and(|s| s.downcast_ref::<EmptyFile>().is_some())
}

/// The longest line read: one edit of a whole element, hex-coded twice, with its framing.
pub const MAX_LINE_BYTES: usize = 4 * crate::limits::MAX_ELEMENT_BYTES + 4096;

/// Why a line did not read, as precisely as can be said.
fn explain(text: &[u8], complete: bool) -> &'static str {
    if !complete {
        return "is cut short";
    }
    if text.last() == Some(&b'\r') {
        return "ends with CR LF (the editor writes LF line ends only)";
    }
    if text.len() > MAX_LINE_BYTES {
        return "is longer than a line may be";
    }
    let Ok(s) = std::str::from_utf8(text) else { return "is not UTF-8 text" };
    match s.rsplit_once(' ') {
        Some((json, check)) if check.len() == 16 && check.bytes().all(|b| b.is_ascii_hexdigit()) => {
            if check.bytes().any(|b| b.is_ascii_uppercase()) && sha256_hex(json.as_bytes())[..16] == check.to_ascii_lowercase() {
                "has upper-case check digits (the editor writes lower-case)"
            } else {
                "fails its check"
            }
        }
        _ => "has no check digits",
    }
}

/// Whether a record is of a shape replay can use, without the image: a safe
/// element ID, a first number of 1 or more, and `before` and `after` the same
/// even number of hex digits and no more than an element can hold.
fn record_shape(r: &Record) -> Result<(), &'static str> {
    if !super::is_safe_id(&r.element_id) {
        return Err("names an element that is not a safe identifier");
    }
    if r.seq == 0 {
        return Err("has the number 0 (edits are numbered from 1)");
    }
    if r.before.len() != r.after.len() || !r.before.len().is_multiple_of(2) {
        return Err("has before and after bytes of different or odd length");
    }
    if r.after.len() > 2 * crate::limits::MAX_ELEMENT_BYTES {
        return Err("changes more bytes than an element holds");
    }
    if !r.before.bytes().chain(r.after.bytes()).all(|b| b.is_ascii_hexdigit()) {
        return Err("has bytes that are not hex");
    }
    Ok(())
}

/// Read a journal. A header whose `schemaVersion` is newer than this build
/// reads is an error [`newer_header`] recognises; 0 is invalid; a file of 0
/// bytes is an error [`is_empty_file`] recognises.
///
/// The rules, all of which the writer's own output meets:
///
/// * Every line ends with LF and is `<json> <check>`, the check being 16
///   lower-case hex digits of the SHA-256 of `<json>`. The file is at most
///   [`crate::limits::MAX_JOURNAL_BYTES`] and a line at most [`MAX_LINE_BYTES`].
/// * The first line is the header; the rest are edits whose numbers rise by
///   exactly one from the first edit's (the first is at least 1: the writer
///   carries the numbers on when a version is saved).
/// * A line that breaks a rule is the **torn** end of an append when it is the
///   last line (dropped, `Tail::Torn`), and **damage** when lines follow it
///   (`Tail::Damaged`: everything before it is read, nothing is written).
///   An edit's number out of order is such a line like any other.
pub fn read(path: &Path) -> io::Result<Contents> {
    read_for_replay(path).map(|(contents, _)| contents)
}

/// Captured with the parsed records. The hash continues incrementally on the
/// writer thread, so even repeated multi-range edits never re-read the journal.
pub(super) struct Resume {
    hash: Sha256,
    physical_len: u64,
    recovery: Option<pending::Recovery>,
}

impl Resume {
    pub(super) fn interrupted(&self) -> bool {
        self.recovery.is_some()
    }
}

/// Check a dormant draft's header without allocating the whole journal or
/// rebuilding the version. A pending multi-range edit also counts as data.
pub(super) fn inspect_draft(path: &Path) -> io::Result<(Header, bool)> {
    let meta = std::fs::symlink_metadata(path)?;
    if !meta.is_file() || meta.len() == 0 || meta.len() > crate::limits::MAX_JOURNAL_BYTES {
        return Err(io::Error::new(io::ErrorKind::InvalidData, "draft journal must be a non-empty plain file within the size limit"));
    }
    let mut line = Vec::new();
    BufReader::new(File::open(path)?).take(MAX_LINE_BYTES as u64).read_until(b'\n', &mut line)?;
    if line.is_empty() {
        return Err(io::Error::new(io::ErrorKind::InvalidData, EmptyFile));
    }
    let header = parse(&line)?.header;
    let header_only = line.len() as u64 == meta.len() && pending::require_absent(path).is_ok();
    Ok((header, header_only))
}

pub(super) fn read_for_replay(path: &Path) -> io::Result<(Contents, Resume)> {
    let meta = match std::fs::symlink_metadata(path) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
            // Never recreate a missing journal over an interrupted edit.
            pending::require_absent(path)?;
            return Err(e);
        }
        result => result?,
    };
    if meta.file_type().is_symlink() || !meta.is_file() {
        return Err(io::Error::new(io::ErrorKind::InvalidData, "journal is a link or a folder, not a plain file"));
    }
    let mut bytes = super::fsio::read_bounded(path, crate::limits::MAX_JOURNAL_BYTES)
        .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, format!("journal {e}")))?;
    if bytes.is_empty() {
        pending::require_absent(path)?;
        return Err(io::Error::new(io::ErrorKind::InvalidData, EmptyFile));
    }
    let physical_len = bytes.len() as u64;
    let recovery = pending::Recovery::inspect(path, &mut bytes)?;
    let mut contents = parse(&bytes)?;
    if recovery.is_some() {
        if contents.tail != Tail::Clean {
            return Err(io::Error::new(io::ErrorKind::InvalidData, "interrupted edit contains invalid journal records"));
        }
        contents.note = Some("recovered an interrupted multi-range edit from journal.pending".into());
    }
    let hash = Sha256::new_with_prefix(&bytes[..contents.good_len as usize]);
    Ok((contents, Resume { hash, physical_len, recovery }))
}

fn parse(bytes: &[u8]) -> io::Result<Contents> {
    let bad = |why: &str| io::Error::new(io::ErrorKind::InvalidData, format!("journal {why}"));
    // The lines as (start, end including the LF, whether it has one), one at a
    // time: a file of nothing but line ends must not become a list as long as it.
    let mut next_line = {
        let mut start = 0usize;
        move || -> Option<(usize, usize, bool)> {
            if start >= bytes.len() {
                return None;
            }
            let line = match bytes[start..].iter().position(|&b| b == b'\n') {
                Some(n) => (start, start + n + 1, true),
                None => (start, bytes.len(), false),
            };
            start = line.1;
            Some(line)
        }
    };
    let good = |&(s, e, complete): &(usize, usize, bool)| -> Option<&str> {
        if !complete || e - s > MAX_LINE_BYTES {
            return None;
        }
        parse_line(std::str::from_utf8(&bytes[s..e - 1]).ok()?)
    };
    let first = next_line().expect("a file of at least one byte has a line");
    let Some(header_json) = good(&first) else {
        return Err(bad(&format!("header {}", explain(&bytes[first.0..first.1.saturating_sub(first.2 as usize)], first.2))));
    };
    // The version first: a newer header may not have the shape this build knows.
    let raw: serde_json::Value = serde_json::from_str(header_json).map_err(|_| bad("header is not readable"))?;
    match raw.get("schemaVersion").and_then(|v| v.as_u64()) {
        Some(v) if v > u64::from(super::model::SCHEMA_VERSION) => {
            return Err(io::Error::new(io::ErrorKind::InvalidData, NewerHeader(v.min(u64::from(u32::MAX)) as u32)));
        }
        Some(0) => return Err(bad("header has schemaVersion 0, which is not valid")),
        Some(_) => {}
        None => return Err(bad("header has no schemaVersion")),
    }
    let header: Header = serde_json::from_value(raw).map_err(|_| bad("header is not readable"))?;
    if !super::is_safe_id(&header.base_version_id) {
        return Err(bad("header names a version that is not a safe identifier"));
    }
    let mut records: Vec<Record> = Vec::new();
    let mut good_len = first.1 as u64;
    let mut tail = Tail::Clean;
    let mut note = None;
    // Each line is judged once the next is known, so the last one is known.
    let mut pending = next_line();
    let mut number = 1usize; // the 1-based position after the header
    while let Some(line) = pending {
        number += 1;
        pending = next_line();
        let parsed = good(&line).and_then(|json| serde_json::from_str::<Record>(json).ok());
        let verdict = match parsed {
            None => Err(explain(&bytes[line.0..line.1.saturating_sub(line.2 as usize)], line.2)),
            Some(r) => match record_shape(&r) {
                Err(why) => Err(why),
                Ok(()) => match records.last() {
                    Some(prev) if prev.seq.checked_add(1) != Some(r.seq) => Err("is not numbered one more than the edit before it"),
                    _ => Ok(r),
                },
            },
        };
        match verdict {
            Ok(r) => {
                records.push(r);
                good_len = line.1 as u64;
            }
            Err(why) => {
                if pending.is_none() {
                    tail = Tail::Torn;
                    note = Some(format!("the last line {why}"));
                } else {
                    tail = Tail::Damaged { line: number };
                    note = Some(format!("line {number} {why}"));
                    break;
                }
            }
        }
    }
    Ok(Contents { header, records, good_len, tail, note })
}

/// The journal open for appending. Only the project's writer holds one.
pub struct Journal {
    path: PathBuf,
    file: File,
    hash: Sha256,
    len: u64,
    next_seq: u64,
}

/// A durable header for the next base. Until publication the existing
/// journal and its open writer are untouched.
pub(super) struct NewJournal {
    staged: StagedWrite,
    header: String,
}

impl NewJournal {
    pub(super) fn header_hash(&self) -> String {
        sha256_hex(self.header.as_bytes())
    }

    pub(super) fn prepare(path: &Path, base_version_id: &str) -> io::Result<Self> {
        let header = Header { schema_version: super::model::SCHEMA_VERSION, base_version_id: base_version_id.into() };
        let text = line(&serde_json::to_string(&header).map_err(io::Error::other)?);
        Ok(Self { staged: StagedWrite::prepare(path, text.as_bytes())?, header: text })
    }

    pub(super) fn check_pending(&self) -> io::Result<()> {
        pending::require_absent(self.staged.path())
    }

    pub(super) fn publish(self, next_seq: u64) -> io::Result<Journal> {
        let path = self.staged.path().to_owned();
        self.check_pending()?;
        self.staged.publish()?;
        let len = self.header.len() as u64;
        let state = Resume { hash: Sha256::new_with_prefix(&self.header), physical_len: len, recovery: None };
        let mut journal = Journal::resume(&path, len, next_seq, state)?;
        // Verify the actual replacement on the writer's own handle. Length
        // alone would miss a different header written during staging.
        let mut actual = vec![0; self.header.len()];
        journal.file.rewind()?;
        journal.file.read_exact(&mut actual)?;
        if actual != self.header.as_bytes() {
            return Err(io::Error::new(io::ErrorKind::InvalidData, "journal header changed during replacement"));
        }
        Ok(journal)
    }
}

impl Journal {
    /// Replace any journal at `path` with an empty one on `base_version_id`.
    pub fn create(path: &Path, base_version_id: &str) -> io::Result<Self> {
        NewJournal::prepare(path, base_version_id)?.publish(1)
    }

    /// Open after a normal v1 read, removing only a confirmed torn last line.
    /// An interrupted group needs the working base checks in Project::replay.
    pub fn open(path: &Path, good_len: u64, next_seq: u64) -> io::Result<Self> {
        let (contents, state) = read_for_replay(path)?;
        if state.interrupted() || contents.good_len != good_len || matches!(contents.tail, Tail::Damaged { .. }) {
            return Err(io::Error::new(io::ErrorKind::InvalidData, "journal changed or needs project recovery"));
        }
        Self::resume(path, good_len, next_seq, state)
    }

    pub(super) fn resume(path: &Path, good_len: u64, next_seq: u64, state: Resume) -> io::Result<Self> {
        if !std::fs::symlink_metadata(path)?.is_file() {
            return Err(io::Error::other("journal is no longer a plain file"));
        }
        let mut file = OpenOptions::new().read(true).write(true).open(path)?;
        if file.metadata()?.len() != state.physical_len {
            return Err(io::Error::other("journal changed during open"));
        }
        if let Some(recovery) = state.recovery {
            recovery.finish(path, &mut file)?;
        } else if state.physical_len > good_len {
            file.set_len(good_len)?;
            file.sync_all()?;
        }
        file.seek(SeekFrom::Start(good_len))?;
        Ok(Self { path: path.to_path_buf(), file, hash: state.hash, len: good_len, next_seq })
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Length the file should have, to notice when something else changes it.
    #[allow(clippy::len_without_is_empty)] // a file length, not a count of entries
    pub fn len(&self) -> u64 {
        self.len
    }

    /// Append one edit and flush it to disk. When this returns `Ok` the edit is
    /// acknowledged.
    pub fn append(&mut self, element_id: &str, offset: u64, before: &[u8], after: &[u8]) -> io::Result<u64> {
        let record = Record { seq: self.next_seq, element_id: element_id.into(), offset, before: hex(before), after: hex(after) };
        self.append_batch(std::slice::from_ref(&record))?;
        Ok(record.seq)
    }

    /// Append all ranges of one logical edit. A multi-range edit is staged
    /// before its first byte is written and recoverable until its last sync.
    pub fn append_batch(&mut self, records: &[Record]) -> io::Result<()> {
        // The async writer stops on its first error. Direct callers can retry,
        // so refuse a stale handle until the project has reopened and recovered.
        pending::require_absent(&self.path)?;
        if self.file.metadata()?.len() != self.len || self.file.stream_position()? != self.len {
            return Err(io::Error::other("journal changed after an interrupted write. Reopen the project"));
        }
        self.flush_records(records, records.len() > 1)
    }

    fn flush_records(&mut self, records: &[Record], grouped: bool) -> io::Result<()> {
        let mut bytes = Vec::new();
        for r in records {
            bytes.extend_from_slice(line(&serde_json::to_string(r).map_err(io::Error::other)?).as_bytes());
        }
        let len = self.len + bytes.len() as u64;
        if len > crate::limits::MAX_JOURNAL_BYTES {
            return Err(io::Error::other("journal full"));
        }
        let hash = self.hash.clone().chain_update(&bytes);
        let marker = if grouped {
            let marker = pending::Marker::stage(&self.path, self.len, &mut bytes, &hash)?;
            if std::fs::metadata(&self.path)?.len() != self.len {
                return Err(io::Error::other("journal changed during staging"));
            }
            Some(marker)
        } else {
            None
        };
        let result = self.file.write_all(&bytes).and_then(|_| self.file.sync_data());
        if let Err(e) = result {
            // A staged flush may have written complete lines. Leave the marker
            // and the exact prefix on disk for replay, even on a sync failure.
            if marker.is_none() {
                let _ = self.file.set_len(self.len);
                let _ = self.file.seek(SeekFrom::Start(self.len));
            }
            return Err(e);
        }
        if let Some(marker) = marker {
            drop(bytes);
            marker.clear(&self.path)?;
        }
        self.hash = hash;
        self.len = len;
        if let Some(last) = records.last() {
            self.next_seq = last.seq + 1;
        }
        Ok(())
    }

    pub fn next_seq(&self) -> u64 {
        self.next_seq
    }
}

/// Why the background writer stopped. Edits made after this are not durable.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum WriterError {
    /// Something else changed the journal file.
    ExternalChange,
    Io(String),
    /// The edit would take the journal past [`crate::limits::MAX_JOURNAL_BYTES`].
    /// Nothing was queued and the writer has not failed: save the edits as a
    /// version (which starts a new journal) and go on.
    Full,
}

#[derive(Default)]
struct Status {
    /// Highest sequence number flushed to disk.
    acked: u64,
    /// Journal length after the last flush.
    len: u64,
    failed: Option<WriterError>,
}

struct Shared {
    status: Mutex<Status>,
    changed: Condvar,
}

/// Appends edits on a background thread so the UI never waits for the disk
/// (a flush can take tens of milliseconds; a keypress must paint within 16).
/// Edits queued while a flush is running go to disk together in the next one
/// (group commit). An edit is acknowledged once its batch is flushed:
/// [`Writer::acknowledged`] and [`Writer::wait`] report that.
pub struct Writer {
    path: PathBuf,
    tx: Option<mpsc::Sender<Vec<Record>>>,
    shared: Arc<Shared>,
    thread: Option<JoinHandle<()>>,
    next_seq: u64,
    /// `next_seq` when started: nothing was submitted while they are equal.
    first_seq: u64,
    /// What the journal's length will be once everything queued is written
    /// (an upper estimate), against [`crate::limits::MAX_JOURNAL_BYTES`].
    queued_len: u64,
}

impl Writer {
    pub fn start(mut journal: Journal) -> Self {
        let (tx, rx) = mpsc::channel::<Vec<Record>>();
        let next_seq = journal.next_seq();
        let shared = Arc::new(Shared {
            status: Mutex::new(Status { acked: next_seq - 1, len: journal.len(), failed: None }),
            changed: Condvar::new(),
        });
        let path = journal.path().to_path_buf();
        let thread_shared = Arc::clone(&shared);
        let thread = std::thread::Builder::new()
            .name("lt-journal".into())
            .spawn(move || {
                while let Ok(first) = rx.recv() {
                    let mut batch = first;
                    // Preserve ordinary group commit for independent keystrokes.
                    let mut grouped = batch.len() > 1;
                    for more in rx.try_iter() {
                        grouped |= more.len() > 1;
                        batch.extend(more);
                    }
                    let outcome = match std::fs::metadata(journal.path()) {
                        Ok(m) if m.len() != journal.len() => Err(WriterError::ExternalChange),
                        Ok(_) => journal.flush_records(&batch, grouped).map_err(|e| WriterError::Io(e.to_string())),
                        Err(e) => Err(WriterError::Io(e.to_string())),
                    };
                    let mut status = thread_shared.status.lock().unwrap_or_else(|p| p.into_inner());
                    match outcome {
                        Ok(()) => {
                            status.acked = batch.last().map_or(status.acked, |r| r.seq);
                            status.len = journal.len();
                        }
                        Err(e) => status.failed = Some(e),
                    }
                    let stop = status.failed.is_some();
                    drop(status);
                    thread_shared.changed.notify_all();
                    if stop {
                        return;
                    }
                }
            })
            .expect("start the journal thread");
        let queued_len = shared.status.lock().unwrap_or_else(|p| p.into_inner()).len;
        Self { path, tx: Some(tx), shared, thread: Some(thread), next_seq, first_seq: next_seq, queued_len }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Queue one edit. Returns its sequence number. Refused once the writer
    /// has failed, so nothing more is shown as made that cannot be kept.
    pub fn submit(&mut self, element_id: &str, offset: u64, before: &[u8], after: &[u8]) -> Result<u64, WriterError> {
        self.submit_batch(element_id, std::iter::once((offset, before, after)))
    }

    /// Check the entire cost before encoding, then send one message. A refusal
    /// consumes neither sequence numbers nor any of the journal budget.
    pub(super) fn submit_batch<'a>(
        &mut self,
        element_id: &str,
        edits: impl Iterator<Item = (u64, &'a [u8], &'a [u8])> + Clone,
    ) -> Result<u64, WriterError> {
        if let Some(e) = self.failure() {
            return Err(e);
        }
        let mut queued_len = self.queued_len;
        for (_, before, after) in edits.clone() {
            // Hex twice over, the keys, the numbers and the check, rounded up.
            let line_len = 160 + element_id.len() as u64 + 2 * (before.len() + after.len()) as u64;
            queued_len = queued_len.saturating_add(line_len);
            if queued_len > crate::limits::MAX_JOURNAL_BYTES {
                return Err(WriterError::Full);
            }
        }
        let mut next_seq = self.next_seq;
        let mut batch = Vec::new();
        for (offset, before, after) in edits {
            batch.push(Record { seq: next_seq, element_id: element_id.into(), offset, before: hex(before), after: hex(after) });
            next_seq += 1;
        }
        if batch.is_empty() {
            return Ok(self.submitted());
        }
        // The writer may have failed while a large edit was being encoded.
        let status = self.shared.status.lock().unwrap_or_else(|p| p.into_inner());
        if let Some(e) = &status.failed {
            return Err(e.clone());
        }
        if !matches!(self.tx.as_ref().map(|tx| tx.send(batch)), Some(Ok(()))) {
            return Err(WriterError::Io("the journal writer stopped".into()));
        }
        self.next_seq = next_seq;
        self.queued_len = queued_len;
        Ok(self.submitted())
    }

    /// Highest sequence number on disk.
    pub fn acknowledged(&self) -> u64 {
        self.shared.status.lock().unwrap_or_else(|p| p.into_inner()).acked
    }

    /// Highest sequence number queued.
    pub fn submitted(&self) -> u64 {
        self.next_seq - 1
    }

    /// True when nothing was submitted to this writer.
    pub fn is_empty(&self) -> bool {
        self.next_seq == self.first_seq
    }

    pub fn failure(&self) -> Option<WriterError> {
        self.shared.status.lock().unwrap_or_else(|p| p.into_inner()).failed.clone()
    }

    /// Journal length after the last flush, when nothing is in flight.
    pub fn settled_len(&self) -> Option<u64> {
        let status = self.shared.status.lock().unwrap_or_else(|p| p.into_inner());
        (status.acked == self.submitted()).then_some(status.len)
    }

    /// Block until everything queued is on disk, or the writer has failed.
    pub fn wait(&self) -> Result<(), WriterError> {
        let target = self.submitted();
        let mut status = self.shared.status.lock().unwrap_or_else(|p| p.into_inner());
        loop {
            if let Some(e) = &status.failed {
                return Err(e.clone());
            }
            if status.acked >= target {
                return Ok(());
            }
            status = self.shared.changed.wait(status).unwrap_or_else(|p| p.into_inner());
        }
    }
}

impl Drop for Writer {
    /// Flush what is queued and stop the thread.
    fn drop(&mut self) {
        self.tx = None;
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_path() -> PathBuf {
        let dir = std::env::temp_dir().join(format!("lt-journal-{}", uuid::Uuid::new_v4().simple()));
        std::fs::create_dir_all(&dir).unwrap();
        dir.join("journal")
    }

    #[test]
    fn a_changed_header_cannot_be_used_to_acknowledge_edits() {
        let path = temp_path();
        let staged = NewJournal::prepare(&path, "v0").unwrap();
        let dir = path.parent().unwrap();
        let temp = std::fs::read_dir(dir).unwrap().next().unwrap().unwrap().path();
        std::fs::write(&temp, vec![b'X'; staged.header.len()]).unwrap();
        assert!(matches!(staged.publish(1), Err(e) if e.kind() == io::ErrorKind::InvalidData));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_full_journal_refuses_the_whole_batch_and_keeps_its_budget() {
        let path = temp_path();
        let mut writer = Writer::start(Journal::create(&path, "v0").unwrap());
        writer.queued_len = crate::limits::MAX_JOURNAL_BYTES - 170;
        let changes = [0, 1].into_iter().map(|offset| (offset, &[0][..], &[1][..]));
        assert_eq!(writer.submit_batch("e1", changes), Err(WriterError::Full));
        assert_eq!(writer.submitted(), 0);
        assert_eq!(writer.submit("e1", 2, &[0], &[1]), Ok(1));
        writer.wait().unwrap();
        drop(writer);
        let records = read(&path).unwrap().records;
        assert_eq!(records.len(), 1);
        assert_eq!(records[0].offset, 2);
        std::fs::remove_file(&path).unwrap();
        std::fs::remove_dir(path.parent().unwrap()).unwrap();
    }

    #[test]
    fn appends_read_back_in_order() {
        let path = temp_path();
        let mut j = Journal::create(&path, "v0").unwrap();
        assert_eq!(j.next_seq(), 1);
        assert_eq!(j.append("e1", 5, &[1], &[2]).unwrap(), 1);
        assert_eq!(j.append("e1", 9, &[3, 4], &[5, 6]).unwrap(), 2);
        drop(j);
        let c = read(&path).unwrap();
        assert_eq!(c.header.base_version_id, "v0");
        assert_eq!(c.tail, Tail::Clean);
        assert_eq!(c.records.len(), 2);
        assert_eq!((c.records[1].offset, c.records[1].before.as_str(), c.records[1].after.as_str()), (9, "0304", "0506"));
        assert_eq!(c.good_len, std::fs::metadata(&path).unwrap().len());
    }

    #[test]
    fn a_torn_last_line_is_dropped_and_appends_continue_cleanly() {
        let path = temp_path();
        let mut j = Journal::create(&path, "v0").unwrap();
        j.append("e1", 1, &[0], &[1]).unwrap();
        drop(j);
        // A crash part-way through the next append.
        let mut f = OpenOptions::new().append(true).open(&path).unwrap();
        f.write_all(b"{\"seq\":2,\"elementId\":\"e1\",\"off").unwrap();
        drop(f);
        let c = read(&path).unwrap();
        assert_eq!((c.records.len(), c.tail), (1, Tail::Torn));
        let mut j = Journal::open(&path, c.good_len, 2).unwrap();
        j.append("e1", 2, &[0], &[7]).unwrap();
        drop(j);
        let c = read(&path).unwrap();
        assert_eq!((c.records.len(), c.tail), (2, Tail::Clean));
        assert_eq!(c.records[1].after, "07");
    }

    #[test]
    fn a_complete_line_with_a_bad_check_at_the_end_is_torn_but_in_the_middle_is_damage() {
        let path = temp_path();
        let mut j = Journal::create(&path, "v0").unwrap();
        for i in 0..3 {
            j.append("e1", i, &[0], &[1]).unwrap();
        }
        drop(j);
        let text = std::fs::read_to_string(&path).unwrap();
        let flipped = text.replacen("\"offset\":1", "\"offset\":8", 1);
        std::fs::write(&path, &flipped).unwrap();
        let c = read(&path).unwrap();
        assert_eq!(c.tail, Tail::Damaged { line: 3 });
        assert_eq!(c.records.len(), 1, "only the lines before the damage are used");

        let last = text.replacen("\"offset\":2", "\"offset\":8", 1);
        std::fs::write(&path, &last).unwrap();
        let c = read(&path).unwrap();
        assert_eq!((c.records.len(), c.tail), (2, Tail::Torn));
    }

    #[test]
    fn no_header_is_an_error() {
        let path = temp_path();
        std::fs::write(&path, b"").unwrap();
        assert!(read(&path).is_err());
        std::fs::write(&path, b"{\"schemaVersion\":1,\"baseVersionId\":\"v\"} 0000000000000000\n").unwrap();
        assert!(read(&path).is_err());
    }
}
