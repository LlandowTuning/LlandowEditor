//! Change project size, as WinOLS calls it: bytes are added to or cut from
//! the start or the end of one element, in every version at once.
//!
//! - **Every version** of the element is rebuilt (and checked against its
//!   recorded SHA-256), changed the same way, and stored again: the first
//!   import, the version marked Original, checkpoints and deltas. Each
//!   version keeps the kind of file it had: a full copy stays a full copy,
//!   a delta is made again against the same base, so the delta chains keep
//!   their shape. The working copy follows (a resize is refused while it has
//!   unsaved edits, so it is its base version).
//! - **What points into the element moves with the data**, by the bytes
//!   added or cut at the start: maps and their memory axes, patches,
//!   dismissed maps and memory regions in every pack, notes and markers in
//!   `comments.json`, bookmarks, checksum blocks, mirror pairs, the evidence
//!   offsets in `identity.json` and `version-identity.json`, and the
//!   element's image-backed regions. A map, patch, checksum block, mirror
//!   pair, note or bookmark with a byte in a cut part is taken out (a note is
//!   cut down to what is left when part of it remains). Files that are not
//!   rewritten (such as saved versions) are left as they are.
//! - **Backup first.** Every file that will change is copied into
//!   `backups/resize-<UTC time>/files/…` and `backup.json` is written (state
//!   `applying`) before any project file changes (see `super::backup`). The files are then written whole and renamed
//!   into place, `project.json` last, and the record is marked `done`.
//! - **Interrupted**, the project is put back as it was before: in the same
//!   run when the failure is an error, or by the next open that can write
//!   when the process died. A read-only open refuses such a project, since
//!   its files may be half old, half new.
//! - **No undo.** [`Project::restore_resize_backup`] puts a backup back, but
//!   only while every file the resize wrote is still exactly as it wrote it.

use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use serde_json::Value;

use super::backup::{self, BACKUP_RECORD, BACKUP_SCHEMA, BACKUPS, BackupFile, BackupKind, BackupRecord, BackupState, ChangeKind, Writes};
use super::fsio::{Fingerprint, sha256_hex};
use super::versions::{BlobHeader, BlobKind, apply_delta, blob_file, delta_body, delta_ranges, encode_blob, read_blob_header};
use super::{
    BOOKMARKS, Bookmark, BookmarksFile, CACHE_DIR, COMMENTS, CommentsFile, Error, IDENTITY, MANIFEST, Manifest, PACKS, Project,
    SCHEMA_VERSION, SUMMARY, VERSIONS, checksums, pack_file, take_lock,
};
use crate::preflight::mirrors;

mod annotations;
mod definitions;
mod geometry;
mod layout;
mod side;
#[cfg(test)]
mod tests;

use definitions::Definitions;
use geometry::Geometry;

/// Kept beside `identity.json` by the app: one identification per version
/// imported from a file. Its evidence offsets move with the data.
pub const VERSION_IDENTITY: &str = "version-identity.json";

/// How to change an element's size.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Resize {
    /// Bytes added (> 0) or cut (< 0) at the start of the element.
    pub front: i64,
    /// Bytes added (> 0) or cut (< 0) at the end.
    pub back: i64,
    /// The value new bytes are filled with.
    pub fill: u8,
}

/// What a resize did, or would do.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ResizeReport {
    pub old_length: u64,
    pub new_length: u64,
    /// Versions rewritten: every version of the project.
    pub versions: usize,
    /// Maps whose address moved (only when `front` is not 0).
    pub maps_moved: usize,
    /// Maps (by name) that had a byte in a cut part and were taken out.
    pub maps_removed: Vec<String>,
    /// Patches whose address moved (only when `front` is not 0).
    pub patches_moved: usize,
    /// Patches (by name) taken out whole because any run had a byte in a cut
    /// part.
    pub patches_removed: Vec<String>,
    /// `file` symbols whose address moved (only when `front` is not 0). `ram`
    /// symbols are not in the file and never move.
    pub symbols_moved: usize,
    /// `file` symbols (by name) that had a byte in a cut part and were taken
    /// out. A map's `inputs` that named one are cleared; the map stays.
    pub symbols_removed: Vec<String>,
    /// Fault tables whose columns moved (only when `front` is not 0).
    pub fault_tables_moved: usize,
    /// Fault tables (by name) taken out whole because any column had a byte,
    /// from its first entry to its last, in a cut part.
    pub fault_tables_removed: Vec<String>,
    /// Mirror pairs whose ranges moved (only when `front` is not 0).
    pub mirrors_moved: usize,
    /// Mirror pairs (by name) taken out because either range had a byte in a
    /// cut part.
    pub mirrors_removed: Vec<String>,
    /// Notes, markers and bookmarks moved, or cut down to the part left.
    pub notes_moved: usize,
    /// Notes, markers and bookmarks wholly in a cut part, taken out.
    pub notes_removed: usize,
    /// The folder the old files were copied to. For a preview, the folder a
    /// resize started now would use.
    pub backup: PathBuf,
}

/// The element being resized. Side files can refer to the first element
/// implicitly, so keep its position as well as the stable ID.
struct Target<'a> {
    id: &'a str,
    index: usize,
    /// It is the project's only element.
    alone: bool,
    geo: Geometry,
}

/// Everything a resize changes apart from the version bytes.
struct Plan {
    geo: Geometry,
    element_id: String,
    layouts: BTreeMap<String, crate::formats::Layout>,
    /// `sha256` of the element is filled in once the first import is made.
    manifest: Manifest,
    definitions: Definitions,
    mirrors: definitions::Changes,
    comments: annotations::Changes<CommentsFile>,
    bookmarks: annotations::Changes<Vec<Bookmark>>,
    /// Other JSON files that change: name and new contents.
    side: Vec<(String, Vec<u8>)>,
}

/// The new bytes of one element in every version.
struct Rewritten {
    /// (file name, contents, mark read-only), the first import first.
    files: Vec<(String, Vec<u8>, bool)>,
    hashes: BTreeMap<String, String>,
    first_sha256: String,
    original: Arc<Vec<u8>>,
    base: Arc<Vec<u8>>,
}

impl Project {
    /// What a resize would do, without changing anything (for the
    /// confirmation). Refuses what [`Project::resize_element`] refuses about
    /// the sizes (no change, nothing left, too large, regions that would not
    /// fit); unsaved edits and a read-only project are only checked by the
    /// resize itself.
    pub fn resize_preview(&self, element: usize, r: Resize) -> Result<ResizeReport, Error> {
        let plan = self.resize_plan(element, r)?;
        let backup = self.root.join(BACKUPS).join(format!("resize-{}", backup::stamp()));
        Ok(self.resize_report(&plan, backup))
    }

    /// Resize every version of an element. Refused while the working copy
    /// has unsaved edits ([`Error::UnsavedEdits`]), on a read-only project,
    /// while a version is marked "Finished (locked)",
    /// when something else changed the project's files, for an empty result
    /// or one past [`crate::project::MAX_ELEMENT_BYTES`], or when a version does not rebuild
    /// to its recorded SHA-256. Nothing is changed when it is refused.
    pub fn resize_element(&mut self, element: usize, r: Resize) -> Result<ResizeReport, Error> {
        self.resize_with(element, r, None)
    }

    /// Tests only: stop, as if the process died, after this many file writes.
    #[doc(hidden)]
    pub fn resize_element_stopping_after(&mut self, element: usize, r: Resize, writes: usize) -> Result<ResizeReport, Error> {
        self.resize_with(element, r, Some(writes))
    }

    fn resize_with(&mut self, element: usize, r: Resize, stop_after: Option<usize>) -> Result<ResizeReport, Error> {
        self.ensure_writable()?;
        self.require_single_draft()?;
        self.finish_cache_writer();
        for name in [MANIFEST, PACKS, COMMENTS, BOOKMARKS] {
            self.check_unchanged(name)?;
        }
        for p in &self.pack_data {
            self.check_unchanged(&pack_file(&p.pack_id))?;
        }
        self.flush()?;
        if self.has_unsaved_edits() || self.has_working_changes() {
            return Err(Error::UnsavedEdits);
        }
        let mut plan = self.resize_plan(element, r)?;
        let new = self.rewrite_versions(element, &plan.geo)?;
        plan.manifest.elements[element].sha256 = new.first_sha256.clone();
        plan.manifest.written_by = self.build.clone();

        // The new versions.json and summary.
        let mut versions = self.versions.clone();
        for v in &mut versions.versions {
            let element = v.elements.get_mut(&plan.element_id).expect("validated version element");
            element.length = plan.geo.new_len;
            element.sha256 = new.hashes[&v.version_id].clone();
            element.layout = plan.layouts.remove(&v.version_id);
        }
        versions.validate(&plan.manifest).map_err(|reason| Error::Invalid { path: self.root.join(VERSIONS), reason })?;
        let mut summary = self.summary();
        for e in &mut summary.elements {
            if e.element_id == plan.element_id {
                e.length = plan.geo.new_len;
            }
        }

        // Every file, in the order they are written: the version bytes, then
        // what points into them, then versions.json, the summary, the manifest.
        let mut files = new.files;
        for (_, pack) in &plan.definitions.packs {
            let name = pack_file(&pack.pack_id);
            let bytes = self.encode_json(&name, pack)?;
            files.push((name, bytes, false));
        }
        if let Some(c) = &plan.comments.replacement {
            files.push((COMMENTS.into(), self.encode_json(COMMENTS, c)?, false));
        }
        if let Some(b) = &plan.bookmarks.replacement {
            let file = BookmarksFile { schema_version: SCHEMA_VERSION, bookmarks: b.clone() };
            files.push((BOOKMARKS.into(), self.encode_json(BOOKMARKS, &file)?, false));
        }
        for (name, bytes) in plan.side.drain(..) {
            files.push((name, bytes, false));
        }
        files.push((VERSIONS.into(), self.encode_json(VERSIONS, &versions)?, false));
        files.push((SUMMARY.into(), self.encode_json(SUMMARY, &summary)?, false));
        files.push((MANIFEST.into(), self.encode_json(MANIFEST, &plan.manifest)?, false));

        let record = serde_json::json!({
            "elementId": plan.element_id,
            "front": r.front,
            "back": r.back,
            "fill": r.fill,
            "oldLength": plan.geo.old_len,
            "newLength": plan.geo.new_len,
        });
        let backup = self.commit_resize(&files, record, stop_after)?;
        self.summary_modified_at = summary.modified_at;

        // The project on disk is resized; bring this instance up to it.
        let report = self.resize_report(&plan, backup);
        for (name, bytes, _) in &files {
            if self.known.contains_key(name) {
                self.known.insert(name.clone(), Some(Fingerprint::of(bytes)));
            }
        }
        self.manifest = plan.manifest;
        self.versions = versions;
        self.pack_generation = self.pack_generation.wrapping_add(1);
        for (i, pack) in plan.definitions.packs {
            self.pack_data[i] = pack;
        }
        if let Some(b) = plan.bookmarks.replacement {
            self.bookmarks = b;
        }
        let e = &mut self.elements[element];
        e.working = new.base.to_vec();
        e.base = new.base;
        e.original = new.original;
        self.cache.lock().unwrap_or_else(|p| p.into_inner()).clear();
        // Rebuilt bytes cached on disk no longer match any version; they
        // would be ignored, but take the room back.
        for v in &self.versions.versions {
            let _ =
                fs::remove_file(self.root.join(CACHE_DIR).join("versions").join(&v.version_id).join(format!("{}.bin", plan.element_id)));
        }
        Ok(report)
    }

    fn resize_report(&self, plan: &Plan, backup: PathBuf) -> ResizeReport {
        ResizeReport {
            old_length: plan.geo.old_len,
            new_length: plan.geo.new_len,
            versions: self.versions.versions.len(),
            maps_moved: plan.definitions.maps.moved,
            maps_removed: plan.definitions.maps.removed.clone(),
            patches_moved: plan.definitions.patches.moved,
            patches_removed: plan.definitions.patches.removed.clone(),
            symbols_moved: plan.definitions.symbols.moved,
            symbols_removed: plan.definitions.symbols.removed.clone(),
            fault_tables_moved: plan.definitions.fault_tables.moved,
            fault_tables_removed: plan.definitions.fault_tables.removed.clone(),
            mirrors_moved: plan.mirrors.moved,
            mirrors_removed: plan.mirrors.removed.clone(),
            notes_moved: plan.comments.moved + plan.bookmarks.moved,
            notes_removed: plan.comments.removed + plan.bookmarks.removed,
            backup,
        }
    }

    /// Shared read-only path for preview and commit. All transformations take
    /// plain project data, and only the adapters here access the file system.
    fn resize_plan(&self, element: usize, r: Resize) -> Result<Plan, Error> {
        self.ensure_none_locked()?;
        let e = self.manifest.elements.get(element).ok_or(Error::UnknownElement(element))?;
        let geo = Geometry::new(e.length, r)?;
        let alone = self.manifest.elements.len() == 1;
        let target = Target { id: &e.element_id, index: element, alone, geo };
        let layouts = target.layouts(&self.versions.versions)?;
        let manifest = target.manifest(self.manifest.clone())?;
        let definitions = target.definitions(&self.pack_data);
        let comments = target.comments(super::read_json(&self.root, COMMENTS, &mut BTreeMap::new())?);
        let bookmarks = target.bookmarks(&self.bookmarks);
        let mut mirrors = definitions::Changes::default();
        let side = self.resize_side_files(&target, &mut mirrors)?;

        Ok(Plan { geo, element_id: e.element_id.clone(), layouts, manifest, definitions, mirrors, comments, bookmarks, side })
    }

    /// Encode changed side files here so preview applies the same bounded
    /// encoding checks as a resize, even before version bytes are rebuilt.
    fn resize_side_files(&self, target: &Target<'_>, mirrored: &mut definitions::Changes) -> Result<Vec<(String, Vec<u8>)>, Error> {
        let mut side = Vec::new();
        let path = self.root.join(checksums::FILE);
        if path.exists() {
            let file = checksums::load(&self.root).map_err(|e| Error::Invalid { path, reason: e.to_string() })?;
            if let Some(file) = target.checksums(file) {
                side.push((checksums::FILE.to_string(), self.encode_json(checksums::FILE, &file)?));
            }
        }
        let invalid = |reason| Error::Invalid { path: self.root.join(mirrors::FILE), reason };
        let (rules, changes) = target.mirrors(mirrors::Rules::read(self).map_err(invalid)?);
        *mirrored = changes;
        if let Some(rules) = rules {
            side.push((mirrors::FILE.to_string(), rules.encode().map_err(invalid)?));
        }
        if let Some(identity) = read_json_value(&self.root, IDENTITY)?.and_then(|file| target.identity(file)) {
            side.push((IDENTITY.to_string(), self.encode_json(IDENTITY, &identity)?));
        }
        if let Some(file) = read_json_value(&self.root, VERSION_IDENTITY)?.and_then(|file| target.version_identities(file)) {
            side.push((VERSION_IDENTITY.to_string(), self.encode_json(VERSION_IDENTITY, &file)?));
        }
        Ok(side)
    }

    /// Rebuild every version of element `i` (checked against its recorded
    /// SHA-256), resize it, and make its new file: the first import, a full
    /// copy where there was one, else a delta against the same base. Each
    /// new delta is applied to its new base in memory and compared before
    /// anything is written.
    fn rewrite_versions(&self, i: usize, geo: &Geometry) -> Result<Rewritten, Error> {
        let element_id = self.manifest.elements[i].element_id.clone();
        let root_id = self.root_version_id().to_string();
        let (original_id, base_id) = (self.versions.original_version_id.clone(), self.versions.working_base_version_id.clone());

        // What each version's file is stored against.
        let mut stored_on: BTreeMap<String, Option<String>> = BTreeMap::new();
        for v in &self.versions.versions {
            if v.version_id == root_id {
                continue;
            }
            let h = read_blob_header(&self.root, &self.root.join(blob_file(&v.version_id, &element_id)))?;
            let base = match h.kind {
                BlobKind::Full => None,
                BlobKind::Delta => Some(h.base_version_id.ok_or_else(|| Error::Invalid {
                    path: self.root.join(blob_file(&v.version_id, &element_id)),
                    reason: "a delta that names no base".into(),
                })?),
            };
            stored_on.insert(v.version_id.clone(), base);
        }
        // Bases before what is stored against them.
        let mut order = vec![root_id.clone()];
        let mut done: std::collections::BTreeSet<String> = [root_id.clone()].into();
        while order.len() < self.versions.versions.len() {
            let before = order.len();
            for (v, base) in &stored_on {
                if !done.contains(v) && base.as_ref().is_none_or(|b| done.contains(b)) {
                    order.push(v.clone());
                    done.insert(v.clone());
                }
            }
            if order.len() == before {
                return Err(Error::Invalid {
                    path: self.root.join(VERSIONS),
                    reason: "the stored versions form a loop or name a base that does not exist".into(),
                });
            }
        }
        // How many files are stored against each version still to be made.
        let mut waiting: HashMap<String, usize> = HashMap::new();
        for base in stored_on.values().flatten() {
            *waiting.entry(base.clone()).or_default() += 1;
        }

        let mut images: HashMap<String, Arc<Vec<u8>>> = HashMap::new();
        let mut out = Rewritten {
            files: Vec::new(),
            hashes: BTreeMap::new(),
            first_sha256: String::new(),
            original: Arc::default(),
            base: Arc::default(),
        };
        for v in &order {
            let new = Arc::new(geo.apply(&self.version_bytes(v, i)?));
            let sha256 = sha256_hex(&new);
            let length = new.len() as u64;
            let base = stored_on.get(v).cloned().flatten();
            if *v == root_id {
                out.first_sha256 = sha256.clone();
                out.files.push((format!("elements/{element_id}.bin"), new.to_vec(), true));
            } else {
                let file = blob_file(v, &element_id);
                let mut header = BlobHeader {
                    schema_version: SCHEMA_VERSION,
                    written_by: self.build.clone(),
                    version_id: v.clone(),
                    element_id: element_id.clone(),
                    kind: BlobKind::Full,
                    base_version_id: None,
                    length,
                    sha256: sha256.clone(),
                    ranges: 0,
                };
                let blob = match &base {
                    None => encode_blob(&header, &new),
                    Some(b) => {
                        let base_bytes = images.get(b).expect("bases are made first and kept while needed");
                        let ranges = delta_ranges(base_bytes, &new);
                        let body = delta_body(base_bytes, &new, &ranges);
                        let mut check = base_bytes.to_vec();
                        apply_delta(&body, ranges.len(), &mut check)
                            .map_err(|reason| Error::Invalid { path: self.root.join(&file), reason })?;
                        if check != *new {
                            return Err(Error::RebuildMismatch {
                                version_id: v.clone(),
                                element_id: element_id.clone(),
                                expected: sha256,
                                found: sha256_hex(&check),
                            });
                        }
                        header.kind = BlobKind::Delta;
                        header.base_version_id = Some(b.clone());
                        header.ranges = ranges.len();
                        encode_blob(&header, &body)
                    }
                };
                out.files.push((file, blob, false));
            }
            out.hashes.insert(v.clone(), sha256);
            if *v == original_id {
                out.original = new.clone();
            }
            if *v == base_id {
                out.base = new.clone();
            }
            if waiting.get(v).is_some_and(|&n| n > 0) {
                images.insert(v.clone(), new);
            }
            if let Some(b) = base {
                let n = waiting.get_mut(&b).expect("counted above");
                *n -= 1;
                if *n == 0 {
                    images.remove(&b);
                }
            }
        }
        Ok(out)
    }

    /// Back up, then write `files` in order. Returns the backup folder.
    fn commit_resize(&mut self, files: &[(String, Vec<u8>, bool)], resize: Value, stop_after: Option<usize>) -> Result<PathBuf, Error> {
        let root = self.root.clone();
        let dir = backup::new_backup_dir_named(&root, &format!("resize-{}", backup::stamp()));
        let mut writes = Writes::new(stop_after);
        let mut record = BackupRecord {
            schema_version: BACKUP_SCHEMA,
            written_by: self.build.clone(),
            kind: BackupKind::Resize,
            from: SCHEMA_VERSION,
            to: SCHEMA_VERSION,
            started_at: super::fsio::now_utc(),
            state: BackupState::Applying,
            steps: vec![format!("Changed the size of an element from {} to {} bytes", resize["oldLength"], resize["newLength"])],
            files: Vec::new(),
            resize: Some(resize),
        };
        // Back up each file that changes; none is held in memory for long.
        let mut changed = Vec::new();
        for (name, new, read_only) in files {
            let path = root.join(name);
            let old = backup::read_if_exists(&path).map_err(|source| Error::Io { path: path.clone(), source })?;
            if old.as_deref() == Some(&new[..]) {
                continue;
            }
            if let Some(old) = &old {
                writes.write(&dir.join("files").join(name), old)?;
            }
            record.files.push(BackupFile {
                file: name.clone(),
                change: if old.is_some() { ChangeKind::Changed } else { ChangeKind::Created },
                sha256: old.as_ref().map(|b| sha256_hex(b)),
                notes: Vec::new(),
                read_only: *read_only,
                new_sha256: Some(sha256_hex(new)),
            });
            changed.push((path, new, *read_only));
        }
        backup::write_record(&dir, &record, &mut writes)?;

        let applied: Result<(), Error> = (|| {
            for (path, new, read_only) in &changed {
                writes.write_file(path, new, *read_only)?;
            }
            record.state = BackupState::Done;
            backup::write_record(&dir, &record, &mut writes)
        })();
        match applied {
            Ok(()) => Ok(dir),
            // A test stop stands for the process dying: leave it for the next open.
            Err(Error::Migration(m)) if m == backup::TEST_STOP => Err(Error::Migration(m)),
            Err(e) => match backup::put_back(&root, &dir, &mut Writes::new(None), BackupState::RolledBack) {
                Ok(()) => Err(e),
                Err(again) => {
                    // Half resized: write nothing more from this instance.
                    self.journal = None;
                    self.lock = None;
                    Err(Error::Migration(format!(
                        "The resize failed ({e}) and the files changed so far could not be put back ({again}). Open the project again: opening puts them back from {}.",
                        dir.display()
                    )))
                }
            },
        }
    }

    /// Put the files a resize changed back from its backup folder (as
    /// [`ResizeReport::backup`] names it, or relative to the project
    /// folder), then reload the project. Refused unless every file the
    /// resize wrote is still exactly as it wrote it: anything saved since
    /// (a version, a map, a note) would otherwise be lost. Refused too with
    /// unsaved edits or on a read-only project. An interrupted restore is
    /// finished by the next open that can write.
    pub fn restore_resize_backup(&mut self, backup: &Path) -> Result<(), Error> {
        self.ensure_writable()?;
        self.require_single_draft()?;
        self.finish_cache_writer();
        self.flush()?;
        if self.has_unsaved_edits() || self.has_working_changes() {
            return Err(Error::UnsavedEdits);
        }
        self.ensure_none_locked()?;
        let root = self.root.clone();
        let dir = if backup.is_absolute() { backup.to_path_buf() } else { root.join(backup) };
        let canon = |p: &Path| fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf());
        if canon(&dir).parent() != Some(&canon(&root.join(BACKUPS))) {
            return Err(Error::VersionRefused(format!("{} is not a backup folder of this project", dir.display())));
        }
        let record_path = dir.join(BACKUP_RECORD);
        let bytes = super::fsio::read_bounded(&record_path, crate::limits::MAX_PROJECT_JSON_BYTES)
            .map_err(|source| Error::Io { path: record_path.clone(), source })?;
        let mut record = backup::parse_record(&record_path, &bytes)?;
        let shown = backup::relative(&root, &dir);
        if record.state != BackupState::Done {
            return Err(Error::VersionRefused(format!("{shown} was already put back")));
        }
        for f in &record.files {
            // Names from the record are untrusted: plain, inside the project.
            backup::check_name(&f.file).map_err(|reason| Error::Invalid { path: record_path.clone(), reason })?;
            let path = root.join(&f.file);
            if !super::fsio::is_inside(&root, &path) {
                return Err(Error::Invalid {
                    path: record_path.clone(),
                    reason: format!("\"{}\" leads out of the project folder", f.file),
                });
            }
            let now = backup::read_if_exists(&path).map_err(|source| Error::Io { path: path.clone(), source })?;
            if now.as_ref().map(|b| sha256_hex(b)) != f.new_sha256 {
                return Err(Error::VersionRefused(format!(
                    "{} has changed since the resize, so putting the backup back would lose that change. Nothing was changed. To go back anyway, close the project and copy the files from {shown}/files over the project's by hand",
                    f.file
                )));
            }
            if let Some(sha) = &f.sha256 {
                let copy = dir.join("files").join(&f.file);
                let bytes = super::fsio::read_bounded(&copy, crate::limits::MAX_DEFINITION_BYTES)
                    .map_err(|source| Error::Io { path: copy.clone(), source })?;
                if sha256_hex(&bytes) != *sha {
                    return Err(Error::VersionRefused(format!("the backup's copy of {} is damaged. Nothing was changed", f.file)));
                }
            }
        }
        let mut writes = Writes::new(None);
        record.state = BackupState::Restoring;
        backup::write_record(&dir, &record, &mut writes)?;
        // From here the project is being changed: this instance writes
        // nothing more until it is reloaded. The lock is kept until the
        // files are back, so no other LlandowEditor starts on them half-way.
        self.journal = None;
        let restored = backup::put_back(&root, &dir, &mut writes, BackupState::Restored);
        if restored.is_ok() {
            let _ = fs::remove_dir_all(root.join(CACHE_DIR).join("versions"));
        }
        self.lock = None;
        restored?;
        *self = Project::open_current(&root, true)?;
        Ok(())
    }
}

fn read_json_value(root: &Path, name: &str) -> Result<Option<Value>, Error> {
    let path = root.join(name);
    match backup::read_if_exists(&path).map_err(|source| Error::Io { path: path.clone(), source })? {
        None => Ok(None),
        Some(bytes) => {
            serde_json::from_slice(&bytes).map(Some).map_err(|e| Error::Invalid { path, reason: format!("not valid JSON: {e}") })
        }
    }
}

/// Called by open before anything else: finish what an interrupted resize,
/// or an interrupted restore from a resize backup, left. An interrupted
/// resize is undone; an interrupted restore is completed. Either way every
/// file the backup lists is put back. Returns the backup folder used,
/// relative to the project folder.
pub(super) fn recover_on_open(root: &Path, writer: bool) -> Result<Option<String>, Error> {
    let unfinished = backup::unfinished_backups(root)?;
    if unfinished.is_empty() {
        return Ok(None);
    }
    let refuse = |why: String| {
        Err(Error::Migration(format!(
            "A resize of this project, or putting one back, was interrupted and must be finished from its backup before the project can open, but {why}. Nothing was changed."
        )))
    };
    if !writer {
        return refuse("it is being opened read-only".into());
    }
    let _ = fs::create_dir_all(root.join(CACHE_DIR));
    let _lock = match take_lock(root) {
        Ok(Ok(file)) => file,
        Ok(Err(Some(holder))) => return refuse(format!("it is open in another LlandowEditor ({holder})")),
        Ok(Err(None)) => return refuse("it is open in another LlandowEditor".into()),
        Err(e) => return refuse(format!("the project folder cannot be locked for writing ({e})")),
    };
    let mut writes = Writes::new(None);
    let mut last = None;
    for dir in &unfinished {
        let path = dir.join(BACKUP_RECORD);
        let bytes = super::fsio::read_bounded(&path, crate::limits::MAX_PROJECT_JSON_BYTES)
            .map_err(|source| Error::Io { path: path.clone(), source })?;
        let state = match backup::parse_record(&path, &bytes)?.state {
            BackupState::Restoring => BackupState::Restored,
            _ => BackupState::RolledBack,
        };
        backup::put_back(root, dir, &mut writes, state)?;
        last = Some(backup::relative(root, dir));
    }
    // Cached rebuilt bytes are checked before use, but may be of the resized bytes.
    let _ = fs::remove_dir_all(root.join(CACHE_DIR).join("versions"));
    Ok(last)
}
