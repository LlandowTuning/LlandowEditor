//! Local .ltplugin v1 packages. Reading, reviewing and installing do not
//! execute a module, grant access or touch plugin settings. Installation
//! publishes the reviewed bytes as one file. No ZIP entry becomes a path.

mod updates;
mod zip;

pub use updates::{InstalledPackage, updates};

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use le_core::limits::MAX_SMALL_FILE_BYTES;
use le_core::project::fsio;
use tempfile::NamedTempFile;

use crate::trust::{self, MAX_WASM_BYTES};
use crate::{Found, Host, Manifest};

/// Two stored files plus two pairs of headers, names (at most 255 bytes
/// each), and the end record. Reject larger downloads before allocating.
pub const MAX_PACKAGE_BYTES: u64 = MAX_SMALL_FILE_BYTES + MAX_WASM_BYTES + 1024;
const CHANGED: &str = "The installed plugins changed. Rescan and review the package again.";

pub fn is_package(path: &Path) -> bool {
    path.extension().is_some_and(|ext| ext.eq_ignore_ascii_case("ltplugin"))
}

fn check_binary(wasm: &[u8]) -> Result<(), String> {
    if wasm.starts_with(b"\0asm\x01\0\0\0") { Ok(()) } else { Err("A package needs a binary WebAssembly core module (.wasm).".into()) }
}

/// A connection is a declarative request for a specific editor integration.
/// Keep the v1 archive layout. The WebAssembly entry must be an empty module
/// without imports, exports, code or data. It never runs.
pub(crate) const EMPTY_MODULE: &[u8] = b"\0asm\x01\0\0\0";

pub fn connection_bytes(text: &[u8]) -> Result<Vec<u8>, String> {
    if text.len() as u64 > MAX_SMALL_FILE_BYTES {
        return Err("Connection manifest too large.".into());
    }
    let manifest = trust::parse_manifest(text)?;
    if manifest.connection.is_none() {
        return Err("This manifest does not declare an editor connection.".into());
    }
    crate::compat::plugin(&manifest).runnable()?;
    Ok(zip::encode(text, &manifest.wasm, EMPTY_MODULE))
}

/// Match a package to an editor-provided manifest using the ordinary grant hash.
pub fn connection_hash(text: &[u8]) -> Result<String, String> {
    connection_bytes(text)?;
    Ok(trust::plugin_hash(text, EMPTY_MODULE))
}

/// Seed a bundled managed connection once. No existing file or development
/// folder is replaced. The normal scan still validates it and rejects duplicates.
pub fn install_connection(root: &Path, text: &[u8]) -> Result<(), String> {
    let bytes = connection_bytes(text)?;
    let (raw, manifest, wasm) = zip::decode(&bytes)?;
    let hash = trust::plugin_hash(raw, wasm);
    let (destination, previous) = target(root, &manifest.id)?;
    if previous.is_some() {
        return Ok(());
    }
    let review = Review { manifest, hash, destination, previous, root: root.to_owned(), bytes: Arc::new(bytes) };
    review.install(false).map(|_| ())
}

/// Pack exactly the two files validated by the editor. Source trees may
/// contain other files, including private build inputs. None are included.
pub fn pack(host: &Host, folder: &Path) -> Result<Vec<u8>, String> {
    let (text, manifest) = trust::folder_manifest(folder)?;
    if manifest.connection.is_some() {
        if folder.join(&manifest.wasm).try_exists().map_err(|e| e.to_string())? {
            return Err("A managed connection is data only. Remove the WebAssembly file before packaging.".into());
        }
        return connection_bytes(&text);
    }
    let (text, found) = trust::folder_files(folder)?;
    let wasm = found.wasm.as_deref().ok_or("Missing .wasm")?;
    check_binary(wasm)?;
    let loaded = host.load(&found)?;
    Ok(zip::encode(&text, &loaded.manifest.wasm, wasm))
}

fn read_bytes(path: &Path) -> Result<Vec<u8>, String> {
    let meta = fs::symlink_metadata(path).map_err(|e| e.to_string())?;
    if !is_package(path) || !meta.is_file() {
        return Err("Select a regular .ltplugin file.".into());
    }
    fsio::read_bounded(path, MAX_PACKAGE_BYTES).map_err(|e| format!("{}: {e}", path.display()))
}

// Installation and removal only need metadata. Keep module bytes for
// discovery, where a worker compiles them after the archive is dropped.
fn scan(path: &Path, keep_wasm: bool) -> Result<Found, String> {
    scan_bytes(path, &read_bytes(path)?, keep_wasm)
}

fn scan_bytes(path: &Path, bytes: &[u8], keep_wasm: bool) -> Result<Found, String> {
    let (text, manifest, wasm) = zip::decode(bytes)?;
    check_binary(wasm)?;
    Ok(Found {
        folder: path.to_owned(),
        manifest: Ok(manifest),
        hash: trust::plugin_hash(text, wasm),
        wasm: keep_wasm.then(|| Arc::new(wasm.to_vec())),
    })
}

fn validate(host: &Host, bytes: &[u8]) -> Result<crate::Loaded, String> {
    let (text, manifest, wasm) = zip::decode(bytes)?;
    check_binary(wasm)?;
    host.load_cached(manifest, &trust::plugin_hash(text, wasm), wasm)
}

/// Like a folder scan, this does not compile the module. Use Host::load
/// before offering a grant, or review for a proposed installation.
pub fn read(path: &Path) -> Result<Found, String> {
    scan(path, true)
}

/// What the user will install, and what (if anything) it will replace.
#[derive(Clone)]
pub struct Review {
    pub manifest: Manifest,
    pub hash: String,
    pub destination: PathBuf,
    /// Existing package metadata. Its module bytes are not retained.
    pub previous: Option<Found>,
    root: PathBuf,
    bytes: Arc<Vec<u8>>,
}

impl std::fmt::Debug for Review {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Review")
            .field("id", &self.manifest.id)
            .field("hash", &self.hash)
            .field("destination", &self.destination)
            .finish_non_exhaustive()
    }
}

// Check before offering an install and again just before publication. Check
// loose manifests even while their module is missing during development.
fn target(root: &Path, id: &str) -> Result<(PathBuf, Option<Found>), String> {
    let mut previous = None;
    for path in trust::sources(root).map_err(|e| e.to_string())? {
        if path.is_dir() {
            if trust::folder_manifest(&path).is_ok_and(|(_, m)| m.id == id) {
                return Err(format!(
                    "{id} is already a development folder at {}. Move it out of the plugins folder first.",
                    path.display()
                ));
            }
        } else if let Ok(found) = scan(&path, false)
            && found.id() == id
        {
            if previous.is_some() {
                return Err(format!("More than one installed package uses {id}. Resolve the duplicate first."));
            }
            previous = Some(found);
        }
    }
    if let Some(found) = previous {
        return Ok((found.folder.clone(), Some(found)));
    }
    let destination = root.join(format!("{id}.ltplugin"));
    match fs::symlink_metadata(&destination) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok((destination, None)),
        Err(e) => Err(e.to_string()),
        Ok(_) => Err(format!("{} is occupied. Nothing will be overwritten.", destination.display())),
    }
}

/// Validate and capture the selected package before presenting it. This
/// compiles the module, so call it off the UI thread.
pub fn review(host: &Host, root: &Path, source: &Path) -> Result<Review, String> {
    review_bytes(host, root, read_bytes(source)?)
}

/// Review bytes offered by a signed-in provider. This is the same bounded
/// validation and immutable snapshot as a local file, with no staging path.
pub fn review_bytes(host: &Host, root: &Path, bytes: Vec<u8>) -> Result<Review, String> {
    if bytes.len() as u64 > MAX_PACKAGE_BYTES {
        return Err("This package is too large.".into());
    }
    let bytes = Arc::new(bytes);
    let loaded = validate(host, &bytes)?;
    let (destination, previous) = target(root, &loaded.manifest.id)?;
    Ok(Review { manifest: loaded.manifest, hash: loaded.hash, destination, previous, root: root.to_owned(), bytes })
}

impl Review {
    /// Use the in-memory snapshot even if the download is subsequently
    /// replaced. Refuse a stale destination, including any new duplicate.
    pub fn install(&self, replace: bool) -> Result<PathBuf, String> {
        if self.previous.is_some() && !replace {
            return Err("Confirm replacement of the installed package first.".into());
        }
        let (text, manifest, wasm) = zip::decode(&self.bytes)?;
        if manifest != self.manifest || trust::plugin_hash(text, wasm) != self.hash {
            return Err(CHANGED.into());
        }
        fs::create_dir_all(&self.root).map_err(|e| e.to_string())?;
        let mut temp = NamedTempFile::new_in(&self.root).map_err(|e| e.to_string())?;
        temp.write_all(&self.bytes).and_then(|_| temp.as_file().sync_all()).map_err(|e| e.to_string())?;
        let (path, previous) = target(&self.root, &manifest.id)?;
        if path != self.destination || previous.as_ref().map(|p| &p.hash) != self.previous.as_ref().map(|p| &p.hash) {
            return Err(CHANGED.into());
        }
        if previous.is_some() { temp.persist(&path) } else { temp.persist_noclobber(&path) }.map_err(|e| e.to_string())?;
        Ok(path)
    }
}

/// Delete a single unchanged package directly inside the configured root.
/// Never remove a development tree, a symlink or an unrecognised file.
pub fn remove(root: &Path, found: &Found) -> Result<(), String> {
    let path = &found.folder;
    if path.parent() != Some(root) || found.manifest.is_err() || found.hash.is_empty() || scan(path, false)?.hash != found.hash {
        return Err(CHANGED.into());
    }
    fs::remove_file(path).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests;
