//! Explicit replacement of one saved image. Saving a child remains the
//! default. As with grouped pack edits, withdrawing the index starts the
//! recoverable interval and publishing the new index ends it. An older
//! editor cannot open a half-written version, even with a warm image cache.

use super::*;
use crate::limits;
use crate::project::fsio::{self, Fingerprint, StagedWrite};
use crate::project::{
    Manifest, OLDEST_VERSIONS_READ, VERSION_IDENTITY, VERSIONS_SCHEMA_VERSION, VersionsFile, journal, read_json_at, schema,
};
use std::collections::BTreeSet;

const OLD: &str = "versions/.versions.json.tmp-before-overwrite";
const PLAN: &str = "versions/.versions.json.tmp-overwrite-plan";

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Plan {
    project: String,
    version: String,
    index: String,
    published: String,
    changes: Vec<Change>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Change {
    name: String,
    before: String,
    after: String,
}

fn invalid(root: &Path, reason: impl Into<String>) -> Error {
    Error::Invalid { path: root.join(VERSIONS), reason: reason.into() }
}

fn previous(path: &Path) -> PathBuf {
    path.with_file_name(format!(".{}.tmp-overwrite", path.file_name().expect("validated project file").to_string_lossy()))
}

fn absent(path: &Path) -> Result<bool, Error> {
    match fs::symlink_metadata(path) {
        Ok(_) => Ok(false),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(true),
        Err(e) => Err(io_at(path)(e)),
    }
}

// Using a streaming hash keeps recovery bounded even for a large journal.
fn digest(root: &Path, path: &Path) -> Result<String, Error> {
    use sha2::{Digest, Sha256};
    let m = fs::symlink_metadata(path).map_err(io_at(path))?;
    if !m.is_file() || m.len() > max_blob_bytes(limits::MAX_ELEMENT_BYTES as u64) || !fsio::is_inside(root, path) {
        return Err(Error::ExternalChange(path.to_owned()));
    }
    let mut f = File::open(path).map_err(io_at(path))?.take(m.len() + 1);
    let mut hash = Sha256::new();
    if std::io::copy(&mut f, &mut hash).map_err(io_at(path))? != m.len() {
        return Err(Error::ExternalChange(path.to_owned()));
    }
    Ok(fsio::hex(&hash.finalize()))
}

fn verify(root: &Path, path: &Path, expected: &str) -> Result<(), Error> {
    if digest(root, path)? != expected {
        return Err(Error::ExternalChange(path.to_owned()));
    }
    Ok(())
}

fn rename(from: &Path, to: &Path) -> Result<(), Error> {
    fs::rename(from, to).map_err(io_at(to))?;
    let dir = to.parent().expect("project file");
    fsio::sync_dir(dir).map_err(io_at(dir))
}

// OLD is the recovery marker. Keep its plan until the marker removal
// is durable, before any later edit can legitimately change the index.
fn finish_commit(root: &Path) -> Result<(), Error> {
    let old = root.join(OLD);
    fs::remove_file(&old).map_err(io_at(&old))?;
    let dir = root.join("versions");
    fsio::sync_dir(&dir).map_err(io_at(&dir))?;
    let _ = fs::remove_file(root.join(PLAN));
    Ok(())
}

impl Plan {
    fn rollback(&self, root: &Path, manifest: &Manifest) -> Result<(), Error> {
        let index = root.join(VERSIONS);
        if !absent(&index)? {
            return Err(Error::ExternalChange(index));
        }
        // The plan is on disk and therefore untrusted. Derive permitted
        // paths only from the checked original index and the manifest.
        verify(root, &root.join(OLD), &self.index)?;
        let old: VersionsFile = read_json_at(root, OLD, &mut BTreeMap::new(), OLDEST_VERSIONS_READ..=VERSIONS_SCHEMA_VERSION)?;
        old.validate(manifest).map_err(|e| invalid(root, e))?;
        let id = &self.version;
        if self.project != manifest.project_id || old.version(id).is_none() {
            return Err(invalid(root, "invalid version overwrite target"));
        }
        let journal = if old.working_drafts.is_empty() && id == &old.working_base_version_id {
            "journal"
        } else {
            &old.working_drafts.iter().find(|d| &d.version_id == id).ok_or_else(|| invalid(root, "missing working draft"))?.journal
        };
        // Discard-and-switch can leave any base, including the first import.
        // Its only permitted replacement is the checked draft's own journal.
        let journal = format!("working/{journal}");
        let journal_only = matches!(self.changes.as_slice(), [change] if change.name == journal);
        let mut allowed = BTreeSet::from([journal]);
        if !journal_only {
            if id == &old.original_version_id
                || old.version(id).is_none_or(|v| v.parent_id.is_none())
                || !plain_folder(&root.join("versions").join(id))
            {
                return Err(invalid(root, "invalid version overwrite target"));
            }
            allowed.extend(manifest.elements.iter().map(|e| blob_file(id, &e.element_id)));
            allowed.insert(VERSION_IDENTITY.into());
        }
        if self.changes.iter().any(|c| !allowed.remove(&c.name)) {
            return Err(invalid(root, "invalid version overwrite file list"));
        }
        // Every step can itself be interrupted. Only restore files whose
        // old and replacement contents match this transaction.
        for change in self.changes.iter().rev() {
            let path = root.join(&change.name);
            let saved = previous(&path);
            if absent(&saved)? {
                verify(root, &path, &change.before)?;
                continue;
            }
            verify(root, &saved, &change.before)?;
            if !absent(&path)? {
                verify(root, &path, &change.after)?;
            }
            rename(&saved, &path)?;
        }
        rename(&root.join(OLD), &index)
    }

    fn withdraw(&self, root: &Path) -> Result<(), Error> {
        for change in &self.changes {
            let path = root.join(&change.name);
            verify(root, &path, &change.before)?;
            if !absent(&previous(&path))? {
                return Err(Error::ExternalChange(previous(&path)));
            }
        }
        let plan = root.join(PLAN);
        atomic_write(&plan, &crate::project::json_bytes(PLAN, self).map_err(io_at(&plan))?).map_err(io_at(&plan))?;
        let index = root.join(VERSIONS);
        verify(root, &index, &self.index)?;
        rename(&index, &root.join(OLD))
    }
}

pub(in crate::project) fn recover_if_needed(root: &Path, manifest: &Manifest, lock: Option<&File>) -> Result<(), Error> {
    if absent(&root.join(OLD))? {
        return Ok(());
    }
    let path = root.join(PLAN);
    let bytes = fsio::read_confined(root, &path, limits::MAX_PROJECT_JSON_BYTES).map_err(io_at(&path))?;
    let plan: Plan = serde_json::from_slice(&bytes).map_err(|e| invalid(root, e.to_string()))?;
    let index = root.join(VERSIONS);
    if !absent(&index)? {
        // Only the committed replacement allows ordinary temporary-file
        // cleanup. Preserve the old files if an outside index appeared.
        verify(root, &index, &plan.published)?;
        if lock.is_some() {
            finish_commit(root)?;
        }
        return Ok(());
    }
    if lock.is_none() {
        return Err(invalid(root, "an interrupted version overwrite requires a writer to recover it"));
    }
    plan.rollback(root, manifest)
}

impl Project {
    /// No disk access. The actual command rechecks permissions, file hashes
    /// and the journal before starting a replacement.
    pub fn overwrite_unavailable(&self) -> Option<String> {
        self.replace_unavailable().or_else(|| self.edit_lock().map(str::to_owned))
    }

    /// The same without the rule for a version built from parts: a rebuild
    /// replaces exactly such a version.
    pub(super) fn replace_unavailable(&self) -> Option<String> {
        let id = &self.versions.working_base_version_id;
        if !self.is_writable() {
            return Some("This project is read-only.".into());
        }
        if let Some(why) = self.version_protection(id) {
            return Some(why.overwrite_refusal());
        }
        if self.report.newer_files.iter().any(|f| f.name == VERSION_IDENTITY) {
            return Some("A newer editor is needed to update this version’s identification.".into());
        }
        if self.parked.iter().any(|(v, d)| d.journal.is_none() && self.version(v).and_then(|v| v.parent_id.as_ref()) == Some(id)) {
            return Some("Reopen the project to finish recovering its child version first.".into());
        }
        None
    }

    /// Replace only the active saved version. Keep its ID, metadata, links,
    /// layout and history, along with every other version's exact bytes.
    pub fn overwrite_working_version(&mut self) -> Result<(), Error> {
        self.ensure_writable()?;
        if let Some(reason) = self.overwrite_unavailable() {
            return Err(Error::VersionRefused(reason));
        }
        self.replace_working_version(|_| {})
    }

    /// Replace the active saved version with the working bytes. `amend` edits
    /// its record in the same index publication as the new hashes.
    pub(super) fn replace_working_version(&mut self, amend: impl FnOnce(&mut Version)) -> Result<(), Error> {
        self.flush()?;
        if !self.has_working_changes() {
            return if self.has_unsaved_edits() { self.discard_unsaved_edits() } else { Ok(()) };
        }
        self.finish_cache_writer();
        let root = self.root.clone();
        let id = &self.versions.working_base_version_id;
        if !plain_folder(&root.join("versions").join(id)) || !absent(&root.join(OLD))? {
            return Err(invalid(&root, "the version folder is unsafe or an earlier overwrite needs recovery"));
        }
        let mut file = self.versions.clone();
        let mut changes = Vec::new();
        let mut staged = Vec::new();
        let mut stage = |name: String, before: String, bytes: Vec<u8>| -> Result<(), Error> {
            let path = root.join(&name);
            staged.push(StagedWrite::prepare(&path, &bytes).map_err(io_at(&path))?);
            changes.push(Change { name, before, after: sha256_hex(&bytes) });
            Ok(())
        };
        let target = file.versions.iter_mut().find(|v| &v.version_id == id).expect("working base");
        for (i, element) in self.elements.iter().enumerate() {
            if element.working == *element.base {
                continue;
            }
            let eid = &self.manifest.elements[i].element_id;
            let name = blob_file(id, eid);
            let path = root.join(&name);
            let before = digest(&root, &path)?;
            // Check the saved base even if an in-memory or disk cache exists.
            self.rebuild_version(id, i)?;
            let blob = self.checkpoint(id, eid, &element.working)?;
            target.elements.get_mut(eid).expect("validated version").sha256 = sha256_hex(&element.working);
            stage(name, before, blob)?;
        }
        amend(target);
        if self.elements[0].working != *self.elements[0].base {
            self.stage_identity_update(id, &mut stage)?;
        }
        let id = id.clone();
        self.publish_replacement(file, changes, staged)?;
        self.cache.lock().unwrap_or_else(|p| p.into_inner()).retain(|(v, _, _)| v != &id);
        let cache = root.join(CACHE_DIR).join("versions");
        let clear_disk = plain_folder(&root.join(CACHE_DIR)) && plain_folder(&cache) && plain_folder(&cache.join(&id));
        for (i, e) in self.elements.iter_mut().enumerate() {
            if e.working != *e.base {
                e.base = Arc::new(e.working.clone());
                if clear_disk {
                    let _ = fs::remove_file(root.join(cache_file(&id, &self.manifest.elements[i].element_id)));
                }
            }
        }
        Ok(())
    }

    /// After the user chooses Discard, keep the old working bytes and journal
    /// until both the new journal and the new base have been published.
    pub fn discard_and_switch_working_copy(&mut self, version_id: &str) -> Result<(), Error> {
        if !self.has_working_changes() {
            return self.switch_working_copy(version_id);
        }
        self.ensure_writable()?;
        if self.version(version_id).is_none() {
            return Err(Error::UnknownVersion(version_id.to_string()));
        }
        if version_id == self.versions.working_base_version_id {
            return self.discard_unsaved_edits();
        }
        if self.other_draft(version_id) {
            return Err(Error::VersionRefused("this version has its own working copy. Open that draft instead".into()));
        }
        let images = self.images_of(version_id)?;
        self.flush()?;
        let mut file = self.versions.clone();
        file.retarget_draft(version_id);
        file.validate(&self.manifest).map_err(|reason| invalid(&self.root, reason))?;
        self.publish_replacement(file, Vec::new(), Vec::new())?;
        for (element, image) in self.elements.iter_mut().zip(images) {
            element.working = image.to_vec();
            element.base = image;
        }
        Ok(())
    }

    /// Overwrite and Discard share the same interrupted-publication recovery.
    /// An empty list of staged blobs changes only the active draft's base.
    fn publish_replacement(&mut self, file: VersionsFile, mut changes: Vec<Change>, staged: Vec<StagedWrite>) -> Result<(), Error> {
        let root = self.root.clone();
        let id = &self.versions.working_base_version_id;
        if !absent(&root.join(OLD))? {
            return Err(invalid(&root, "an earlier version change needs recovery"));
        }
        let journal_path = self.journal_path();
        let journal = NewJournal::prepare(&journal_path, &file.working_base_version_id).map_err(io_at(&journal_path))?;
        let before = digest(&root, &journal_path)?;
        let (contents, state) = journal::read_for_replay(&journal_path).map_err(io_at(&journal_path))?;
        let expected = self.elements.iter().map(|e| sha256_hex(&e.working));
        if state.interrupted()
            || contents.tail != journal::Tail::Clean
            || &contents.header.base_version_id != id
            || self.journal.as_ref().and_then(Writer::settled_len) != Some(contents.good_len)
            || contents.records.last().map(|r| r.seq) != Some(self.submitted())
            || !self.replayed_hashes(id, &contents.records).is_some_and(|hashes| hashes.into_iter().eq(expected))
        {
            return Err(Error::ExternalChange(journal_path));
        }
        let name = format!("working/{}", journal_path.file_name().expect("journal").to_string_lossy());
        changes.push(Change { name, before, after: journal.header_hash() });
        let index = self.encode_json(VERSIONS, &file)?;
        let plan = Plan {
            project: self.manifest.project_id.clone(),
            version: id.clone(),
            index: self.versions_fingerprint().expect("loaded index").to_owned(),
            published: sha256_hex(&index),
            changes,
        };
        let summary = self.encode_summary(Self::derive_summary(&self.manifest, &file, now_utc()))?;
        let new_index = StagedWrite::prepare(&root.join(VERSIONS), &index).map_err(io_at(&root.join(VERSIONS)))?;
        if !staged.is_empty() {
            self.detach_deltas(id)?;
        }
        self.ensure_writable()?;
        journal.check_pending().map_err(io_at(&journal_path))?;
        let next = self.submitted() + 1;
        let publish = || {
            plan.withdraw(&root)?;
            #[cfg(test)]
            tests::interrupt("withdrawn")?;
            for (change, new) in plan.changes.iter().zip(staged) {
                let path = root.join(&change.name);
                rename(&path, &previous(&path))?;
                new.publish().map_err(io_at(&path))?;
                verify(&root, &path, &change.after)?;
                #[cfg(test)]
                tests::interrupt(if change.name == VERSION_IDENTITY { "identity" } else { "blob" })?;
            }
            rename(&journal_path, &previous(&journal_path))?;
            #[cfg(test)]
            tests::interrupt("moved")?;
            let fresh = journal.publish(next).map_err(io_at(&journal_path))?;
            #[cfg(test)]
            tests::interrupt("journal")?;
            let path = root.join(VERSIONS);
            if !absent(&path)? {
                return Err(Error::ExternalChange(path));
            }
            // A directory sync or network rename can fail after the index
            // has in fact been installed. Check its content before rollback.
            if let Err(e) = new_index.publish()
                && verify(&root, &path, &plan.published).is_err()
            {
                return Err(io_at(&path)(e));
            }
            #[cfg(test)]
            tests::interrupt("published")?;
            Ok(fresh)
        };
        let fresh = match publish() {
            Ok(fresh) => fresh,
            Err(e) => {
                if !absent(&root.join(OLD)).unwrap_or(false)
                    && let Err(rollback) = plan.rollback(&root, &self.manifest)
                {
                    self.report.read_only = Some(ReadOnlyReason::VersionRecovery);
                    return Err(invalid(
                        &root,
                        format!("{e}. Could not restore the previous version ({rollback}). Reopen the project to recover."),
                    ));
                }
                return Err(e);
            }
        };
        self.journal = Some(Writer::start(fresh));
        self.report.recovered_edits = 0;
        self.report.dropped_torn_edit = false;
        self.report.journal_note = None;
        self.versions = file;
        self.known.insert(VERSIONS.into(), Some(Fingerprint::of(&index)));
        if self.check_unchanged(SUMMARY).is_ok() {
            let _ = self.write_summary(summary);
        }
        for change in &plan.changes {
            let _ = fs::remove_file(previous(&root.join(&change.name)));
        }
        if finish_commit(&root).is_err() {
            // The new version is already durable. Keep it visible, but
            // prevent further index changes until cleanup can complete.
            self.report.read_only = Some(ReadOnlyReason::VersionRecovery);
        }
        Ok(())
    }

    fn checkpoint(&self, version: &str, element: &str, bytes: &[u8]) -> Result<Vec<u8>, Error> {
        let header = BlobHeader {
            schema_version: SCHEMA_VERSION,
            written_by: self.build.clone(),
            version_id: version.into(),
            element_id: element.into(),
            kind: BlobKind::Full,
            base_version_id: None,
            length: bytes.len() as u64,
            sha256: sha256_hex(bytes),
            ranges: 0,
        };
        let blob = encode_blob(&header, bytes);
        parse_blob(&self.root.join(blob_file(version, element)), &blob)?;
        Ok(blob)
    }

    /// History parents and actual delta bases may differ. Convert only
    /// direct dependents of the changed bytes. Each checkpoint is valid on
    /// both sides of the transaction and can stand even if the save fails.
    fn detach_deltas(&self, id: &str) -> Result<(), Error> {
        for (i, e) in self.elements.iter().enumerate() {
            if e.working == *e.base {
                continue;
            }
            for version in &self.versions.versions {
                if version.parent_id.is_none() || version.version_id == id {
                    continue;
                }
                let eid = &self.manifest.elements[i].element_id;
                let path = self.root.join(blob_file(&version.version_id, eid));
                let header = read_blob_header(&self.root, &path)?;
                if header.kind != BlobKind::Delta || header.base_version_id.as_deref() != Some(id) {
                    continue;
                }
                if !plain_folder(path.parent().expect("version directory")) {
                    return Err(Error::ExternalChange(path));
                }
                let old = digest(&self.root, &path)?;
                let bytes = self.rebuild_version(&version.version_id, i)?;
                let blob = self.checkpoint(&version.version_id, eid, &bytes)?;
                verify(&self.root, &path, &old)?;
                atomic_write(&path, &blob).map_err(io_at(&path))?;
            }
        }
        Ok(())
    }

    /// Per-version identification describes an exact input image. Preserve
    /// sibling answers and project-level evidence for the immutable import.
    fn stage_identity_update(&self, id: &str, stage: &mut impl FnMut(String, String, Vec<u8>) -> Result<(), Error>) -> Result<(), Error> {
        let path = self.root.join(VERSION_IDENTITY);
        if absent(&path)? {
            return Ok(());
        }
        let bytes = fsio::read_confined(&self.root, &path, limits::MAX_PROJECT_JSON_BYTES).map_err(io_at(&path))?;
        let mut value: serde_json::Value =
            serde_json::from_slice(&bytes).map_err(|e| Error::Invalid { path: path.clone(), reason: e.to_string() })?;
        schema::check(&path, &value)?;
        let versions =
            value["versions"].as_object_mut().ok_or_else(|| Error::Invalid { path, reason: "expected a versions object".into() })?;
        if versions.remove(id).is_some() {
            stage(VERSION_IDENTITY.into(), sha256_hex(&bytes), self.encode_json(VERSION_IDENTITY, &value)?)?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests;
