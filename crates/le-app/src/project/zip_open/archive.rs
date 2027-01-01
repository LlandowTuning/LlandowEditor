//! Reading a ZIP the user did not necessarily make, into an empty temporary
//! folder.
//!
//! The list of files at the end of the ZIP (the central directory) is read and
//! judged whole first: a name that would leave the folder, a password, too many
//! or too large files refuse the ZIP before anything is written. Then each file
//! is unpacked, never past the size the list gave for it, and checked against
//! its CRC. A ZIP inside the ZIP is one more file.

use std::collections::HashSet;
use std::fs::{self, File};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};

use le_core::limits::{MAX_ZIP_DIRECTORY_BYTES, MAX_ZIP_ENTRIES, MAX_ZIP_ENTRY_BYTES, MAX_ZIP_TOTAL_BYTES};

const DAMAGED: &str = "This ZIP is damaged, or it is not a ZIP file.";
const LOCKED: &str = "This ZIP is password protected. Unpack it yourself, then open the files.";
const ZIP64: &str = "This ZIP is in the ZIP64 format, which is not read. Unpack it yourself, then open the files.";
const STOPPED: &str = "Stopped.";

/// The end record without its comment.
const END_LEN: usize = 22;
/// A file's record in the central directory, without name, extra and comment.
const CENTRAL_LEN: usize = 46;
/// A file's record before its data, without name and extra.
const LOCAL_LEN: usize = 30;
/// Folders inside folders: more than a project or a set of reads needs.
const MAX_DEPTH: usize = 16;

/// One file or folder of the ZIP.
struct Member {
    /// Its path inside the ZIP, with `/`, judged safe.
    name: String,
    folder: bool,
    stored: bool,
    crc: u32,
    packed: u64,
    size: u64,
    /// Where its local header starts.
    at: u64,
}

fn u16_at(b: &[u8], i: usize) -> u16 {
    u16::from_le_bytes([b[i], b[i + 1]])
}

fn u32_at(b: &[u8], i: usize) -> u32 {
    u32::from_le_bytes([b[i], b[i + 1], b[i + 2], b[i + 3]])
}

fn read_at(file: &mut File, at: u64, len: usize) -> Result<Vec<u8>, String> {
    let mut out = vec![0; len];
    file.seek(SeekFrom::Start(at)).and_then(|_| file.read_exact(&mut out)).map_err(|_| DAMAGED)?;
    Ok(out)
}

/// The list of files, every one judged. Nothing has been written when this
/// refuses.
fn directory(file: &mut File) -> Result<Vec<Member>, String> {
    let len = file.metadata().map_err(|e| e.to_string())?.len();
    // The end record is last, followed only by a comment of at most 64 KiB.
    let tail_len = len.min((END_LEN + usize::from(u16::MAX)) as u64);
    let tail = read_at(file, len - tail_len, tail_len as usize)?;
    let end = (0..=tail.len().checked_sub(END_LEN).ok_or(DAMAGED)?)
        .rev()
        .find(|&i| tail[i..].starts_with(b"PK\x05\x06") && usize::from(u16_at(&tail, i + 20)) == tail.len() - i - END_LEN)
        .ok_or(DAMAGED)?;
    let record = &tail[end..];
    let count = u16_at(record, 10);
    let (size, start) = (u32_at(record, 12), u32_at(record, 16));
    if count == u16::MAX || size == u32::MAX || start == u32::MAX {
        return Err(ZIP64.into());
    }
    let (size, start) = (u64::from(size), u64::from(start));
    if u16_at(record, 4) != 0 || u16_at(record, 6) != 0 || u16_at(record, 8) != count {
        return Err(DAMAGED.into());
    }
    if usize::from(count) > MAX_ZIP_ENTRIES {
        return Err(format!("This ZIP holds more than {MAX_ZIP_ENTRIES} files."));
    }
    if size > MAX_ZIP_DIRECTORY_BYTES {
        return Err("This ZIP's list of files is too large to read.".into());
    }
    if start + size > len - tail_len + end as u64 {
        return Err(DAMAGED.into());
    }
    let list = read_at(file, start, size as usize)?;
    let mut rest = &list[..];
    let mut members = Vec::with_capacity(count.into());
    let mut names = Names::default();
    let mut total = 0u64;
    for _ in 0..count {
        let head = rest.get(..CENTRAL_LEN).filter(|h| h.starts_with(b"PK\x01\x02")).ok_or(DAMAGED)?;
        let flags = u16_at(head, 8);
        let method = u16_at(head, 10);
        let (packed, unpacked, at) = (u32_at(head, 20), u32_at(head, 24), u32_at(head, 42));
        let name_len = usize::from(u16_at(head, 28));
        let record = CENTRAL_LEN + name_len + usize::from(u16_at(head, 30)) + usize::from(u16_at(head, 32));
        let raw = rest.get(CENTRAL_LEN..CENTRAL_LEN + name_len).ok_or(DAMAGED)?;
        let (name, folder) = safe_path(&decode_name(raw, flags & 0x800 != 0)?)?;
        // Bit 0 is encryption, bit 6 the strong kind; 99 is AES.
        if flags & 0x41 != 0 || method == 99 {
            return Err(LOCKED.into());
        }
        if packed == u32::MAX || unpacked == u32::MAX || at == u32::MAX {
            return Err(ZIP64.into());
        }
        // Made on Unix, and a symbolic link there.
        if head[5] == 3 && (u32_at(head, 38) >> 16) & 0o170_000 == 0o120_000 {
            return Err(format!("This ZIP holds a link ({}). Nothing was unpacked.", shown(&name)));
        }
        let size = u64::from(unpacked);
        if size > MAX_ZIP_ENTRY_BYTES {
            return Err(format!("This ZIP holds a file larger than {} MiB ({}).", MAX_ZIP_ENTRY_BYTES >> 20, shown(&name)));
        }
        total += size;
        if total > MAX_ZIP_TOTAL_BYTES {
            return Err(format!("This ZIP unpacks to more than {} GiB.", MAX_ZIP_TOTAL_BYTES >> 30));
        }
        // Store and Deflate are what Windows, macOS and the usual tools write.
        if !folder && method != 0 && method != 8 {
            return Err("This ZIP is compressed in a way that is not read. Unpack it yourself, then open the files.".into());
        }
        // `.` alone names the folder itself.
        if !name.is_empty() {
            names.add(&name, folder)?;
            members.push(Member { name, folder, stored: method == 0, crc: u32_at(head, 16), packed: packed.into(), size, at: at.into() });
        }
        rest = rest.get(record..).ok_or(DAMAGED)?;
    }
    if members.iter().all(|m| m.folder) {
        return Err("This ZIP is empty.".into());
    }
    Ok(members)
}

/// UTF-8, or else the old PC code page 437 that Windows Explorer writes names
/// with accented letters in.
fn decode_name(raw: &[u8], utf8: bool) -> Result<String, String> {
    const HIGH: &str = "ÇüéâäàåçêëèïîìÄÅÉæÆôöòûùÿÖÜ¢£¥₧ƒáíóúñÑªº¿⌐¬½¼¡«»░▒▓│┤╡╢╖╕╣║╗╝╜╛┐└┴┬├─┼╞╟╚╔╩╦╠═╬╧╨╤╥╙╘╒╓╫╪┘┌█▄▌▐▀αßΓπΣσµτΦΘΩδ∞φε∩≡±≥≤⌠⌡÷≈°∙·√ⁿ²■\u{a0}";
    match std::str::from_utf8(raw) {
        Ok(name) => Ok(name.to_owned()),
        Err(_) if utf8 => Err(DAMAGED.into()),
        Err(_) => Ok(raw
            .iter()
            .map(|&b| if b.is_ascii() { char::from(b) } else { HIGH.chars().nth(usize::from(b - 0x80)).unwrap_or('_') })
            .collect()),
    }
}

/// A name as a message can hold it.
fn shown(name: &str) -> String {
    name.chars().take(80).map(|c| if c.is_control() { '?' } else { c }).collect()
}

/// The path to unpack `name` to, inside the folder, and whether it is a folder.
/// Some Windows tools write `\` for the separator, so it counts as one.
fn safe_path(name: &str) -> Result<(String, bool), String> {
    let path = name.replace('\\', "/");
    let outside = || format!("This ZIP holds a path that leads outside its folder ({}). Nothing was unpacked.", shown(name));
    let unusable = || format!("This ZIP holds a name Windows cannot keep ({}). Nothing was unpacked.", shown(name));
    let drive = path.as_bytes().get(1) == Some(&b':');
    if path.starts_with('/') || drive || path.split('/').any(|part| part == "..") {
        return Err(outside());
    }
    let folder = path.ends_with('/');
    let mut parts = Vec::new();
    for part in path.strip_suffix('/').unwrap_or(&path).split('/') {
        if part == "." {
            continue;
        }
        le_core::project::check_file_name(part).map_err(|_| unusable())?;
        parts.push(part);
    }
    if parts.len() > MAX_DEPTH {
        return Err(unusable());
    }
    Ok((parts.join("/"), folder))
}

/// The names seen, without regard to case as Windows has it, so that no file
/// is written over another.
#[derive(Default)]
struct Names {
    files: HashSet<String>,
    folders: HashSet<String>,
}

impl Names {
    fn add(&mut self, name: &str, folder: bool) -> Result<(), String> {
        let twice = || format!("This ZIP holds the same name twice ({}). Nothing was unpacked.", shown(name));
        let lower = name.to_lowercase();
        for (i, _) in lower.match_indices('/') {
            if self.files.contains(&lower[..i]) {
                return Err(twice());
            }
            self.folders.insert(lower[..i].to_owned());
        }
        if folder {
            if self.files.contains(&lower) {
                return Err(twice());
            }
            self.folders.insert(lower);
        } else if self.folders.contains(&lower) || !self.files.insert(lower) {
            return Err(twice());
        }
        Ok(())
    }
}

/// Unpack one file to `to`, which must not exist yet.
fn extract(file: &mut File, m: &Member, to: &Path, stop: &AtomicBool) -> Result<(), String> {
    let head = read_at(file, m.at, LOCAL_LEN)?;
    if !head.starts_with(b"PK\x03\x04") {
        return Err(DAMAGED.into());
    }
    let data = m.at + (LOCAL_LEN + usize::from(u16_at(&head, 26)) + usize::from(u16_at(&head, 28))) as u64;
    file.seek(SeekFrom::Start(data)).map_err(|_| DAMAGED)?;
    let packed = file.take(m.packed);
    let mut from: Box<dyn Read + '_> = if m.stored { Box::new(packed) } else { Box::new(flate2::read::DeflateDecoder::new(packed)) };
    let failed = |e: std::io::Error| format!("The ZIP could not be unpacked: {e}");
    let mut out = File::create_new(to).map_err(failed)?;
    let mut chunk = vec![0; 64 * 1024];
    let mut crc = crc32fast::Hasher::new();
    let mut written = 0u64;
    loop {
        if stop.load(Ordering::Acquire) {
            return Err(STOPPED.into());
        }
        let n = from.read(&mut chunk).map_err(|_| DAMAGED)?;
        if n == 0 {
            break;
        }
        written += n as u64;
        // The limits were checked against the claimed size: never pass it.
        if written > m.size {
            return Err(DAMAGED.into());
        }
        crc.update(&chunk[..n]);
        out.write_all(&chunk[..n]).map_err(failed)?;
    }
    if written != m.size || crc.finalize() != m.crc {
        return Err(DAMAGED.into());
    }
    Ok(())
}

/// Unpack every file of `zip` under `into`, an empty folder the caller owns and
/// removes whatever happens. Returns the files' paths inside the ZIP, in its
/// order. `stop` ends the work early.
pub(crate) fn unpack(zip: &Path, into: &Path, stop: &AtomicBool) -> Result<Vec<String>, String> {
    let mut file = File::open(zip).map_err(|e| format!("The ZIP cannot be read: {e}"))?;
    let members = directory(&mut file)?;
    let failed = |e: std::io::Error| format!("The ZIP could not be unpacked: {e}");
    let mut files = Vec::new();
    for m in members {
        if stop.load(Ordering::Acquire) {
            return Err(STOPPED.into());
        }
        let to = m.name.split('/').fold(into.to_path_buf(), |path, part| path.join(part));
        if m.folder {
            fs::create_dir_all(&to).map_err(failed)?;
            continue;
        }
        if let Some(parent) = to.parent() {
            fs::create_dir_all(parent).map_err(failed)?;
        }
        extract(&mut file, &m, &to, stop)?;
        files.push(m.name);
    }
    Ok(files)
}

#[cfg(test)]
pub(crate) mod tests;
