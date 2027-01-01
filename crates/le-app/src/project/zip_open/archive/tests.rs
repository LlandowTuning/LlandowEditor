use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;

use le_core::limits::{MAX_ZIP_DIRECTORY_BYTES, MAX_ZIP_ENTRIES, MAX_ZIP_ENTRY_BYTES, MAX_ZIP_TOTAL_BYTES};

use super::unpack;
use crate::services::extensions::tests::TempDir;

/// One entry of a ZIP made for a test. The defaults give an honest, deflated
/// file; a test changes one field to make the lie it wants.
#[derive(Clone)]
pub(crate) struct Entry {
    pub name: Vec<u8>,
    pub data: Vec<u8>,
    pub method: u16,
    pub flags: u16,
    /// The unpacked size the headers claim, when not the true one.
    pub claim: Option<u32>,
    pub crc: Option<u32>,
    /// Unix file type and permissions, for a link.
    pub unix_mode: u32,
}

pub(crate) fn entry(name: &str, data: &[u8]) -> Entry {
    Entry { name: name.as_bytes().to_vec(), data: data.to_vec(), method: 8, flags: 0x0800, claim: None, crc: None, unix_mode: 0 }
}

pub(crate) fn zip_bytes(entries: &[Entry]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut directory = Vec::new();
    for e in entries {
        let packed = if e.method == 8 {
            let mut z = flate2::write::DeflateEncoder::new(Vec::new(), flate2::Compression::default());
            z.write_all(&e.data).unwrap();
            z.finish().unwrap()
        } else {
            e.data.clone()
        };
        // Version, flags, method, time, date, CRC, both sizes, name length.
        let mut common = Vec::new();
        for v in [20, e.flags, e.method, 0, 33] {
            common.extend(v.to_le_bytes());
        }
        common.extend(e.crc.unwrap_or_else(|| crc32fast::hash(&e.data)).to_le_bytes());
        common.extend((packed.len() as u32).to_le_bytes());
        common.extend(e.claim.unwrap_or(e.data.len() as u32).to_le_bytes());
        common.extend((e.name.len() as u16).to_le_bytes());
        common.extend(0u16.to_le_bytes());
        let offset = out.len() as u32;
        out.extend(b"PK\x03\x04");
        out.extend(&common);
        out.extend(&e.name);
        out.extend(&packed);
        directory.extend(b"PK\x01\x02");
        directory.extend((if e.unix_mode == 0 { 20u16 } else { 0x0314 }).to_le_bytes());
        directory.extend(&common);
        directory.extend([0; 6]);
        directory.extend((e.unix_mode << 16).to_le_bytes());
        directory.extend(offset.to_le_bytes());
        directory.extend(&e.name);
    }
    let start = out.len() as u32;
    let count = entries.len() as u16;
    out.extend(&directory);
    out.extend(b"PK\x05\x06\0\0\0\0");
    out.extend(count.to_le_bytes());
    out.extend(count.to_le_bytes());
    out.extend((directory.len() as u32).to_le_bytes());
    out.extend(start.to_le_bytes());
    out.extend([0; 2]);
    out
}

/// A test folder holding `in.zip` and an empty `out`.
fn made(bytes: &[u8]) -> (TempDir, PathBuf, PathBuf) {
    let dir = TempDir::new("zip-read");
    let zip = dir.0.join("in.zip");
    let out = dir.0.join("out");
    std::fs::write(&zip, bytes).unwrap();
    std::fs::create_dir_all(&out).unwrap();
    (dir, zip, out)
}

fn run(zip: &Path, out: &Path) -> Result<Vec<String>, String> {
    unpack(zip, out, &AtomicBool::new(false))
}

fn files_under(dir: &Path) -> usize {
    std::fs::read_dir(dir).unwrap().flatten().map(|e| if e.path().is_dir() { files_under(&e.path()) } else { 1 }).sum()
}

/// The ZIP is refused with `words`, and nothing at all was written.
fn refused(entries: &[Entry], words: &str) {
    refused_bytes(&zip_bytes(entries), words);
}

fn refused_bytes(bytes: &[u8], words: &str) {
    let (dir, zip, out) = made(bytes);
    let why = run(&zip, &out).expect_err("the ZIP was accepted");
    assert!(why.contains(words), "{why}");
    assert_eq!(files_under(&dir.0), 1, "only the ZIP itself may be there");
}

/// A ZIP written by Python's zipfile: a deflated file in a folder and a stored
/// one with a UTF-8 name. The other tests use this module's own writer.
#[test]
fn a_zip_from_another_program_is_unpacked_byte_for_byte() {
    let hex = concat!(
        "504b0304140000000800000021504c7e365245000000000100000f00000072656164732f73746f636b2e62696e",
        "6360646266616563e7e0e4e2e6e1e5e3171014121611151397909492969195935750545256515553d7d0d4d2d6d1d5d33730",
        "343236313533b7b0b4b2b6b1b5b36718e2fa01",
        "504b03041400000800000000215086a6103605000000050000000b0000004772c3b6c39f652e74787468656c6c6f",
        "504b01021400140000000800000021504c7e365245000000000100000f000000000000000000000080010000000072656164732f73746f636b2e62696e",
        "504b010214001400000800000000215086a6103605000000050000000b00000000000000000000008001720000004772c3b6c39f652e747874",
        "504b0506000000000200020076000000a00000000000",
    );
    let (_dir, zip, out) = made(&::hex::decode(hex).unwrap());
    assert_eq!(run(&zip, &out).unwrap(), ["reads/stock.bin", "Größe.txt"]);
    let stock: Vec<u8> = (0..4).flat_map(|_| 0..64u8).collect();
    assert_eq!(std::fs::read(out.join("reads").join("stock.bin")).unwrap(), stock);
    assert_eq!(std::fs::read(out.join("Größe.txt")).unwrap(), b"hello");
}

#[test]
fn folders_backslashes_and_an_old_code_page_name_are_read() {
    let mut old = entry("x", b"old");
    // "Gr\x94\xE1e" in code page 437, without the UTF-8 flag, as Explorer writes it.
    old.name = b"Gr\x94\xe1e.bin".to_vec();
    old.flags = 0;
    let entries = [entry("car/", b""), entry("car\\maps\\a.bin", b"a"), entry("./b.bin", b"b"), old];
    let (_dir, zip, out) = made(&zip_bytes(&entries));
    assert_eq!(run(&zip, &out).unwrap(), ["car/maps/a.bin", "b.bin", "Größe.bin"]);
    assert_eq!(std::fs::read(out.join("car").join("maps").join("a.bin")).unwrap(), b"a");
}

#[test]
fn a_path_that_leaves_the_folder_is_refused() {
    let elsewhere = TempDir::new("zip-target");
    let absolute = elsewhere.0.join("evil.bin");
    let absolute = absolute.to_str().unwrap().replace('\\', "/");
    for name in ["../evil.bin", "a/../../evil.bin", "..\\evil.bin", "/evil.bin", "\\\\server\\share\\evil.bin", &absolute, "Z:evil.bin"] {
        refused(&[entry("good.bin", b"good"), entry(name, b"evil")], "leads outside its folder");
    }
    assert_eq!(files_under(&elsewhere.0), 0);
}

#[test]
fn a_name_windows_would_change_or_cannot_keep_is_refused() {
    for name in ["a/.. /evil.bin", "a/con.bin", "evil.bin.", "file.bin:stream", "a?.bin", "a//b.bin", "a\u{1}.bin", &"n".repeat(300)] {
        refused(&[entry(name, b"evil")], "name");
    }
    let deep = format!("{}a.bin", "d/".repeat(40));
    refused(&[entry(&deep, b"x")], "name");
}

#[test]
fn two_files_of_one_name_and_a_link_are_refused() {
    refused(&[entry("a.bin", b"1"), entry("A.BIN", b"2")], "twice");
    refused(&[entry("a", b"1"), entry("a/b.bin", b"2")], "twice");
    let mut link = entry("link", b"C:/Windows");
    link.unix_mode = 0o120_777;
    refused(&[link], "holds a link");
}

#[test]
fn a_password_protected_zip_is_refused() {
    let mut secret = entry("secret.bin", b"secret");
    secret.flags |= 1;
    refused(&[entry("good.bin", b"good"), secret], "password protected");
    let mut aes = entry("secret.bin", b"secret");
    aes.method = 99;
    refused(&[aes], "password protected");
}

#[test]
fn a_damaged_zip_is_refused() {
    let good = zip_bytes(&[entry("a.bin", &[7; 100])]);
    refused_bytes(b"", "damaged");
    refused_bytes(b"not a zip at all, only some text", "damaged");
    refused_bytes(&good[..good.len() - 5], "damaged");
    refused_bytes(&good[10..], "damaged");
    let mut wrong_crc = entry("a.bin", &[7; 100]);
    wrong_crc.crc = Some(1);
    let mut too_short = entry("a.bin", &[7; 100]);
    too_short.claim = Some(101);
    // These two are found while unpacking, in the temporary folder.
    for lie in [wrong_crc, too_short] {
        let (_dir, zip, out) = made(&zip_bytes(&[lie]));
        let why = run(&zip, &out).expect_err("the ZIP was accepted");
        assert!(why.contains("damaged"), "{why}");
    }
}

#[test]
fn a_method_this_editor_does_not_read_is_refused() {
    let mut other = entry("a.bin", b"x");
    other.method = 12;
    refused(&[other], "compressed in a way");
}

#[test]
fn a_file_that_unpacks_to_more_than_it_claims_is_stopped() {
    let mut bomb = entry("bomb.bin", &vec![0; 8 << 20]);
    bomb.claim = Some(10);
    let (_dir, zip, out) = made(&zip_bytes(&[bomb]));
    let why = run(&zip, &out).unwrap_err();
    assert!(why.contains("damaged"), "{why}");
    // What reached the disk stops at the claim.
    let written = std::fs::metadata(out.join("bomb.bin")).map_or(0, |m| m.len());
    assert!(written <= 10, "{written}");
}

#[test]
fn the_sizes_and_the_number_of_files_are_limited_before_anything_is_written() {
    let claim = |name: &str, bytes: u64| {
        let mut e = entry(name, b"x");
        e.claim = Some(bytes as u32);
        e
    };
    refused(&[entry("first.bin", b"first"), claim("big.bin", MAX_ZIP_ENTRY_BYTES + 1)], "larger than 256 MiB");
    let each = MAX_ZIP_ENTRY_BYTES;
    let many: Vec<Entry> = (0..=MAX_ZIP_TOTAL_BYTES / each).map(|n| claim(&format!("{n}.bin"), each)).collect();
    refused(&many, "more than 1 GiB");
    let crowd: Vec<Entry> = (0..=MAX_ZIP_ENTRIES).map(|n| entry(&format!("{n}"), b"")).collect();
    refused(&crowd, "more than 10000 files");
    let long: Vec<Entry> = (0..MAX_ZIP_DIRECTORY_BYTES / 1000 + 1)
        .map(|n| entry(&format!("{n:0>200}/{:0>200}/{:0>200}/{:0>200}/{:0>200}", 1, 1, 1, 1), b""))
        .collect();
    refused(&long, "list of files is too large");
}

#[test]
fn an_empty_zip_says_so() {
    refused(&[], "is empty");
}

#[test]
fn a_stopped_job_writes_nothing() {
    let (dir, zip, out) = made(&zip_bytes(&[entry("a.bin", b"a")]));
    assert!(unpack(&zip, &out, &AtomicBool::new(true)).is_err());
    assert_eq!(files_under(&dir.0), 1);
}
