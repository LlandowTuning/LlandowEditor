//! One writer, many working copies. While a viewport runs it sees the same
//! Project API as before. Only the mutable image, its journal and its replay
//! status move on a switch. The version tree, lock and packs never move out.

use super::*;
use std::collections::BTreeSet;
use std::mem;

#[derive(Default)]
pub(super) struct Parked {
    elements: Vec<ElementBytes>,
    pub(super) journal: Option<Writer>,
    recovered: usize,
    torn: bool,
    note: Option<String>,
}

impl VersionsFile {
    pub(super) fn validate_drafts(&self, versions: &BTreeSet<&str>) -> Result<(), String> {
        // One working copy, with its edits in `working/journal`.
        if self.working_drafts.is_empty() {
            return Ok(());
        }
        if self.schema_version != VERSIONS_SCHEMA_VERSION {
            return Err("multiple working copies require versions schema 2".into());
        }
        let mut bases = BTreeSet::new();
        let mut journals = BTreeSet::new();
        for draft in &self.working_drafts {
            if !versions.contains(draft.version_id.as_str()) || !bases.insert(draft.version_id.as_str()) {
                return Err("a working draft names a missing or repeated base version".into());
            }
            // Stable names, unique even on case-insensitive volumes. No
            // extensions: each journal reserves its own .pending companion.
            let valid = draft.journal == "journal"
                || draft
                    .journal
                    .strip_prefix("journal-")
                    .is_some_and(|s| s.len() == 32 && s.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')));
            if !valid || !journals.insert(draft.journal.as_str()) {
                return Err("invalid or repeated draft journal name".into());
            }
        }
        if !bases.contains(self.working_base_version_id.as_str()) {
            return Err("the working base has no draft journal".into());
        }
        Ok(())
    }

    fn draft(&self, id: &str) -> Option<&WorkingDraft> {
        self.working_drafts.iter().find(|d| d.version_id == id)
    }

    /// The index publication that adds a child must move only that draft's
    /// base. The journal keeps its name so replay can finish an interrupted save.
    pub(super) fn retarget_draft(&mut self, next: &str) {
        if let Some(d) = self.working_drafts.iter_mut().find(|d| d.version_id == self.working_base_version_id) {
            d.version_id = next.into();
        }
        self.working_base_version_id = next.into();
    }
}

impl Project {
    pub(super) fn journal_path(&self) -> PathBuf {
        let name = self.versions.draft(&self.versions.working_base_version_id).map_or("journal", |d| d.journal.as_str());
        self.root.join("working").join(name)
    }

    /// Whether another editor or an unopened recovery already owns this
    /// version. Use `activate_draft` to resume it instead of replacing it.
    pub fn other_draft(&self, id: &str) -> bool {
        self.parked.contains_key(id) || (id != self.versions.working_base_version_id && self.versions.draft(id).is_some())
    }

    pub(super) fn require_single_draft(&self) -> Result<(), Error> {
        if !self.parked.is_empty() || self.versions.working_drafts.len() > 1 {
            return Err(Error::VersionRefused("close other versions and save or discard their drafts before resizing this project".into()));
        }
        Ok(())
    }

    pub(super) fn refresh_draft_originals(&mut self) {
        for draft in self.parked.values_mut() {
            for (other, active) in draft.elements.iter_mut().zip(&self.elements) {
                other.original = active.original.clone();
            }
        }
    }

    /// Loaded and recoverable working copies. The currently selected one is first.
    pub fn draft_versions(&self) -> Vec<String> {
        let active = &self.versions.working_base_version_id;
        let mut out = vec![active.clone()];
        out.extend(self.parked.keys().cloned());
        out.extend(
            self.versions
                .working_drafts
                .iter()
                .filter(|d| &d.version_id != active && !self.parked.contains_key(&d.version_id))
                .map(|d| d.version_id.clone()),
        );
        out
    }

    /// Saved bytes under a particular editor, including a parked draft.
    /// Looking at another editor must not switch the project's active writer.
    pub fn draft_base(&self, version_id: &str, element: usize) -> Option<&[u8]> {
        if self.versions.working_base_version_id == version_id {
            self.working_base(element)
        } else {
            Some(self.parked.get(version_id)?.elements.get(element)?.base.as_slice())
        }
    }

    /// An unopened recovery journal is advertised until replay can establish
    /// whether its final edit changed any bytes (for instance, after undo).
    pub fn has_draft_changes(&self, version_id: &str) -> bool {
        if self.versions.working_base_version_id == version_id {
            return self.has_unsaved_edits() && self.has_working_changes();
        }
        if let Some(d) = self.parked.get(version_id) {
            return (d.recovered != 0 || d.journal.as_ref().is_some_and(|j| !j.is_empty()))
                && d.elements.iter().any(|e| e.working != *e.base);
        }
        self.versions.draft(version_id).is_some()
    }

    fn exchange_draft(&mut self, mut id: String, mut next: Parked) -> (String, Parked) {
        mem::swap(&mut self.versions.working_base_version_id, &mut id);
        mem::swap(&mut self.elements, &mut next.elements);
        mem::swap(&mut self.journal, &mut next.journal);
        mem::swap(&mut self.report.recovered_edits, &mut next.recovered);
        mem::swap(&mut self.report.dropped_torn_edit, &mut next.torn);
        mem::swap(&mut self.report.journal_note, &mut next.note);
        (id, next)
    }

    /// Select a version's independent working copy. Frame-to-frame switches
    /// exchange already loaded buffers with no I/O. Selecting a saved version
    /// for the first time never flushes, discards or renames a sibling draft.
    pub fn activate_draft(&mut self, version_id: &str) -> Result<(), Error> {
        if version_id == self.versions.working_base_version_id {
            return Ok(());
        }
        if let Some((id, next)) = self.parked.remove_entry(version_id) {
            let (old, previous) = self.exchange_draft(id, next);
            self.parked.insert(old, previous);
            return Ok(());
        }
        let elements = self
            .images_of(version_id)?
            .into_iter()
            .zip(&self.elements)
            .map(|(base, current)| ElementBytes { original: current.original.clone(), working: base.to_vec(), base })
            .collect();
        let mut draft = Parked { elements, ..Parked::default() };
        let resume = self.versions.draft(version_id).is_some();
        let writer = self.lock.is_some() && self.report.read_only.is_none();
        if writer && resume {
            self.check_unchanged(VERSIONS)?;
        }
        if writer && !resume {
            draft.journal = Some(self.create_draft_writer(version_id)?);
        }
        let (old, previous) = self.exchange_draft(version_id.to_owned(), draft);
        if resume && let Err(e) = self.replay(writer) {
            self.exchange_draft(old, previous);
            return Err(e);
        }
        self.parked.insert(old, previous);
        Ok(())
    }

    fn write_draft_index(&mut self, file: VersionsFile) -> Result<(), Error> {
        file.validate(&self.manifest).map_err(|reason| Error::Invalid { path: self.root.join(VERSIONS), reason })?;
        // Never upgrade a single-journal project over a missing primary,
        // or retire the last good journal after a sibling disappeared.
        for d in &file.working_drafts {
            let path = self.root.join("working").join(&d.journal);
            let meta = fs::symlink_metadata(&path).map_err(io_at(&path))?;
            if !meta.is_file() || meta.len() == 0 || meta.len() > limits::MAX_JOURNAL_BYTES {
                return Err(Error::ExternalChange(path));
            }
        }
        let bytes = self.encode_json(VERSIONS, &file)?;
        self.check_unchanged(VERSIONS)?;
        self.write_encoded(VERSIONS, &bytes)?;
        self.versions = file;
        Ok(())
    }

    /// Publish a fresh durable header first. Only the atomic versions index
    /// admits edits to that file.
    fn create_draft_writer(&mut self, id: &str) -> Result<Writer, Error> {
        self.ensure_writable()?;
        let mut file = self.versions.clone();
        if file.working_drafts.is_empty() {
            file.working_drafts.push(WorkingDraft {
                version_id: file.working_base_version_id.clone(),
                journal: "journal".into(),
                extra: Default::default(),
            });
        }
        let journal = format!("journal-{}", new_id());
        let path = self.root.join("working").join(&journal);
        file.working_drafts.push(WorkingDraft { version_id: id.into(), journal, extra: Default::default() });
        let fresh = Journal::create(&path, id).map_err(io_at(&path))?;
        if let Err(error) = self.write_draft_index(file) {
            drop(fresh);
            // A rename on a share may have succeeded despite an I/O error.
            if self.check_unchanged(VERSIONS).is_ok() {
                let _ = fs::remove_file(&path);
            }
            return Err(error);
        }
        Ok(Writer::start(fresh))
    }

    /// Release an inactive editor's clean draft. Unsaved work stays
    /// recoverable. If the index cannot be updated, preserve the journal.
    pub fn release_draft(&mut self, id: &str) {
        let Some(d) = self.parked.get(id) else { return };
        if self.has_draft_changes(id) {
            return;
        }
        if let Some(j) = &d.journal {
            if j.wait().is_err() || self.ensure_writable().is_err() {
                return;
            }
            let path = j.path().to_owned();
            // File length alone cannot detect a replaced journal. Even a
            // draft with a net-zero undo history must replay to its base.
            let Ok((contents, state)) = journal::read_for_replay(&path) else { return };
            if state.interrupted()
                || contents.tail != Tail::Clean
                || Some(contents.good_len) != j.settled_len()
                || contents.header.base_version_id != id
                || !self.journal_already_saved(&contents, id)
            {
                return;
            }
            let mut file = self.versions.clone();
            file.working_drafts.retain(|d| d.version_id != id);
            if self.write_draft_index(file).is_ok() {
                self.parked.remove(id);
                let _ = fs::remove_file(path);
            }
        } else if self.lock.is_none() {
            self.parked.remove(id);
        }
    }

    pub(super) fn journal_already_saved(&self, contents: &journal::Contents, base: &str) -> bool {
        if matches!(contents.tail, Tail::Damaged { .. }) {
            return false;
        }
        if contents.records.is_empty() {
            return true;
        }
        let Some(version) = self.version(base) else { return false };
        let expected = self.manifest.elements.iter().map(|e| &version.elements[&e.element_id].sha256);
        self.replayed_hashes(&contents.header.base_version_id, &contents.records).is_some_and(|hashes| hashes.iter().eq(expected))
    }

    /// Check every header before making recovery writes. Loading the images
    /// and replaying real edits remain lazy. Settle interrupted saves now,
    /// before an old parent needed to verify them can be deleted.
    pub(super) fn inspect_inactive_drafts(&self) -> Result<BTreeSet<String>, Error> {
        let mut clean = BTreeSet::new();
        for d in &self.versions.working_drafts {
            if d.version_id == self.versions.working_base_version_id {
                continue;
            }
            let path = self.root.join("working").join(&d.journal);
            let (header, header_only) = journal::inspect_draft(&path).map_err(|e| match journal::newer_header(&e) {
                Some(found) => Error::NewerSchema { path: path.clone(), found, supported: SCHEMA_VERSION },
                None => Error::Invalid { path: path.clone(), reason: e.to_string() },
            })?;
            if header_only {
                clean.insert(d.journal.clone());
            } else if header.base_version_id != d.version_id {
                let (contents, state) = journal::read_for_replay(&path).map_err(io_at(&path))?;
                if state.interrupted() || !self.journal_already_saved(&contents, &d.version_id) {
                    return Err(Error::Invalid { path, reason: "the journal does not match its working draft".into() });
                }
                // A matching hash in the index is not proof that the child's
                // files survived. Keep its old journal if rebuilding fails.
                for i in 0..self.element_count() {
                    self.rebuild_version(&d.version_id, i)?;
                }
                clean.insert(d.journal.clone());
            }
        }
        Ok(clean)
    }

    pub(super) fn retire_clean_drafts(&mut self, clean: BTreeSet<String>) -> Result<(), Error> {
        if !clean.is_empty() {
            let mut file = self.versions.clone();
            file.working_drafts.retain(|d| !clean.contains(&d.journal));
            if self.is_writable() {
                self.write_draft_index(file)?;
                for name in clean {
                    let _ = fs::remove_file(self.root.join("working").join(name));
                }
            } else {
                self.versions = file;
            }
        }
        Ok(())
    }
}
