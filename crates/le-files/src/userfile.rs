//! The version rule for per-user files: settings, the plugin folder choice, the
//! plugin grants, the extension block list and the Analyser preferences. They
//! live in the user's configuration folder, outside every project, and losing
//! one costs a nuisance (a window layout, a grant to give again), not data. So
//! the rule is gentler than the project's (`le_core::project::schema`), but
//! still explicit:
//!
//! - A file with **no `schemaVersion`**, 0 or an **older** number was written by
//!   an older build and is not read ([`older_than`]): it is treated as one that
//!   cannot be read, below. The plugin grants and the Analyser preferences,
//!   which have no number, are the exceptions.
//! - A file with a **newer** number is read as far as this build understands
//!   it, and before this build first overwrites it, the file is copied aside
//!   once as `<name>.newer-<schemaVersion>.bak` in the same folder
//!   ([`before_overwrite`]). An existing copy is never replaced.
//! - A file that **cannot be read** as what it should be (not JSON, not an
//!   object, or fields of the wrong kind) is never trusted and never silently
//!   destroyed: the reader falls back to its safest state (a choice that
//!   switches something off stays off), and before this build first overwrites
//!   the file it is copied aside as `<name>.unreadable-<hash>.bak`
//!   ([`before_overwrite_checked`]), named by its contents so the same bytes
//!   are kept once.
//! - Each file has its own constant (`SETTINGS_VERSION` and so on), because
//!   they change independently of each other and of the project format.

use std::io;
use std::path::{Path, PathBuf};

use serde_json::Value;

/// What a per-user file says about its own version.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stamp {
    /// Not JSON, or not a JSON object.
    Unreadable,
    /// No `schemaVersion`, or 0.
    Unversioned,
    Version(u32),
}

/// The version `bytes` (a per-user JSON file) declare.
pub fn stamp(bytes: &[u8]) -> Stamp {
    match serde_json::from_slice::<Value>(bytes) {
        Ok(Value::Object(map)) => match map.get("schemaVersion").and_then(Value::as_u64) {
            None | Some(0) => Stamp::Unversioned,
            Some(v) => Stamp::Version(v.min(u64::from(u32::MAX)) as u32),
        },
        _ => Stamp::Unreadable,
    }
}

/// The version `bytes` declare when it is newer than `supported`.
pub fn newer_than(bytes: &[u8], supported: u32) -> Option<u32> {
    match stamp(bytes) {
        Stamp::Version(v) if v > supported => Some(v),
        _ => None,
    }
}

/// `bytes` are a JSON object of an older version than `current`, the only one
/// this build reads, or of none.
pub fn older_than(bytes: &[u8], current: u32) -> bool {
    match stamp(bytes) {
        Stamp::Unversioned => true,
        Stamp::Version(v) => v < current,
        Stamp::Unreadable => false,
    }
}

/// Where the copy of a newer file goes: `settings.json` of schema 3 is kept as
/// `settings.json.newer-3.bak` beside it.
pub fn backup_path(path: &Path, found: u32) -> PathBuf {
    let mut name = path.file_name().unwrap_or_default().to_os_string();
    name.push(format!(".newer-{found}.bak"));
    path.with_file_name(name)
}

/// Where the copy of an unreadable file goes: `settings.json` is kept as
/// `settings.json.unreadable-<12 hex digits of its SHA-256>.bak` beside it.
pub fn unreadable_path(path: &Path, bytes: &[u8]) -> PathBuf {
    let mut name = path.file_name().unwrap_or_default().to_os_string();
    name.push(format!(".unreadable-{}.bak", &crate::sha256_hex(bytes)[..12]));
    path.with_file_name(name)
}

/// Call before writing the per-user file at `path`, which this build reads up
/// to `supported`. If the file on disk is newer, copy it aside once (see the
/// module docs). Returns the copy's path when this call made it. An error means
/// the copy could not be made, and the file must not be overwritten.
///
/// A file that is not a JSON object is copied aside too. Use
/// [`before_overwrite_checked`] where the caller can also tell that an object
/// has fields it cannot read.
pub fn before_overwrite(path: &Path, supported: u32) -> io::Result<Option<PathBuf>> {
    before_overwrite_checked(path, supported, |_| true)
}

/// As [`before_overwrite`], and a file `usable` refuses is copied aside as
/// unreadable. `usable` is given the bytes of a JSON object that is not newer
/// than `supported`. An empty file holds nothing to keep.
pub fn before_overwrite_checked(path: &Path, supported: u32, usable: impl FnOnce(&[u8]) -> bool) -> io::Result<Option<PathBuf>> {
    let bytes = match std::fs::read(path) {
        Ok(b) => b,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e),
    };
    let copy = match stamp(&bytes) {
        Stamp::Version(found) if found > supported => backup_path(path, found),
        Stamp::Unreadable if bytes.iter().all(u8::is_ascii_whitespace) => return Ok(None),
        Stamp::Unreadable => unreadable_path(path, &bytes),
        _ if usable(&bytes) => return Ok(None),
        _ => unreadable_path(path, &bytes),
    };
    if copy.exists() {
        return Ok(None);
    }
    // Whole or not at all: a half-written copy would later pass for the kept file.
    crate::atomic_write(&copy, &bytes)?;
    Ok(Some(copy))
}

/// `value` (a JSON object) with `schemaVersion` set to `version`.
pub fn stamped(mut value: Value, version: u32) -> Value {
    if let Value::Object(map) = &mut value {
        map.insert("schemaVersion".into(), version.into());
    }
    value
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp() -> PathBuf {
        let dir = std::env::temp_dir().join(format!("le-userfile-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn stamps_are_read() {
        assert_eq!(stamp(b"{}"), Stamp::Unversioned);
        assert_eq!(stamp(br#"{"schemaVersion":0}"#), Stamp::Unversioned);
        assert_eq!(stamp(br#"{"schemaVersion":4}"#), Stamp::Version(4));
        assert_eq!(stamp(b"nope"), Stamp::Unreadable);
        assert_eq!(stamp(b"[1]"), Stamp::Unreadable);
        assert_eq!(newer_than(br#"{"schemaVersion":4}"#, 3), Some(4));
        assert_eq!(newer_than(br#"{"schemaVersion":3}"#, 3), None);
        assert_eq!(newer_than(b"{}", 3), None);
    }

    #[test]
    fn a_file_without_the_current_number_is_older() {
        for (bytes, older) in [
            (&b"{}"[..], true),
            (br#"{"schemaVersion":0}"#, true),
            (br#"{"schemaVersion":1}"#, true),
            (br#"{"schemaVersion":2}"#, false),
            (br#"{"schemaVersion":3}"#, false),
            (b"nope", false),
        ] {
            assert_eq!(older_than(bytes, 2), older, "{}", String::from_utf8_lossy(bytes));
        }
    }

    #[test]
    fn a_newer_file_is_copied_aside_once() {
        let dir = temp();
        let file = dir.join("settings.json");
        assert_eq!(before_overwrite(&file, 1).unwrap(), None, "nothing to copy yet");
        std::fs::write(&file, br#"{"schemaVersion":7,"x":1}"#).unwrap();
        let copy = before_overwrite(&file, 1).unwrap().expect("copied");
        assert_eq!(copy, dir.join("settings.json.newer-7.bak"));
        assert_eq!(std::fs::read(&copy).unwrap(), br#"{"schemaVersion":7,"x":1}"#);
        // The file is then overwritten by this build; a second call copies nothing.
        std::fs::write(&file, br#"{"schemaVersion":1}"#).unwrap();
        assert_eq!(before_overwrite(&file, 1).unwrap(), None);
        // A later newer file does not replace the first copy.
        std::fs::write(&file, br#"{"schemaVersion":7,"x":2}"#).unwrap();
        assert_eq!(before_overwrite(&file, 1).unwrap(), None);
        assert_eq!(std::fs::read(&copy).unwrap(), br#"{"schemaVersion":7,"x":1}"#);
        // A file with no version, or the current one, is not copied.
        std::fs::write(&file, b"{}").unwrap();
        assert_eq!(before_overwrite(&file, 1).unwrap(), None);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn an_unreadable_file_is_copied_aside_by_its_contents_before_it_is_overwritten() {
        let dir = temp();
        let file = dir.join("settings.json");
        for empty in ["", " \n"] {
            std::fs::write(&file, empty).unwrap();
            assert_eq!(before_overwrite(&file, 1).unwrap(), None, "nothing to keep");
        }
        std::fs::write(&file, b"{\"theme\": tru").unwrap();
        let copy = before_overwrite(&file, 1).unwrap().expect("copied");
        assert_eq!(copy, unreadable_path(&file, b"{\"theme\": tru"));
        assert!(copy.file_name().unwrap().to_string_lossy().starts_with("settings.json.unreadable-"));
        assert_eq!(std::fs::read(&copy).unwrap(), b"{\"theme\": tru");
        assert_eq!(before_overwrite(&file, 1).unwrap(), None, "the same bytes are kept once");
        // Different damage gets its own copy, and the first one stays.
        std::fs::write(&file, b"[1]").unwrap();
        let second = before_overwrite(&file, 1).unwrap().expect("copied");
        assert_ne!(second, copy);
        assert_eq!(std::fs::read(&copy).unwrap(), b"{\"theme\": tru");
        // An object the caller cannot use is unreadable too; one it can use is left alone.
        let wrong = br#"{"blocked":"all"}"#;
        std::fs::write(&file, wrong).unwrap();
        assert_eq!(before_overwrite(&file, 1).unwrap(), None);
        assert_eq!(before_overwrite_checked(&file, 1, |_| true).unwrap(), None);
        let third = before_overwrite_checked(&file, 1, |_| false).unwrap().expect("copied");
        assert_eq!(std::fs::read(&third).unwrap(), wrong);
        // A newer file keeps its own rule and is not judged by the caller.
        std::fs::write(&file, br#"{"schemaVersion":9}"#).unwrap();
        assert_eq!(before_overwrite_checked(&file, 1, |_| false).unwrap(), Some(backup_path(&file, 9)));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn stamping_sets_the_version() {
        assert_eq!(stamped(serde_json::json!({"a": 1}), 2), serde_json::json!({"a": 1, "schemaVersion": 2}));
    }
}
