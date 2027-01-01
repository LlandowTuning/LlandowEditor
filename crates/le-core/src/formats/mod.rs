//! ECU file formats: raw binary, Intel HEX and Motorola S-record (SPEC3 §9).
//!
//! Projects store flat element bytes. This module only converts between file
//! contents and those flat bytes, plus a [`Layout`] that says where the bytes
//! sit in the ECU's address space and how to write the file back.
//!
//! Reading a HEX or S-record file collects every data record, sorts them by
//! address and lays them into one flat image starting at the lowest address.
//! Addresses no record covers are gaps: they are filled with
//! [`ReadOptions::fill`] and listed by [`Layout::gaps`]. Writing sends only the
//! occupied [`Layout::blocks`], so an unchanged file writes back with the same
//! records' bytes and addresses. A file this module wrote itself writes back
//! byte for byte.
//!
//! Every malformed input ends in a [`FormatError`] carrying the line number and
//! the reason. Nothing here panics on bad input, and an image can never grow
//! past [`ReadOptions::max_len`].

use std::fmt;

use serde::{Deserialize, Serialize};

pub mod chips;
mod ihex;
mod srec;

pub use ihex::{read_ihex, write_ihex};
pub use srec::{read_srec, write_srec};

/// The kind of file.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum FileFormat {
    /// Raw bytes, no addresses.
    Binary,
    IntelHex,
    /// Motorola S-record (S19 / S28 / S37).
    SRecord,
}

impl FileFormat {
    pub fn label(self) -> &'static str {
        match self {
            FileFormat::Binary => "Binary",
            FileFormat::IntelHex => "Intel HEX",
            FileFormat::SRecord => "Motorola S-record",
        }
    }
}

/// Look at the content and say which format it is. Anything that does not
/// clearly look like HEX or S-record text is binary.
///
/// The first few non-blank lines must all be well-formed record text of the
/// same kind: a colon (HEX) or `S` and a digit (S-record) followed by an even
/// number of hex digits.
pub fn detect(bytes: &[u8]) -> FileFormat {
    let text = strip_bom(bytes);
    let mut lines = text.split(|&b| b == b'\n').map(trim).filter(|l| !l.is_empty()).take(4);
    let Some(first) = lines.next() else { return FileFormat::Binary };
    let kind = if is_ihex_line(first) {
        FileFormat::IntelHex
    } else if is_srec_line(first) {
        FileFormat::SRecord
    } else {
        return FileFormat::Binary;
    };
    for line in lines {
        let same = match kind {
            FileFormat::IntelHex => is_ihex_line(line),
            _ => is_srec_line(line),
        };
        if !same {
            return FileFormat::Binary;
        }
    }
    kind
}

fn is_ihex_line(l: &[u8]) -> bool {
    l.len() >= 11 && l[0] == b':' && all_hex_pairs(&l[1..])
}

fn is_srec_line(l: &[u8]) -> bool {
    l.len() >= 8 && l[0] == b'S' && l[1].is_ascii_digit() && all_hex_pairs(&l[2..])
}

fn all_hex_pairs(s: &[u8]) -> bool {
    s.len().is_multiple_of(2) && s.iter().all(u8::is_ascii_hexdigit)
}

/// Options for reading HEX and S-record files.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ReadOptions {
    /// Byte written into gaps between records. Default 0xFF (erased flash).
    pub fill: u8,
    /// Largest flat image allowed, lowest to highest address. A file whose
    /// records are spread further apart is refused rather than allocated.
    /// Default 128 MiB.
    pub max_len: usize,
}

impl Default for ReadOptions {
    fn default() -> Self {
        Self { fill: 0xFF, max_len: 128 << 20 }
    }
}

/// A read problem: where it is and what is wrong.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FormatError {
    /// 1-based line number in the file; 0 when the problem is not on one line
    /// (a missing end record, an image too large, a bad layout when writing).
    pub line: usize,
    /// The ECU address involved, when there is one.
    pub address: Option<u64>,
    pub reason: String,
}

impl FormatError {
    pub(crate) fn new(line: usize, reason: impl Into<String>) -> Self {
        Self { line, address: None, reason: reason.into() }
    }

    pub(crate) fn at(line: usize, address: u64, reason: impl Into<String>) -> Self {
        Self { line, address: Some(address), reason: reason.into() }
    }
}

impl fmt::Display for FormatError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.line > 0 {
            write!(f, "line {}: ", self.line)?;
        }
        write!(f, "{}", self.reason)?;
        if let Some(a) = self.address {
            write!(f, " (address 0x{a:08X})")?;
        }
        Ok(())
    }
}

impl std::error::Error for FormatError {}

/// A run of addresses the file actually holds data for.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Block {
    /// First ECU address.
    pub start: u32,
    /// Number of bytes, at least 1.
    pub len: u32,
}

impl Block {
    /// One past the last address. Can be 2^32.
    pub fn end(&self) -> u64 {
        self.start as u64 + self.len as u64
    }
}

/// Line ending used when writing text formats. Reading keeps whatever the
/// file used.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum LineEnding {
    #[default]
    CrLf,
    Lf,
}

impl LineEnding {
    fn as_bytes(self) -> &'static [u8] {
        match self {
            LineEnding::CrLf => b"\r\n",
            LineEnding::Lf => b"\n",
        }
    }
}

/// How Intel HEX addresses above 64 KiB are reached.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum HexAddressing {
    /// No extended address records: 16-bit addresses only. The writer moves
    /// to `Linear` if the data reaches past 64 KiB.
    None,
    /// Type 02 extended segment address records (up to 1 MiB). The writer
    /// moves to `Linear` if the data reaches past 1 MiB.
    Segment,
    /// Type 04 extended linear address records (full 32-bit).
    #[default]
    Linear,
}

/// Intel HEX start address record.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum HexStart {
    /// Type 03: CS:IP.
    Segment { cs: u16, ip: u16 },
    /// Type 05: 32-bit EIP.
    Linear(u32),
}

/// What an Intel HEX file needs beyond the bytes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HexInfo {
    pub addressing: HexAddressing,
    pub start: Option<HexStart>,
}

/// S-record data record kind: the address width.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum SrecKind {
    /// 16-bit addresses, S9 termination.
    S1,
    /// 24-bit addresses, S8 termination.
    S2,
    /// 32-bit addresses, S7 termination.
    #[default]
    S3,
}

impl SrecKind {
    /// Address bytes in a data record.
    pub fn address_bytes(self) -> usize {
        match self {
            SrecKind::S1 => 2,
            SrecKind::S2 => 3,
            SrecKind::S3 => 4,
        }
    }

    /// One past the highest address this kind can reach.
    pub fn limit(self) -> u64 {
        1u64 << (8 * self.address_bytes())
    }

    /// The usual file extension for this kind.
    pub fn extension(self) -> &'static str {
        match self {
            SrecKind::S1 => "s19",
            SrecKind::S2 => "s28",
            SrecKind::S3 => "s37",
        }
    }
}

/// S-record record-count record.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum SrecCount {
    /// 16-bit count. The writer moves to S6 above 65,535 records.
    S5,
    /// 24-bit count.
    S6,
}

/// The S0 header record.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SrecHeader {
    /// Address field of the S0 record, normally 0.
    pub address: u16,
    /// Header bytes, usually ASCII text.
    pub data: Vec<u8>,
}

impl SrecHeader {
    /// The header as text, with anything not printable shown as U+FFFD.
    pub fn text(&self) -> String {
        String::from_utf8_lossy(&self.data).into_owned()
    }
}

/// What an S-record file needs beyond the bytes.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SrecInfo {
    pub header: Option<SrecHeader>,
    /// Widest data record kind in the file. The writer widens it if the data
    /// or start address needs more.
    pub data_kind: SrecKind,
    /// Count record written after the data, if any.
    pub count: Option<SrecCount>,
    /// Address in the S7/S8/S9 termination record; `None` if the file had none.
    pub start: Option<u32>,
}

/// Format-specific details of a [`Layout`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", tag = "format", content = "info")]
pub enum FormatInfo {
    Binary,
    IntelHex(HexInfo),
    SRecord(SrecInfo),
}

/// Where flat image bytes sit in the ECU address space and how to write them
/// back out.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Layout {
    /// ECU address of the image's first byte.
    pub base_address: u32,
    /// Occupied address runs, sorted, not overlapping, not touching. Only
    /// these are written to HEX and S-record files. Empty for an empty image.
    pub blocks: Vec<Block>,
    /// Byte the gaps were filled with on reading.
    pub fill: u8,
    /// Data bytes per record when writing. Reading sets it to the longest
    /// data record in the file.
    pub record_size: u8,
    pub line_ending: LineEnding,
    pub info: FormatInfo,
}

impl Layout {
    /// A layout for `len` bytes at `base_address`, all occupied, with the
    /// format's usual defaults (16 bytes per HEX record, 32 per S-record,
    /// linear HEX addressing, S3 records with a count and S7 start of 0).
    pub fn new(format: FileFormat, base_address: u32, len: u32) -> Self {
        let blocks = if len > 0 { vec![Block { start: base_address, len }] } else { Vec::new() };
        let (record_size, info) = match format {
            FileFormat::Binary => (16, FormatInfo::Binary),
            FileFormat::IntelHex => (16, FormatInfo::IntelHex(HexInfo::default())),
            FileFormat::SRecord => {
                (32, FormatInfo::SRecord(SrecInfo { header: None, data_kind: SrecKind::S3, count: Some(SrecCount::S5), start: Some(0) }))
            }
        };
        Self { base_address, blocks, fill: 0xFF, record_size, line_ending: LineEnding::CrLf, info }
    }

    pub fn format(&self) -> FileFormat {
        match self.info {
            FormatInfo::Binary => FileFormat::Binary,
            FormatInfo::IntelHex(_) => FileFormat::IntelHex,
            FormatInfo::SRecord(_) => FileFormat::SRecord,
        }
    }

    /// Length of the flat image: lowest to highest occupied address.
    pub fn span(&self) -> u64 {
        match (self.blocks.first(), self.blocks.last()) {
            (Some(first), Some(last)) => last.end().saturating_sub(first.start as u64),
            _ => 0,
        }
    }

    /// Address runs between blocks that no record covered. They hold
    /// [`Layout::fill`] in the image.
    pub fn gaps(&self) -> Vec<Block> {
        self.blocks.windows(2).map(|w| Block { start: (w[0].end()) as u32, len: (w[1].start as u64 - w[0].end()) as u32 }).collect()
    }

    /// Mark the whole span occupied, so the gaps are written too (with
    /// whatever bytes the image holds there). SPEC3 §9: sparse export needs
    /// an explicit choice, and this is the "write everything" one.
    pub fn make_dense(&mut self) {
        let span = self.span();
        if span > 0 {
            self.blocks = vec![Block { start: self.base_address, len: span as u32 }];
        }
    }

    /// The S-record header text, if this is an S-record layout with one.
    pub fn header_text(&self) -> Option<String> {
        match &self.info {
            FormatInfo::SRecord(SrecInfo { header: Some(h), .. }) => Some(h.text()),
            _ => None,
        }
    }

    /// The usual file extension for writing in this layout's own format.
    pub fn extension(&self) -> &'static str {
        match &self.info {
            FormatInfo::Binary => "bin",
            FormatInfo::IntelHex(_) => "hex",
            FormatInfo::SRecord(s) => s.data_kind.extension(),
        }
    }

    /// Check the layout describes `bytes`: blocks sorted, non-empty, not
    /// overlapping, inside 32-bit space, the first at `base_address`, and the
    /// image exactly as long as the span.
    pub fn check(&self, bytes: &[u8]) -> Result<(), FormatError> {
        self.check_len(bytes.len() as u64)
    }

    /// Validate a saved layout without materialising the version's image.
    pub(crate) fn check_len(&self, len: u64) -> Result<(), FormatError> {
        if let Some(first) = self.blocks.first()
            && first.start != self.base_address
        {
            return Err(FormatError::at(0, first.start as u64, "layout's first block does not start at the base address"));
        }
        let mut prev_end: Option<u64> = None;
        for b in &self.blocks {
            if b.len == 0 {
                return Err(FormatError::at(0, b.start as u64, "layout has an empty block"));
            }
            if b.end() > 1 << 32 {
                return Err(FormatError::at(0, b.start as u64, "layout block runs past the 32-bit address space"));
            }
            if prev_end.is_some_and(|e| (b.start as u64) <= e) {
                return Err(FormatError::at(0, b.start as u64, "layout blocks overlap, touch or are out of order"));
            }
            prev_end = Some(b.end());
        }
        if len != self.span() {
            return Err(FormatError::new(0, format!("image is {len} bytes but the layout spans {} bytes", self.span())));
        }
        Ok(())
    }
}

mod placement;

/// Flat image bytes and the layout to write them back.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileImage {
    pub bytes: Vec<u8>,
    pub layout: Layout,
}

/// Detect the format and read it.
pub fn read(input: &[u8], opts: &ReadOptions) -> Result<FileImage, FormatError> {
    read_as(detect(input), input, opts)
}

/// Read as a given format, whatever the content looks like.
pub fn read_as(format: FileFormat, input: &[u8], opts: &ReadOptions) -> Result<FileImage, FormatError> {
    match format {
        FileFormat::Binary => read_bin(input),
        FileFormat::IntelHex => read_ihex(input, opts),
        FileFormat::SRecord => read_srec(input, opts),
    }
}

/// A raw binary: the bytes as they are, at address 0.
pub fn read_bin(input: &[u8]) -> Result<FileImage, FormatError> {
    let len = u32::try_from(input.len()).map_err(|_| FormatError::new(0, "binary is larger than 4 GiB"))?;
    Ok(FileImage { bytes: input.to_vec(), layout: Layout::new(FileFormat::Binary, 0, len) })
}

/// The flat image as raw bytes, gaps included as they are in the image.
pub fn write_bin(bytes: &[u8]) -> Vec<u8> {
    bytes.to_vec()
}

/// Write in the layout's own format.
pub fn write(bytes: &[u8], layout: &Layout) -> Result<Vec<u8>, FormatError> {
    write_as(layout.format(), bytes, layout)
}

/// Write in a chosen format. Converting between HEX and S-record keeps the
/// addresses, blocks and record size; format-specific details take that
/// format's defaults.
pub fn write_as(format: FileFormat, bytes: &[u8], layout: &Layout) -> Result<Vec<u8>, FormatError> {
    match format {
        FileFormat::Binary => {
            layout.check(bytes)?;
            Ok(write_bin(bytes))
        }
        FileFormat::IntelHex => write_ihex(bytes, layout),
        FileFormat::SRecord => write_srec(bytes, layout),
    }
}

// ---- shared helpers for the text formats ----

pub(crate) fn strip_bom(b: &[u8]) -> &[u8] {
    b.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(b)
}

pub(crate) fn trim(l: &[u8]) -> &[u8] {
    l.trim_ascii()
}

/// The line ending of the first line that has one.
pub(crate) fn detect_line_ending(text: &[u8]) -> LineEnding {
    match memchr::memchr(b'\n', text) {
        Some(i) if i > 0 && text[i - 1] == b'\r' => LineEnding::CrLf,
        Some(_) => LineEnding::Lf,
        None => LineEnding::CrLf,
    }
}

/// Hex digit pairs to bytes.
pub(crate) fn decode_hex(digits: &[u8], line: usize) -> Result<Vec<u8>, FormatError> {
    if !digits.len().is_multiple_of(2) {
        return Err(FormatError::new(line, "odd number of hex digits"));
    }
    let nib = |c: u8| match c {
        b'0'..=b'9' => Some(c - b'0'),
        b'a'..=b'f' => Some(c - b'a' + 10),
        b'A'..=b'F' => Some(c - b'A' + 10),
        _ => None,
    };
    digits
        .as_chunks::<2>()
        .0
        .iter()
        .enumerate()
        .map(|(i, p)| match (nib(p[0]), nib(p[1])) {
            (Some(h), Some(l)) => Ok(h << 4 | l),
            _ => Err(FormatError::new(line, format!("not a hex digit at column {}", i * 2 + 2))),
        })
        .collect()
}

pub(crate) fn push_hex(out: &mut Vec<u8>, bytes: &[u8]) {
    const DIGITS: &[u8; 16] = b"0123456789ABCDEF";
    for &b in bytes {
        out.push(DIGITS[(b >> 4) as usize]);
        out.push(DIGITS[(b & 15) as usize]);
    }
}

/// One data record as read: its address, bytes and line.
pub(crate) struct DataRecord {
    pub addr: u64,
    pub data: Vec<u8>,
    pub line: usize,
}

/// Lay data records into one flat image. Records may come in any order;
/// overlapping records must agree on the bytes they share.
pub(crate) fn assemble(mut recs: Vec<DataRecord>, opts: &ReadOptions) -> Result<(u32, Vec<u8>, Vec<Block>), FormatError> {
    recs.retain(|r| !r.data.is_empty());
    if recs.is_empty() {
        return Ok((0, Vec::new(), Vec::new()));
    }
    recs.sort_by_key(|r| r.addr);
    let base = recs[0].addr;
    let far = recs.iter().max_by_key(|r| r.addr + r.data.len() as u64).expect("not empty");
    let span = far.addr + far.data.len() as u64 - base;
    if span > opts.max_len as u64 {
        return Err(FormatError::at(
            far.line,
            far.addr,
            format!("records spread over {span} bytes, more than the {} byte limit", opts.max_len),
        ));
    }
    let mut bytes = vec![opts.fill; span as usize];
    let mut blocks: Vec<Block> = Vec::new();
    for r in &recs {
        let off = (r.addr - base) as usize;
        let len = r.data.len();
        match blocks.last_mut() {
            Some(b) if r.addr <= b.end() => {
                let shared = (b.end().min(r.addr + len as u64) - r.addr) as usize;
                if let Some(i) = (0..shared).find(|&i| bytes[off + i] != r.data[i]) {
                    return Err(FormatError::at(r.line, r.addr + i as u64, "record overlaps an earlier one with different data"));
                }
                if r.addr + len as u64 > b.end() {
                    b.len = (r.addr + len as u64 - b.start as u64) as u32;
                }
            }
            _ => blocks.push(Block { start: r.addr as u32, len: len as u32 }),
        }
        bytes[off..off + len].copy_from_slice(&r.data);
    }
    Ok((base as u32, bytes, blocks))
}

/// Longest data record, or the default when there were none.
pub(crate) fn record_size(recs: &[DataRecord], default: u8) -> u8 {
    recs.iter().map(|r| r.data.len()).max().filter(|&n| n > 0).map_or(default, |n| n.min(255) as u8)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_by_content() {
        assert_eq!(detect(b":10010000214601360121470136007EFE09D2190140\n:00000001FF\n"), FileFormat::IntelHex);
        assert_eq!(detect(b"\xEF\xBB\xBF\r\n:00000001FF"), FileFormat::IntelHex);
        assert_eq!(detect(b"S00600004844521B\nS9030000FC\n"), FileFormat::SRecord);
        assert_eq!(detect(b""), FileFormat::Binary);
        assert_eq!(detect(&[0xFF; 64]), FileFormat::Binary);
        assert_eq!(detect(b":not hex at all"), FileFormat::Binary);
        assert_eq!(detect(b"S1 is a word"), FileFormat::Binary);
        assert_eq!(detect(b":00000001FF\n\x00\x01\x02binary after"), FileFormat::Binary);
    }

    #[test]
    fn gaps_and_dense() {
        let mut l = Layout::new(FileFormat::IntelHex, 0x100, 0);
        l.blocks = vec![Block { start: 0x100, len: 0x10 }, Block { start: 0x200, len: 4 }];
        assert_eq!(l.span(), 0x104);
        assert_eq!(l.gaps(), vec![Block { start: 0x110, len: 0xF0 }]);
        assert!(l.check(&[0; 0x104]).is_ok());
        assert!(l.check(&[0; 0x103]).is_err());
        l.make_dense();
        assert_eq!(l.blocks, vec![Block { start: 0x100, len: 0x104 }]);
        assert!(l.gaps().is_empty());
    }

    #[test]
    fn assemble_rejects_conflicting_overlap_and_accepts_identical() {
        let opts = ReadOptions::default();
        let r = |addr, data: &[u8], line| DataRecord { addr, data: data.to_vec(), line };
        let (base, bytes, blocks) = assemble(vec![r(4, &[1, 2, 3], 1), r(0, &[9, 9], 2), r(5, &[2, 3, 4], 3)], &opts).unwrap();
        assert_eq!(base, 0);
        assert_eq!(bytes, vec![9, 9, 0xFF, 0xFF, 1, 2, 3, 4]);
        assert_eq!(blocks, vec![Block { start: 0, len: 2 }, Block { start: 4, len: 4 }]);
        let e = assemble(vec![r(4, &[1, 2, 3], 1), r(5, &[2, 7], 7)], &opts).unwrap_err();
        assert_eq!((e.line, e.address), (7, Some(6)));
        let e = assemble(vec![r(0, &[1], 1), r(1 << 30, &[1], 2)], &opts).unwrap_err();
        assert_eq!(e.line, 2);
    }
}
