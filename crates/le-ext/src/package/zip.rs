//! The v1 profile accepts a single encoding of the two files. Neither
//! decompression nor interpreting arbitrary ZIP metadata is necessary.
//! See docs/PLUGINS.md for the byte-level contract.

use super::{MAX_SMALL_FILE_BYTES, MAX_WASM_BYTES, Manifest, trust};

const MANIFEST: &str = "plugin.toml";
const LOCAL_LEN: usize = 30;
const BAD: &str = "Invalid .ltplugin v1 ZIP. Use le-plugin pack to create a package.";

/// ZIP32 fields shared between the local header and central directory:
/// version 2.0, UTF-8, stored, 1980-01-01 00:00, CRC, sizes, name and extra lengths.
fn common(name: &str, data: &[u8]) -> [u8; 26] {
    // Names and sizes in this profile fit comfortably in u16 and u32.
    let mut fields = [0; 26];
    fields[..10].copy_from_slice(&[20, 0, 0, 8, 0, 0, 0, 0, 33, 0]);
    fields[10..14].copy_from_slice(&crc32fast::hash(data).to_le_bytes());
    fields[14..18].copy_from_slice(&(data.len() as u32).to_le_bytes());
    fields[18..22].copy_from_slice(&(data.len() as u32).to_le_bytes());
    fields[22..24].copy_from_slice(&(name.len() as u16).to_le_bytes());
    fields
}

fn directory(entries: &[(&str, &[u8; 26], usize); 2], start: usize) -> Vec<u8> {
    let mut out = Vec::new();
    for &(name, fields, offset) in entries {
        out.extend(b"PK\x01\x02\x14\x00"); // Made by DOS, version 2.0
        out.extend(fields);
        out.extend([0; 10]); // no comment, disk number or attributes
        out.extend((offset as u32).to_le_bytes());
        out.extend(name.as_bytes());
    }
    let size = out.len() as u32;
    out.extend(b"PK\x05\x06\x00\x00\x00\x00\x02\x00\x02\x00");
    out.extend(size.to_le_bytes());
    out.extend((start as u32).to_le_bytes());
    out.extend([0; 2]);
    out
}

pub(super) fn encode(text: &[u8], name: &str, wasm: &[u8]) -> Vec<u8> {
    let first = common(MANIFEST, text);
    let second = common(name, wasm);
    let mut out = Vec::with_capacity(text.len() + wasm.len() + 1024);
    let offset = LOCAL_LEN + MANIFEST.len() + text.len();
    let entries = [(MANIFEST, &first, 0), (name, &second, offset)];
    for ((name, fields, _), data) in entries.into_iter().zip([text, wasm]) {
        out.extend(b"PK\x03\x04");
        out.extend(fields);
        out.extend(name.as_bytes());
        out.extend(data);
    }
    out.extend(directory(&entries, out.len()));
    out
}

// Only the bounded stored length is taken from the input. Compare every
// other byte of both headers (including CRC) and the entire directory.
fn entry<'a>(input: &mut &'a [u8], name: &str, limit: u64) -> Result<(&'a [u8], [u8; 26]), String> {
    let (header, rest) = input.split_at_checked(LOCAL_LEN).ok_or(BAD)?;
    let len = u32::from_le_bytes(header[18..22].try_into().unwrap());
    if u64::from(len) > limit {
        return Err(format!("{name} exceeds the {limit} byte limit."));
    }
    let rest = rest.strip_prefix(name.as_bytes()).ok_or_else(|| format!("Expected {name} at the package root. {BAD}"))?;
    let (data, rest) = rest.split_at_checked(len as usize).ok_or(BAD)?;
    let fields = common(name, data);
    if &header[..4] != b"PK\x03\x04" || header[4..] != fields {
        return Err(format!("{name} has a bad header or CRC. {BAD}"));
    }
    *input = rest;
    Ok((data, fields))
}

pub(super) fn decode(bytes: &[u8]) -> Result<(&[u8], Manifest, &[u8]), String> {
    let mut input = bytes;
    let (text, first) = entry(&mut input, MANIFEST, MAX_SMALL_FILE_BYTES)?;
    let manifest = trust::parse_manifest(text)?;
    let offset = bytes.len() - input.len();
    let (wasm, second) = entry(&mut input, &manifest.wasm, MAX_WASM_BYTES)?;
    let entries = [(MANIFEST, &first, 0), (manifest.wasm.as_str(), &second, offset)];
    if input != directory(&entries, bytes.len() - input.len()) {
        return Err(BAD.into());
    }
    Ok((text, manifest, wasm))
}
