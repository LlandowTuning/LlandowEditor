//! Saved versions (SPEC3 §3.2 VER-1…VER-9, STO-3).
//!
//! - The first import of each element is `elements/<elementId>.bin` and is
//!   the root version's bytes. It is never rewritten (VER-1).
//! - Every other version stores, per element, one file
//!   `versions/<versionId>/<elementId>.ltv`: either a **delta** against a base
//!   version (sorted, non-overlapping ranges, each with the bytes it expects
//!   before and the bytes after) or a **full** copy (a checkpoint). A full
//!   copy is written when the delta chain down to the nearest full copy would
//!   pass [`CHECKPOINT_HOPS`] hops, or when the delta covers more than a
//!   quarter of the element (STO-3).
//! - Each file names its own base, so it rebuilds the same bytes whatever
//!   `versions.json` says about the tree. That is what lets delete rebase a
//!   child onto its grandparent safely: the child's file is replaced first,
//!   `versions.json` after.
//! - Rebuilding checks every expected before-byte on the way and the
//!   recorded SHA-256 at the end. A mismatch is an error, never ignored.
//! - Rebuilt bytes are cached in memory (a few) and under
//!   `.lteditor/versions/` on disk. A disk entry is used only when its
//!   SHA-256 is the version's recorded one, so deleting or damaging the cache
//!   loses nothing (STO-4).
//! - Writes are whole files renamed into place, with `versions.json` last, so
//!   a crash leaves either the old tree or the new one. Files a crash leaves
//!   behind (temp files, a version folder `versions.json` never named) are
//!   removed when the writer next opens the project.

use std::collections::BTreeMap;
use std::fs::{self, File};
use std::io::Read;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use serde::{Deserialize, Serialize};

use super::fsio::{atomic_write, is_temp_name, now_utc, sha256_hex};
use super::journal::{NewJournal, Writer};
use super::{
    CACHE_DIR, ElementBytes, ElementHash, Error, OriginalMove, Project, ReadOnlyReason, SCHEMA_VERSION, SUMMARY, VERSIONS, Version,
    WrittenBy, io_at, is_safe_id, new_id,
};

pub mod consolidate;
mod merge;
pub use merge::{
    BUILT_FROM_PARTS, MAX_PARTS, MergeChoice, MergeKind, MergeMemory, MergeOp, MergeRange, MergeReview, MergeScope, PartSource, PartsBuild,
    PartsRecipe, PartsStatus, SavedChoice, VersionMerge,
};
mod rebuild;
use rebuild::Cache;
mod lock;
pub(super) mod overwrite;
mod publish;
pub use lock::{LOCKED_STATE, Protection, is_locked_state};

/// A full copy is stored when a delta chain would pass this many hops.
pub const CHECKPOINT_HOPS: usize = 16;
/// A full copy is stored when a delta covers more than 1/this of the element.
pub const CHECKPOINT_SHARE: u64 = 4;
/// Rebuilt versions kept in memory.
pub(super) const MEMORY_CACHE: usize = 8;
/// Changed runs closer than this are stored as one range: a range costs
/// 12 bytes of framing, an unchanged byte inside one costs 2.
const MERGE_GAP: u64 = 6;
const MAGIC: &[u8; 8] = b"LTVBLOB1";
const MAX_HEADER: usize = crate::limits::MAX_BLOB_HEADER_BYTES;
/// The longest chain of deltas a reader follows down to a full copy. The writer
/// makes a full copy before a chain passes [`CHECKPOINT_HOPS`]; a reader allows
/// far more, so another writer's longer chains read, and stops a file that
/// leads on for ever (or only for very long) before it costs more than it should.
pub const MAX_DELTA_CHAIN: usize = 1024;

/// The most bytes a `.ltv` file of an element of `length` bytes can have: the
/// magic and length, a header of at most [`MAX_HEADER`], and, for a delta, at
/// most `length` ranges (each covers a byte at least) of 12 bytes of framing and
/// the byte twice. A file of more is not one this element can have.
fn max_blob_bytes(length: u64) -> u64 {
    12 + MAX_HEADER as u64 + length.saturating_mul(14)
}

/// The file holding one element of one saved version, relative to the
/// project folder.
pub fn blob_file(version_id: &str, element_id: &str) -> String {
    format!("versions/{version_id}/{element_id}.ltv")
}

fn cache_file(version_id: &str, element_id: &str) -> String {
    format!("{CACHE_DIR}/versions/{version_id}/{element_id}.bin")
}

/// The user-editable properties of a version (VER-9).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct VersionProps {
    pub name: String,
    pub notes: String,
    pub state: String,
}

impl VersionProps {
    pub fn named(name: &str) -> Self {
        Self { name: name.to_string(), ..Self::default() }
    }
}

/// The 8-bit sum of one element of a version and of the original (VER-5).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Sum8 {
    pub sum: u64,
    pub original_sum: u64,
    /// `sum - original_sum`.
    pub difference: i64,
}

/// The JSON header at the start of a `.ltv` file.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct BlobHeader {
    pub schema_version: u32,
    /// The build that wrote this file. Information only.
    pub written_by: WrittenBy,
    pub version_id: String,
    pub element_id: String,
    pub kind: BlobKind,
    /// The version a delta applies to. `None` for a full copy.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base_version_id: Option<String>,
    /// Length and SHA-256 of the bytes this file rebuilds to.
    pub length: u64,
    pub sha256: String,
    /// Number of ranges in a delta.
    #[serde(default)]
    pub ranges: usize,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum BlobKind {
    Full,
    Delta,
}

/// The 8-bit sum of an image: every byte added as an unsigned number.
pub fn sum8(bytes: &[u8]) -> u64 {
    bytes.iter().map(|&b| u64::from(b)).sum()
}

/// How far the 8-bit sum of `version` is from that of `original`.
pub fn sum8_difference(version: &[u8], original: &[u8]) -> i64 {
    sum8(version) as i64 - sum8(original) as i64
}

/// The byte ranges where `a` and `b` differ, sorted. Only the common length
/// is compared; versions always have the same length (VER-3).
pub fn changed_ranges(a: &[u8], b: &[u8]) -> Vec<Range<u64>> {
    let n = a.len().min(b.len());
    let mut out = Vec::new();
    let mut i = 0;
    while i < n {
        // Skip equal 64-byte blocks quickly.
        if i % 64 == 0 && i + 64 <= n && a[i..i + 64] == b[i..i + 64] {
            i += 64;
            continue;
        }
        if a[i] == b[i] {
            i += 1;
            continue;
        }
        let start = i;
        while i < n && a[i] != b[i] {
            i += 1;
        }
        out.push(start as u64..i as u64);
    }
    out
}

/// [`changed_ranges`] with runs separated by small gaps joined, as stored.
pub(super) fn delta_ranges(base: &[u8], bytes: &[u8]) -> Vec<Range<u64>> {
    let mut out: Vec<Range<u64>> = Vec::new();
    for r in changed_ranges(base, bytes) {
        match out.last_mut() {
            Some(last) if r.start - last.end <= MERGE_GAP => last.end = r.end,
            _ => out.push(r),
        }
    }
    out
}

/// A `.ltv` file: the magic, the length of the JSON header, the header, the body.
pub fn encode_blob(header: &BlobHeader, body: &[u8]) -> Vec<u8> {
    let json = serde_json::to_vec(header).expect("a blob header serialises");
    let mut out = Vec::with_capacity(MAGIC.len() + 4 + json.len() + body.len());
    out.extend_from_slice(MAGIC);
    out.extend_from_slice(&(json.len() as u32).to_le_bytes());
    out.extend_from_slice(&json);
    out.extend_from_slice(body);
    out
}

/// The header and where the body starts. The header's `schemaVersion` is
/// checked as `project::schema` says: missing or 0 is invalid, newer is
/// [`Error::NewerSchema`]. `path` is only named in errors.
pub fn parse_blob(path: &Path, file: &[u8]) -> Result<(BlobHeader, usize), Error> {
    let invalid = |reason: String| Error::Invalid { path: path.to_path_buf(), reason };
    if file.len() < MAGIC.len() + 4 || &file[..MAGIC.len()] != MAGIC {
        return Err(invalid("not a version file".into()));
    }
    let len = u32::from_le_bytes(file[8..12].try_into().expect("4 bytes")) as usize;
    // The length is the file's own claim: it must fit the header limit and
    // the bytes that are there, before anything is cut out of them.
    if len > MAX_HEADER {
        return Err(invalid(format!("the version file header claims {len} bytes; the most allowed is {MAX_HEADER}")));
    }
    if file.len() - 12 < len {
        return Err(invalid("the version file header is cut short".into()));
    }
    // The version first: a newer header may not have the shape this build knows.
    let raw: serde_json::Value =
        serde_json::from_slice(&file[12..12 + len]).map_err(|e| invalid(format!("the version file header is not valid: {e}")))?;
    super::schema::check(path, &raw)?;
    let header: BlobHeader = serde_json::from_value(raw).map_err(|e| invalid(format!("the version file header is not valid: {e}")))?;
    if !is_safe_id(&header.version_id)
        || !is_safe_id(&header.element_id)
        || header.base_version_id.as_deref().is_some_and(|b| !is_safe_id(b))
    {
        return Err(invalid("the version file header names a version or element that is not a safe identifier".into()));
    }
    if header.length > crate::limits::MAX_ELEMENT_BYTES as u64 || header.ranges as u64 > crate::limits::MAX_BLOB_RANGES.min(header.length) {
        return Err(invalid(format!(
            "the version file header claims {} bytes and {} ranges, which no element holds",
            header.length, header.ranges
        )));
    }
    Ok((header, 12 + len))
}

/// Read the header from a bounded prefix, without loading the entire blob.
pub(super) fn read_blob_header(root: &Path, path: &Path) -> Result<BlobHeader, Error> {
    read_header_under(&root.canonicalize().map_err(io_at(root))?, path)
}

fn read_header_under(resolved: &Path, path: &Path) -> Result<BlobHeader, Error> {
    let invalid = |reason: String| Error::Invalid { path: path.to_path_buf(), reason };
    let meta = fs::symlink_metadata(path).map_err(io_at(path))?;
    if meta.file_type().is_symlink() || !meta.is_file() || !path.canonicalize().is_ok_and(|child| child.starts_with(resolved)) {
        return Err(invalid("the version file is a link, a folder or leads out of the project folder".into()));
    }
    // A single buffered read normally covers the prefix and JSON header.
    let mut file = std::io::BufReader::with_capacity(1024, File::open(path).map_err(io_at(path))?);
    let mut start = [0u8; 12];
    file.read_exact(&mut start).map_err(|_| invalid("the version file is cut short".into()))?;
    let len = u32::from_le_bytes(start[8..12].try_into().expect("4 bytes")) as usize;
    if &start[..8] != MAGIC || len > MAX_HEADER || 12 + len as u64 > meta.len() {
        return Err(invalid("not a version file".into()));
    }
    let mut buf = start.to_vec();
    buf.resize(12 + len, 0);
    file.read_exact(&mut buf[12..]).map_err(|_| invalid("the version file header is cut short".into()))?;
    parse_blob(path, &buf).map(|(h, _)| h)
}

pub(super) fn delta_body(base: &[u8], bytes: &[u8], ranges: &[Range<u64>]) -> Vec<u8> {
    let size: u64 = ranges.iter().map(|r| 12 + 2 * (r.end - r.start)).sum();
    let mut out = Vec::with_capacity(size as usize);
    for r in ranges {
        let (s, e) = (r.start as usize, r.end as usize);
        out.extend_from_slice(&r.start.to_le_bytes());
        out.extend_from_slice(&((e - s) as u32).to_le_bytes());
        out.extend_from_slice(&base[s..e]);
        out.extend_from_slice(&bytes[s..e]);
    }
    out
}

/// Apply a delta body in place, checking every range's before-bytes and
/// that the ranges are sorted, apart and inside the element. Every position
/// and length read from the body is checked with checked arithmetic against
/// the body and the element before it is used.
pub(super) fn apply_delta(body: &[u8], count: usize, target: &mut [u8]) -> Result<(), String> {
    // A range covers a byte at least, and ranges do not overlap.
    if count > target.len() {
        return Err("the delta has more ranges than the element has bytes".into());
    }
    let mut pos = 0usize;
    let mut last_end = 0u64;
    for k in 0..count {
        let head_end = pos.checked_add(12).filter(|&e| e <= body.len()).ok_or("the delta is cut short")?;
        let head = &body[pos..head_end];
        let offset = u64::from_le_bytes(head[..8].try_into().expect("8 bytes"));
        let len = u32::from_le_bytes(head[8..].try_into().expect("4 bytes")) as usize;
        pos = head_end;
        if len == 0 || (k > 0 && offset < last_end) {
            return Err(format!("range {k} is empty, out of order or overlaps the one before"));
        }
        let end =
            offset.checked_add(len as u64).filter(|&e| e <= target.len() as u64).ok_or(format!("range {k} is outside the element"))?;
        let before_end = pos.checked_add(len).filter(|&e| e <= body.len()).ok_or("the delta is cut short")?;
        let after_end = before_end.checked_add(len).filter(|&e| e <= body.len()).ok_or("the delta is cut short")?;
        let (before, after) = (&body[pos..before_end], &body[before_end..after_end]);
        let slot = &mut target[offset as usize..end as usize];
        if slot != before {
            return Err(format!("range {k} at {offset:#x} was made against different bytes"));
        }
        slot.copy_from_slice(after);
        pos = after_end;
        last_end = end;
    }
    if pos != body.len() {
        return Err("the delta has bytes after its last range".into());
    }
    Ok(())
}

/// Record the selected name, including its directory, without resolving links
/// or requiring the source file to still exist.
pub fn import_source_path(path: &Path) -> String {
    if path.is_relative()
        && !path.as_os_str().is_empty()
        && let Ok(full) = std::path::absolute(path)
    {
        return full.display().to_string();
    }
    path.display().to_string()
}

/// The name of the person using this computer, for "imported by", comments
/// and export receipts. Empty when the system does not say.
pub fn os_user() -> String {
    ["USERNAME", "USER"].iter().find_map(|k| std::env::var(k).ok()).map(|v| v.trim().to_string()).unwrap_or_default()
}

/// The properties that record a project's import: the file and who.
pub fn import_record(bin: &std::path::Path) -> Vec<(&'static str, String)> {
    let mut out = vec![(crate::index::keys::IMPORT_SOURCE, import_source_path(bin))];
    let user = os_user();
    if !user.is_empty() {
        out.push((crate::index::keys::IMPORTED_BY, user));
    }
    out
}

/// The original selection stays in the project. Only the file bytes go
/// to a conversion provider, never the workstation or network path.
fn import_note(path: &std::path::Path) -> String {
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    let source = import_source_path(path);
    format!("Imported file: {name}\nOriginal path: {source}")
}

pub fn add_import_note(values: &mut BTreeMap<String, String>, path: &std::path::Path) {
    if path.file_name().is_none() {
        return;
    }
    let note = import_note(path);
    let notes = values.entry(crate::index::keys::NOTES.to_owned()).or_default();
    if notes.ends_with(&note) {
        return;
    }
    if !notes.is_empty() {
        notes.push_str("\n\n");
    }
    notes.push_str(&note);
}

#[test]
fn original_import_note_keeps_existing_text_and_selected_path() {
    let mut values = BTreeMap::from([(crate::index::keys::NOTES.into(), "Owner's notes".into())]);
    let path = std::path::Path::new("Original folder/Read 1.ols");
    add_import_note(&mut values, path);
    add_import_note(&mut values, path);
    assert_eq!(
        values[crate::index::keys::NOTES],
        format!("Owner's notes\n\nImported file: Read 1.ols\nOriginal path: {}", std::path::absolute(path).unwrap().display())
    );
}

/// Source metadata committed in the same transaction as an imported image.
#[derive(Default)]
pub struct ImportDetails<'a> {
    pub path: Option<&'a Path>,
    pub layout: Option<crate::formats::Layout>,
    /// Source creation and last modification in Unix seconds.
    pub dates: Option<(u32, u32)>,
}

enum VersionSource<'a> {
    Save,
    Duplicate(&'a str),
    Merge(serde_json::Value),
    /// A version built from a base and parts, with its list of parts.
    Parts(serde_json::Value),
    Import {
        index: usize,
        details: ImportDetails<'a>,
    },
}

impl Version {
    /// A file can contain several top-level versions. Their blobs can still
    /// use the first image as a delta base without nesting them in the UI.
    pub fn display_parent_id(&self) -> Option<&str> {
        if self.extra.get("displayRoot").and_then(serde_json::Value::as_bool) == Some(true) {
            return None;
        }
        self.parent_id.as_deref()
    }

    /// Last change recorded by the source application, in UTC.
    pub fn source_changed_at(&self) -> Option<&str> {
        self.extra.get("sourceChangedAt").and_then(serde_json::Value::as_str)
    }

    fn apply_source_dates(&mut self, (created, changed): (u32, u32)) {
        self.created_at = super::fsio::format_utc(created.into());
        self.extra.insert("sourceChangedAt".into(), super::fsio::format_utc(changed.into()).into());
    }
}

impl Project {
    /// Attach reviewed source metadata while constructing an imported project.
    /// Keep the storage graph, version IDs and bytes unchanged.
    pub fn set_imported_version_details(&mut self, id: &str, top_level: bool, dates: Option<(u32, u32)>) -> Result<(), Error> {
        self.ensure_writable()?;
        let mut file = self.versions.clone();
        let v = file.versions.iter_mut().find(|v| v.version_id == id).ok_or_else(|| Error::UnknownVersion(id.to_owned()))?;
        if top_level && v.parent_id.is_some() {
            v.extra.insert("displayRoot".into(), true.into());
        } else {
            v.extra.remove("displayRoot");
        }
        if let Some(times) = dates {
            v.apply_source_dates(times);
        }
        if file == self.versions {
            return Ok(());
        }
        self.write_versions(file)
    }

    // ----- reading -----

    pub fn version(&self, id: &str) -> Option<&Version> {
        self.versions.version(id)
    }

    /// The file selected for this import. Only the first import may fall back
    /// to the project's source, even if the Original marker has since moved.
    pub fn version_import_path(&self, version_id: &str) -> Option<&str> {
        self.import_path_for(self.version(version_id)?)
    }

    /// Version browsers already have a row from this project. Resolve the
    /// first import's fallback without looking that row up a second time.
    pub fn import_path_for<'a>(&'a self, version: &'a Version) -> Option<&'a str> {
        if let Some(path) = version.import_path.as_deref().filter(|s| !s.trim().is_empty()) {
            return Some(path);
        }
        if version.parent_id.is_some() {
            return None;
        }
        self.manifest.properties.get(crate::index::keys::IMPORT_SOURCE).map(String::as_str).filter(|s| !s.trim().is_empty())
    }

    /// Digest of the version list we loaded or last published. This includes
    /// names, parents, state and paths. Reading it performs no disk I/O.
    pub fn versions_fingerprint(&self) -> Option<&str> {
        self.known.get(VERSIONS)?.as_ref().map(|f| f.sha256.as_str())
    }

    /// The first import's version: the root of the tree.
    pub fn root_version_id(&self) -> &str {
        &self.versions.versions.iter().find(|v| v.parent_id.is_none()).expect("validated: one root").version_id
    }

    /// Versions whose parent is `id`, oldest first.
    pub fn children(&self, id: &str) -> Vec<&Version> {
        self.versions.versions.iter().filter(|v| v.parent_id.as_deref() == Some(id)).collect()
    }

    /// The bytes of the version the working copy sits on, element `i`.
    pub fn working_base(&self, i: usize) -> Option<&[u8]> {
        self.elements.get(i).map(|e| e.base.as_slice())
    }

    /// The first import of element `i` (VER-1), whatever is marked Original.
    pub fn first_import(&self, i: usize) -> Result<Arc<Vec<u8>>, Error> {
        let root = self.root_version_id().to_string();
        self.version_bytes(&root, i)
    }

    /// True when the working copy's bytes differ from its base version.
    pub fn has_working_changes(&self) -> bool {
        self.elements.iter().any(|e| e.working != *e.base)
    }

    /// The bytes of element `i` of a saved version, read-only, for example as
    /// a diff baseline (VER-7). Rebuilt and checked against the recorded
    /// SHA-256 unless already at hand.
    pub fn version_bytes(&self, version_id: &str, i: usize) -> Result<Arc<Vec<u8>>, Error> {
        let element_id = self.manifest.elements.get(i).ok_or(Error::UnknownElement(i))?.element_id.clone();
        if self.versions.version(version_id).is_none() {
            return Err(Error::UnknownVersion(version_id.to_string()));
        }
        if let Some(e) = self.elements.get(i) {
            if version_id == self.versions.working_base_version_id {
                return Ok(e.base.clone());
            }
            if version_id == self.versions.original_version_id {
                return Ok(e.original.clone());
            }
        }
        self.rebuild(version_id, &element_id, Cache::Use)
    }

    /// Rebuild element `i` of a version from storage alone, ignoring every
    /// cache, and check it against its recorded SHA-256.
    pub fn rebuild_version(&self, version_id: &str, i: usize) -> Result<Vec<u8>, Error> {
        let element_id = self.manifest.elements.get(i).ok_or(Error::UnknownElement(i))?.element_id.clone();
        self.rebuild(version_id, &element_id, Cache::Ignore).map(Arc::unwrap_or_clone)
    }

    /// Rebuild every element of every version from storage and check each
    /// against its recorded SHA-256. Returns how many were checked; the
    /// first failure is the error.
    pub fn verify_versions(&self) -> Result<usize, Error> {
        let mut n = 0;
        for v in &self.versions.versions {
            for i in 0..self.manifest.elements.len() {
                self.rebuild_version(&v.version_id, i)?;
                n += 1;
            }
        }
        Ok(n)
    }

    /// The 8-bit sum of element `i` of a version, and versus the version
    /// marked Original.
    pub fn version_sum8(&self, version_id: &str, i: usize) -> Result<Sum8, Error> {
        let bytes = self.version_bytes(version_id, i)?;
        let original = self.version_bytes(&self.versions.original_version_id.clone(), i)?;
        let (sum, original_sum) = (sum8(&bytes), sum8(&original));
        Ok(Sum8 { sum, original_sum, difference: sum as i64 - original_sum as i64 })
    }

    // ----- changing -----

    /// Save the working copy as a new version, a child of the version it
    /// sits on (VER-4). The working copy then sits on the new version with no
    /// unsaved edits. An empty name becomes "Version N". Returns the new ID.
    pub fn save_version(&mut self, props: VersionProps) -> Result<String, Error> {
        self.ensure_writable()?;
        let parent = self.versions.working_base_version_id.clone();
        let images: Vec<Arc<Vec<u8>>> = self.elements.iter().map(|e| Arc::new(e.working.clone())).collect();
        self.add_version(&parent, images, props, VersionSource::Save)
    }

    /// Put the working copy on another version, to branch from it.
    /// Refused with [`Error::UnsavedEdits`] while the working copy differs
    /// from its base; save or [`Project::discard_unsaved_edits`] first.
    pub fn switch_working_copy(&mut self, version_id: &str) -> Result<(), Error> {
        self.ensure_writable()?;
        if self.versions.version(version_id).is_none() {
            return Err(Error::UnknownVersion(version_id.to_string()));
        }
        if version_id == self.versions.working_base_version_id {
            return Ok(());
        }
        if self.other_draft(version_id) {
            return Err(Error::VersionRefused("this version has its own working copy. Open that draft instead".into()));
        }
        if self.has_working_changes() {
            return Err(Error::UnsavedEdits);
        }
        let images = self.images_of(version_id)?;
        self.flush()?;
        let previous = self.versions.working_base_version_id.clone();
        // The empty journal first: if the next step never happens, open finds
        // an empty journal on another version and simply starts a new one.
        self.reset_journal(version_id)?;
        let mut file = self.versions.clone();
        file.retarget_draft(version_id);
        if let Err(e) = self.write_versions(file) {
            // Never acknowledge edits on the target journal if the index
            // still names the previous base and rollback also failed.
            if let Err(rollback) = self.reset_journal(&previous) {
                self.journal = None;
                return Err(rollback);
            }
            return Err(e);
        }
        for (e, image) in self.elements.iter_mut().zip(images) {
            e.working = image.to_vec();
            e.base = image;
        }
        Ok(())
    }

    /// Throw away every edit since the working copy's base was saved.
    pub fn discard_unsaved_edits(&mut self) -> Result<(), Error> {
        self.ensure_writable()?;
        self.flush()?;
        let base = self.versions.working_base_version_id.clone();
        self.reset_journal(&base)?;
        for e in &mut self.elements {
            e.working = e.base.to_vec();
        }
        Ok(())
    }

    /// As Original (VER-5, VER-6): move the Original marker to a version.
    /// No stored bytes are rewritten; the move is recorded with its time and
    /// the previous marker. [`Project::original`] follows the marker.
    pub fn set_original(&mut self, version_id: &str) -> Result<(), Error> {
        self.ensure_writable()?;
        if self.versions.version(version_id).is_none() {
            return Err(Error::UnknownVersion(version_id.to_string()));
        }
        if version_id == self.versions.original_version_id {
            return Ok(());
        }
        let images = self.images_of(version_id)?;
        let mut file = self.versions.clone();
        file.original_history.push(OriginalMove {
            at: now_utc(),
            previous_version_id: Some(file.original_version_id.clone()),
            version_id: version_id.to_string(),
            extra: Default::default(),
        });
        file.original_version_id = version_id.to_string();
        self.write_versions(file)?;
        for (e, image) in self.elements.iter_mut().zip(images) {
            e.original = image;
        }
        self.refresh_draft_originals();
        Ok(())
    }

    /// Rename a version or change its notes and state (VER-9). An empty name
    /// is refused.
    pub fn set_version_properties(&mut self, version_id: &str, props: VersionProps) -> Result<(), Error> {
        self.edit_version_properties(version_id, props, None)
    }

    /// Apply the entire Properties form. Omitted output fields stay untouched.
    pub fn edit_version_properties(&mut self, version_id: &str, props: VersionProps, extras: Option<VersionExtras>) -> Result<(), Error> {
        self.ensure_writable()?;
        if props.name.trim().is_empty() {
            return Err(Error::VersionRefused("a version needs a name".into()));
        }
        let mut file = self.versions.clone();
        let v =
            file.versions.iter_mut().find(|v| v.version_id == version_id).ok_or_else(|| Error::UnknownVersion(version_id.to_string()))?;
        let new = (props.name.trim().to_string(), props.notes, props.state);
        if v.is_locked() && !is_locked_state(&new.2) {
            // The State is the lock: only Unlock takes it off, never a form.
            return Err(Error::VersionRefused(format!("“{}” is finished and locked. Unlock it to change its state.", v.name)));
        }
        if (&v.name, &v.notes, &v.state) == (&new.0, &new.1, &new.2) {
            return extras.map_or(Ok(()), |extra| self.set_version_extras(version_id, extra));
        }
        (v.name, v.notes, v.state) = new;
        self.write_versions_with_details(file, extras.map(|extra| (version_id, extra)))
    }

    /// Duplicate a version (VER-9): a new version with the same bytes and
    /// properties, beside it under the same parent ("… copy"). The first
    /// import has no parent, so its duplicate is its child. Returns the new ID.
    pub fn duplicate_version(&mut self, version_id: &str) -> Result<String, Error> {
        self.ensure_writable()?;
        let v = self.versions.version(version_id).ok_or_else(|| Error::UnknownVersion(version_id.to_string()))?.clone();
        let images = self.images_of(version_id)?;
        let parent = v.parent_id.clone().unwrap_or_else(|| v.version_id.clone());
        // A copy is made to be worked on, so it does not take the lock with it.
        let state = if v.is_locked() { String::new() } else { v.state };
        let props = VersionProps { name: format!("{} copy", v.name), notes: v.notes, state };
        self.add_version(&parent, images, props, VersionSource::Duplicate(version_id))
    }

    /// Delete a version (VER-9). The first import, the version marked
    /// Original, a locked version ([`Project::version_protection`]) and the
    /// working copy's base are refused. Children of the
    /// deleted version move to its parent: their stored deltas are rebuilt
    /// against it first, so every remaining version still rebuilds exactly.
    pub fn delete_version(&mut self, version_id: &str) -> Result<(), Error> {
        self.ensure_writable()?;
        let v = self.versions.version(version_id).ok_or_else(|| Error::UnknownVersion(version_id.to_string()))?.clone();
        if let Some(why) = self.version_protection(version_id) {
            return Err(Error::VersionRefused(why.delete_refusal()));
        }
        let Some(parent) = v.parent_id.clone() else {
            return Err(Error::VersionRefused(Protection::FirstImport.delete_refusal()));
        };
        if version_id == self.versions.working_base_version_id || self.other_draft(version_id) {
            return Err(Error::VersionRefused("the working copy sits on this version; switch it to another version first".into()));
        }
        if self
            .parked
            .iter()
            .any(|(id, d)| d.journal.is_none() && self.version(id).and_then(|v| v.parent_id.as_deref()) == Some(version_id))
        {
            // A failed journal replacement may have committed a child whose
            // old journal still needs its parent for recovery on reopen.
            return Err(Error::VersionRefused(
                "reopen this project to finish recovering the child draft before deleting its parent".into(),
            ));
        }
        if self.attachments()?.iter().any(|a| a.is_project_log() && a.version_id.as_deref() == Some(version_id)) {
            return Err(Error::VersionRefused(
                "Reassign or remove the project logs tested against this version before deleting it.".into(),
            ));
        }
        if self.dyno_links()?.iter().any(|link| link.version_id == version_id) {
            return Err(Error::VersionRefused("Reassign or unlink power runs tested against this version before deleting it.".into()));
        }
        // Everything stored against this version: its children, and (only if
        // something else made them) any other file naming it as base.
        let mut dependents: Vec<String> = Vec::new();
        for d in &self.versions.versions {
            if d.version_id == version_id || d.parent_id.is_none() {
                continue;
            }
            let mut depends = d.parent_id.as_deref() == Some(version_id);
            for e in &self.manifest.elements {
                let h = read_blob_header(&self.root, &self.root.join(blob_file(&d.version_id, &e.element_id)))?;
                depends |= h.base_version_id.as_deref() == Some(version_id);
            }
            if depends {
                dependents.push(d.version_id.clone());
            }
        }
        // Rebase: rebuild each dependent, then store it against the parent.
        // Each file is replaced whole and names its own base, so the tree
        // rebuilds correctly at every step even if this is interrupted.
        let parent_images = self.images_of(&parent)?;
        for d in &dependents {
            let images = self.images_of(d)?;
            for (i, e) in self.manifest.elements.iter().enumerate() {
                self.store(d, &e.element_id, &images[i], &parent, &parent_images[i], sha256_hex(&images[i]))?;
            }
        }
        let mut file = self.versions.clone();
        file.versions.retain(|x| x.version_id != version_id);
        for x in &mut file.versions {
            if dependents.contains(&x.version_id) {
                if x.parent_id.as_deref() == Some(version_id) && v.display_parent_id().is_none() {
                    x.extra.insert("displayRoot".into(), true.into());
                }
                x.parent_id = Some(parent.clone());
            }
        }
        self.write_versions(file)?;
        self.finish_cache_writer();
        self.cache.lock().unwrap_or_else(|p| p.into_inner()).retain(|(vid, _, _)| vid != version_id);
        let _ = remove_version_dir(&self.root.join("versions").join(version_id));
        let _ = remove_version_dir(&self.root.join(CACHE_DIR).join("versions").join(version_id));
        Ok(())
    }

    /// Import a modified file as a new version, a child of `parent`
    /// (VER-8). It must be exactly as long as the element (VER-3); other
    /// elements keep the parent's bytes. The working copy does not move.
    /// Use [`changed_ranges`] against [`Project::version_bytes`] to show what
    /// changes before calling this. Returns the new ID.
    pub fn import_version(&mut self, parent: &str, i: usize, bytes: Vec<u8>, props: VersionProps) -> Result<String, Error> {
        self.import_with_layout(parent, i, bytes, props, None, None)
    }

    /// Like [`Self::import_version`], recording the original file selected by the
    /// user, including when a converter supplied the bytes. The path is metadata
    /// committed with the version and is never opened to rebuild its contents.
    pub fn import_version_from(
        &mut self,
        parent: &str,
        i: usize,
        bytes: Vec<u8>,
        props: VersionProps,
        path: &Path,
    ) -> Result<String, Error> {
        self.import_with_layout(parent, i, bytes, props, Some(path), None)
    }

    /// Import an element after fitting its record layout to the project.
    pub fn import_with_layout(
        &mut self,
        parent: &str,
        i: usize,
        bytes: Vec<u8>,
        props: VersionProps,
        path: Option<&Path>,
        layout: Option<crate::formats::Layout>,
    ) -> Result<String, Error> {
        self.import_with_details(parent, i, bytes, props, ImportDetails { path, layout, dates: None })
    }

    /// Import one selected image into an existing project. Its chosen native
    /// parent is independent of the display tree in the source project.
    pub fn import_with_details(
        &mut self,
        parent: &str,
        i: usize,
        bytes: Vec<u8>,
        props: VersionProps,
        details: ImportDetails<'_>,
    ) -> Result<String, Error> {
        let layout = details.layout.filter(|l| l.format() != crate::formats::FileFormat::Binary);
        if let Some(l) = &layout {
            l.check(&bytes).map_err(|e| Error::VersionRefused(e.to_string()))?;
        }
        self.ensure_writable()?;
        let element = self.manifest.elements.get(i).ok_or(Error::UnknownElement(i))?;
        if bytes.len() as u64 != element.length {
            return Err(Error::LengthMismatch { element: i, expected: element.length, found: bytes.len() as u64 });
        }
        if self.versions.version(parent).is_none() {
            return Err(Error::UnknownVersion(parent.to_string()));
        }
        let mut images = self.images_of(parent)?;
        images[i] = Arc::new(bytes);
        self.add_version(parent, images, props, VersionSource::Import { index: i, details: ImportDetails { layout, ..details } })
    }

    // ----- internals -----

    /// Refuse writes the way the rest of the project does, and refuse when
    /// something else changed `versions.json` or `summary.json` (STO-5).
    pub(super) fn ensure_writable(&self) -> Result<(), Error> {
        if let Some(why) = &self.report.read_only {
            return Err(Error::ReadOnly(why.clone()));
        }
        if let Some(e) = self.journal_failure() {
            return Err(e);
        }
        if self.lock.is_none() || self.journal.is_none() {
            return Err(Error::ReadOnly(ReadOnlyReason::CannotLock));
        }
        self.check_unchanged(VERSIONS)?;
        self.check_unchanged(SUMMARY)
    }

    pub(super) fn images_of(&self, version_id: &str) -> Result<Vec<Arc<Vec<u8>>>, Error> {
        (0..self.manifest.elements.len()).map(|i| self.version_bytes(version_id, i)).collect()
    }

    /// Store `images` as a new version under `parent` and commit it.
    fn add_version(
        &mut self,
        parent: &str,
        images: Vec<Arc<Vec<u8>>>,
        props: VersionProps,
        source: VersionSource<'_>,
    ) -> Result<String, Error> {
        let parent_images = self.images_of(parent)?;
        let template = match &source {
            VersionSource::Duplicate(id) => *id,
            _ => parent,
        };
        let template = self.versions.version(template).ok_or_else(|| Error::UnknownVersion(template.to_owned()))?;
        let id = new_id();
        let mut hashes = BTreeMap::new();
        for (i, e) in self.manifest.elements.iter().enumerate() {
            let layout = match &source {
                VersionSource::Import { index, details } if *index == i => details.layout.clone(),
                _ => template.elements[&e.element_id].layout.clone(),
            };
            let hash = ElementHash { length: images[i].len() as u64, sha256: sha256_hex(&images[i]), layout, extra: Default::default() };
            hashes.insert(e.element_id.clone(), hash);
        }
        let name = match props.name.trim() {
            "" => format!("Version {}", self.versions.versions.len()),
            n => n.to_string(),
        };
        let saving = matches!(source, VersionSource::Save);
        let mut file = self.versions.clone();
        let mut added = Version {
            version_id: id.clone(),
            parent_id: Some(parent.to_string()),
            import_path: match &source {
                VersionSource::Import { details, .. } => details.path.filter(|p| !p.as_os_str().is_empty()).map(import_source_path),
                _ => None,
            },
            name,
            notes: props.notes,
            state: props.state,
            created_at: now_utc(),
            elements: hashes,
            extra: Default::default(),
        };
        match source {
            VersionSource::Merge(record) => {
                added.extra.insert("versionMerge".into(), record);
            }
            VersionSource::Parts(record) => {
                added.extra.insert(BUILT_FROM_PARTS.into(), record);
            }
            VersionSource::Import { details, .. } => {
                if let Some(times) = details.dates {
                    added.apply_source_dates(times);
                }
            }
            VersionSource::Duplicate(_) if template.parent_id.is_some() && template.display_parent_id().is_none() => {
                added.extra.insert("displayRoot".into(), true.into());
            }
            _ => {}
        }
        file.versions.push(added);
        if saving {
            file.retarget_draft(&id);
        }
        let journal = self.publish_addition(file, &images, &parent_images, saving)?;
        for (i, e) in self.manifest.elements.iter().enumerate() {
            self.cache_put(&id, &e.element_id, images[i].clone());
        }
        if let Some(journal) = journal {
            for (element, image) in self.elements.iter_mut().zip(images) {
                element.base = image;
            }
            // The committed index names the new base. Recovery recognises
            // the old edits if publication of the fresh header is interrupted.
            self.install_journal(journal)?;
        }
        Ok(id)
    }

    /// Write one element of a version: a delta against `base`, or a full
    /// copy when the chain would be too long or the delta too large.
    fn store(&self, version_id: &str, element_id: &str, bytes: &[u8], base: &str, base_bytes: &[u8], sha256: String) -> Result<(), Error> {
        let length = bytes.len() as u64;
        let ranges = delta_ranges(base_bytes, bytes);
        let changed: u64 = ranges.iter().map(|r| r.end - r.start).sum();
        let full = self.hops(base, element_id)? + 1 > CHECKPOINT_HOPS || changed * CHECKPOINT_SHARE > length;
        let header = BlobHeader {
            schema_version: SCHEMA_VERSION,
            written_by: self.build.clone(),
            version_id: version_id.to_string(),
            element_id: element_id.to_string(),
            kind: if full { BlobKind::Full } else { BlobKind::Delta },
            base_version_id: (!full).then(|| base.to_string()),
            length,
            sha256,
            ranges: if full { 0 } else { ranges.len() },
        };
        let blob = if full { encode_blob(&header, bytes) } else { encode_blob(&header, &delta_body(base_bytes, bytes, &ranges)) };
        let path = self.root.join(blob_file(version_id, element_id));
        let dir = path.parent().expect("inside versions/");
        fs::create_dir_all(dir).map_err(io_at(dir))?;
        atomic_write(&path, &blob).map_err(io_at(&path))
    }

    /// Delta hops from a version down to the nearest full copy (the first
    /// import counts as one).
    fn hops(&self, version_id: &str, element_id: &str) -> Result<usize, Error> {
        if version_id == self.root_version_id() {
            return Ok(0);
        }
        let resolved = self.root.canonicalize().map_err(io_at(&self.root))?;
        let mut cur = version_id.to_string();
        for n in 0..=self.versions.versions.len() {
            let v = self.versions.version(&cur).ok_or_else(|| Error::UnknownVersion(cur.clone()))?;
            if v.parent_id.is_none() {
                return Ok(n);
            }
            let path = self.root.join(blob_file(&cur, element_id));
            let h = read_header_under(&resolved, &path)?;
            match (h.kind, h.base_version_id) {
                (BlobKind::Full, _) => return Ok(n),
                (BlobKind::Delta, Some(base)) => cur = base,
                (BlobKind::Delta, None) => return Err(Error::Invalid { path, reason: "a delta that names no base".into() }),
            }
        }
        Err(self.chain_loops(version_id))
    }

    fn chain_loops(&self, version_id: &str) -> Error {
        Error::Invalid { path: self.root.join(VERSIONS), reason: format!("the stored versions under {version_id} form a loop") }
    }

    fn cache_get(&self, version_id: &str, element_id: &str) -> Option<Arc<Vec<u8>>> {
        let cache = self.cache.lock().unwrap_or_else(|p| p.into_inner());
        cache.iter().find(|(v, e, _)| v == version_id && e == element_id).map(|(_, _, b)| b.clone())
    }

    fn cache_put(&self, version_id: &str, element_id: &str, bytes: Arc<Vec<u8>>) {
        let mut cache = self.cache.lock().unwrap_or_else(|p| p.into_inner());
        cache.retain(|(v, e, _)| !(v == version_id && e == element_id));
        cache.insert(0, (version_id.to_string(), element_id.to_string(), bytes));
        cache.truncate(MEMORY_CACHE);
    }

    /// Commit `versions.json`, then the summary derived from it.
    fn write_versions(&mut self, file: super::VersionsFile) -> Result<(), Error> {
        self.write_versions_with_details(file, None)
    }

    fn write_versions_with_details(&mut self, file: super::VersionsFile, details: Option<(&str, VersionExtras)>) -> Result<(), Error> {
        file.validate(&self.manifest).map_err(|reason| Error::Invalid { path: self.root.join(VERSIONS), reason })?;
        // Both JSON files must fit before moving the working base.
        let summary = self.encode_summary(Self::derive_summary(&self.manifest, &file, now_utc()))?;
        let bytes = self.encode_json(VERSIONS, &file)?;
        // The side-file writer checks the on-disk revision and encoded size before
        // publishing. A refused details edit must never publish a new name.
        let rollback = match details {
            Some((id, extras)) => Some((id, self.replace_version_extras(id, extras)?)),
            None => None,
        };
        if let Err(write) = self.write_encoded(VERSIONS, &bytes) {
            if let Some((id, previous)) = rollback
                && let Err(undo) = self.set_version_extras(id, previous)
            {
                return Err(Error::VersionRefused(format!(
                    "Partial save. Could not write version properties ({write}) or restore output and torque ({undo}). Reopen the project to review the saved values."
                )));
            }
            return Err(write);
        }
        self.versions = file;
        // The summary is derived and rewritten on open when stale, so the
        // version change stands even if this write fails.
        let _ = self.write_summary(summary);
        Ok(())
    }

    /// Replace the journal with an empty one on `base`. Edit numbers carry
    /// on from the old journal, so [`Project::acknowledged`] never goes back.
    fn reset_journal(&mut self, base: &str) -> Result<(), Error> {
        let path = self.journal_path();
        self.install_journal(NewJournal::prepare(&path, base).map_err(io_at(&path))?)
    }

    fn install_journal(&mut self, staged: NewJournal) -> Result<(), Error> {
        let next = self.journal.as_ref().map_or(1, |j| j.submitted() + 1);
        self.journal = None;
        let path = self.journal_path();
        let journal = staged.publish(next).map_err(io_at(&path))?;
        self.journal = Some(Writer::start(journal));
        self.report.recovered_edits = 0;
        self.report.dropped_torn_edit = false;
        Ok(())
    }

    /// The bytes `records` make from version `base_id`, if every record
    /// applies; used to recognise a journal whose edits were already saved.
    pub(super) fn replayed_hashes(&self, base_id: &str, records: &[super::journal::Record]) -> Option<Vec<String>> {
        let mut images: Vec<Vec<u8>> = (0..self.manifest.elements.len())
            .map(|i| self.rebuild(base_id, &self.manifest.elements[i].element_id, Cache::Use).ok().map(Arc::unwrap_or_clone))
            .collect::<Option<_>>()?;
        super::apply_records(&self.manifest, &self.journal_path(), records, &mut images).ok()?;
        Some(images.iter().map(|b| sha256_hex(b)).collect())
    }

    /// Remove what an interrupted version write left: temp files in version
    /// folders, and version files in folders `versions.json` does not name.
    /// The same for the rebuilt-bytes cache. Only the writer calls this.
    pub(super) fn tidy_version_folders(&self) {
        for top in [self.root.join("versions"), self.root.join(CACHE_DIR).join("versions")] {
            if !plain_folder(&top) {
                continue;
            }
            let Ok(entries) = fs::read_dir(&top) else { continue };
            for entry in entries.flatten() {
                let name = entry.file_name().to_string_lossy().into_owned();
                if !entry.file_type().is_ok_and(|t| t.is_dir()) || !is_safe_id(&name) {
                    continue;
                }
                if self.versions.version(&name).is_some() {
                    let Ok(files) = fs::read_dir(entry.path()) else { continue };
                    for f in files.flatten() {
                        if is_temp_name(&f.file_name().to_string_lossy()) {
                            let _ = fs::remove_file(f.path());
                        }
                    }
                } else {
                    let _ = remove_version_dir(&entry.path());
                }
            }
        }
    }
}

fn plain_folder(path: &Path) -> bool {
    let Ok(meta) = fs::symlink_metadata(path) else { return false };
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;
        if meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
            return false;
        }
    }
    meta.is_dir() && !meta.file_type().is_symlink()
}

/// Remove a version folder: only its version files, cache files and temp
/// files, then the folder if that left it empty. Anything else is kept.
fn remove_version_dir(dir: &Path) -> std::io::Result<()> {
    // A folder that is a link, or leads out of the project, is not entered:
    // what is removed here must be this project's own files.
    let meta = fs::symlink_metadata(dir)?;
    let inside = dir.ancestors().nth(2).is_some_and(|project| super::fsio::is_inside(project, dir));
    if meta.file_type().is_symlink() || !meta.is_dir() || !inside {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "a version folder that is a link or leads out of the project is left alone",
        ));
    }
    for f in fs::read_dir(dir)?.flatten() {
        let name = f.file_name().to_string_lossy().into_owned();
        if f.file_type().is_ok_and(|t| t.is_file()) && (name.ends_with(".ltv") || name.ends_with(".bin") || is_temp_name(&name)) {
            fs::remove_file(f.path())?;
        }
    }
    fs::remove_dir(dir)
}

// ----- version details, comments, maps different (SPEC3 UX-20) -----
//
// Kept in their own files beside `versions.json`. Each is read when asked for
// and written whole.

/// Output, torque and comments, per version and for the project (UX-20).
pub const VERSION_DETAILS: &str = "version-details.json";

/// Output and torque of one version, as typed (the version
/// properties). Empty means not given.
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct VersionExtras {
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub output_ps: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub output_kw: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub torque_nm: String,
}

impl VersionExtras {
    pub fn is_empty(&self) -> bool {
        self.output_ps.trim().is_empty() && self.output_kw.trim().is_empty() && self.torque_nm.trim().is_empty()
    }

    /// "150 PS / 110 kW · 320 Nm", leaving out what is empty.
    pub fn text(&self) -> String {
        let mut output = Vec::new();
        if !self.output_ps.trim().is_empty() {
            output.push(format!("{} PS", self.output_ps.trim()));
        }
        if !self.output_kw.trim().is_empty() {
            output.push(format!("{} kW", self.output_kw.trim()));
        }
        let mut parts = Vec::new();
        if !output.is_empty() {
            parts.push(output.join(" / "));
        }
        if !self.torque_nm.trim().is_empty() {
            parts.push(format!("{} Nm", self.torque_nm.trim()));
        }
        parts.join(" · ")
    }
}

/// A comment on one version, or on the project when `version_id` is `None`.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Comment {
    pub comment_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version_id: Option<String>,
    pub at: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub author: String,
    pub text: String,
}

/// `version-details.json`.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct VersionDetailsFile {
    pub schema_version: u32,
    #[serde(default)]
    pub versions: BTreeMap<String, VersionExtras>,
    /// Organisational folders never participate in the version graph.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub folders: BTreeMap<String, std::collections::BTreeSet<String>>,
    #[serde(default)]
    pub comments: Vec<Comment>,
}

impl Default for VersionDetailsFile {
    fn default() -> Self {
        Self { schema_version: SCHEMA_VERSION, versions: BTreeMap::new(), folders: BTreeMap::new(), comments: Vec::new() }
    }
}

/// One map whose bytes differ between two versions.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MapDifferent {
    pub pack_id: String,
    pub map_id: String,
    pub name: String,
    pub address: u64,
}

/// Whether any of `map`'s bytes (values, and axes read from the image) fall
/// in `ranges`, which must be sorted and apart, as [`changed_ranges`] gives.
pub fn map_touches(map: &crate::maps::MapDef, ranges: &[Range<u64>]) -> bool {
    map.occupied().iter().any(|r| {
        let (start, end) = (r.start as u64, r.end as u64);
        // The first changed range that ends after `start`.
        let i = ranges.partition_point(|c| c.end <= start);
        ranges.get(i).is_some_and(|c| c.start < end)
    })
}

/// Read a JSON file kept beside the project's own files. A missing file is
/// the default; the rest is checked as `read_json` does: no `schemaVersion` or
/// 0 is invalid, and a version this build does not read is
/// [`Error::NewerSchema`] or [`Error::OlderSchema`].
pub(super) fn read_side_file<T: serde::de::DeserializeOwned + Default>(
    root: &Path,
    name: &str,
) -> Result<(T, Option<super::fsio::Fingerprint>), Error> {
    let path = root.join(name);
    let bytes = match super::fsio::read_confined(root, &path, crate::limits::MAX_PROJECT_JSON_BYTES) {
        Ok(b) => b,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok((T::default(), None)),
        Err(e) => return Err(Error::Io { path, source: e }),
    };
    let invalid = |reason: String| Error::Invalid { path: path.clone(), reason };
    let raw: serde_json::Value = serde_json::from_slice(&bytes).map_err(|e| invalid(format!("not valid JSON: {e}")))?;
    let schema = super::schema::check(&path, &raw)?;
    if name == super::attachments::ATTACHMENTS
        && schema < super::attachments::ATTACHMENTS_SCHEMA_VERSION
        && raw["attachments"].as_array().is_some_and(|list| list.iter().any(|a| a["kind"] == super::attachments::PROJECT_LOG))
    {
        return Err(invalid("A project recording requires attachment schema 2.".into()));
    }
    let value = serde_json::from_value(raw).map_err(|e| invalid(e.to_string()))?;
    Ok((value, Some(super::fsio::Fingerprint::of(&bytes))))
}

impl Project {
    /// Read a side file (version details, attachments, receipts).
    pub(super) fn side_file<T: serde::de::DeserializeOwned + Default>(&self, name: &str) -> Result<T, Error> {
        read_side_file(&self.root, name).map(|(v, _)| v)
    }

    /// Change a side file: read it fresh, let `change` edit it, write it
    /// whole. Refused on a read-only project, and when something else changed
    /// the file since this instance last wrote it (STO-5). Nothing is
    /// written when `change` returns an error.
    pub(super) fn update_side_file<T, R>(&mut self, name: &str, change: impl FnOnce(&mut T) -> Result<R, Error>) -> Result<R, Error>
    where
        T: serde::de::DeserializeOwned + Serialize + Default,
    {
        if let Some(why) = &self.report.read_only {
            return Err(Error::ReadOnly(why.clone()));
        }
        let (mut value, found) = read_side_file::<T>(&self.root, name)?;
        if let Some(known) = self.known.get(name)
            && *known != found
        {
            return Err(Error::ExternalChange(self.root.join(name)));
        }
        let out = change(&mut value)?;
        let path = self.root.join(name);
        if let Some(dir) = path.parent() {
            fs::create_dir_all(dir).map_err(io_at(dir))?;
        }
        self.write_json(name, &value)?;
        Ok(out)
    }

    /// The side files the Versions window displays can change independently
    /// of the version tree. Compare the last published digests without disk I/O.
    pub fn version_side_fingerprints(&self) -> impl Iterator<Item = Option<&str>> {
        [VERSION_DETAILS, super::attachments::ATTACHMENTS, super::receipts::RECEIPTS, super::IDENTITY, super::dyno::FILE]
            .into_iter()
            .map(|name| self.known.get(name)?.as_ref().map(|f| f.sha256.as_str()))
    }

    /// Output and torque of a version; empty when never given, and also when
    /// the details file cannot be read. Use this only to show them.
    pub fn version_extras(&self, version_id: &str) -> VersionExtras {
        self.try_version_extras(version_id).unwrap_or_default()
    }

    /// The same, but an unreadable details file is an error. A caller that
    /// writes because nothing is there must not take "cannot tell" for that.
    pub fn try_version_extras(&self, version_id: &str) -> Result<VersionExtras, Error> {
        self.version_details().map(|f| f.versions.get(version_id).cloned().unwrap_or_default())
    }

    /// All of `version-details.json`, for a window that shows several
    /// versions at once.
    pub fn version_details(&self) -> Result<VersionDetailsFile, Error> {
        self.side_file(VERSION_DETAILS)
    }

    /// An empty folder name moves a version back to the unfiled list.
    pub fn move_to_version_folder(&mut self, version_id: &str, folder: &str) -> Result<(), Error> {
        if self.version(version_id).is_none() {
            return Err(Error::UnknownVersion(version_id.to_owned()));
        }
        let folder = folder.trim();
        if folder.chars().count() > 120 || folder.chars().any(char::is_control) {
            return Err(Error::VersionRefused("Use a single line of up to 120 characters for a folder.".into()));
        }
        self.update_side_file(VERSION_DETAILS, |file: &mut VersionDetailsFile| {
            for ids in file.folders.values_mut() {
                ids.remove(version_id);
            }
            if !folder.is_empty() {
                file.folders.entry(folder.to_owned()).or_default().insert(version_id.to_owned());
            }
            Ok(())
        })
    }

    /// Only empty folders can be removed. Ignore references to deleted versions.
    pub fn remove_version_folder(&mut self, name: &str) -> Result<(), Error> {
        let live: std::collections::BTreeSet<_> = self.versions.versions.iter().map(|v| v.version_id.clone()).collect();
        self.update_side_file(VERSION_DETAILS, |file: &mut VersionDetailsFile| {
            if file.folders.get(name).is_some_and(|ids| !ids.is_disjoint(&live)) {
                return Err(Error::VersionRefused("Move every version out of this folder before removing it.".into()));
            }
            file.folders.remove(name);
            Ok(())
        })
    }

    /// Set a version's output and torque. Values are kept trimmed.
    pub fn set_version_extras(&mut self, version_id: &str, extras: VersionExtras) -> Result<(), Error> {
        self.replace_version_extras(version_id, extras).map(drop)
    }

    fn replace_version_extras(&mut self, version_id: &str, extras: VersionExtras) -> Result<VersionExtras, Error> {
        if self.versions.version(version_id).is_none() {
            return Err(Error::UnknownVersion(version_id.to_string()));
        }
        let extras = VersionExtras {
            output_ps: extras.output_ps.trim().to_string(),
            output_kw: extras.output_kw.trim().to_string(),
            torque_nm: extras.torque_nm.trim().to_string(),
        };
        let id = version_id.to_string();
        self.update_side_file(VERSION_DETAILS, move |f: &mut VersionDetailsFile| {
            let old = if extras.is_empty() { f.versions.remove(&id) } else { f.versions.insert(id, extras) };
            Ok(old.unwrap_or_default())
        })
    }

    /// Every comment, oldest first.
    pub fn comments(&self) -> Result<Vec<Comment>, Error> {
        self.side_file::<VersionDetailsFile>(VERSION_DETAILS).map(|f| f.comments)
    }

    /// Add a comment to a version, or to the project with `None`. Returns its ID.
    pub fn add_comment(&mut self, version_id: Option<&str>, author: &str, text: &str) -> Result<String, Error> {
        self.store_comment(version_id, author, text.trim())
    }

    /// Keep a source version's comment verbatim, including indentation and line endings.
    pub fn add_imported_comment(&mut self, version_id: &str, author: &str, text: &str) -> Result<String, Error> {
        self.store_comment(Some(version_id), author, text)
    }

    /// Preserve the source project's comment, including line endings and
    /// indentation. It stays visible even when a specific version is omitted.
    pub fn add_imported_project_comment(&mut self, author: &str, text: &str) -> Result<String, Error> {
        self.store_comment(None, author, text)
    }

    fn store_comment(&mut self, version_id: Option<&str>, author: &str, text: &str) -> Result<String, Error> {
        if text.is_empty() {
            return Err(Error::VersionRefused("a comment needs some text".into()));
        }
        if let Some(v) = version_id
            && self.versions.version(v).is_none()
        {
            return Err(Error::UnknownVersion(v.to_string()));
        }
        let comment = Comment {
            comment_id: new_id(),
            version_id: version_id.map(str::to_string),
            at: now_utc(),
            author: author.trim().to_string(),
            text: text.to_string(),
        };
        let id = comment.comment_id.clone();
        self.update_side_file(VERSION_DETAILS, move |f: &mut VersionDetailsFile| {
            f.comments.push(comment);
            Ok(())
        })?;
        Ok(id)
    }

    /// Remove a comment. An unknown ID changes nothing.
    pub fn remove_comment(&mut self, comment_id: &str) -> Result<(), Error> {
        self.update_side_file(VERSION_DETAILS, |f: &mut VersionDetailsFile| {
            f.comments.retain(|c| c.comment_id != comment_id);
            Ok(())
        })
    }

    /// The maps of the enabled packs whose bytes differ between the version
    /// marked Original and `version_id` in element `i` ("N maps different
    /// from: Original"). In pack order, then map order.
    pub fn maps_different(&self, version_id: &str, i: usize) -> Result<Vec<MapDifferent>, Error> {
        let original = self.versions.original_version_id.clone();
        self.maps_different_between(&original, version_id, i)
    }

    /// The same between any two versions.
    pub fn maps_different_between(&self, a: &str, b: &str, i: usize) -> Result<Vec<MapDifferent>, Error> {
        let ranges = changed_ranges(&self.version_bytes(a, i)?, &self.version_bytes(b, i)?);
        self.maps_in_ranges(i, &ranges)
    }

    /// The maps of the enabled packs, in element `i`, with bytes in `ranges`
    /// (sorted and apart, as [`changed_ranges`] gives).
    pub fn maps_in_ranges(&self, i: usize, ranges: &[Range<u64>]) -> Result<Vec<MapDifferent>, Error> {
        let element = &self.manifest.elements.get(i).ok_or(Error::UnknownElement(i))?.element_id;
        let mut out = Vec::new();
        if ranges.is_empty() {
            return Ok(out);
        }
        for (pack, enabled) in self.pack_list() {
            if !enabled {
                continue;
            }
            for m in pack.maps.iter().filter(|m| &m.element_id == element) {
                if map_touches(m, ranges) {
                    out.push(MapDifferent {
                        pack_id: pack.pack_id.clone(),
                        map_id: m.map_id.clone(),
                        name: m.name.clone(),
                        address: m.address,
                    });
                }
            }
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn changed_ranges_finds_runs() {
        let a = vec![0u8; 200];
        let mut b = a.clone();
        b[3] = 1;
        b[4] = 1;
        b[70] = 2;
        b[199] = 3;
        assert_eq!(changed_ranges(&a, &b), vec![3..5, 70..71, 199..200]);
        assert!(changed_ranges(&a, &a).is_empty());
        // Small gaps are joined for storage.
        b[8] = 9;
        assert_eq!(delta_ranges(&a, &b), vec![3..9, 70..71, 199..200]);
    }

    #[test]
    fn deltas_round_trip_and_check_before_bytes() {
        let base: Vec<u8> = (0..=255).collect();
        let mut new = base.clone();
        new[10..14].copy_from_slice(&[9, 9, 9, 9]);
        new[200] = 0;
        let ranges = delta_ranges(&base, &new);
        let body = delta_body(&base, &new, &ranges);
        let mut out = base.clone();
        apply_delta(&body, ranges.len(), &mut out).unwrap();
        assert_eq!(out, new);
        // Applied to the wrong bytes, it says so.
        let mut wrong = base.clone();
        wrong[11] = 77;
        assert!(apply_delta(&body, ranges.len(), &mut wrong).unwrap_err().contains("different bytes"));
        // Cut short, or with a wrong count, it says so.
        assert!(apply_delta(&body[..body.len() - 1], ranges.len(), &mut base.clone()).is_err());
        assert!(apply_delta(&body, ranges.len() - 1, &mut base.clone()).is_err());
    }

    #[test]
    fn sums() {
        assert_eq!(sum8(&[0xFF, 0xFF, 2]), 512);
        assert_eq!(sum8_difference(&[1, 2], &[3, 3]), -3);
    }
}
