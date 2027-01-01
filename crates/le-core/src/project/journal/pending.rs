//! Recovery for a flush containing a multi-range edit. The journal itself is
//! always ordinary v1 text. Before touching it publish the intended lines with
//! a trailer binding them to their exact starting point and journal contents.
//! Keep the marker until the journal is durable. Only a writer which has also
//! checked the before-bytes of every record may complete an interrupted append.

use std::fs::{self, File};
use std::io::{self, Read, Seek, Write};
use std::path::{Path, PathBuf};

use sha2::{Digest, Sha256};

use crate::limits::MAX_JOURNAL_BYTES;
use crate::project::fsio::{self, Fingerprint};

const TAG: &[u8; 4] = b"LTJ1";
const TRAILER: usize = TAG.len() + 8 + 32;

fn path(journal: &Path) -> PathBuf {
    journal.with_extension("pending")
}

fn conflict() -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidData,
        "interrupted edit: journal.pending and journal do not agree or changed during recovery. Keep both files for review",
    )
}

fn exists(journal: &Path) -> io::Result<bool> {
    match fs::symlink_metadata(path(journal)) {
        Ok(_) => Ok(true),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(e),
    }
}

pub(super) fn require_absent(journal: &Path) -> io::Result<()> {
    if exists(journal)? {
        return Err(conflict());
    }
    Ok(())
}

fn read(journal: &Path) -> io::Result<Vec<u8>> {
    let root = journal.parent().ok_or_else(conflict)?;
    fsio::read_confined(root, &path(journal), MAX_JOURNAL_BYTES + TRAILER as u64)
        .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, format!("cannot read interrupted edit journal.pending: {e}")))
}

fn seal(completed: &Sha256, start: u64) -> [u8; 32] {
    completed.clone().chain_update(TAG).chain_update(start.to_le_bytes()).finalize().into()
}

pub(super) struct Marker(Fingerprint);

impl Marker {
    pub(super) fn stage(journal: &Path, start: u64, lines: &mut Vec<u8>, completed: &Sha256) -> io::Result<Self> {
        require_absent(journal)?;
        let len = lines.len();
        lines.reserve_exact(TRAILER);
        lines.extend_from_slice(TAG);
        lines.extend_from_slice(&start.to_le_bytes());
        lines.extend_from_slice(&seal(completed, start));
        let marker = Self(Fingerprint::of(lines));
        fsio::atomic_write(&path(journal), lines)?;
        lines.truncate(len);
        Ok(marker)
    }

    fn checked_bytes(&self, journal: &Path) -> io::Result<Vec<u8>> {
        let bytes = read(journal)?;
        if Fingerprint::of(&bytes) != self.0 {
            return Err(conflict());
        }
        Ok(bytes)
    }

    pub(super) fn clear(self, journal: &Path) -> io::Result<()> {
        self.checked_bytes(journal)?;
        fs::remove_file(path(journal))?;
        fsio::sync_dir(journal.parent().ok_or_else(conflict)?)
    }
}

/// No disk writes during inspection. The caller parses the resulting bytes
/// with the ordinary v1 parser and checks all records against the base.
pub(super) struct Recovery {
    marker: Marker,
    observed: [u8; 32],
    missing: usize,
}

impl Recovery {
    pub(super) fn inspect(journal: &Path, bytes: &mut Vec<u8>) -> io::Result<Option<Self>> {
        if !exists(journal)? {
            // A live writer might have finished and removed its marker while
            // a read-only open captured an intermediate journal length.
            if fs::metadata(journal).map_err(|_| conflict())?.len() != bytes.len() as u64 {
                return Err(conflict());
            }
            return Ok(None);
        }
        let marker = read(journal)?;
        let (lines, trailer) = marker.split_at(marker.len().checked_sub(TRAILER).ok_or_else(conflict)?);
        let start = u64::from_le_bytes(trailer[4..12].try_into().unwrap());
        if !trailer.starts_with(TAG)
            || start == 0
            || start > bytes.len() as u64
            || start + lines.len() as u64 > MAX_JOURNAL_BYTES
            || bytes[start as usize - 1] != b'\n'
            || !lines.ends_with(b"\n")
            || !lines[..lines.len() - 1].contains(&b'\n')
            || !lines.starts_with(&bytes[start as usize..])
        {
            return Err(conflict());
        }
        let observed = Sha256::digest(&*bytes).into();
        let remaining = &lines[bytes.len() - start as usize..];
        bytes.reserve_exact(remaining.len());
        bytes.extend_from_slice(remaining);
        if seal(&Sha256::new_with_prefix(bytes), start) != trailer[12..] {
            return Err(conflict());
        }
        Ok(Some(Self { marker: Marker(Fingerprint::of(&marker)), observed, missing: remaining.len() }))
    }

    /// Check both files again at the point of publication. Never replace or
    /// truncate a prefix. If interrupted, the next open can repeat this step.
    pub(super) fn finish(self, journal: &Path, file: &mut File) -> io::Result<()> {
        let marker = self.marker.checked_bytes(journal)?;
        let mut current = Sha256::new();
        file.rewind()?;
        io::copy(&mut file.take(MAX_JOURNAL_BYTES + 1), &mut current)?;
        let digest: [u8; 32] = current.finalize().into();
        if digest != self.observed {
            return Err(conflict());
        }
        let end = marker.len() - TRAILER;
        file.write_all(&marker[end - self.missing..end])?;
        drop(marker);
        file.sync_all()?;
        self.marker.clear(journal)
    }
}

#[cfg(test)]
mod tests;
