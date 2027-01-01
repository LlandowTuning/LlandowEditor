//! Load one publisher-approved companion for this exact Windows x64 executable.
//! No directory scan, search-path fallback or independent native plugin API.

use le_services::ui::ExtensionFactory;
use libloading::os::windows::{LOAD_LIBRARY_SEARCH_SYSTEM32, Library};
use sha2::{Digest, Sha256};
use std::fs::File;
use std::io;
use std::os::windows::fs::{MetadataExt, OpenOptionsExt};
use std::path::Path;

const FILE_SHARE_READ: u32 = 1;
const FILE_FLAG_OPEN_REPARSE_POINT: u32 = 0x0020_0000;
const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;

type Factory = unsafe fn() -> Box<dyn ExtensionFactory>;

/// The caller has authenticated the digest and its binding to the host
/// executable. Keep a read-only handle excluding writers and deletes from
/// before the hash check through the OS loader's second open of the file.
pub(super) fn load(path: &Path, hash: &str) -> Result<Box<dyn ExtensionFactory>, String> {
    if !path.is_absolute() || !path.extension().is_some_and(|ext| ext.eq_ignore_ascii_case("dll")) {
        return Err("Invalid native extension path.".into());
    }
    let mut file = File::options()
        .read(true)
        .share_mode(FILE_SHARE_READ)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
        .open(path)
        .map_err(|e| e.to_string())?;
    let meta = file.metadata().map_err(|e| e.to_string())?;
    if !meta.is_file() || meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 || !(1..=512 << 20).contains(&meta.len()) {
        return Err("Expected a regular native extension file.".into());
    }
    let mut digest = Sha256::new();
    if io::copy(&mut file, &mut digest).map_err(|e| e.to_string())? != meta.len() || hex::encode(digest.finalize()) != hash {
        return Err("Native extension does not match the signed release.".into());
    }
    // SAFETY: The verified companion is trusted application code. Its dependent
    // DLLs may only be resolved from System32, never the cache or current folder.
    let library = unsafe { Library::load_with_flags(path, LOAD_LIBRARY_SEARCH_SYSTEM32) }.map_err(|e| e.to_string())?;
    drop(file);
    // SAFETY: The signed pair is compiled together with identical Rust ABI and
    // shared crate versions. Pin the library for all vtables, static metadata
    // and destructors that can outlive even the returned factory.
    let factory = unsafe { library.get::<Factory>(b"le_extension_factory_v1\0") }.map_err(|e| e.to_string())?;
    let _pinned = library.into_raw();
    // SAFETY: The checked entry point takes no arguments and returns ownership.
    let factory = unsafe { factory() };
    if factory.connection_manifest().is_none() {
        return Err("The native extension must offer a managed connection.".into());
    }
    Ok(factory)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn refuses_relative_paths_corrupt_files_and_concurrent_writers() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("example.dll");
        let bytes = b"fixture";
        let hash = hex::encode(Sha256::digest(bytes));
        assert!(load(Path::new("example.dll"), &hash).is_err());
        std::fs::write(&path, bytes).unwrap();
        let corrupt = load(&path, &"0".repeat(64)).err().unwrap();
        assert!(corrupt.contains("signed release"));
        let writer = File::options().write(true).open(&path).unwrap();
        assert_ne!(load(&path, &"0".repeat(64)).err().unwrap(), corrupt);
        drop(writer);
        assert_eq!(load(&path, &"0".repeat(64)).err().unwrap(), corrupt);
    }

    #[test]
    #[ignore = "requires a trusted fixture from the same release build and its verified catalogue digest"]
    fn trusted_companion_fixture() {
        let path = std::env::var_os("LE_NATIVE_FIXTURE_DLL").expect("missing companion fixture");
        let hash = std::env::var("LE_NATIVE_FIXTURE_SHA256").expect("missing trusted digest");
        let factory = load(Path::new(&path), &hash).unwrap();
        let manifest = factory.connection_manifest().unwrap();
        let parsed = le_ext::Manifest::parse(manifest).unwrap();
        assert_eq!(parsed.connection.as_deref(), Some(factory.info().id));
        assert_eq!(parsed.version, factory.info().version);
        le_ext::package::connection_hash(manifest.as_bytes()).unwrap();
    }
}
