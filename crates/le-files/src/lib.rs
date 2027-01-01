//! Small file helpers shared by the editor and the Analyser: crash-safe
//! writes, SHA-256 and hex, the per-user configuration folder and the version
//! rule for per-user files ([`userfile`]).
//!
//! It sits below `le-core` and depends on no other workspace crate, so the
//! Analyser can use it without taking in the editor's core.

use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};

use sha2::{Digest, Sha256};

pub mod userfile;

/// Write `bytes` to `path` so that a crash leaves either the old file or the
/// new one, never a mix: write a temporary file beside it, flush it to disk,
/// then rename it over the target.
pub fn atomic_write(path: &Path, bytes: &[u8]) -> io::Result<()> {
    StagedWrite::prepare(path, bytes)?.publish()
}

/// A same-directory replacement. Independent files can be flushed in
/// parallel, then published one at a time in the order the caller needs.
pub struct StagedWrite {
    path: PathBuf,
    temp: Option<PathBuf>,
    durable: bool,
}

impl StagedWrite {
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Write `bytes` to a new temporary file beside `path` and flush it to disk.
    pub fn prepare(path: &Path, bytes: &[u8]) -> io::Result<Self> {
        Self::write(path, bytes, true)
    }

    /// As [`Self::prepare`] for a disposable cache entry: nothing is flushed,
    /// so a power loss can cost the entry but never leaves half of it.
    pub fn prepare_cache(path: &Path, bytes: &[u8]) -> io::Result<Self> {
        Self::write(path, bytes, false)
    }

    fn write(path: &Path, bytes: &[u8], durable: bool) -> io::Result<Self> {
        let dir = path.parent().ok_or_else(|| io::Error::other("no parent folder"))?;
        let name = path.file_name().ok_or_else(|| io::Error::other("no file name"))?.to_string_lossy();
        let temp = dir.join(format!(".{name}.tmp-{}", uuid::Uuid::new_v4().simple()));
        let mut file = OpenOptions::new().write(true).create_new(true).open(&temp)?;
        let staged = Self { path: path.to_owned(), temp: Some(temp), durable };
        let result = file.write_all(bytes).and_then(|()| if durable { file.sync_all() } else { Ok(()) });
        drop(file);
        result?;
        Ok(staged)
    }

    /// Rename the temporary file over the target. Dropping a staged write
    /// that was not published removes its temporary file.
    pub fn publish(mut self) -> io::Result<()> {
        fs::rename(self.temp.as_ref().expect("unpublished file"), &self.path)?;
        self.temp = None;
        if self.durable {
            sync_dir(self.path.parent().expect("validated parent"))?;
        }
        Ok(())
    }
}

impl Drop for StagedWrite {
    fn drop(&mut self) {
        if let Some(temp) = &self.temp {
            let _ = fs::remove_file(temp);
        }
    }
}

/// Make a rename durable. Windows has no directory handle to flush; NTFS
/// journals the rename itself.
pub fn sync_dir(dir: &Path) -> io::Result<()> {
    #[cfg(unix)]
    fs::File::open(dir)?.sync_all()?;
    #[cfg(not(unix))]
    let _ = dir;
    Ok(())
}

/// Leftover temporary files from an interrupted [`atomic_write`]
/// (`.<name>.tmp-<id>`). They are never read.
pub fn is_temp_name(name: &str) -> bool {
    name.starts_with('.') && name.contains(".tmp-")
}

/// The SHA-256 of `bytes` as lowercase hex.
pub fn sha256_hex(bytes: &[u8]) -> String {
    hex(&Sha256::digest(bytes))
}

/// `bytes` as lowercase hex, with no separators.
pub fn hex(bytes: &[u8]) -> String {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    let mut s = String::with_capacity(bytes.len() * 2);
    for &b in bytes {
        s.push(DIGITS[(b >> 4) as usize] as char);
        s.push(DIGITS[(b & 15) as usize] as char);
    }
    s
}

/// The bytes of an even number of hex digits in either case.
pub fn unhex(s: &str) -> Option<Vec<u8>> {
    if !s.len().is_multiple_of(2) || !s.bytes().all(|c| c.is_ascii_hexdigit()) {
        return None;
    }
    (0..s.len()).step_by(2).map(|i| u8::from_str_radix(&s[i..i + 2], 16).ok()).collect()
}

/// The per-user configuration folder called `name` (`xdg_name` on Linux):
/// under `%APPDATA%` on Windows, `~/Library/Application Support` on macOS,
/// and `$XDG_CONFIG_HOME` or `~/.config` elsewhere. An empty variable counts
/// as unset.
pub fn config_dir_named(name: &str, xdg_name: &str) -> Option<PathBuf> {
    let env = |k: &str| std::env::var_os(k).filter(|v| !v.is_empty()).map(PathBuf::from);
    if cfg!(windows) {
        env("APPDATA").map(|p| p.join(name))
    } else if cfg!(target_os = "macos") {
        env("HOME").map(|p| p.join("Library/Application Support").join(name))
    } else {
        env("XDG_CONFIG_HOME").or_else(|| env("HOME").map(|h| h.join(".config"))).map(|p| p.join(xdg_name))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hex_round_trips_and_rejects_junk() {
        assert_eq!(hex(&[0x00, 0xAB, 0xFF]), "00abff");
        assert_eq!(unhex("00abFF"), Some(vec![0x00, 0xAB, 0xFF]));
        assert_eq!(unhex(""), Some(vec![]));
        assert_eq!(unhex("abc"), None);
        assert_eq!(unhex("+1"), None);
        assert_eq!(unhex("zz"), None);
    }

    #[test]
    fn a_write_replaces_the_file_and_leaves_no_temporary_file() {
        let dir = std::env::temp_dir().join(format!("le-files-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&dir).unwrap();
        let file = dir.join("settings.json");
        atomic_write(&file, b"one").unwrap();
        atomic_write(&file, b"two").unwrap();
        drop(StagedWrite::prepare(&file, b"three").unwrap());
        assert_eq!(fs::read(&file).unwrap(), b"two");
        let names: Vec<_> = fs::read_dir(&dir).unwrap().map(|e| e.unwrap().file_name()).collect();
        assert_eq!(names, ["settings.json"]);
        assert!(is_temp_name(".settings.json.tmp-0123abcd") && !is_temp_name("settings.json"));
        let _ = fs::remove_dir_all(&dir);
    }
}
