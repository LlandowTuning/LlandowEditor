//! Checksum blocks: verify and correct (SPEC3 §10 CHK-1…CHK-4, CHK-6, CHK-7,
//! EXT-4, CMP-7).
//!
//! A [`Block`] says which bytes are covered, where the checksum is stored, in
//! what byte order, and which [`Algorithm`] computes it. Blocks are kept per
//! project in `checksums.json` (see [`crate::project::checksums`]).
//!
//! - [`verify`] reports each block as verified, invalid, missing a
//!   prerequisite, unsupported or failed (CHK-3). Areas no block covers stay
//!   visible through [`uncovered`].
//! - [`propose_correction`] works out the bytes to write as one
//!   [`Proposal`], applied only when the user asks, through the same undo
//!   history as any other edit (EXT-1). [`correct_output`] does the same to a
//!   copy for export, then checks the result again (CHK-4).
//! - [`excluded_ranges`] gives the storage bytes that transfers and copies
//!   must leave alone (CMP-7); [`strip_excluded`] takes them out of a proposal.
//!
//! The generic algorithms ([`algo`]) are built in. Anything ECU-specific is a
//! [`ChecksumRoutine`] (EXT-4), registered in a [`Registry`] and named by a
//! block's [`Algorithm::Routine`]. The built-in algorithms go through the same
//! trait, so first-party and plugin routines are verified and applied the same
//! way.
//!
//! The blocks of one file can be kept as a named [`profiles::Profile`] and set
//! up again in the next file of the same kind.

pub mod algo;
pub mod calculator;
pub mod lookup;
pub mod profiles;

use std::ops::Range;
use std::sync::Arc;

use serde::{Deserialize, Serialize};

pub use algo::{CRC_PRESETS, Complement, CrcSpec, Order, SumSpec};

use crate::Image;
use crate::edit::{Patch, Proposal};

/// Version of the built-in checksum module, for export receipts (CHK-6).
pub const MODULE_VERSION: &str = concat!("lt-core-checksum/", env!("CARGO_PKG_VERSION"), "+1");

/// How a block's checksum is computed.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", tag = "kind")]
pub enum Algorithm {
    Sum(SumSpec),
    Crc(CrcSpec),
    /// A routine registered under this id (EXT-4): first-party ECU modules and
    /// user plugins. `params` is passed to it unread.
    Routine {
        id: String,
        #[serde(default)]
        params: serde_json::Value,
    },
}

impl Algorithm {
    /// The additive block of Bosch-style multipoint tables: 16-bit LoHi words
    /// added into 32 bits, stored with its complement after it (use
    /// [`Storage::with_complement`]). Generic: no ECU variant is claimed.
    pub const MULTIPOINT: Algorithm = Algorithm::Sum(SumSpec::new(2, 32, Complement::None, Order::Little));

    /// Bytes the checksum value takes, before any complement copy.
    pub fn value_bytes(&self) -> Option<usize> {
        match self {
            Algorithm::Sum(s) => Some(s.bits as usize / 8),
            Algorithm::Crc(c) => Some(c.bytes()),
            Algorithm::Routine { .. } => None,
        }
    }

    pub fn label(&self) -> String {
        match self {
            Algorithm::Sum(s) => {
                let words = if s.word == 1 { "bytes".to_string() } else { format!("{}-bit {} words", s.word as u32 * 8, s.order.label()) };
                let comp = match s.complement {
                    Complement::None => "",
                    Complement::Ones => ", inverted",
                    Complement::Twos => ", negated",
                };
                format!("{}-bit sum of {words}{comp}", s.bits)
            }
            Algorithm::Crc(c) => match CRC_PRESETS.iter().find(|(_, p, _)| p == c) {
                Some((name, ..)) => name.to_string(),
                None => format!("CRC-{} poly {:X}h", c.width, c.poly),
            },
            Algorithm::Routine { id, .. } => format!("routine {id}"),
        }
    }
}

/// Where the checksum is kept.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Storage {
    /// Byte offset in the element.
    pub offset: u64,
    #[serde(default)]
    pub order: Order,
    /// The value is followed by its bit-inverted copy (multipoint tables).
    #[serde(default)]
    pub with_complement: bool,
}

/// One checksum block (CHK-1).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Block {
    pub id: String,
    pub name: String,
    /// The element the block is in. Empty: the first element.
    #[serde(default)]
    pub element_id: String,
    pub algorithm: Algorithm,
    /// Covered byte ranges, end exclusive, in the order they are fed to the
    /// algorithm. Storage bytes inside them are skipped.
    pub ranges: Vec<Span>,
    pub storage: Storage,
    /// The method needs the unmodified stock original (CHK-2).
    #[serde(default)]
    pub needs_original: bool,
}

/// A byte range that serialises as `{ "start", "end" }`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Span {
    pub start: u64,
    pub end: u64,
}

impl Span {
    pub fn range(self) -> Range<usize> {
        self.start as usize..self.end as usize
    }
}

impl From<Range<usize>> for Span {
    fn from(r: Range<usize>) -> Self {
        Span { start: r.start as u64, end: r.end as u64 }
    }
}

impl Block {
    /// A block over `ranges` with its checksum at `storage`.
    pub fn new(name: impl Into<String>, algorithm: Algorithm, ranges: Vec<Range<usize>>, storage: Storage) -> Self {
        Block {
            id: uuid::Uuid::new_v4().to_string(),
            name: name.into(),
            element_id: String::new(),
            algorithm,
            ranges: ranges.into_iter().map(Span::from).collect(),
            storage,
            needs_original: false,
        }
    }

    /// The storage bytes, if the algorithm says how many.
    pub fn storage_range(&self, registry: &Registry) -> Option<Range<usize>> {
        let n = match &self.algorithm {
            Algorithm::Routine { id, .. } => registry.get(id)?.info().storage_bytes,
            a => a.value_bytes()?,
        };
        let n = if self.storage.with_complement { n.checked_mul(2)? } else { n };
        let start = usize::try_from(self.storage.offset).ok()?;
        Some(start..start.checked_add(n)?)
    }

    /// The covered bytes in order, storage skipped. `None` if a range runs
    /// past the end, or the ranges together hold more bytes than `bytes`.
    pub fn data(&self, bytes: &[u8], skip: Option<Range<usize>>) -> Option<Vec<u8>> {
        let mut out = Vec::new();
        let mut total = 0usize;
        for r in self.ranges.iter().map(|s| s.range()) {
            if r.start > r.end {
                return None;
            }
            let part = bytes.get(r.clone())?;
            total = total.saturating_add(part.len());
            // A project from elsewhere can repeat a range thousands of times,
            // which would ask for any amount of memory.
            if total > bytes.len() {
                return None;
            }
            match &skip {
                Some(s) if s.start < r.end && r.start < s.end => {
                    for (i, &b) in part.iter().enumerate() {
                        if !s.contains(&(r.start + i)) {
                            out.push(b);
                        }
                    }
                }
                _ => out.extend_from_slice(part),
            }
        }
        Some(out)
    }

    /// Bytes covered, storage included.
    pub fn covered_len(&self) -> usize {
        self.ranges.iter().map(|s| s.range().len()).sum()
    }
}

/// How the project's original was identified (CHK-2). The original is
/// whichever version the user marks (D7), so marking alone proves nothing.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OriginalEvidence {
    /// SHA-256 of the original the evidence is for.
    pub sha256: String,
    pub source: EvidenceSource,
    #[serde(default)]
    pub note: String,
    pub recorded_at: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum EvidenceSource {
    /// The user set the marker. Not stock evidence.
    UserMarked,
    /// The user says they read it from the ECU before any change.
    ReadFromEcu,
    /// The checksum lookup service matched it to a known stock file.
    ServerVerified,
}

impl EvidenceSource {
    pub fn is_stock_evidence(&self) -> bool {
        !matches!(self, EvidenceSource::UserMarked)
    }

    pub fn label(&self) -> &'static str {
        match self {
            EvidenceSource::UserMarked => "marked as Original by the user",
            EvidenceSource::ReadFromEcu => "read from the ECU before any change",
            EvidenceSource::ServerVerified => "matched to a stock file by the lookup service",
        }
    }
}

/// `checksums.json`. `schemaVersion` is the project's format number and is
/// required; every other field has a default.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChecksumsFile {
    pub schema_version: u32,
    #[serde(default)]
    pub blocks: Vec<Block>,
    #[serde(default)]
    pub original_evidence: Option<OriginalEvidence>,
    /// Additional elements each need their own declaration, even for identical images.
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub element_evidence: std::collections::BTreeMap<String, OriginalEvidence>,
}

impl Default for ChecksumsFile {
    fn default() -> Self {
        ChecksumsFile {
            schema_version: crate::project::SCHEMA_VERSION,
            blocks: Vec::new(),
            original_evidence: None,
            element_evidence: Default::default(),
        }
    }
}

impl ChecksumsFile {
    pub fn new() -> Self {
        Self::default()
    }

    /// The first element's evidence has a field of its own; the others are listed by element.
    pub fn evidence_in(&self, element: &str, first: &str) -> Option<&OriginalEvidence> {
        if element == first { self.original_evidence.as_ref() } else { self.element_evidence.get(element) }
    }

    pub fn set_evidence_in(&mut self, element: &str, first: &str, evidence: Option<OriginalEvidence>) {
        if element == first {
            self.original_evidence = evidence;
        } else if let Some(evidence) = evidence {
            self.element_evidence.insert(element.to_string(), evidence);
        } else {
            self.element_evidence.remove(element);
        }
    }

    pub fn blocks_in<'a>(&'a self, element_id: &'a str, first_element: &'a str) -> impl Iterator<Item = &'a Block> + 'a {
        self.blocks.iter().filter(move |b| b.element_id == element_id || (b.element_id.is_empty() && element_id == first_element))
    }
}

// ---------------------------------------------------------------------------
// EXT-4: the checksum routine interface.

/// What a routine declares about itself (CHK-1).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MethodInfo {
    pub id: String,
    pub version: String,
    pub name: String,
    /// ECU, software and layout variants it applies to. Empty for generic.
    #[serde(default)]
    pub variants: Vec<String>,
    /// What it covers, in words, for the support matrix.
    #[serde(default)]
    pub covers: String,
    /// Bytes its stored value takes.
    pub storage_bytes: usize,
    /// It needs the unmodified stock original.
    #[serde(default)]
    pub needs_original: bool,
    /// Independently verified for the variants listed (CHK-7). Only qualified
    /// routines may be advertised as supported.
    #[serde(default)]
    pub qualified: bool,
}

/// What a routine is given for one block.
pub struct Input<'a> {
    pub block: &'a Block,
    /// The whole element as it is now.
    pub image: &'a [u8],
    /// The original, when the method needs it and there is stock evidence.
    pub original: Option<&'a [u8]>,
}

/// A checksum routine (EXT-4). The plugin host's WASM adapter implements this
/// for user plugins; first-party ECU modules implement it directly.
///
/// A routine only computes. It never writes: [`Registry::correct`] turns its
/// answer into patches, and the caller turns those into a [`Proposal`] the
/// user applies.
pub trait ChecksumRoutine: Send + Sync {
    fn info(&self) -> MethodInfo;

    /// The bytes that belong at the block's storage offset (value only; the
    /// complement copy is added by the host when the block asks for it).
    fn compute(&self, input: &Input) -> Result<Vec<u8>, String>;

    /// The writes that correct the block. The default writes `compute` at the
    /// storage offset. A routine that corrects by other means (a balancing
    /// word elsewhere, several tables) overrides this.
    fn correct(&self, input: &Input, storage: &[u8]) -> Result<Vec<(usize, Vec<u8>)>, String> {
        Ok(vec![(input.block.storage.offset as usize, storage.to_vec())])
    }
}

/// The built-in generic algorithms, as a routine like any other.
struct Generic;

impl Generic {
    fn value(block: &Block, image: &[u8]) -> Result<Vec<u8>, String> {
        let width = block.algorithm.value_bytes().ok_or("not a built-in algorithm")?;
        let skip = block.storage_range(&Registry::empty());
        let data = block.data(image, skip).ok_or_else(|| {
            if block.ranges.iter().all(|s| s.start <= s.end && s.end <= image.len() as u64) {
                "the covered ranges overlap and cover more bytes than the file holds"
            } else {
                "a covered range runs past the end of the file"
            }
        })?;
        let v = match &block.algorithm {
            Algorithm::Sum(s) => s.compute(&data)?,
            Algorithm::Crc(c) => c.compute(&data)?,
            Algorithm::Routine { .. } => unreachable!(),
        };
        Ok(block.storage.order.write(v, width))
    }
}

/// The routines a project can use.
pub struct Registry {
    routines: Vec<Arc<dyn ChecksumRoutine>>,
    /// Routines a block names that cannot be used now, with why (the provider
    /// is missing, not granted, changed, incompatible or not ready). A block
    /// of such a routine is reported as [`Status::CannotCheck`] with that text.
    unavailable: std::collections::BTreeMap<String, String>,
}

impl Default for Registry {
    fn default() -> Self {
        Self::empty()
    }
}

impl Registry {
    pub fn empty() -> Self {
        Registry { routines: Vec::new(), unavailable: Default::default() }
    }

    /// Say why the routine `id` cannot be used, for the blocks that name it.
    /// Has no effect on a routine that is registered.
    pub fn mark_unavailable(&mut self, id: &str, reason: impl Into<String>) {
        self.unavailable.insert(id.to_string(), reason.into());
    }

    /// Why the routine `id` cannot be used, when something said so.
    pub fn unavailable_reason(&self, id: &str) -> Option<&str> {
        self.unavailable.get(id).map(String::as_str)
    }

    /// Add a routine. A later one with the same id replaces the earlier.
    pub fn register(&mut self, routine: Box<dyn ChecksumRoutine>) {
        self.register_shared(Arc::from(routine));
    }

    /// Add a routine that is shared with whoever provides it (a plugin's
    /// adapter, say). A later one with the same id replaces the earlier.
    pub fn register_shared(&mut self, routine: Arc<dyn ChecksumRoutine>) {
        let id = routine.info().id;
        self.routines.retain(|r| r.info().id != id);
        self.routines.push(routine);
    }

    pub fn get(&self, id: &str) -> Option<&dyn ChecksumRoutine> {
        self.routines.iter().find(|r| r.info().id == id).map(|r| r.as_ref())
    }

    pub fn methods(&self) -> Vec<MethodInfo> {
        self.routines.iter().map(|r| r.info()).collect()
    }

    /// The full stored bytes for a block (with its complement copy if asked).
    fn expected(&self, input: &Input) -> Result<Vec<u8>, String> {
        let mut v = match &input.block.algorithm {
            Algorithm::Routine { id, .. } => self.get(id).ok_or_else(|| format!("no routine {id} is installed"))?.compute(input)?,
            _ => Generic::value(input.block, input.image)?,
        };
        if input.block.storage.with_complement {
            let inv: Vec<u8> = v.iter().map(|b| !b).collect();
            v.extend(inv);
        }
        Ok(v)
    }

    fn correct(&self, input: &Input, expected: &[u8]) -> Result<Vec<(usize, Vec<u8>)>, String> {
        match &input.block.algorithm {
            Algorithm::Routine { id, .. } => self.get(id).ok_or_else(|| format!("no routine {id} is installed"))?.correct(input, expected),
            _ => Ok(vec![(input.block.storage.offset as usize, expected.to_vec())]),
        }
    }
}

// ---------------------------------------------------------------------------
// Verification (CHK-3).

/// One block's state.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Status {
    /// The stored value matches.
    Verified,
    /// The stored value does not match: stale after an edit, or wrong.
    Invalid { stored: Vec<u8>, expected: Vec<u8> },
    /// Needs something the project lacks, such as a stock original (`needs_original`).
    MissingPrerequisite(String),
    /// No routine for it is installed, or the block cannot be read this way.
    Unsupported(String),
    /// The routine is known but cannot be used now: its provider is missing,
    /// not granted, changed, incompatible or not ready. The text is the
    /// provider's own reason. Never counted as verified.
    CannotCheck(String),
    /// The routine failed.
    Failed(String),
}

impl Status {
    pub fn label(&self) -> String {
        match self {
            Status::Verified => "OK".into(),
            Status::Invalid { .. } => "wrong".into(),
            Status::MissingPrerequisite(why) => format!("needs {why}"),
            Status::Unsupported(why) => format!("unknown: {why}"),
            Status::CannotCheck(why) => format!("cannot be checked: {why}"),
            Status::Failed(why) => format!("failed: {why}"),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Report {
    pub block_id: String,
    pub name: String,
    pub status: Status,
}

/// What the project knows about its original, for `needs_original` blocks.
#[derive(Clone, Copy, Default)]
pub struct Original<'a> {
    pub bytes: Option<&'a [u8]>,
    pub evidence: Option<&'a OriginalEvidence>,
}

impl Original<'_> {
    /// The original bytes, if there is stock evidence for exactly them.
    fn stock(&self) -> Result<&[u8], String> {
        let bytes = self.bytes.ok_or("the original file")?;
        match self.evidence {
            Some(e) if e.source.is_stock_evidence() && e.sha256 == crate::project::fsio::sha256_hex(bytes) => Ok(bytes),
            Some(e) if e.source.is_stock_evidence() => {
                Err("stock evidence for the current original (the evidence is for another file)".into())
            }
            _ => Err("needs_original: evidence that the original is unmodified stock".into()),
        }
    }
}

fn check(block: &Block, image: &[u8], original: Original, registry: &Registry) -> (Status, Option<Vec<u8>>) {
    if let Algorithm::Routine { id, .. } = &block.algorithm
        && registry.get(id).is_none()
    {
        return match registry.unavailable_reason(id) {
            Some(why) => (Status::CannotCheck(why.to_string()), None),
            None => (Status::Unsupported(format!("no routine {id} is installed")), None),
        };
    }
    let needs_original = block.needs_original
        || matches!(&block.algorithm, Algorithm::Routine { id, .. } if registry.get(id).is_some_and(|r| r.info().needs_original));
    let stock = if needs_original {
        match original.stock() {
            Ok(b) => Some(b),
            Err(why) => return (Status::MissingPrerequisite(why), None),
        }
    } else {
        None
    };
    let Some(storage) = block.storage_range(registry) else {
        return (Status::Unsupported("the storage size is not known".into()), None);
    };
    let Some(stored) = image.get(storage.clone()) else {
        return (Status::Failed("the storage runs past the end of the file".into()), None);
    };
    let input = Input { block, image, original: stock };
    match registry.expected(&input) {
        Ok(expected) if expected.len() != storage.len() => {
            (Status::Failed(format!("the routine gave {} bytes for {} of storage", expected.len(), storage.len())), None)
        }
        Ok(expected) if expected == stored => (Status::Verified, Some(expected)),
        Ok(expected) => (Status::Invalid { stored: stored.to_vec(), expected: expected.clone() }, Some(expected)),
        Err(e) => (Status::Failed(e), None),
    }
}

/// Check every block against `image`.
pub fn verify(blocks: &[Block], image: &[u8], original: Original, registry: &Registry) -> Vec<Report> {
    blocks.iter().map(|b| Report { block_id: b.id.clone(), name: b.name.clone(), status: check(b, image, original, registry).0 }).collect()
}

/// Ranges of the file no block covers (CHK-3: uncovered areas stay visible).
pub fn uncovered(blocks: &[Block], len: usize) -> Vec<Range<usize>> {
    let covered = merge(blocks.iter().flat_map(|b| b.ranges.iter().map(|s| s.range())).collect());
    let mut out = Vec::new();
    let mut at = 0;
    for r in covered {
        if r.start > at {
            out.push(at..r.start.min(len));
        }
        at = at.max(r.end);
    }
    if at < len {
        out.push(at..len);
    }
    out
}

/// Where a file's checksum blocks reach, for drawing it: each list sorted,
/// merged and cut to the file. A block whose storage width is unknown (its
/// routine is not installed) has no storage here.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Reach {
    pub covered: Vec<Range<usize>>,
    pub storage: Vec<Range<usize>>,
}

impl Reach {
    pub fn of(blocks: &[Block], len: usize, registry: &Registry) -> Reach {
        let cut = |r: Range<usize>| r.start.min(len)..r.end.min(len);
        Reach {
            covered: merge(blocks.iter().flat_map(|b| b.ranges.iter().map(|s| cut(s.range()))).collect()),
            storage: merge(blocks.iter().filter_map(|b| b.storage_range(registry)).map(cut).collect()),
        }
    }

    pub fn is_empty(&self) -> bool {
        self.covered.is_empty() && self.storage.is_empty()
    }

    /// Whether any byte of `cell` is covered.
    pub fn covers(&self, cell: Range<usize>) -> bool {
        first_touching(&self.covered, cell).is_some()
    }

    /// The first storage place with a byte in `cell`.
    pub fn storage_at(&self, cell: Range<usize>) -> Option<Range<usize>> {
        first_touching(&self.storage, cell)
    }
}

/// The first of the sorted, separate `spans` that shares a byte with `cell`.
fn first_touching(spans: &[Range<usize>], cell: Range<usize>) -> Option<Range<usize>> {
    spans.get(spans.partition_point(|r| r.end <= cell.start)).filter(|r| r.start < cell.end).cloned()
}

/// The verdict the status bar and the export confirmation show.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Summary {
    pub blocks: usize,
    pub verified: usize,
    pub wrong: usize,
    /// Missing prerequisite, unsupported or failed.
    pub unknown: usize,
}

impl Summary {
    pub fn of(reports: &[Report]) -> Self {
        let mut s = Summary { blocks: reports.len(), ..Default::default() };
        for r in reports {
            match r.status {
                Status::Verified => s.verified += 1,
                Status::Invalid { .. } => s.wrong += 1,
                _ => s.unknown += 1,
            }
        }
        s
    }

    /// Every block verified, and there is at least one.
    pub fn all_ok(&self) -> bool {
        self.blocks > 0 && self.verified == self.blocks
    }

    /// "OK", "2 wrong", "1 unknown" and so on.
    pub fn label(&self) -> String {
        if self.blocks == 0 {
            return "no blocks".into();
        }
        let mut parts = Vec::new();
        if self.wrong > 0 {
            parts.push(format!("{} wrong", self.wrong));
        }
        if self.unknown > 0 {
            parts.push(format!("{} unknown", self.unknown));
        }
        if parts.is_empty() { "OK".into() } else { parts.join(", ") }
    }
}

// ---------------------------------------------------------------------------
// Correction (CHK-4).

/// Why correction stopped.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Refused {
    pub block: String,
    pub reason: String,
}

impl std::fmt::Display for Refused {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}: {}", self.block, self.reason)
    }
}

/// Schedule each writer before every block which reads its storage. A block
/// skips its own storage. An overlap between writers or a cycle is ambiguous.
fn correction_order(blocks: &[Block], registry: &Registry) -> Result<Vec<usize>, Refused> {
    let refuse = |i: usize, reason: &str| Refused { block: blocks[i].name.clone(), reason: reason.into() };
    let mut storage = blocks
        .iter()
        .enumerate()
        .map(|(i, block)| {
            block
                .storage_range(registry)
                .filter(|s| !s.is_empty())
                .map(|s| (s, i))
                .ok_or_else(|| refuse(i, "The checksum storage width is unknown."))
        })
        .collect::<Result<Vec<_>, _>>()?;
    storage.sort_by_key(|(s, _)| s.start);
    for pair in storage.windows(2) {
        if pair[0].0.end > pair[1].0.start {
            return Err(refuse(pair[1].1, "Two blocks share checksum storage. Resolve the overlap before correction."));
        }
    }
    let mut readers = vec![Vec::new(); blocks.len()];
    let mut pending = vec![0usize; blocks.len()];
    let mut limit = crate::limits::MAX_PROJECT_JSON_BYTES as usize / std::mem::size_of::<usize>();
    for (to, b) in blocks.iter().enumerate() {
        for span in &b.ranges {
            let r = span.range();
            let first = storage.partition_point(|(s, _)| s.end <= r.start);
            for (s, from) in &storage[first..] {
                if s.start >= r.end {
                    break;
                }
                if *from != to && readers[*from].last() != Some(&to) {
                    limit = limit.checked_sub(1).ok_or_else(|| refuse(to, "Too many checksum dependencies."))?;
                    readers[*from].push(to);
                    pending[to] += 1;
                }
            }
        }
    }
    let mut order: Vec<usize> = (0..blocks.len()).filter(|&i| pending[i] == 0).collect();
    let mut next = 0;
    while let Some(&from) = order.get(next) {
        next += 1;
        for &to in &readers[from] {
            pending[to] -= 1;
            if pending[to] == 0 {
                order.push(to);
            }
        }
    }
    if let Some(i) = pending.iter().position(|&n| n != 0) {
        return Err(refuse(i, "Circular checksum dependency. No correction was applied."));
    }
    Ok(order)
}

fn correct_in_place(blocks: &[Block], bytes: &mut [u8], original: Original, registry: &Registry) -> Result<(), Refused> {
    for i in correction_order(blocks, registry)? {
        let block = &blocks[i];
        let refuse = |reason| Refused { block: block.name.clone(), reason };
        match check(block, bytes, original, registry).0 {
            Status::Verified => {}
            Status::Invalid { expected, .. } => {
                let input = Input { block, image: bytes, original: original.stock().ok() };
                for (at, data) in registry.correct(&input, &expected).map_err(refuse)? {
                    let slot = bytes
                        .get_mut(at..at.saturating_add(data.len()))
                        .ok_or_else(|| refuse("A write runs past the end of the file.".into()))?;
                    slot.copy_from_slice(&data);
                }
            }
            other => return Err(refuse(other.label())),
        }
    }
    Ok(())
}

/// Return a single verified proposal. A failed or incomplete correction
/// leaves the image and undo history unchanged.
pub fn propose_correction(blocks: &[Block], image: &Image, original: Original, registry: &Registry) -> (Proposal, Vec<Refused>) {
    let Corrected { bytes: copy, refused, .. } = correct_output(blocks, image.data(), original, registry);
    let mut patches: Vec<Patch> = Vec::new();
    let data = image.data();
    let mut i = 0;
    while i < copy.len() {
        if copy[i] == data[i] {
            i += 1;
            continue;
        }
        let start = i;
        while i < copy.len() && copy[i] != data[i] {
            i += 1;
        }
        patches.push(Patch { offset: start, before: data[start..i].to_vec(), after: copy[start..i].to_vec() });
    }
    let cells = patches.iter().map(|p| p.after.len()).sum();
    (Proposal { label: "correct checksums".into(), patches, cells, clamped: 0, merge_key: None }, refused)
}

/// The result of correcting an export copy.
#[derive(Clone, Debug)]
pub struct Corrected {
    pub bytes: Vec<u8>,
    /// Blocks after correction, checked again on the emitted bytes.
    pub recheck: Vec<Report>,
    pub refused: Vec<Refused>,
}

impl Corrected {
    /// A block that was corrected but does not verify is a failure (CHK-4).
    pub fn failures(&self) -> Vec<&Report> {
        self.recheck.iter().filter(|r| matches!(r.status, Status::Invalid { .. } | Status::Failed(_))).collect()
    }
}

/// Correct a copy of `bytes` for export and check the copy again. The stored
/// version is never touched (CHK-4). Call [`verify`] once more on the file as
/// written and read back.
pub fn correct_output(blocks: &[Block], bytes: &[u8], original: Original, registry: &Registry) -> Corrected {
    let before = verify(blocks, bytes, original, registry);
    let mut refused: Vec<_> = before
        .iter()
        .filter(|r| !matches!(r.status, Status::Verified | Status::Invalid { .. }))
        .map(|r| Refused { block: r.name.clone(), reason: r.status.label() })
        .collect();
    let mut out = bytes.to_vec();
    if refused.is_empty() {
        match correct_in_place(blocks, &mut out, original, registry) {
            Err(reason) => refused.push(reason),
            Ok(()) => {
                // Provider-specific balancing writes can affect other blocks
                // outside the declared storage. Never expose a partial result.
                let recheck = verify(blocks, &out, original, registry);
                refused.extend(
                    recheck
                        .iter()
                        .filter(|r| r.status != Status::Verified)
                        .map(|r| Refused { block: r.name.clone(), reason: format!("Recheck failed · {}", r.status.label()) }),
                );
                if refused.is_empty() {
                    return Corrected { bytes: out, recheck, refused };
                }
            }
        }
        out.copy_from_slice(bytes);
    }
    Corrected { bytes: out, recheck: before, refused }
}

// ---------------------------------------------------------------------------
// CMP-7: storage excluded from transfers and copies.

fn merge(mut ranges: Vec<Range<usize>>) -> Vec<Range<usize>> {
    ranges.retain(|r| r.start < r.end);
    ranges.sort_by_key(|r| r.start);
    let mut out: Vec<Range<usize>> = Vec::new();
    for r in ranges {
        match out.last_mut() {
            Some(last) if r.start <= last.end => last.end = last.end.max(r.end),
            _ => out.push(r),
        }
    }
    out
}

/// The checksum storage bytes of the given element, sorted and merged.
/// Transfers and copies must not write them (CMP-7). Blocks whose storage
/// size is unknown (a routine that is not installed) cannot be excluded and
/// are named in the second list, so the caller can refuse or warn.
pub fn excluded_ranges(
    file: &ChecksumsFile,
    element_id: &str,
    first_element: &str,
    registry: &Registry,
) -> (Vec<Range<usize>>, Vec<String>) {
    let mut ranges = Vec::new();
    let mut unknown = Vec::new();
    for b in file.blocks_in(element_id, first_element) {
        match b.storage_range(registry) {
            Some(r) => ranges.push(r),
            None => unknown.push(b.name.clone()),
        }
    }
    (merge(ranges), unknown)
}

/// `p` without any write to `excluded`, and how many bytes were dropped.
/// Patches are split around excluded bytes.
pub fn strip_excluded(p: Proposal, excluded: &[Range<usize>]) -> (Proposal, usize) {
    let mut dropped = 0;
    let mut patches = Vec::new();
    for patch in p.patches {
        let mut run: Option<Patch> = None;
        for i in 0..patch.after.len() {
            let at = patch.offset + i;
            if excluded.iter().any(|r| r.contains(&at)) {
                if patch.before[i] != patch.after[i] {
                    dropped += 1;
                }
                patches.extend(run.take());
                continue;
            }
            let r = run.get_or_insert_with(|| Patch { offset: at, before: Vec::new(), after: Vec::new() });
            r.before.push(patch.before[i]);
            r.after.push(patch.after[i]);
        }
        patches.extend(run);
    }
    patches.retain(|p| p.before != p.after);
    (Proposal { patches, ..p }, dropped)
}

// ---------------------------------------------------------------------------
// Bosch-style multipoint tables.

/// Read a multipoint descriptor table: `count` entries of 16 bytes, each
/// start address, end address (inclusive), sum and inverted sum, all 32-bit
/// LoHi. Addresses are made file offsets by taking off `base`. Each entry
/// becomes a [`Algorithm::MULTIPOINT`] block storing into its own entry.
///
/// This reads the generic layout only. Where a table sits and which base
/// applies are ECU-specific and must come from a qualified definition.
pub fn read_multipoint_table(bytes: &[u8], table: usize, count: usize, base: u32) -> Result<Vec<Block>, String> {
    // The table address and count may be typed by a user or read from a file:
    // neither may wrap, nor size an allocation beyond what the file can hold.
    let mut out = Vec::with_capacity(count.min(bytes.len().saturating_sub(table) / 16));
    for i in 0..count {
        out.push(read_multipoint_entry(bytes, table, i, base)?);
    }
    Ok(out)
}

/// Entry `index` of the table [`read_multipoint_table`] reads, so that a
/// caller can show every entry and say why one is refused.
pub fn read_multipoint_entry(bytes: &[u8], table: usize, index: usize, base: u32) -> Result<Block, String> {
    let i = index;
    let (at, entry) = i
        .checked_mul(16)
        .and_then(|skip| table.checked_add(skip))
        .and_then(|at| Some((at, bytes.get(at..at.checked_add(16)?)?)))
        .ok_or_else(|| format!("entry {i} runs past the end of the file"))?;
    let start = Order::Little.read(&entry[0..4]);
    let end = Order::Little.read(&entry[4..8]);
    let (Some(s), Some(e)) = (start.checked_sub(base), end.checked_sub(base)) else {
        return Err(format!("entry {i}: address {start:X}h is below the base {base:X}h"));
    };
    if e < s || e as usize >= bytes.len() {
        return Err(format!("entry {i}: {start:X}h–{end:X}h is not inside the file"));
    }
    let mut b = Block::new(
        format!("multipoint {}", i + 1),
        Algorithm::MULTIPOINT,
        vec![s as usize..e as usize + 1],
        Storage { offset: at as u64 + 8, order: Order::Little, with_complement: true },
    );
    b.id = format!("multipoint-{at:x}");
    Ok(b)
}

#[cfg(test)]
mod tests;
