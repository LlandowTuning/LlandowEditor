//! Finding plugins and keeping the user's grants (SPEC3 EXT-2, Appendix B).
//!
//! Trust in the alpha is the user's own decision, pinned to the exact files:
//!
//! - A plugin is a folder or a local `.ltplugin` package in the user's plugins
//!   folder. Each contains `plugin.toml` and the `.wasm` it names.
//! - The user accepts the plugin with all declared capabilities or declines it.
//! - A grant records the SHA-256 of `plugin.toml` and the `.wasm` together. If
//!   either file changes, the grant no longer applies and the user is asked again.
//! - There is no signing or curated list yet (SPEC3 EXT-5, later), so no plugin
//!   is trusted because of where it came from or who says they made it.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::manifest::{Capability, Kind, Manifest, is_safe_id};

/// The largest `.wasm` accepted.
pub const MAX_WASM_BYTES: u64 = 16 << 20;

/// One plugin as found on disk.
#[derive(Clone, Debug)]
pub struct Found {
    /// Source path, including the file name for a package.
    pub folder: PathBuf,
    /// The manifest, or why it could not be read.
    pub manifest: Result<Manifest, String>,
    /// SHA-256 of `plugin.toml` and the `.wasm`, hex. Empty if they could not be read.
    pub hash: String,
    /// The module bytes for host validation. Metadata-only records omit these.
    pub wasm: Option<std::sync::Arc<Vec<u8>>>,
}

impl Found {
    /// The plugin's id, or the folder name when the manifest is unreadable.
    pub fn id(&self) -> String {
        match &self.manifest {
            Ok(m) => m.id.clone(),
            Err(_) => self.folder.file_name().map(|f| f.to_string_lossy().into_owned()).unwrap_or_default(),
        }
    }
}

/// The grant hash covers a little-endian u64 manifest length, the raw
/// `plugin.toml`, a zero byte and the raw `.wasm`.
pub fn plugin_hash(manifest: &[u8], wasm: &[u8]) -> String {
    let mut h = Sha256::new();
    h.update((manifest.len() as u64).to_le_bytes());
    h.update(manifest);
    h.update([0]);
    h.update(wasm);
    le_core::project::fsio::hex(&h.finalize())
}

pub(crate) fn parse_manifest(bytes: &[u8]) -> Result<Manifest, String> {
    Manifest::parse(std::str::from_utf8(bytes).map_err(|_| "plugin.toml is not UTF-8 text")?)
}

/// Read and validate a development manifest before its module is built.
pub fn folder_manifest(folder: &Path) -> Result<(Vec<u8>, Manifest), String> {
    let bytes = le_core::project::fsio::read_bounded(&folder.join("plugin.toml"), le_core::limits::MAX_SMALL_FILE_BYTES)
        .map_err(|e| format!("plugin.toml: {e}"))?;
    let manifest = parse_manifest(&bytes)?;
    Ok((bytes, manifest))
}

pub(crate) fn folder_files(folder: &Path) -> Result<(Vec<u8>, Found), String> {
    let (bytes, manifest) = folder_manifest(folder)?;
    let wasm = le_core::project::fsio::read_bounded(&folder.join(&manifest.wasm), MAX_WASM_BYTES).map_err(|e| {
        if e.kind() == std::io::ErrorKind::InvalidData {
            format!("{} is larger than {} MiB ({e})", manifest.wasm, MAX_WASM_BYTES >> 20)
        } else {
            format!("{}: {e}", manifest.wasm)
        }
    })?;
    let found = Found {
        folder: folder.to_owned(),
        hash: plugin_hash(&bytes, &wasm),
        manifest: Ok(manifest),
        wasm: Some(std::sync::Arc::new(wasm)),
    };
    Ok((bytes, found))
}

fn unreadable(path: &Path, why: String) -> Found {
    Found { folder: path.to_owned(), manifest: Err(why), hash: String::new(), wasm: None }
}

/// Read one plugin folder.
pub fn read_folder(folder: &Path) -> Found {
    folder_files(folder).map(|(_, found)| found).unwrap_or_else(|why| unreadable(folder, why))
}

/// Read a single source. The caller must still check it with Host::load.
pub fn read_source(path: &Path) -> Found {
    if crate::package::is_package(path) && !path.is_dir() {
        crate::package::read(path).unwrap_or_else(|why| unreadable(path, why))
    } else {
        read_folder(path)
    }
}

pub(crate) fn sources(root: &Path) -> std::io::Result<Vec<PathBuf>> {
    sources_while(root, &|| true)
}

fn sources_while(root: &Path, active: &impl Fn() -> bool) -> std::io::Result<Vec<PathBuf>> {
    let mut paths = Vec::new();
    let dir = match std::fs::read_dir(root) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(paths),
        other => other?,
    };
    for entry in dir {
        if !active() {
            return Err(std::io::ErrorKind::Interrupted.into());
        }
        let path = entry?.path();
        if (crate::package::is_package(&path) && !path.is_dir()) || path.join("plugin.toml").is_file() {
            paths.push(path);
        }
    }
    paths.sort();
    Ok(paths)
}

/// Every plugin folder or package directly inside `root`, sorted by name.
/// A missing root is an empty list.
pub fn discover(root: &Path) -> Vec<Found> {
    discover_while(root, || true).unwrap_or_default()
}

/// Like discover, but reports directory errors and lets a desktop rescan
/// cancel between entries. Never publish a partial set before duplicate
/// IDs have been checked across the entire directory.
pub fn discover_while(root: &Path, active: impl Fn() -> bool) -> std::io::Result<Vec<Found>> {
    let mut out: Vec<Found> = Vec::new();
    // Reject duplicate IDs as we go, releasing their modules immediately.
    let mut seen: BTreeMap<String, usize> = BTreeMap::new();
    for path in sources_while(root, &active)? {
        if !active() {
            return Err(std::io::ErrorKind::Interrupted.into());
        }
        let mut found = read_source(&path);
        if let Ok(m) = &found.manifest
            && let Some(previous) = seen.insert(m.id.clone(), out.len())
        {
            let why = format!("another plugin also uses the id \"{}\"", m.id);
            out[previous] = unreadable(&out[previous].folder, why.clone());
            found = unreadable(&path, why);
        }
        out.push(found);
    }
    Ok(out)
}

fn detector_capabilities(caps: &BTreeSet<Capability>) -> bool {
    use Capability::{ImageRead, Log, MapsPropose};
    caps.contains(&ImageRead) && caps.contains(&MapsPropose) && caps.iter().all(|c| matches!(c, ImageRead | MapsPropose | Log))
}

/// Automatic scans are limited to local detectors. Permissions are granted
/// to the whole plugin, so check its entire request, including other commands.
pub fn eligible_detector(m: &Manifest, id: &str) -> bool {
    m.account.is_none()
        && m.hosts.is_empty()
        && m.command(id).is_some_and(|command| command.kind == Kind::Detector)
        && detector_capabilities(&m.requested())
}

/// What the user granted one plugin.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Grant {
    /// The plugin hash the grant was given for.
    pub hash: String,
    pub capabilities: BTreeSet<Capability>,
    /// The version shown when it was granted, for the list.
    #[serde(default)]
    pub version: String,
    /// Detector commands explicitly enabled for project opening on this hash.
    #[serde(default, rename = "offerMaps", skip_serializing_if = "BTreeSet::is_empty")]
    pub offer_maps: BTreeSet<String>,
}

/// Where a plugin stands with the user.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Status {
    /// Never granted: it cannot run.
    NotGranted,
    /// Granted for exactly these files.
    Granted(BTreeSet<Capability>),
    /// Either the files changed or a saved grant does not cover exactly the
    /// requested capabilities. The user needs to approve the plugin again.
    Changed,
}

/// The format number of the per-user `plugin-grants.json`. It is its own
/// number (not the project's): the file lives in the user's configuration
/// folder. A file with no number is read as 1 and gets the field on the next
/// save; a newer one grants nothing here and is copied aside once as
/// `plugin-grants.json.newer-<n>.bak` before this build overwrites it
/// (`le_core::userfile`). A bump means: read the old number too, say so in
/// `docs/PROJECT-FORMAT.md` ("Format versions"), and keep failing safe.
pub const GRANTS_VERSION: u32 = 1;

/// The user's grants, one small JSON file per user.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Grants {
    #[serde(default)]
    pub grants: BTreeMap<String, Grant>,
}

impl Grants {
    /// Fails safe: a missing, unreadable or newer file means nothing is
    /// granted. A newer file is left alone until [`save`](Self::save), which
    /// copies it aside first.
    pub fn load(path: &Path) -> Grants {
        let Ok(bytes) = le_core::project::fsio::read_bounded(path, le_core::limits::MAX_SMALL_FILE_BYTES) else { return Grants::default() };
        if le_core::userfile::newer_than(&bytes, GRANTS_VERSION).is_some() {
            return Grants::default();
        }
        let mut saved: Grants = serde_json::from_slice(&bytes).unwrap_or_default();
        // The manifest is only available after discovery. Reject impossible
        // opt-ins here, then recheck the command and full request at use.
        for (id, grant) in &mut saved.grants {
            if grant.hash.is_empty() || !is_safe_id(id) || !detector_capabilities(&grant.capabilities) {
                grant.offer_maps.clear();
            } else {
                grant.offer_maps.retain(|command| is_safe_id(command));
            }
        }
        saved
    }

    /// Written to a temporary file first, then moved into place, with
    /// `schemaVersion`. A newer file already there, or one [`load`](Self::load)
    /// cannot parse, is copied aside first; if that fails, nothing is written.
    pub fn save(&self, path: &Path) -> std::io::Result<()> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        le_core::userfile::before_overwrite_checked(path, GRANTS_VERSION, |b| serde_json::from_slice::<Grants>(b).is_ok())?;
        let value = le_core::userfile::stamped(serde_json::to_value(self).expect("grants serialise"), GRANTS_VERSION);
        le_core::project::fsio::atomic_write(path, &serde_json::to_vec_pretty(&value).expect("grants serialise"))
    }

    /// Raw grant record for these files. This can include a legacy partial
    /// grant. Use [`Self::status_for`] before authorising any operation.
    pub fn status(&self, id: &str, hash: &str) -> Status {
        match self.grants.get(id) {
            None => Status::NotGranted,
            Some(g) if g.hash == hash && !hash.is_empty() => Status::Granted(g.capabilities.clone()),
            Some(_) => Status::Changed,
        }
    }

    /// Only a grant for these files and exactly this full declaration
    /// authorises the plugin. Older partial records need explicit reapproval.
    pub fn status_for(&self, manifest: &Manifest, hash: &str) -> Status {
        match self.status(&manifest.id, hash) {
            Status::Granted(caps) if caps != manifest.requested() => Status::Changed,
            status => status,
        }
    }

    /// Replace the previous choice with an approval of the entire plugin.
    /// An incomplete or inconsistent decision cannot leave any access in force.
    pub fn grant(&mut self, manifest: &Manifest, hash: &str, capabilities: &BTreeSet<Capability>) {
        let previous = self.grants.remove(&manifest.id);
        if hash.is_empty() || *capabilities != manifest.requested() {
            return;
        }
        let mut offer_maps =
            previous.filter(|old| old.hash == hash && old.capabilities == *capabilities).map(|old| old.offer_maps).unwrap_or_default();
        offer_maps.retain(|id| eligible_detector(manifest, id));
        self.grants.insert(
            manifest.id.clone(),
            Grant { hash: hash.to_string(), capabilities: capabilities.clone(), version: manifest.version.clone(), offer_maps },
        );
    }

    /// The user enabled this detector on this exact, still fully granted build.
    /// Call again when dispatching, receiving and accepting a proposal.
    pub fn offers_maps(&self, m: &Manifest, hash: &str, command_id: &str) -> bool {
        self.grants.get(&m.id).is_some_and(|g| {
            !hash.is_empty()
                && g.hash == hash
                && g.offer_maps.contains(command_id)
                && eligible_detector(m, command_id)
                && g.capabilities == m.requested()
        })
    }

    /// Change the automatic scan preference without granting any permissions.
    pub fn set_offers_maps(&mut self, m: &Manifest, hash: &str, command_id: &str, enabled: bool) -> Result<(), String> {
        let Some(g) = self.grants.get_mut(&m.id).filter(|g| !hash.is_empty() && g.hash == hash) else {
            return Err("Grant this plugin version permission before enabling automatic map detection.".into());
        };
        if enabled {
            if !eligible_detector(m, command_id) {
                return Err("Only local detectors that read the image, propose maps and optionally log can run on opening.".into());
            }
            if g.capabilities != m.requested() {
                return Err("Automatic map detection needs all of the plugin's requested permissions.".into());
            }
            g.offer_maps.insert(command_id.to_string());
        } else {
            g.offer_maps.remove(command_id);
        }
        Ok(())
    }

    pub fn revoke(&mut self, id: &str) {
        self.grants.remove(id);
    }
}

#[cfg(test)]
mod tests;
