//! Local half of a signed catalogue update. Only the caller fetches and
//! authenticates releases. It cannot supply a destination or transfer a grant.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use semver::Version;

use super::{CHANGED, Host, read_bytes, review_bytes, scan_bytes, trust};
use crate::compat;

/// One unchanged, uniquely installed WebAssembly package. No code or settings
/// are retained during the download.
#[derive(Debug)]
pub struct InstalledPackage {
    id: String,
    path: PathBuf,
    version: Version,
    grant_hash: String,
    sha256: String,
}

/// Scan once for update candidates. A development manifest reserves its id
/// even while its module is missing. A managed connection or a package with
/// a non-semantic version also counts for duplicate detection.
pub fn updates(root: &Path) -> Result<BTreeMap<String, InstalledPackage>, String> {
    let mut seen = BTreeSet::new();
    let mut packages = BTreeMap::new();
    for path in trust::sources(root).map_err(|e| e.to_string())? {
        if path.is_dir() {
            if let Ok((_, m)) = trust::folder_manifest(&path) {
                packages.remove(&m.id);
                seen.insert(m.id);
            }
            continue;
        }
        let Ok(bytes) = read_bytes(&path) else { continue };
        let Ok(found) = scan_bytes(&path, &bytes, false) else { continue };
        let Ok(m) = found.manifest else { continue };
        if !seen.insert(m.id.clone()) {
            packages.remove(&m.id);
            continue;
        }
        if m.connection.is_some() {
            continue;
        }
        let Ok(version) = Version::parse(&m.version) else { continue };
        let sha256 = le_core::project::fsio::sha256_hex(&bytes);
        packages.insert(m.id.clone(), InstalledPackage { id: m.id, path, version, grant_hash: found.hash, sha256 });
    }
    Ok(packages)
}

impl InstalledPackage {
    /// Lowercase SHA-256 of the whole .ltplugin file. Check this against the
    /// signed list of supported predecessors before requesting a download.
    pub fn sha256(&self) -> &str {
        &self.sha256
    }

    /// A change in build metadata alone is not an upgrade.
    pub fn is_older_than(&self, version: &str) -> bool {
        Version::parse(version).is_ok_and(|new| new.pre.is_empty() && self.version.cmp_precedence(&new).is_lt())
    }

    /// Replace this exact package with authenticated bytes of the specified
    /// release. Validation compiles the module without running it. Automatic
    /// replacement requires all services to work on this editor, even when a
    /// manual install would allow partial use. Existing grants stay pinned.
    pub fn update(&self, host: &Host, version: &str, bytes: Vec<u8>, editor_version: &str) -> Result<PathBuf, String> {
        if !self.is_older_than(version) {
            return Err("A plugin update needs a newer stable version.".into());
        }
        let review = review_bytes(host, self.path.parent().ok_or(CHANGED)?, bytes)?;
        let m = &review.manifest;
        if m.id != self.id || m.version != version || m.connection.is_some() {
            return Err("The package does not match the advertised plugin release.".into());
        }
        if review.destination != self.path || review.previous.as_ref().is_none_or(|old| old.hash != self.grant_hash) {
            return Err(CHANGED.into());
        }
        if let Some(note) = compat::editor_note(m, editor_version) {
            return Err(note);
        }
        for service in &m.services {
            compat::service(m, service).runnable()?;
        }
        review.install(true)
    }
}

#[cfg(test)]
mod tests;
