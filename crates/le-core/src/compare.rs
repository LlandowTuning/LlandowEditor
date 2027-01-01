//! Comparing two files that are lined up at an offset (SPEC3 §8, CMP-1…CMP-4).
//!
//! A comparison has two sides, A (the donor) and B (the recipient). Each side
//! has its own reference (usually its own Original). Between the sides there is
//! an offset: the byte at `a` in A lines up with the byte at `a + offset` in B.
//! The files may differ in length; bytes with no counterpart are "unmatched".
//!
//! Everything here works on plain byte slices of one element per side, so the
//! caller decides which version and which reference each side shows (see
//! [`Side`]). Maps are those of side A's element unless said otherwise.

use std::collections::HashMap;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use crate::diff::Diffs;
use crate::maps::{AxisDir, AxisSource, MapDef};
use crate::project::{Error, Project};
use crate::transfer::{self, UnitReview};

use crate::decode;

mod cells;
mod many;
pub use cells::{MAX_FOUND, MAX_PATTERN_CELLS, find_cells, find_cells_in, find_cells_until};
pub use many::{Across, AcrossValues, compare_across, values_across};

// ---------------------------------------------------------------------------
// Sides and references
// ---------------------------------------------------------------------------

/// What a side is compared against.
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub enum Reference {
    /// Nothing: the side shows no differences of its own.
    None,
    /// Whatever version the side's project marks Original (the default).
    #[default]
    Original,
    /// A saved version of the side's own project.
    Version(String),
    /// The other side's bytes, lined up at the offset.
    OtherSide,
}

/// One side of a comparison: a project, the version shown and its reference.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Side {
    pub project_root: PathBuf,
    /// The saved version shown; `None` is the working copy.
    pub version_id: Option<String>,
    /// Which element of the project (0 for single-file projects).
    pub element: usize,
    pub reference: Reference,
}

impl Side {
    /// The working copy of element 0, against the project's Original.
    pub fn new(project_root: &Path) -> Side {
        Side { project_root: project_root.to_path_buf(), version_id: None, element: 0, reference: Reference::Original }
    }

    /// The bytes this side shows, from `project` (opened from `project_root`,
    /// normally with [`Project::open_read_only`]).
    pub fn bytes(&self, project: &Project) -> Result<Arc<Vec<u8>>, Error> {
        match &self.version_id {
            Some(v) => project.version_bytes(v, self.element),
            None => project.working(self.element).map(|b| Arc::new(b.to_vec())).ok_or(Error::UnknownElement(self.element)),
        }
    }

    /// The bytes of this side's own reference. `None` for [`Reference::None`]
    /// and [`Reference::OtherSide`] (the caller has the other side's bytes).
    pub fn reference_bytes(&self, project: &Project) -> Result<Option<Arc<Vec<u8>>>, Error> {
        match &self.reference {
            Reference::None | Reference::OtherSide => Ok(None),
            Reference::Original => {
                project.original(self.element).map(|b| Some(Arc::new(b.to_vec()))).ok_or(Error::UnknownElement(self.element))
            }
            Reference::Version(v) => project.version_bytes(v, self.element).map(Some),
        }
    }
}

// ---------------------------------------------------------------------------
// Alignment
// ---------------------------------------------------------------------------

/// How the sides line up: byte `a` of A is byte `a + offset` of B.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Alignment {
    pub offset: i64,
}

impl Alignment {
    pub fn a_to_b(self, a: usize, b_len: usize) -> Option<usize> {
        map_a_to_b(self.offset, a, b_len)
    }

    pub fn b_to_a(self, b: usize, a_len: usize) -> Option<usize> {
        map_b_to_a(self.offset, b, a_len)
    }
}

/// The byte of B that byte `a` of A lines up with, or `None` when it falls
/// outside B (unmatched).
pub fn map_a_to_b(offset: i64, a: usize, b_len: usize) -> Option<usize> {
    let b = (a as i64).checked_add(offset)?;
    (b >= 0 && (b as u64) < b_len as u64).then_some(b as usize)
}

/// The byte of A that byte `b` of B lines up with, or `None` when it falls outside A.
pub fn map_b_to_a(offset: i64, b: usize, a_len: usize) -> Option<usize> {
    map_a_to_b(offset.checked_neg()?, b, a_len)
}

/// The bytes of A that have a counterpart in B at `offset`.
pub fn matched_range(offset: i64, a_len: usize, b_len: usize) -> Range<usize> {
    let start = (-offset).clamp(0, a_len as i64) as usize;
    let end = (b_len as i64 - offset).clamp(0, a_len as i64) as usize;
    start..end.max(start)
}

// ---------------------------------------------------------------------------
// Rolling hash
// ---------------------------------------------------------------------------

/// A random 64-bit value per byte value, so the hash mixes well.
const fn byte_table() -> [u64; 256] {
    let mut t = [0u64; 256];
    let mut s: u64 = 0x9E37_79B9_7F4A_7C15;
    let mut i = 0;
    while i < 256 {
        s = s.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = s;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        t[i] = z ^ (z >> 31);
        i += 1;
    }
    t
}

static TABLE: [u64; 256] = byte_table();
const BASE: u64 = 0x0100_0000_01B3 | 1;

fn pow_base(k: usize) -> u64 {
    (0..k).fold(1u64, |p, _| p.wrapping_mul(BASE))
}

/// Hash of `k` bytes, the same value the rolling form gives.
fn hash_of(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0u64, |h, &b| h.wrapping_mul(BASE).wrapping_add(TABLE[b as usize]))
}

/// Call `f(position, hash)` for every `k`-byte window of `bytes`.
#[inline]
fn roll(bytes: &[u8], k: usize, mut f: impl FnMut(usize, u64)) {
    if bytes.len() < k || k == 0 {
        return;
    }
    let out_pow = pow_base(k - 1);
    let mut h = hash_of(&bytes[..k]);
    f(0, h);
    for i in k..bytes.len() {
        h = h.wrapping_sub(TABLE[bytes[i - k] as usize].wrapping_mul(out_pow)).wrapping_mul(BASE).wrapping_add(TABLE[bytes[i] as usize]);
        f(i + 1 - k, h);
    }
}

/// Too plain to place anything: fewer than `min` different byte values.
fn is_plain(bytes: &[u8], min: usize) -> bool {
    let mut seen = [false; 256];
    let mut n = 0;
    for &b in bytes {
        if !seen[b as usize] {
            seen[b as usize] = true;
            n += 1;
            if n >= min {
                return false;
            }
        }
    }
    true
}

/// A bit set on the top bits of a hash, to skip most table lookups.
struct Filter {
    bits: Vec<u64>,
    shift: u32,
}

impl Filter {
    fn new(log2_bits: u32) -> Filter {
        Filter { bits: vec![0; 1 << (log2_bits - 6)], shift: 64 - log2_bits }
    }
    #[inline]
    fn insert(&mut self, h: u64) {
        let i = (h >> self.shift) as usize;
        self.bits[i >> 6] |= 1 << (i & 63);
    }
    #[inline]
    fn may_hold(&self, h: u64) -> bool {
        let i = (h >> self.shift) as usize;
        self.bits[i >> 6] & (1 << (i & 63)) != 0
    }
}

// ---------------------------------------------------------------------------
// Finding the offset
// ---------------------------------------------------------------------------

/// A possible offset and how well the bytes agree there.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Candidate {
    pub offset: i64,
    /// Share of the window's bytes that are equal at this offset, 0..1
    /// (bytes falling outside B count as unequal).
    pub score: f64,
}

/// Most candidates [`best_offset`] returns.
pub const MAX_CANDIDATES: usize = 8;
/// Bytes per piece of the window that is looked for in B.
const PIECE: usize = 16;
/// Positions of B a search goes through between two looks at whether to stop.
const STOP_EVERY: usize = 1 << 14;

/// The offsets at which the `window` bytes of A around `around` best match B,
/// with |offset| up to `max_shift`. Best first; several when the bytes repeat
/// in B. Empty when the window is too plain to place (erased flash, zeros).
///
/// Works by looking for pieces of the window in B with a rolling hash, so the
/// window may hold differences (a tuned map) and still be placed.
pub fn best_offset(a: &[u8], b: &[u8], around: usize, window: usize, max_shift: u64) -> Vec<Candidate> {
    best_offset_near(a, b, around, window, 0, max_shift)
}

/// As [`best_offset`], with offsets searched within `max_shift` of `near`
/// (the offset in use, say) and ties going to the one nearest it.
pub fn best_offset_near(a: &[u8], b: &[u8], around: usize, window: usize, near: i64, max_shift: u64) -> Vec<Candidate> {
    best_offset_until(a, b, around, window, near, max_shift, &|| false).unwrap_or_default()
}

/// As [`best_offset_near`], asking `stop` now and then: `None` once it says so.
pub fn best_offset_until(
    a: &[u8],
    b: &[u8],
    around: usize,
    window: usize,
    near: i64,
    max_shift: u64,
    stop: &dyn Fn() -> bool,
) -> Option<Vec<Candidate>> {
    if a.len() < PIECE || b.len() < PIECE {
        return Some(Vec::new());
    }
    let window = window.clamp(PIECE, a.len());
    let a_start = around.saturating_sub(window / 2).min(a.len() - window);
    let a_end = a_start + window;

    // The window's pieces, every half piece, plain ones left out.
    let mut pieces: Vec<(u64, u32)> = Vec::new();
    let mut filter = Filter::new(16);
    let mut p = a_start;
    while p + PIECE <= a_end {
        let piece = &a[p..p + PIECE];
        if !is_plain(piece, 3) {
            let h = hash_of(piece);
            pieces.push((h, p as u32));
            filter.insert(h);
        }
        p += PIECE / 2;
    }
    if pieces.is_empty() {
        return Some(Vec::new());
    }
    pieces.sort_unstable();

    // Where in B a piece may sit for the offset to stay in range.
    let shift = max_shift.min(i64::MAX as u64 / 2) as i64;
    let lo = (a_start as i64).saturating_add(near).saturating_sub(shift).clamp(0, b.len() as i64) as usize;
    let hi = (a_end as i64).saturating_add(near).saturating_add(shift).clamp(0, b.len() as i64) as usize;
    let mut votes: HashMap<i64, u32> = HashMap::new();
    let mut stopped = stop();
    if hi > lo {
        let region = &b[lo..hi];
        roll(region, PIECE, |q, h| {
            if !stopped && q % STOP_EVERY == 0 {
                stopped = stop();
            }
            if stopped || !filter.may_hold(h) {
                return;
            }
            let first = pieces.partition_point(|e| e.0 < h);
            for &(ph, pa) in &pieces[first..] {
                if ph != h {
                    break;
                }
                let pa = pa as usize;
                if a[pa..pa + PIECE] == region[q..q + PIECE] {
                    let off = (lo + q) as i64 - pa as i64;
                    if off.abs_diff(near) <= shift as u64 {
                        *votes.entry(off).or_insert(0) += 1;
                    }
                }
            }
        });
    }

    if stopped {
        return None;
    }

    let mut ranked: Vec<(i64, u32)> = votes.into_iter().collect();
    ranked.sort_unstable_by(|x, y| y.1.cmp(&x.1).then(x.0.abs_diff(near).cmp(&y.0.abs_diff(near))).then(x.0.cmp(&y.0)));
    ranked.truncate(4 * MAX_CANDIDATES);
    let mut out: Vec<Candidate> =
        ranked.iter().map(|&(offset, _)| Candidate { offset, score: agreement(a, b, a_start..a_end, offset) }).collect();
    out.sort_by(|x, y| {
        y.score.total_cmp(&x.score).then(x.offset.abs_diff(near).cmp(&y.offset.abs_diff(near))).then(x.offset.cmp(&y.offset))
    });
    let best = out.first().map_or(0.0, |c| c.score);
    out.retain(|c| c.score >= best * 0.5);
    out.truncate(MAX_CANDIDATES);
    Some(out)
}

/// Share of the bytes of A in `range` that equal their counterpart in B.
pub fn agreement(a: &[u8], b: &[u8], range: Range<usize>, offset: i64) -> f64 {
    let range = range.start.min(a.len())..range.end.min(a.len());
    if range.is_empty() {
        return 0.0;
    }
    let m = matched_range(offset, a.len(), b.len());
    let (s, e) = (range.start.max(m.start), range.end.min(m.end));
    let equal = if s < e {
        let bs = (s as i64 + offset) as usize;
        a[s..e].iter().zip(&b[bs..bs + (e - s)]).filter(|(x, y)| x == y).count()
    } else {
        0
    };
    equal as f64 / range.len() as f64
}

/// A stretch of A that sits at one offset in B.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RegionOffset {
    /// From the first to the end of the last anchor found in it.
    pub a: Range<usize>,
    pub offset: i64,
    /// Unique blocks that agree on this offset.
    pub anchors: usize,
}

const ANCHOR: usize = 32;
const ANCHOR_STEP: usize = 64;

/// A suggested offset per region, for software where code and data moved by
/// different amounts in different places. Anchors are 32-byte blocks of A,
/// sampled every 64 bytes, that occur exactly once in A and once in B; runs
/// of anchors with the same offset make a region (two anchors at least).
/// Sorted by position in A.
pub fn region_offsets(a: &[u8], b: &[u8]) -> Vec<RegionOffset> {
    if a.len() < ANCHOR || b.len() < ANCHOR {
        return Vec::new();
    }
    // (hash, position in A), sampled, plain blocks left out.
    let mut samples: Vec<(u64, u32)> = (0..=(a.len() - ANCHOR) / ANCHOR_STEP)
        .map(|i| i * ANCHOR_STEP)
        .filter(|&p| !is_plain(&a[p..p + ANCHOR], 6))
        .map(|p| (hash_of(&a[p..p + ANCHOR]), p as u32))
        .collect();
    samples.sort_unstable();
    // Blocks sampled twice are not unique.
    let mut keep = vec![true; samples.len()];
    for i in 1..samples.len() {
        if samples[i].0 == samples[i - 1].0 {
            keep[i] = false;
            keep[i - 1] = false;
        }
    }
    let samples: Vec<(u64, u32)> = samples.into_iter().zip(keep).filter(|(_, k)| *k).map(|(s, _)| s).collect();
    if samples.is_empty() {
        return Vec::new();
    }
    let log2 = (samples.len().next_power_of_two().trailing_zeros() + 5).clamp(12, 24);
    let mut filter = Filter::new(log2);
    for s in &samples {
        filter.insert(s.0);
    }
    let find = |h: u64| -> Option<usize> { samples.binary_search_by(|e| e.0.cmp(&h)).ok() };

    // Count each sample's occurrences in A, and in B with where.
    let mut in_a = vec![0u8; samples.len()];
    roll(a, ANCHOR, |p, h| {
        if filter.may_hold(h)
            && let Some(i) = find(h)
        {
            let at = samples[i].1 as usize;
            if a[p..p + ANCHOR] == a[at..at + ANCHOR] {
                in_a[i] = in_a[i].saturating_add(1);
            }
        }
    });
    let mut in_b = vec![(0u8, 0u32); samples.len()];
    roll(b, ANCHOR, |q, h| {
        if filter.may_hold(h)
            && let Some(i) = find(h)
        {
            let at = samples[i].1 as usize;
            if b[q..q + ANCHOR] == a[at..at + ANCHOR] {
                in_b[i] = (in_b[i].0.saturating_add(1), q as u32);
            }
        }
    });
    let mut anchors: Vec<(usize, i64)> = samples
        .iter()
        .enumerate()
        .filter(|(i, _)| in_a[*i] == 1 && in_b[*i].0 == 1)
        .map(|(i, s)| (s.1 as usize, in_b[i].1 as i64 - s.1 as i64))
        .collect();
    anchors.sort_unstable();

    // An anchor counts when a neighbour agrees with it; agreeing runs are regions.
    let n = anchors.len();
    let agreed: Vec<(usize, i64)> = (0..n)
        .filter(|&i| (i > 0 && anchors[i - 1].1 == anchors[i].1) || (i + 1 < n && anchors[i + 1].1 == anchors[i].1))
        .map(|i| anchors[i])
        .collect();
    let mut out: Vec<RegionOffset> = Vec::new();
    for (p, off) in agreed {
        match out.last_mut() {
            Some(r) if r.offset == off => {
                r.a.end = p + ANCHOR;
                r.anchors += 1;
            }
            _ => out.push(RegionOffset { a: p..p + ANCHOR, offset: off, anchors: 1 }),
        }
    }
    out.retain(|r| r.anchors >= 2);
    out
}

/// The offset of the region holding `a`, or else of the nearest region.
pub fn offset_at(regions: &[RegionOffset], a: usize) -> Option<i64> {
    regions.iter().min_by_key(|r| if r.a.contains(&a) { 0 } else { r.a.start.abs_diff(a).min((r.a.end - 1).abs_diff(a)) }).map(|r| r.offset)
}

// ---------------------------------------------------------------------------
// Differences between the sides
// ---------------------------------------------------------------------------

/// The differences between the sides at an offset, in A's positions.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SideDiffs {
    /// Runs of A whose bytes differ from B's at the offset.
    pub diffs: Diffs,
    /// The bytes of A that have a counterpart in B; the rest are unmatched
    /// and never listed as differences.
    pub matched: Range<usize>,
}

/// The [`Diffs`] runs between A and B lined up at `offset`, in A's positions.
pub fn diff_runs(a: &[u8], b: &[u8], offset: i64) -> SideDiffs {
    let matched = matched_range(offset, a.len(), b.len());
    // B in A's positions; unmatched bytes are taken from A so they never differ.
    let mut b_at_a = a.to_vec();
    if !matched.is_empty() {
        let bs = (matched.start as i64 + offset) as usize;
        b_at_a[matched.clone()].copy_from_slice(&b[bs..bs + matched.len()]);
    }
    SideDiffs { diffs: Diffs::compute(&b_at_a, a), matched }
}

// ---------------------------------------------------------------------------
// Cell values and signed differences
// ---------------------------------------------------------------------------

/// A cell's shown value read from `bytes` at `at`.
fn value_in(map: &MapDef, bytes: &[u8], at: Option<usize>) -> Option<f64> {
    let raw = decode(bytes, at?, map.storage)?;
    Some(map.value_of(map.field(raw))).filter(|v| v.is_finite())
}

/// Every cell's shown value with the map's cells read from `bytes`, moved by
/// `shift` bytes, row after row (`row * columns + col`). `None` past the end.
pub fn map_values(map: &MapDef, bytes: &[u8], shift: i64) -> Vec<Option<f64>> {
    let mut out = Vec::with_capacity(map.cells());
    for r in 0..map.rows as usize {
        for c in 0..map.columns as usize {
            out.push(value_in(map, bytes, map_a_to_b(shift, map.cell_offset(r, c), bytes.len())));
        }
    }
    out
}

/// Signed difference per cell, B minus A, in the map's units: the map's cells
/// in `a`, and the same cells at `offset` in `b`. Row after row; `None` where
/// either side has no value (out of the file, or not a number).
pub fn cell_delta(map: &MapDef, a: &[u8], b: &[u8], offset: i64) -> Vec<Option<f64>> {
    let va = map_values(map, a, 0);
    let vb = map_values(map, b, offset);
    va.into_iter().zip(vb).map(|(x, y)| Some(y? - x?)).collect()
}

/// Which way a cell differs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Direction {
    Same,
    Higher,
    Lower,
}

/// How to colour a cell's difference.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Shade {
    pub direction: Direction,
    /// Size of the difference against `span`, 0..1. Above 0 for any difference.
    pub strength: f32,
}

/// The colour of a difference: higher or lower, and how strongly, measured
/// against `span` (see [`value_span`] and [`type_span`]).
pub fn shade(delta: Option<f64>, span: f64) -> Shade {
    match delta {
        Some(d) if d != 0.0 && d.is_finite() => {
            let s = if span > 0.0 && span.is_finite() { (d.abs() / span).min(1.0) as f32 } else { 1.0 };
            Shade { direction: if d > 0.0 { Direction::Higher } else { Direction::Lower }, strength: s.max(f32::MIN_POSITIVE) }
        }
        _ => Shade { direction: Direction::Same, strength: 0.0 },
    }
}

/// The whole range a cell can hold, in the map's units (1 for floats).
/// A formula or reciprocal conversion is measured through itself: the spread
/// of the shown values over the stored range (its ends and an even sample).
pub fn type_span(map: &MapDef) -> f64 {
    if map.storage.is_float() {
        return 1.0;
    }
    let (lo, hi) = match map.bits {
        Some(b) => b.int_range(map.signed),
        None => map.storage.int_range(map.signed),
    };
    if !map.is_linear() {
        let shown = (0..=64)
            .map(|k| lo + (hi - lo) * k / 64)
            .filter_map(|n| Some(map.value_of(map.raw_for_stored(n as f64).0)).filter(|v| v.is_finite()));
        let (min, max) = shown.fold((f64::INFINITY, f64::NEG_INFINITY), |(a, b), v| (a.min(v), b.max(v)));
        if max > min {
            return max - min;
        }
    }
    (hi - lo) as f64 * map.factor.abs().max(f64::MIN_POSITIVE)
}

/// From the smallest to the largest value of the map on both sides, the
/// natural scale for colouring its differences; [`type_span`] when flat.
pub fn value_span(map: &MapDef, a: &[u8], b: &[u8], offset: i64) -> f64 {
    decoded_span(map, &map_values(map, a, 0), &map_values(map, b, offset))
}

/// Colour differences on the same scale as the independently decoded cells.
pub fn decoded_span(map: &MapDef, a: &[Option<f64>], b: &[Option<f64>]) -> f64 {
    let (lo, hi) = a.iter().chain(b).copied().flatten().fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), v| (lo.min(v), hi.max(v)));
    if hi > lo { hi - lo } else { type_span(map) }
}

// ---------------------------------------------------------------------------
// Map matching (CMP-4)
// ---------------------------------------------------------------------------

/// How a map of A was found in B.
#[derive(serde::Serialize, serde::Deserialize, Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum How {
    /// A map of B with the same map ID (the same pack in both projects).
    ById,
    /// A map of B with the same symbol and structure.
    BySymbol,
    /// A map of B with the same name and structure.
    ByName,
    /// A map of B with the same structure where the offset puts A's map.
    ByStructure,
    /// A's axis and map bytes found in B near where the offset puts them.
    ByBytes,
    /// Only A's axes found in B near where the offset puts them: B's own
    /// values differ too much from A's reference to be found by bytes (a
    /// different stock calibration). Weaker than the other routes, so the
    /// place should be checked before values are copied.
    ByAxis,
    /// Several places fit equally well: see [`MapMatch::alternatives`].
    Ambiguous,
    /// Maps of B with the same symbol or name, but a different structure
    /// (size, storage or axis breakpoints): never a match on their own.
    StructureDiffers,
    NotFound,
}

impl How {
    pub fn label(self) -> &'static str {
        match self {
            How::ById => "same ID",
            How::BySymbol => "same symbol",
            How::ByName => "same name",
            How::ByStructure => "same structure",
            How::ByBytes => "by bytes",
            How::ByAxis => "by axis",
            How::Ambiguous => "ambiguous",
            How::StructureDiffers => "structure differs",
            How::NotFound => "not found",
        }
    }

    /// Whether a single place in B was settled on.
    pub fn is_found(self) -> bool {
        matches!(self, How::ById | How::BySymbol | How::ByName | How::ByStructure | How::ByBytes | How::ByAxis)
    }

    /// Found by where its axes are, not by its own values or a definition.
    pub fn is_weak(self) -> bool {
        self == How::ByAxis
    }
}

/// A place in B.
#[derive(serde::Serialize, serde::Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
pub struct BPlace {
    /// Index into B's maps when the place is one of B's maps.
    pub map: Option<usize>,
    /// Where the map's first value is in B.
    pub address: u64,
}

/// Where a map of A is in B.
#[derive(serde::Serialize, serde::Deserialize, Clone, Debug, PartialEq)]
pub struct MapMatch {
    /// Index into A's maps.
    pub a: usize,
    pub how: How,
    /// The place settled on; for [`How::StructureDiffers`], the one map of B
    /// with that name when there is exactly one.
    pub b: Option<BPlace>,
    /// Other places that fit: every candidate when ambiguous or when the
    /// structure differs, and runners-up when one was picked because it sits
    /// exactly where the offset puts the map.
    pub alternatives: Vec<BPlace>,
    /// A's map layout (size, storage, strides, axis breakpoints) holds at `b`,
    /// so values can be compared and copied cell for cell.
    pub same_structure: bool,
}

/// How far from where the offset puts a map [`How::ByStructure`] and
/// [`How::ByBytes`] look.
pub const MATCH_SLACK: u64 = 0x1000;

/// An axis's breakpoints read from `bytes`.
fn axis_values_in(map: &MapDef, dir: AxisDir, bytes: &[u8]) -> Vec<f64> {
    map.axis_values_in(dir, bytes)
}

fn same_number(x: f64, y: f64) -> bool {
    (x.is_nan() && y.is_nan()) || (x - y).abs() <= 1e-9_f64.max(1e-6 * x.abs().max(y.abs()))
}

/// Whether map `a` (in `a_img`) and map `b` (in `b_img`) have the same
/// structure: size, storage, layout, and axis breakpoints.
pub fn same_structure(a: &MapDef, a_img: &[u8], b: &MapDef, b_img: &[u8]) -> bool {
    a.columns == b.columns
        && a.rows == b.rows
        && a.storage == b.storage
        && a.signed == b.signed
        && a.column_major == b.column_major
        && a.rows_reversed == b.rows_reversed
        && a.transpose == b.transpose
        && a.mirror_x == b.mirror_x
        && a.mirror_y == b.mirror_y
        && a.cell_stride == b.cell_stride
        && a.row_stride == b.row_stride
        && a.bits == b.bits
        && [AxisDir::X, AxisDir::Y].into_iter().all(|d| {
            let (x, y) = (axis_values_in(a, d, a_img), axis_values_in(b, d, b_img));
            x.len() == y.len() && x.iter().zip(&y).all(|(p, q)| same_number(*p, *q))
        })
}

/// `map` with its values and its axes stored in the image moved by `delta`
/// bytes. `None` if that would put an address below zero.
pub fn moved(map: &MapDef, delta: i64) -> Option<MapDef> {
    let shift = |addr: u64| u64::try_from(addr as i64 + delta).ok().filter(|_| addr <= i64::MAX as u64);
    let mut m = map.clone();
    m.address = shift(map.address)?;
    for axis in [&mut m.x_axis, &mut m.y_axis] {
        if let AxisSource::Memory { address, .. } = &mut axis.source {
            *address = shift(*address)?;
        }
    }
    Some(m)
}

fn key(s: &str) -> String {
    s.trim().to_lowercase()
}

/// Find each of A's maps in B.
///
/// `a_img` should be A's reference (its Original) so the donor's changed
/// values do not hide a map; `b_img` the bytes of B being compared. `offset`
/// is the alignment (from [`best_offset`] or [`region_offsets`]). The routes,
/// tried in order: same ID, same symbol, same name, same structure where the
/// offset puts the map, A's bytes near there, and last A's axes alone near
/// there ([`How::ByAxis`]). A symbol or name match
/// counts only when the structure is the same; several equally good places
/// make the match ambiguous unless exactly one sits where the offset puts it.
pub fn match_maps(a_maps: &[MapDef], b_maps: &[MapDef], a_img: &[u8], b_img: &[u8], offset: i64) -> Vec<MapMatch> {
    match_maps_with(a_maps, b_maps, a_img, b_img, |_| offset)
}

/// As [`match_maps`], with an offset per map, such as
/// `|m| offset_at(&regions, m.address as usize).unwrap_or(0)` when the
/// software moved by different amounts in different places.
pub fn match_maps_with(
    a_maps: &[MapDef],
    b_maps: &[MapDef],
    a_img: &[u8],
    b_img: &[u8],
    offset_for: impl Fn(&MapDef) -> i64,
) -> Vec<MapMatch> {
    let mut by_id: HashMap<&str, usize> = HashMap::new();
    let mut by_symbol: HashMap<String, Vec<usize>> = HashMap::new();
    let mut by_name: HashMap<String, Vec<usize>> = HashMap::new();
    let mut by_addr: Vec<(u64, usize)> = Vec::with_capacity(b_maps.len());
    for (i, m) in b_maps.iter().enumerate() {
        if !m.map_id.is_empty() {
            by_id.entry(m.map_id.as_str()).or_insert(i);
        }
        if !m.symbol.trim().is_empty() {
            by_symbol.entry(key(&m.symbol)).or_default().push(i);
        }
        if !m.name.trim().is_empty() {
            by_name.entry(key(&m.name)).or_default().push(i);
        }
        by_addr.push((m.address, i));
    }
    by_addr.sort_unstable();

    a_maps
        .iter()
        .enumerate()
        .map(|(ai, am)| match_one(ai, am, b_maps, a_img, b_img, offset_for(am), &by_id, &by_symbol, &by_name, &by_addr))
        .collect()
}

#[allow(clippy::too_many_arguments)]
fn match_one(
    ai: usize,
    am: &MapDef,
    b_maps: &[MapDef],
    a_img: &[u8],
    b_img: &[u8],
    offset: i64,
    by_id: &HashMap<&str, usize>,
    by_symbol: &HashMap<String, Vec<usize>>,
    by_name: &HashMap<String, Vec<usize>>,
    by_addr: &[(u64, usize)],
) -> MapMatch {
    let expected = am.address as i64 + offset;
    let place = |i: usize| BPlace { map: Some(i), address: b_maps[i].address };
    let found = |how, b: BPlace, alternatives: Vec<BPlace>, same| MapMatch { a: ai, how, b: Some(b), alternatives, same_structure: same };
    let same = |i: usize| same_structure(am, a_img, &b_maps[i], b_img);

    if let Some(&i) = by_id.get(am.map_id.as_str()) {
        return found(How::ById, place(i), Vec::new(), same(i));
    }

    // Symbol, then name: only maps of the same structure count.
    let mut weak: Vec<usize> = Vec::new();
    for (how, index, k) in [(How::BySymbol, by_symbol, key(&am.symbol)), (How::ByName, by_name, key(&am.name))] {
        if k.is_empty() {
            continue;
        }
        let Some(hits) = index.get(&k) else { continue };
        let (fit, differ): (Vec<usize>, Vec<usize>) = hits.iter().partition(|&&i| same(i));
        for i in differ {
            if !weak.contains(&i) {
                weak.push(i);
            }
        }
        if let Some(m) = pick(ai, fit.iter().map(|&i| place(i)).collect(), expected, how) {
            return m;
        }
    }

    // Same structure where the offset puts the map.
    let lo = (expected - MATCH_SLACK as i64).max(0) as u64;
    let hi = expected.saturating_add(MATCH_SLACK as i64).max(0) as u64;
    let first = by_addr.partition_point(|e| e.0 < lo);
    let near: Vec<BPlace> = by_addr[first..]
        .iter()
        .take_while(|e| e.0 <= hi)
        .filter(|e| (e.0 as i64 == expected || am.cells() > 1) && same(e.1))
        .map(|e| place(e.1))
        .collect();
    if let Some(m) = pick(ai, near, expected, How::ByStructure) {
        return m;
    }

    // A byte or axis hit cannot establish row order. Never infer A's order
    // over an explicit definition of the same table with the opposite order.
    let compatible = |mut hits: Vec<BPlace>| {
        hits.retain(|hit| {
            let first = by_addr.partition_point(|e| e.0 < hit.address);
            !by_addr[first..].iter().take_while(|e| e.0 == hit.address).any(|&(_, i)| {
                let bm = &b_maps[i];
                bm.rows == am.rows && bm.columns == am.columns && bm.storage == am.storage && bm.rows_reversed != am.rows_reversed
            })
        });
        hits
    };

    // A map whose cells run past A's end has no bytes of its own to look for.
    let whole = am.cell_ranges().iter().all(|r| r.end <= a_img.len());

    // A's bytes near where the offset puts them.
    if whole && let Some(m) = pick(ai, compatible(by_bytes(am, a_img, b_img, offset)), expected, How::ByBytes) {
        return m;
    }

    // A's axes alone near where the offset puts them: B's values differ.
    if whole && let Some(mut m) = pick(ai, compatible(by_axis(am, a_img, b_img, offset)), expected, How::ByAxis) {
        if m.how == How::Ambiguous {
            return m;
        }
        m.how = How::ByAxis;
        return m;
    }

    match weak.len() {
        0 => MapMatch { a: ai, how: How::NotFound, b: None, alternatives: Vec::new(), same_structure: false },
        n => MapMatch {
            a: ai,
            how: How::StructureDiffers,
            b: (n == 1).then(|| place(weak[0])),
            alternatives: weak.into_iter().map(place).collect(),
            same_structure: false,
        },
    }
}

/// One place: found. Several: the one exactly where the offset puts the map,
/// else ambiguous. None: `None`.
fn pick(ai: usize, mut places: Vec<BPlace>, expected: i64, how: How) -> Option<MapMatch> {
    places.sort_by_key(|p| (p.address.abs_diff(expected.max(0) as u64), p.address));
    places.dedup();
    match places.len() {
        0 => None,
        1 => Some(MapMatch { a: ai, how, b: Some(places[0]), alternatives: Vec::new(), same_structure: true }),
        _ if places[0].address as i64 == expected => {
            let b = places.remove(0);
            Some(MapMatch { a: ai, how, b: Some(b), alternatives: places, same_structure: true })
        }
        _ => Some(MapMatch { a: ai, how: How::Ambiguous, b: None, alternatives: places, same_structure: true }),
    }
}

/// Places in B, near where `offset` puts the map, where A's axis bytes and
/// map bytes are found. With an axis stored apart, the axis is looked for
/// first and the best by map bytes are kept; otherwise the map's own bytes.
fn by_bytes(am: &MapDef, a_img: &[u8], b_img: &[u8], offset: i64) -> Vec<BPlace> {
    let span_of = |ranges: &[Range<usize>]| -> Option<Range<usize>> {
        let s = ranges.iter().map(|r| r.start).min()?;
        let e = ranges.iter().map(|r| r.end).max()?;
        (e <= a_img.len() && s < e).then_some(s..e)
    };
    let cells = am.cell_ranges();
    let window = |r: &Range<usize>| -> Option<Range<usize>> {
        let s = (r.start as i64 + offset - MATCH_SLACK as i64).clamp(0, b_img.len() as i64) as usize;
        let e = (r.end as i64 + offset + MATCH_SLACK as i64).clamp(0, b_img.len() as i64) as usize;
        (e > s).then_some(s..e)
    };
    let to_place = |map_at: i64| u64::try_from(map_at).ok().map(|address| BPlace { map: None, address });

    // An axis stored apart from the map, long enough to be telling.
    let axis = [AxisDir::X, AxisDir::Y]
        .into_iter()
        .filter(|&d| matches!(am.axis(d).source, AxisSource::Memory { .. }))
        .filter_map(|d| am.axis(d).extent(am.axis_len(d)))
        .filter(|r| r.end <= a_img.len() && r.len() >= 4 && !is_plain(&a_img[r.clone()], 3))
        .max_by_key(|r| r.len());
    let other_axes: Vec<Range<usize>> = [AxisDir::X, AxisDir::Y]
        .into_iter()
        .filter(|&d| matches!(am.axis(d).source, AxisSource::Memory { .. }))
        .filter_map(|d| am.axis(d).extent(am.axis_len(d)))
        .filter(|r| r.end <= a_img.len() && Some(r) != axis.as_ref())
        .collect();

    let fits = |delta: i64, ranges: &[Range<usize>]| -> usize {
        ranges
            .iter()
            .map(|r| {
                let bs = r.start as i64 + delta;
                if bs < 0 || bs as usize + r.len() > b_img.len() {
                    return 0;
                }
                let bs = bs as usize;
                a_img[r.clone()].iter().zip(&b_img[bs..bs + r.len()]).filter(|(x, y)| x == y).count()
            })
            .sum()
    };
    let cell_bytes: usize = cells.iter().map(|r| r.len()).sum();

    if let Some(ax) = axis {
        let Some(w) = window(&ax) else { return Vec::new() };
        let needle = &a_img[ax.clone()];
        let hits: Vec<i64> = memchr::memmem::find_iter(&b_img[w.clone()], needle).map(|h| (w.start + h) as i64 - ax.start as i64).collect();
        // Every other axis must be there too; then the best by map bytes.
        let other_len: usize = other_axes.iter().map(|r| r.len()).sum();
        let scored: Vec<(i64, usize)> =
            hits.into_iter().filter(|&d| fits(d, &other_axes) == other_len).map(|d| (d, fits(d, &cells))).collect();
        let best = scored.iter().map(|s| s.1).max().unwrap_or(0);
        // Axes are shared between maps, so an axis alone is not enough: most
        // of the map's bytes must agree as well.
        if best * 2 < cell_bytes {
            return Vec::new();
        }
        return scored.into_iter().filter(|s| s.1 == best).filter_map(|(d, _)| to_place(am.address as i64 + d)).collect();
    }

    // No axis apart: the map's own bytes (with any axis inside them).
    let mut all = cells.clone();
    all.extend(am.axis_ranges(AxisDir::X));
    all.extend(am.axis_ranges(AxisDir::Y));
    let Some(span) = span_of(&all) else { return Vec::new() };
    if span.len() < 8 || cell_bytes < 4 || is_plain(&a_img[span.clone()], 3) {
        return Vec::new();
    }
    let Some(w) = window(&span) else { return Vec::new() };
    memchr::memmem::find_iter(&b_img[w.clone()], &a_img[span.clone()])
        .filter_map(|h| to_place(am.address as i64 + (w.start + h) as i64 - span.start as i64))
        .collect()
}

/// Places in B, near where `offset` puts the map, where every axis A stores
/// in the image is found byte for byte at the same distance from the map, whatever
/// the map's own bytes hold. The longest axis stored apart from the map is
/// looked for; the other axes must agree at the same shift. Used when B's
/// values differ too much from A's reference for [`by_bytes`].
fn by_axis(am: &MapDef, a_img: &[u8], b_img: &[u8], offset: i64) -> Vec<BPlace> {
    let mut axes: Vec<Range<usize>> =
        [AxisDir::X, AxisDir::Y].into_iter().flat_map(|d| am.axis_ranges(d)).filter(|r| r.end <= a_img.len() && r.start < r.end).collect();
    let anchor = [AxisDir::X, AxisDir::Y]
        .into_iter()
        .filter(|&d| matches!(am.axis(d).source, AxisSource::Memory { .. }))
        .filter_map(|d| am.axis(d).extent(am.axis_len(d)))
        .filter(|r| r.end <= a_img.len() && r.len() >= 4 && !is_plain(&a_img[r.clone()], 3))
        .max_by_key(|r| r.len());
    let Some(anchor) = anchor else { return Vec::new() };
    axes.retain(|r| *r != anchor);
    let s = (anchor.start as i64 + offset - MATCH_SLACK as i64).clamp(0, b_img.len() as i64) as usize;
    let e = (anchor.end as i64 + offset + MATCH_SLACK as i64).clamp(0, b_img.len() as i64) as usize;
    if e <= s {
        return Vec::new();
    }
    let all_there = |delta: i64| {
        axes.iter().all(|r| {
            let bs = r.start as i64 + delta;
            bs >= 0
                && (bs as usize).checked_add(r.len()).is_some_and(|end| end <= b_img.len())
                && a_img[r.clone()] == b_img[bs as usize..bs as usize + r.len()]
        })
    };
    let fits_in_b = |delta: i64| {
        am.cell_ranges().iter().all(|r| {
            let bs = r.start as i64 + delta;
            bs >= 0 && (bs as usize).checked_add(r.len()).is_some_and(|end| end <= b_img.len())
        })
    };
    memchr::memmem::find_iter(&b_img[s..e], &a_img[anchor.clone()])
        .map(|h| (s + h) as i64 - anchor.start as i64)
        .filter(|&d| all_there(d) && fits_in_b(d))
        .filter_map(|d| u64::try_from(am.address as i64 + d).ok().map(|address| BPlace { map: None, address }))
        .collect()
}

// ---------------------------------------------------------------------------
// Donor summary (the maps view)
// ---------------------------------------------------------------------------

/// One row of the maps view of a comparison.
#[derive(Clone, Debug, PartialEq)]
pub struct MapRow {
    /// Index into A's maps.
    pub a: usize,
    pub how: How,
    pub b: Option<BPlace>,
    pub cells: usize,
    /// Cells of A that differ from A's reference; `None` with no reference.
    pub changed_in_a: Option<usize>,
    /// Whether A's axes stored in the image differ from A's reference.
    pub axes_changed_in_a: Option<bool>,
    /// Cells of B that differ from B's own reference.
    pub changed_in_b: Option<usize>,
    /// Whether B's stored axes differ from B's own reference.
    pub axes_changed_in_b: Option<bool>,
    /// B's map equals A's reference: the donor's change applies cleanly.
    pub b_equals_a_ref: Option<bool>,
    /// B's map equals A: B already holds the change.
    pub b_equals_a: Option<bool>,
    /// Actual cell words and stored breakpoints, including other bits of
    /// packed words. Stride padding and addresses do not participate.
    pub equal_bytes: Option<bool>,
    /// Why the values cannot be compared despite a matching layout.
    pub unit_issue: Option<String>,
    /// How A's values were expressed in B's units, or missing labels.
    pub unit_note: Option<String>,
    /// Largest |B − A| over the cells, in the map's units.
    pub max_abs_delta: Option<f64>,
    /// Largest |B − A| / |A| over the cells with A not zero, in percent.
    pub max_pct_delta: Option<f64>,
}

impl MapRow {
    pub fn is_changed_in_a(&self) -> bool {
        self.changed_in_a.is_some_and(|n| n > 0) || self.axes_changed_in_a == Some(true)
    }

    pub fn differs_between_sides(&self) -> bool {
        self.b_equals_a == Some(false)
    }

    pub fn is_not_found(&self) -> bool {
        self.how == How::NotFound
    }
}

/// The filters of the maps view.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum RowFilter {
    All,
    /// The default for the donor job.
    #[default]
    ChangedInA,
    DifferentBetweenSides,
    DifferentBytes,
    NotFoundInB,
    Ambiguous,
}

impl RowFilter {
    pub fn keeps(self, row: &MapRow) -> bool {
        match self {
            RowFilter::All => true,
            RowFilter::ChangedInA => row.is_changed_in_a(),
            RowFilter::DifferentBetweenSides => row.differs_between_sides(),
            RowFilter::DifferentBytes => row.equal_bytes == Some(false),
            RowFilter::NotFoundInB => row.is_not_found(),
            RowFilter::Ambiguous => row.how == How::Ambiguous && row.b.is_none(),
        }
    }
}

fn changed_cells(x: &[Option<f64>], y: &[Option<f64>]) -> usize {
    x.iter().zip(y).filter(|(p, q)| p != q).count()
}

/// Compare in B's units. Only discard floating point round-off from
/// equivalent conversions, never round to the display precision.
pub fn physical_delta(a: f64, b: f64) -> f64 {
    let d = b - a;
    if d.abs() <= 8.0 * f64::EPSILON * a.abs().max(b.abs()) { 0.0 } else { d }
}

/// Compare only the bytes that back each definition, at its own addresses.
/// Strided and embedded layouts must not include the gaps between words.
fn equal_bytes(a: &MapDef, a_bytes: &[u8], b: &MapDef, b_bytes: &[u8]) -> Option<bool> {
    let mut equal = true;
    let same = |x: usize, wx: usize, y: usize, wy: usize| Some(a_bytes.get(x..x.checked_add(wx)?)? == b_bytes.get(y..y.checked_add(wy)?)?);
    for r in 0..a.rows as usize {
        for c in 0..a.columns as usize {
            equal &= same(a.cell_offset(r, c), a.width(), b.cell_offset(r, c), b.width())?;
        }
    }
    for d in [AxisDir::X, AxisDir::Y] {
        let width = |m: &MapDef| match m.axis(d).source {
            AxisSource::Memory { storage, .. } | AxisSource::EmbeddedInRow { storage, .. } => Some(storage.width()),
            _ => None,
        };
        match (width(a), width(b)) {
            (None, None) => {}
            (Some(aw), Some(bw)) => {
                for i in 0..a.axis_len(d) {
                    equal &= same(a.axis_offset(d, i)?, aw, b.axis_offset(d, i)?, bw)?;
                }
            }
            _ => return Some(false),
        }
    }
    Some(equal)
}

fn axes_changed(map: &MapDef, current: &[u8], reference: &[u8]) -> bool {
    [AxisDir::X, AxisDir::Y].into_iter().flat_map(|dir| map.axis_ranges(dir)).any(|r| current.get(r.clone()) != reference.get(r))
}

// Across files the same breakpoint may be stored at a different address or
// scaled differently. Compare the breakpoints in map units in display order.
fn axes_equal(a: &MapDef, a_bytes: &[u8], b: &MapDef, b_bytes: &[u8], units: &UnitReview) -> Option<bool> {
    for dir in [AxisDir::X, AxisDir::Y] {
        let x = axis_values_in(a, dir, a_bytes);
        let y = axis_values_in(b, dir, b_bytes);
        for (p, q) in x.into_iter().zip(y) {
            let value = units.convert_axis(dir, p);
            if !value.is_finite() || !q.is_finite() {
                return None;
            }
            if physical_delta(value, q) != 0.0 {
                return Some(false);
            }
        }
    }
    Some(true)
}

/// B definitions without a settled match or an unresolved candidate in A.
/// Keep these separate from donor rows so no B index is ever treated as A.
pub fn unmatched_b<'a>(count: usize, matches: impl IntoIterator<Item = &'a MapMatch>) -> Vec<usize> {
    let mut seen = vec![false; count];
    for m in matches {
        let candidates = if m.b.is_none() { m.alternatives.as_slice() } else { &[] };
        for place in m.b.iter().chain(candidates) {
            if let Some(entry) = place.map.and_then(|i| seen.get_mut(i)) {
                *entry = true;
            }
        }
    }
    seen.into_iter().enumerate().filter_map(|(i, used)| (!used).then_some(i)).collect()
}

/// The rows of the maps view, one per match (from [`match_maps`] on the same
/// `a_maps`). A's maps are read in `a_cur` and `a_ref`; B's at the matched
/// place in `b_cur` and `b_ref`. Values of B are compared only where the
/// match keeps A's structure. Assumes axes move together with the cells.
pub fn donor_changes(
    a_maps: &[MapDef],
    matches: &[MapMatch],
    a_cur: &[u8],
    a_ref: Option<&[u8]>,
    b_cur: &[u8],
    b_ref: Option<&[u8]>,
) -> Vec<MapRow> {
    donor_changes_with_maps(a_maps, &[], matches, a_cur, a_ref, b_cur, b_ref)
}

/// As [`donor_changes`], using B's own definition for cells, axes and scaling.
/// This returns one donor row per match. [`unmatched_b`] completes the report
/// after all batches have been processed.
pub fn donor_changes_with_maps(
    a_maps: &[MapDef],
    b_maps: &[MapDef],
    matches: &[MapMatch],
    a_cur: &[u8],
    a_ref: Option<&[u8]>,
    b_cur: &[u8],
    b_ref: Option<&[u8]>,
) -> Vec<MapRow> {
    matches
        .iter()
        .filter_map(|m| {
            let am = a_maps.get(m.a)?;
            let va = map_values(am, a_cur, 0);
            let va_ref = a_ref.map(|r| map_values(am, r, 0));
            let mut row = MapRow {
                a: m.a,
                how: m.how,
                b: m.b,
                cells: am.cells(),
                changed_in_a: va_ref.as_ref().map(|r| changed_cells(&va, r)),
                axes_changed_in_a: a_ref.map(|r| axes_changed(am, a_cur, r)),
                changed_in_b: None,
                axes_changed_in_b: None,
                b_equals_a_ref: None,
                b_equals_a: None,
                equal_bytes: None,
                unit_issue: None,
                unit_note: None,
                max_abs_delta: None,
                max_pct_delta: None,
            };
            if let (Some(b), true) = (m.b, m.how.is_found()) {
                let shift = b.address as i64 - am.address as i64;
                let inferred;
                let bm = if let Some(def) = b.map.and_then(|i| b_maps.get(i)) {
                    def
                } else if shift == 0 {
                    am
                } else {
                    let Some(layout) = moved(am, shift) else { return Some(row) };
                    inferred = layout;
                    &inferred
                };
                if am.columns != bm.columns || am.rows != bm.rows {
                    return Some(row);
                }
                let vb = map_values(bm, b_cur, 0);
                row.changed_in_b = b_ref.map(|r| changed_cells(&vb, &map_values(bm, r, 0)));
                row.axes_changed_in_b = b_ref.map(|r| axes_changed(bm, b_cur, r));
                row.equal_bytes = equal_bytes(am, a_cur, bm, b_cur);
                let units = match transfer::unit_review(am, bm) {
                    Ok(u) if u.unknown.is_empty() => u,
                    Ok(u) => {
                        row.unit_issue = Some(u.unknown.join(" · "));
                        return Some(row);
                    }
                    Err(e) => {
                        row.unit_issue = Some(e.to_string());
                        return Some(row);
                    }
                };
                if !units.conversions.is_empty() {
                    row.unit_note = Some(units.conversions.join(" · "));
                } else if !units.unlabelled.is_empty() {
                    row.unit_note = Some(format!("No unit labels for {}", units.unlabelled.join(", ")));
                }
                // A shared ID may identify the same physical axes in different
                // storage or units. This never promotes a weak match for copying.
                if !m.same_structure && axes_equal(am, a_cur, bm, b_cur, &units) != Some(true) {
                    return Some(row);
                }
                let equals_b = |cells: &[Option<f64>], bytes: &[u8]| {
                    let mut same = true;
                    for (&x, &y) in cells.iter().zip(&vb) {
                        let converted = units.convert_value(x?);
                        if !converted.is_finite() {
                            return None;
                        }
                        same &= physical_delta(converted, y?) == 0.0;
                    }
                    Some(same && axes_equal(am, bytes, bm, b_cur, &units)?)
                };
                row.b_equals_a_ref = va_ref.as_ref().zip(a_ref).and_then(|(r, bytes)| equals_b(r, bytes));
                row.b_equals_a = equals_b(&va, a_cur);
                for (&x, &y) in va.iter().zip(&vb) {
                    let (Some(x), Some(y)) = (x, y) else { continue };
                    let x = units.convert_value(x);
                    let delta = physical_delta(x, y).abs();
                    if !delta.is_finite() {
                        continue;
                    }
                    row.max_abs_delta = Some(row.max_abs_delta.unwrap_or(0.0).max(delta));
                    if x != 0.0 && units.ratio_refusal.is_none() {
                        row.max_pct_delta = Some(row.max_pct_delta.unwrap_or(0.0).max(delta / x.abs() * 100.0));
                    }
                }
            }
            Some(row)
        })
        .collect()
}

#[cfg(test)]
mod conversion_tests {
    use super::*;
    use crate::DataMode;
    use crate::maps::Formula;

    #[test]
    fn values_are_read_through_a_formula_or_a_reciprocal_and_the_span_is_measured_through_it() {
        // Shown = x * x / 10 on a u8: 0 to 6502.5.
        let mut f = MapDef::new("f", "e", 0, 2, 1, DataMode::U8);
        f.set_formula(Some(Formula::new("x * x / 10", None)));
        let img = [10u8, 20, 0, 0];
        assert_eq!(map_values(&f, &img, 0), [Some(10.0), Some(40.0)]);
        assert_eq!(cell_delta(&f, &img, &[20, 20, 0, 0], 0), [Some(30.0), Some(0.0)]);
        assert!((type_span(&f) - 6502.5).abs() < 1e-9, "the spread of the shown values: {}", type_span(&f));

        // A reciprocal conversion was read as a straight line here before.
        let mut r = MapDef::new("r", "e", 0, 2, 1, DataMode::U8);
        r.reciprocal = true;
        r.factor = 100.0;
        r.pre_offset = 0.0;
        let img = [4u8, 10, 0, 0];
        assert_eq!(map_values(&r, &img, 0), [Some(25.0), Some(10.0)]);

        // A cell the formula shows as an error is no value at all.
        let mut e = MapDef::new("e", "e", 0, 2, 1, DataMode::U8);
        e.set_formula(Some(Formula::new("10 / x", None)));
        assert_eq!(map_values(&e, &[0, 5], 0), [None, Some(2.0)]);
    }
}
