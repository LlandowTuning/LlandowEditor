//! A new version can require four durable file flushes. Allow independent
//! temporary files to flush concurrently, but only the caller can publish
//! metadata, and only after all version blobs are in place.
use super::*;
use crate::project::VersionsFile;
use crate::project::fsio::{Fingerprint, StagedWrite};

struct Metadata {
    index: StagedWrite,
    summary: Option<StagedWrite>,
    journal: Option<NewJournal>,
}

impl Project {
    pub(super) fn publish_addition(
        &mut self,
        file: VersionsFile,
        images: &[Arc<Vec<u8>>],
        parents: &[Arc<Vec<u8>>],
        saving: bool,
    ) -> Result<Option<NewJournal>, Error> {
        let path = self.root.join(VERSIONS);
        file.validate(&self.manifest).map_err(|reason| Error::Invalid { path: path.clone(), reason })?;
        let index = self.encode_json(VERSIONS, &file)?;
        let summary = self.encode_summary(Self::derive_summary(&self.manifest, &file, now_utc()))?;
        let version = file.versions.last().expect("new version");
        let base = version.parent_id.as_deref().expect("a new version has a parent");
        let store = || {
            for (i, e) in self.manifest.elements.iter().enumerate() {
                let hash = &version.elements[&e.element_id];
                self.store(&version.version_id, &e.element_id, &images[i], base, &parents[i], hash.sha256.clone())?;
            }
            Ok(())
        };
        let reset = saving.then_some(version.version_id.as_str());
        let commit = || {
            let journal = self.journal_path();
            let staged = stage(&self.root, &index, &summary.bytes, &journal, reset, store)?;
            if let Some(header) = &staged.journal {
                // The writer can finish the last edit while we prepare the
                // save. Its multi-range marker must be gone before commit.
                self.flush()?;
                header.check_pending().map_err(io_at(&journal))?;
            }
            // A network flush can take long enough for an outside edit.
            self.check_unchanged(VERSIONS)?;
            self.check_unchanged(SUMMARY)?;
            staged.index.publish().map_err(io_at(&path))?;
            Ok((staged.summary, staged.journal))
        };
        let (derived, journal) = match commit() {
            Ok(done) => done,
            Err(e) => {
                // A failed rename or directory sync can have an uncertain
                // outcome on a share. Never remove a possibly referenced blob.
                if self.check_unchanged(VERSIONS).is_ok() {
                    let _ = remove_version_dir(&self.root.join("versions").join(&version.version_id));
                }
                return Err(e);
            }
        };
        self.versions = file;
        self.known.insert(VERSIONS.into(), Some(Fingerprint::of(&index)));
        // A stale or unavailable summary is repairable on the next open.
        if derived.is_some_and(|s| s.publish().is_ok()) {
            self.known.insert(SUMMARY.into(), Some(Fingerprint::of(&summary.bytes)));
            self.summary_modified_at = summary.modified_at;
        }
        Ok(journal)
    }
}

fn stage(
    root: &Path,
    index: &[u8],
    summary: &[u8],
    journal: &Path,
    reset: Option<&str>,
    store: impl FnOnce() -> Result<(), Error>,
) -> Result<Metadata, Error> {
    let versions = root.join(VERSIONS);
    let prepare_index = || StagedWrite::prepare(&versions, index).map_err(io_at(&versions));
    let prepare_summary = || StagedWrite::prepare(&root.join(SUMMARY), summary).ok();
    let prepare_journal = || reset.map(|base| NewJournal::prepare(journal, base).map_err(io_at(journal))).transpose();
    std::thread::scope(|scope| {
        // At most three helpers. Fall back to the calling thread if a
        // worker cannot start. All helpers finish before cleanup or commit.
        let index_job = std::thread::Builder::new().spawn_scoped(scope, prepare_index).ok();
        let summary_job = std::thread::Builder::new().spawn_scoped(scope, prepare_summary).ok();
        let journal_job = reset.and_then(|_| std::thread::Builder::new().spawn_scoped(scope, prepare_journal).ok());
        store()?;
        let index = index_job.map_or_else(prepare_index, |job| job.join().expect("stage version index"))?;
        let summary = summary_job.map_or_else(prepare_summary, |job| job.join().expect("stage project summary"));
        let journal = journal_job.map_or_else(prepare_journal, |job| job.join().expect("stage journal header"))?;
        Ok(Metadata { index, summary, journal })
    })
}
