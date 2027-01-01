//! Writing the ZIP of a project pack, for the reader in
//! [`crate::project::zip_open::archive`] and for any other ZIP tool.
//!
//! Only what that reader takes is written: Deflate, no ZIP64, no folder
//! entries, names in UTF-8 with `/`. A file is streamed and never held whole:
//! its header goes out with blanks, the compressed data behind it, and then
//! the header is filled in with the CRC and the sizes, which every reader
//! finds again in the list at the end.

use std::fs::{self, File, OpenOptions};
use std::io::{self, BufWriter, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

use le_core::project::fsio::sync_dir;
use le_core::project::ltpack::{MANIFEST, Staged};

pub(crate) const STOPPED: &str = "Stopped.";
const TOO_LARGE: &str = "The project is too large for one file.";

/// "Version 2.0": Deflate and nothing newer.
const VERSION: u16 = 20;
/// Names are UTF-8.
const FLAGS: u16 = 0x0800;
const DEFLATE: u16 = 8;

/// One file already written, for the list at the end.
struct Listed {
    name: String,
    crc: u32,
    packed: u32,
    size: u32,
    /// Where its header starts.
    at: u32,
}

struct ZipWriter<W: Write + Seek> {
    out: W,
    listed: Vec<Listed>,
    /// The time and date every entry carries, in the form a ZIP holds.
    stamp: (u16, u16),
}

fn failed(e: io::Error) -> String {
    format!("The file could not be written: {e}")
}

fn fits(n: u64) -> Result<u32, String> {
    // The largest value means "look in the ZIP64 record", which is not written.
    u32::try_from(n).ok().filter(|n| *n != u32::MAX).ok_or_else(|| TOO_LARGE.into())
}

impl<W: Write + Seek> ZipWriter<W> {
    fn new(out: W, stamp: (u16, u16)) -> Self {
        Self { out, listed: Vec::new(), stamp }
    }

    /// What a file's header and its line in the list share, from the version
    /// needed to the length of the extra field.
    fn common(&self, entry: &Listed) -> Vec<u8> {
        let mut b = Vec::with_capacity(26);
        for v in [VERSION, FLAGS, DEFLATE, self.stamp.0, self.stamp.1] {
            b.extend(v.to_le_bytes());
        }
        for v in [entry.crc, entry.packed, entry.size] {
            b.extend(v.to_le_bytes());
        }
        b.extend((entry.name.len() as u16).to_le_bytes());
        b.extend(0u16.to_le_bytes());
        b
    }

    /// Add one file, read from `from` to its end.
    fn add(&mut self, name: &str, from: &mut dyn Read, stop: &AtomicBool) -> Result<(), String> {
        if name.len() > usize::from(u16::MAX) {
            return Err(format!("{name}: the name is too long for a ZIP."));
        }
        let at = self.out.stream_position().map_err(failed)?;
        let mut entry = Listed { name: name.to_owned(), crc: 0, packed: 0, size: 0, at: fits(at)? };
        let header = self.common(&entry);
        self.out
            .write_all(b"PK\x03\x04")
            .and_then(|_| self.out.write_all(&header))
            .and_then(|_| self.out.write_all(name.as_bytes()))
            .map_err(failed)?;
        let data = self.out.stream_position().map_err(failed)?;
        let mut packer = flate2::write::DeflateEncoder::new(&mut self.out, flate2::Compression::default());
        let mut crc = crc32fast::Hasher::new();
        let mut chunk = vec![0; 64 * 1024];
        let mut size = 0u64;
        loop {
            if stop.load(Ordering::Acquire) {
                return Err(STOPPED.into());
            }
            let n = from.read(&mut chunk).map_err(|e| format!("{name}: {e}"))?;
            if n == 0 {
                break;
            }
            size += n as u64;
            crc.update(&chunk[..n]);
            packer.write_all(&chunk[..n]).map_err(failed)?;
        }
        packer.finish().map_err(failed)?;
        let end = self.out.stream_position().map_err(failed)?;
        fits(end)?;
        entry.crc = crc.finalize();
        entry.packed = fits(end - data)?;
        entry.size = fits(size)?;
        // The CRC and the sizes start 14 bytes into the header.
        let filled = self.common(&entry);
        self.out
            .seek(SeekFrom::Start(at + 14))
            .and_then(|_| self.out.write_all(&filled[10..22]))
            .and_then(|_| self.out.seek(SeekFrom::Start(end)))
            .map_err(failed)?;
        self.listed.push(entry);
        Ok(())
    }

    /// Write the list of files and the end record.
    fn finish(mut self) -> Result<W, String> {
        let count = u16::try_from(self.listed.len()).ok().filter(|n| *n != u16::MAX).ok_or(TOO_LARGE)?;
        let start = self.out.stream_position().map_err(failed)?;
        for entry in &self.listed {
            let mut line = b"PK\x01\x02".to_vec();
            // Made by: the same version, on no particular system.
            line.extend(VERSION.to_le_bytes());
            line.extend(self.common(entry));
            // No comment, first disk, no attributes inside or outside.
            line.extend([0; 10]);
            line.extend(entry.at.to_le_bytes());
            line.extend(entry.name.as_bytes());
            self.out.write_all(&line).map_err(failed)?;
        }
        let end = self.out.stream_position().map_err(failed)?;
        let mut record = b"PK\x05\x06\0\0\0\0".to_vec();
        record.extend(count.to_le_bytes());
        record.extend(count.to_le_bytes());
        record.extend(fits(end - start)?.to_le_bytes());
        record.extend(fits(start)?.to_le_bytes());
        record.extend(0u16.to_le_bytes());
        self.out.write_all(&record).and_then(|_| self.out.flush()).map_err(failed)?;
        Ok(self.out)
    }
}

/// `2026-12-31T18:04:11Z` as the time and date a ZIP holds. Anything else,
/// and a year a ZIP cannot hold, becomes the first day it can.
fn stamp(utc: &str) -> (u16, u16) {
    let n = |at: std::ops::Range<usize>| utc.get(at).and_then(|s| s.parse::<u16>().ok());
    match (n(0..4), n(5..7), n(8..10), n(11..13), n(14..16), n(17..19)) {
        (Some(y @ 1980..=2107), Some(mo @ 1..=12), Some(d @ 1..=31), Some(h @ 0..=23), Some(mi @ 0..=59), Some(s @ 0..=59)) => {
            ((h << 11) | (mi << 5) | (s / 2), ((y - 1980) << 9) | (mo << 5) | d)
        }
        _ => (0, (1 << 5) | 1),
    }
}

/// The half-written file, removed unless it was renamed into place.
struct Unfinished(Option<PathBuf>);

impl Drop for Unfinished {
    fn drop(&mut self) {
        if let Some(path) = &self.0 {
            let _ = fs::remove_file(path);
        }
    }
}

/// Write the staged project to `to` as a pack: the manifest first, then every
/// file it lists under the project's folder. A temporary file beside `to` is
/// written, flushed to disk and only then renamed to `to`, so there is either
/// the whole pack or none. Returns the pack's size.
pub(crate) fn write_pack(staged: &Staged, to: &Path, stop: &AtomicBool) -> Result<u64, String> {
    let (Some(dir), Some(name)) = (to.parent(), to.file_name()) else { return Err("Choose a file name for the pack.".into()) };
    let temp = dir.join(format!(".{}.tmp-{}", name.to_string_lossy(), uuid::Uuid::new_v4().simple()));
    let file = OpenOptions::new().write(true).create_new(true).open(&temp).map_err(failed)?;
    let mut unfinished = Unfinished(Some(temp.clone()));
    let mut zip = ZipWriter::new(BufWriter::new(file), stamp(&staged.manifest.created_at));
    zip.add(MANIFEST, &mut &staged.manifest.to_bytes()?[..], stop)?;
    for f in &staged.manifest.files {
        let from = f.path.split('/').fold(staged.folder.clone(), |path, part| path.join(part));
        let mut file = File::open(&from).map_err(|e| format!("{}: {e}", f.path))?;
        zip.add(&format!("{}/{}", staged.manifest.project_folder, f.path), &mut file, stop)?;
    }
    let file = zip.finish()?.into_inner().map_err(|e| failed(e.into_error()))?;
    file.sync_all().map_err(failed)?;
    let len = file.metadata().map_err(failed)?.len();
    drop(file);
    if stop.load(Ordering::Acquire) {
        return Err(STOPPED.into());
    }
    fs::rename(&temp, to).map_err(failed)?;
    unfinished.0 = None;
    // The pack is in place; a rename that could not be flushed is not a failure to report.
    let _ = sync_dir(dir);
    Ok(len)
}
