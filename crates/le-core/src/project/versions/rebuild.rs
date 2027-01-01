//! Rebuild checked version images, keeping optional cache writes off the
//! opening path. The writer lock outlives every cache job.

use super::*;
use crate::project::fsio;

/// Keep typical small deltas for the return walk. Long or dense chains
/// still need only one file at a time beyond this fixed budget.
const DELTA_BUFFER: usize = 1024 * 1024;

struct Delta {
    path: PathBuf,
    header: BlobHeader,
    body: Option<Box<[u8]>>,
}

pub(super) enum Cache<'a> {
    Ignore,
    Use,
    Opening(&'a mut Vec<CacheWrite>),
}

pub(in crate::project) struct CacheWrite {
    relative: String,
    bytes: Arc<Vec<u8>>,
}

impl CacheWrite {
    fn publish(self, root: &Path) {
        let path = root.join(self.relative);
        let Some(version) = path.parent() else { return };
        let cache = root.join(CACHE_DIR);
        if !plain_folder(&cache) {
            return;
        }
        // Even a link *inside* the project could redirect a cache write
        // onto elements/<id>.bin. Check each level before creating the next.
        for dir in [cache.join("versions").as_path(), version] {
            if !plain_folder(dir) && (fs::create_dir(dir).is_err() || !plain_folder(dir)) {
                return;
            }
        }
        let _ = fsio::write_cache(&path, &self.bytes);
    }
}

impl Project {
    /// Check the final bytes against versions.json even when the manifest
    /// already verified the first import.
    pub(super) fn rebuild(&self, version_id: &str, element_id: &str, cache: Cache<'_>) -> Result<Arc<Vec<u8>>, Error> {
        let use_cache = !matches!(cache, Cache::Ignore);
        let version = self.versions.version(version_id).ok_or_else(|| Error::UnknownVersion(version_id.to_string()))?;
        let expected = version.elements.get(element_id).ok_or_else(|| Error::Invalid {
            path: self.root.join(VERSIONS),
            reason: format!("version {version_id} records no hash for element {element_id}"),
        })?;
        if use_cache && let Some(hit) = self.cache_get(version_id, element_id) {
            return Ok(hit);
        }
        let (bytes, found, persist) = if version.parent_id.is_none() {
            let (bytes, hash) = self.read_first_import(element_id)?;
            (bytes, hash, false)
        } else if use_cache && let Some(bytes) = self.cached_image(version_id, element_id, expected) {
            (bytes, expected.sha256.clone(), false)
        } else {
            let (bytes, persist) = self.read_chain(version_id, element_id, expected.length, use_cache)?;
            let hash = sha256_hex(&bytes);
            (bytes, hash, persist)
        };
        if bytes.len() as u64 != expected.length || found != expected.sha256 {
            return Err(Error::RebuildMismatch {
                version_id: version_id.to_string(),
                element_id: element_id.to_string(),
                expected: expected.sha256.clone(),
                found,
            });
        }
        let bytes = Arc::new(bytes);
        if use_cache {
            self.cache_put(version_id, element_id, bytes.clone());
        }
        if use_cache && persist && self.lock.is_some() && self.report.read_only.is_none() {
            let write = CacheWrite { relative: cache_file(version_id, element_id), bytes: bytes.clone() };
            match cache {
                Cache::Opening(pending) => pending.push(write),
                Cache::Use => write.publish(&self.root),
                Cache::Ignore => {}
            }
        }
        Ok(bytes)
    }

    fn cached_image(&self, version: &str, element: &str, expected: &ElementHash) -> Option<Vec<u8>> {
        let path = self.root.join(cache_file(version, element));
        let bytes = fsio::read_confined(&self.root, &path, expected.length).ok()?;
        (bytes.len() as u64 == expected.length && sha256_hex(&bytes) == expected.sha256).then_some(bytes)
    }

    /// Follow the actual blob bases (they may differ from the history
    /// parents), then replay in reverse order. Also decide whether a full
    /// disk cache entry will save meaningful work on the next open.
    fn read_chain(&self, version_id: &str, element_id: &str, length: u64, use_cache: bool) -> Result<(Vec<u8>, bool), Error> {
        let resolved = self.root.canonicalize().map_err(io_at(&self.root))?;
        let mut chain = Vec::new();
        let mut remaining = DELTA_BUFFER;
        let mut cur = version_id.to_string();
        let mut bytes: Vec<u8> = loop {
            if chain.len() > self.versions.versions.len() {
                return Err(self.chain_loops(version_id));
            }
            if chain.len() > MAX_DELTA_CHAIN {
                return Err(Error::Invalid {
                    path: self.root.join(VERSIONS),
                    reason: format!(
                        "version {version_id} is stored as more than {MAX_DELTA_CHAIN} deltas on deltas, which is not a chain this editor follows"
                    ),
                });
            }
            if use_cache
                && cur != version_id
                && let Some(hit) = self.cache_get(&cur, element_id)
            {
                break hit.to_vec();
            }
            let cv = self.versions.version(&cur).ok_or_else(|| Error::Invalid {
                path: self.root.join(VERSIONS),
                reason: format!("version {version_id} is stored against version {cur}, which does not exist"),
            })?;
            if cv.parent_id.is_none() {
                break self.read_first_import(element_id)?.0;
            }
            let recorded = cv.elements.get(element_id);
            let path = self.root.join(blob_file(&cur, element_id));
            let file = fsio::read_under(&resolved, &path, max_blob_bytes(length)).map_err(io_at(&path))?;
            let invalid = |reason: String| Error::Invalid { path: path.clone(), reason };
            let (h, start) = parse_blob(&path, &file)?;
            if h.version_id != cur || h.element_id != element_id || recorded.is_none_or(|r| r.length != h.length || r.sha256 != h.sha256) {
                return Err(invalid(format!(
                    "holds {} of version {}, not what versions.json records for {cur}",
                    h.element_id, h.version_id
                )));
            }
            match h.kind {
                BlobKind::Full => {
                    if (file.len() - start) as u64 != h.length {
                        return Err(invalid("the full copy has the wrong length".into()));
                    }
                    break file[start..].to_vec();
                }
                BlobKind::Delta => {
                    let base = h.base_version_id.clone().ok_or_else(|| invalid("a delta that names no base".into()))?;
                    let body = &file[start..];
                    let body = (body.len() <= remaining).then(|| {
                        remaining -= body.len();
                        Box::from(body)
                    });
                    chain.push(Delta { path, header: h, body });
                    cur = base;
                }
            }
        };
        for delta in chain.iter().rev() {
            Self::apply_stored_delta(&resolved, delta, &mut bytes)?;
        }

        // A full checkpoint is itself an image. Uploading another copy
        // for a few small deltas can stall close while the cache drains,
        // whether the starting bytes came from a checkpoint or memory.
        let sparse = bytes.len() >= DELTA_BUFFER
            && chain.len() <= CHECKPOINT_HOPS
            && chain.iter().all(|d| d.body.is_some())
            && DELTA_BUFFER - remaining <= bytes.len() / 4;
        Ok((bytes, !chain.is_empty() && !sparse))
    }

    fn apply_stored_delta(resolved: &Path, delta: &Delta, bytes: &mut [u8]) -> Result<(), Error> {
        let invalid = |reason| Error::Invalid { path: delta.path.clone(), reason };
        if bytes.len() as u64 != delta.header.length {
            return Err(invalid("its base has a different length (VER-3)".into()));
        }
        let file;
        let body = match &delta.body {
            Some(body) => body.as_ref(),
            None => {
                file = fsio::read_under(resolved, &delta.path, max_blob_bytes(delta.header.length)).map_err(io_at(&delta.path))?;
                let (again, start) = parse_blob(&delta.path, &file)?;
                if again != delta.header {
                    return Err(invalid("the version file changed while it was being read".into()));
                }
                &file[start..]
            }
        };
        apply_delta(body, delta.header.ranges, bytes).map_err(invalid)
    }

    fn read_first_import(&self, element_id: &str) -> Result<(Vec<u8>, String), Error> {
        let e = self.manifest.elements.iter().find(|e| e.element_id == element_id).ok_or_else(|| Error::Invalid {
            path: self.root.join(VERSIONS),
            reason: format!("element {element_id} is not in the project"),
        })?;
        let path = self.root.join("elements").join(format!("{element_id}.bin"));
        // At most the element's length: a longer file is not read.
        let bytes = fsio::read_confined(&self.root, &path, e.length).map_err(io_at(&path))?;
        let hash = sha256_hex(&bytes);
        if bytes.len() as u64 != e.length || hash != e.sha256 {
            return Err(Error::Invalid { path, reason: "the first import does not match its recorded length and SHA-256".into() });
        }
        Ok((bytes, hash))
    }

    /// Read every element of the working base and the Original into memory,
    /// checked. Called by open before the journal is replayed.
    pub(in crate::project) fn load_elements(&mut self) -> Result<Vec<CacheWrite>, Error> {
        let (base, original) = (&self.versions.working_base_version_id, &self.versions.original_version_id);
        let original_first = original == self.root_version_id();
        let (first, second) = if original_first { (original, base) } else { (base, original) };
        let mut pending = Vec::new();
        let mut out = Vec::with_capacity(self.manifest.elements.len());
        for element in &self.manifest.elements {
            // A delta chain often ends at the first import. Put those
            // checked bytes in memory first so the walk can stop there.
            let a = self.rebuild(first, &element.element_id, Cache::Opening(&mut pending))?;
            let b = if first == second { a.clone() } else { self.rebuild(second, &element.element_id, Cache::Opening(&mut pending))? };
            let (original, base) = if original_first { (a, b) } else { (b, a) };
            out.push(ElementBytes { working: base.to_vec(), base, original });
        }
        self.elements = out;
        Ok(pending)
    }

    /// Only start after recovery and cleanup have succeeded. The cache
    /// shares immutable checked images, never the journalled working copy.
    pub(in crate::project) fn start_cache_writer(&mut self, writes: Vec<CacheWrite>) {
        if writes.is_empty() {
            return;
        }
        let root = self.root.clone();
        self.cache_writer = std::thread::Builder::new()
            .name("lt-version-cache".into())
            .spawn(move || {
                for write in writes {
                    write.publish(&root);
                }
            })
            .ok();
    }

    pub(in crate::project) fn finish_cache_writer(&mut self) {
        if let Some(worker) = self.cache_writer.take() {
            let _ = worker.join();
        }
    }
}
