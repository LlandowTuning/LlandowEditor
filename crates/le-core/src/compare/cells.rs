//! Where the cells of a selection or a map sit in another file.
//!
//! A place counts when four cells in five agree, so every start in B has to be
//! ruled out, not just looked up. Comparing cell by cell gives up on a start
//! only after a fifth of the cells have disagreed: for 500 cells in an 8 MiB
//! file that is most of a thousand million comparisons. So the starts are
//! thinned out first. The cells are split into [`GROUPS`] runs, and each cell
//! of B is marked with the runs that hold any value it would agree with. The
//! marks inside a run can be counted for the next start from the count for
//! this one, by the cell that enters and the one that leaves. A start whose
//! counts add up to fewer cells than must agree cannot be a place. The others
//! are compared cell by cell. Nothing is lost: a mark is only ever too
//! generous.

use std::ops::Range;

use super::Candidate;
use crate::{DataMode, decode};

/// Most places [`find_cells`] returns.
pub const MAX_FOUND: usize = 200;
/// Most cells of a selection or a map that [`find_cells`] looks for.
pub const MAX_PATTERN_CELLS: usize = 2048;
/// Share of the cells that may be off, tolerance aside, for a place still to
/// count: a tuned map is found where most of it is as it was.
const MAY_DIFFER: f64 = 0.2;
/// Runs the cells are split into: one bit each of a mark.
const GROUPS: usize = 8;
/// Starts gone through between two looks at whether to stop.
const CHUNK: usize = 1 << 14;
/// Above this tolerance nearly every value agrees with every other, and the
/// bounds of what agrees are no longer exact enough to rely on.
const MOST_TOLERANCE: f64 = 0.9;

/// Every place in B where the cells of `range` of A are found, as offsets
/// (byte `a` of A is byte `a + offset` of B). A cell agrees when the values
/// are equal, or differ by no more than `tolerance` (0.05 is 5 %) of the
/// larger; a place counts when at least four cells in five agree. Best first,
/// ties going to the offset nearest `near`; [`MAX_FOUND`] at most. Empty when
/// the cells are too plain to place (all one or two values).
pub fn find_cells(a: &[u8], b: &[u8], range: Range<usize>, mode: DataMode, signed: bool, tolerance: f64, near: i64) -> Vec<Candidate> {
    find_cells_in(a, b, range, mode, signed, tolerance, near, None)
}

/// As [`find_cells`], optionally restricting where a match may start in B.
/// Overlapping bands count a place once. An empty set allows no starts.
/// Only eligible places compete for the [`MAX_FOUND`] slots.
#[allow(clippy::too_many_arguments)]
pub fn find_cells_in(
    a: &[u8],
    b: &[u8],
    range: Range<usize>,
    mode: DataMode,
    signed: bool,
    tolerance: f64,
    near: i64,
    starts: Option<Vec<Range<usize>>>,
) -> Vec<Candidate> {
    find_cells_until(a, b, range, mode, signed, tolerance, near, starts, &|| false).unwrap_or_default()
}

/// As [`find_cells_in`], asking `stop` now and then: `None` once it says so.
#[allow(clippy::too_many_arguments)]
pub fn find_cells_until(
    a: &[u8],
    b: &[u8],
    range: Range<usize>,
    mode: DataMode,
    signed: bool,
    tolerance: f64,
    near: i64,
    starts: Option<Vec<Range<usize>>>,
    stop: &dyn Fn() -> bool,
) -> Option<Vec<Candidate>> {
    let w = mode.width();
    let start = range.start.min(a.len());
    let cells = (range.end.min(a.len()).saturating_sub(start) / w).min(MAX_PATTERN_CELLS);
    let Some(pattern) = Pattern::read(&a[start..start + cells * w], mode, signed, tolerance) else { return Some(Vec::new()) };
    let mut search = Search { pattern, b, start, near, found: Vec::new(), compared: 0 };
    search.run(starts, stop).then(|| search.best())
}

/// The cells looked for.
struct Pattern {
    mode: DataMode,
    signed: bool,
    tolerance: f64,
    cells: Vec<(u32, f64)>,
    /// Cells that may disagree at a place.
    allowed: usize,
    marks: Marks,
}

impl Pattern {
    /// `None` when the cells are too few or too plain to place.
    fn read(bytes: &[u8], mode: DataMode, signed: bool, tolerance: f64) -> Option<Pattern> {
        let w = mode.width();
        let cells: Vec<(u32, f64)> =
            (0..bytes.len() / w).filter_map(|i| decode(bytes, i * w, mode)).map(|raw| (raw, mode.number(raw, signed))).collect();
        let mut kinds: Vec<u32> = cells.iter().map(|c| c.0).collect();
        kinds.sort_unstable();
        kinds.dedup();
        if kinds.len() < 3 {
            return None;
        }
        let tolerance = tolerance.max(0.0);
        let allowed = (cells.len() as f64 * MAY_DIFFER) as usize;
        let marks = Marks::new(&cells, mode, signed, tolerance);
        Some(Pattern { mode, signed, tolerance, cells, allowed, marks })
    }

    /// The cells of group `g`, by index.
    fn group(cells: usize, g: usize) -> Range<usize> {
        cells * g / GROUPS..cells * (g + 1) / GROUPS
    }
}

/// Which groups hold a value that a cell of B would agree with: a bit per group.
struct Marks {
    /// The mark of every raw value, for cells of one or two bytes.
    table: Vec<u8>,
    /// Else: `masks[i]` holds from `edges[i - 1]` up to `edges[i]`.
    edges: Vec<f64>,
    masks: Vec<u8>,
}

impl Marks {
    fn new(cells: &[(u32, f64)], mode: DataMode, signed: bool, tolerance: f64) -> Marks {
        // Where the values that agree with a cell begin and end, by group. The
        // ends are moved out a little, for the rounding in the comparison.
        let mut always = 0u8;
        let mut ends: Vec<(f64, usize, i32)> = Vec::new();
        for g in 0..GROUPS {
            for &(_, x) in &cells[Pattern::group(cells.len(), g)] {
                if !x.is_finite() || tolerance >= MOST_TOLERANCE {
                    always |= 1 << g;
                    continue;
                }
                let (near, far) = (x.abs() * (1.0 - tolerance), x.abs() / (1.0 - tolerance));
                let (near, far) = (near * (1.0 - 1e-12) - 1e-300, far * (1.0 + 1e-12) + 1e-300);
                let (from, to) = if x < 0.0 { (-far, -near) } else { (near, far) };
                ends.extend([(from, g, 1), (to, g, -1)]);
            }
        }
        ends.sort_unstable_by(|x, y| x.0.total_cmp(&y.0));
        let mut open = [0i32; GROUPS];
        let (mut edges, mut masks) = (Vec::new(), vec![always]);
        for at_edge in ends.chunk_by(|x, y| x.0 == y.0) {
            for &(_, g, step) in at_edge {
                open[g] += step;
            }
            edges.push(at_edge[0].0);
            masks.push((0..GROUPS).filter(|&g| open[g] > 0).fold(always, |mask, g| mask | 1 << g));
        }
        let mut marks = Marks { table: Vec::new(), edges, masks };
        if mode.width() <= 2 {
            marks.table = (0..1u32 << (8 * mode.width())).map(|raw| marks.of_number(mode.number(raw, signed))).collect();
        }
        marks
    }

    fn of_number(&self, y: f64) -> u8 {
        // Infinity is within any share of itself of every number.
        if !y.is_finite() { u8::MAX } else { self.masks[self.edges.partition_point(|&e| e <= y)] }
    }

    #[inline]
    fn of(&self, raw: u32, mode: DataMode, signed: bool) -> u8 {
        self.table.get(raw as usize).copied().unwrap_or_else(|| self.of_number(mode.number(raw, signed)))
    }
}

struct Search<'a> {
    pattern: Pattern,
    b: &'a [u8],
    /// Where the pattern sits in A.
    start: usize,
    near: i64,
    found: Vec<Candidate>,
    /// Cells compared one by one: the work of the search, for the tests.
    compared: usize,
}

impl Search<'_> {
    /// Go through the allowed starts. False when it was stopped.
    fn run(&mut self, starts: Option<Vec<Range<usize>>>, stop: &dyn Fn() -> bool) -> bool {
        let Some(last) = self.b.len().checked_sub(self.pattern.cells.len() * self.pattern.mode.width()) else { return !stop() };
        let bands = starts.map_or_else(|| std::iter::once(0..last + 1).collect(), crate::selection::merge);
        let mut marks = Vec::new();
        for band in bands {
            let end = band.end.min(last + 1);
            for from in (band.start..end).step_by(CHUNK) {
                if stop() {
                    return false;
                }
                self.chunk(from..end.min(from + CHUNK), &mut marks);
                if self.found.len() > 64 * MAX_FOUND {
                    self.keep_best();
                }
            }
        }
        !stop()
    }

    fn chunk(&mut self, starts: Range<usize>, marks: &mut Vec<u8>) {
        let Pattern { mode, signed, ref cells, allowed, marks: ref known, .. } = self.pattern;
        let (w, n) = (mode.width(), cells.len());
        // The mark of every cell a start in this chunk can reach.
        marks.clear();
        let reach = starts.start..starts.end + (n - 1) * w;
        marks.extend(reach.map(|at| decode(self.b, at, mode).map_or(0, |raw| known.of(raw, mode, signed))));
        let marks = &marks[..];
        let groups: [Range<usize>; GROUPS] = std::array::from_fn(|g| Pattern::group(n, g));
        let bit = |at: usize, g: usize| usize::from(marks[at] >> g & 1);
        for first in 0..w.min(starts.len()) {
            let mut may_agree: usize =
                groups.iter().enumerate().map(|(g, r)| r.clone().filter(|i| bit(first + i * w, g) == 1).count()).sum();
            let mut at = first;
            loop {
                if may_agree + allowed >= n {
                    self.compare(starts.start + at);
                }
                if at + w >= starts.len() {
                    break;
                }
                for (g, r) in groups.iter().enumerate() {
                    may_agree += bit(at + r.end * w, g);
                    may_agree -= bit(at + r.start * w, g);
                }
                at += w;
            }
        }
    }

    /// Compare the cells at one start, and keep it when enough of them agree.
    fn compare(&mut self, at: usize) {
        let Pattern { mode, signed, tolerance, ref cells, allowed, .. } = self.pattern;
        let mut off = 0;
        for (i, &(raw, x)) in cells.iter().enumerate() {
            let Some(other) = decode(self.b, at + i * mode.width(), mode) else { return };
            self.compared += 1;
            let y = mode.number(other, signed);
            // Not a number is never near anything.
            let near = (x - y).abs() <= tolerance * x.abs().max(y.abs());
            if raw != other && !near {
                off += 1;
                if off > allowed {
                    return;
                }
            }
        }
        self.found.push(Candidate { offset: at as i64 - self.start as i64, score: 1.0 - off as f64 / cells.len() as f64 });
    }

    fn keep_best(&mut self) {
        let near = self.near;
        self.found.sort_by(|x, y| {
            y.score.total_cmp(&x.score).then(x.offset.abs_diff(near).cmp(&y.offset.abs_diff(near))).then(x.offset.cmp(&y.offset))
        });
        self.found.truncate(MAX_FOUND);
    }

    fn best(mut self) -> Vec<Candidate> {
        self.keep_best();
        self.found
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn allowed_starts_are_filtered_before_ranking_and_limiting_cell_matches() {
        use crate::DataMode;
        let pattern = [1, 2, 3, 4];
        let b = pattern.repeat(MAX_FOUND + 1);
        let last = b.len() - pattern.len();
        let find = |starts| find_cells_in(&pattern, &b, 0..pattern.len(), DataMode::U8, false, 0.0, 0, starts);
        let all = find(None);
        assert_eq!(all.len(), MAX_FOUND);
        assert!(all.iter().all(|c| c.offset < last as i64));
        assert!(find(Some(vec![])).is_empty());
        // The last hit starts on the last eligible byte. Overlapping bands
        // and an out-of-file range must neither duplicate it nor overrun B.
        let hits = find(Some(vec![last..last + 1, b.len()..usize::MAX, last - 1..last + 1]));
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].offset, last as i64);
    }

    #[test]
    fn find_cells_places_a_map_exactly_and_within_a_tolerance() {
        use crate::DataMode;
        // A 16-bit map of 32 cells at 0x40 in A; in B it sits at 0x100 with two cells tuned.
        let mut a = vec![0u8; 0x200];
        let mut b = vec![0xFFu8; 0x300];
        for i in 0..32u16 {
            let v = 1000 + i * 37;
            a[0x40 + i as usize * 2..][..2].copy_from_slice(&v.to_be_bytes());
            b[0x100 + i as usize * 2..][..2].copy_from_slice(&v.to_be_bytes());
        }
        b[0x100 + 6..][..2].copy_from_slice(&5000u16.to_be_bytes());
        b[0x100 + 20..][..2].copy_from_slice(&6000u16.to_be_bytes());
        let found = find_cells(&a, &b, 0x40..0x80, DataMode::U16HiLo, false, 0.0, 0);
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].offset, 0xC0);
        assert!((found[0].score - 30.0 / 32.0).abs() < 1e-9);
        // Every cell 2 % higher: not found exactly, found within 5 %.
        let mut c = vec![0u8; 0x300];
        for i in 0..32u16 {
            let v = ((1000 + i * 37) as f64 * 1.02) as u16;
            c[0x180 + i as usize * 2..][..2].copy_from_slice(&v.to_be_bytes());
        }
        assert!(find_cells(&a, &c, 0x40..0x80, DataMode::U16HiLo, false, 0.0, 0).is_empty());
        let near = find_cells(&a, &c, 0x40..0x80, DataMode::U16HiLo, false, 0.05, 0);
        assert_eq!(near.first().map(|f| f.offset), Some(0x140));
        // Erased flash is too plain to place.
        assert!(find_cells(&b, &a, 0..0x40, DataMode::U16HiLo, false, 0.0, 0).is_empty());
    }

    /// A cheap generator, the same numbers every time.
    fn numbers(seed: u64) -> impl FnMut() -> u32 {
        let mut x = seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1;
        move || {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            (x >> 24) as u32
        }
    }

    /// Every place, by comparing every cell everywhere.
    fn by_hand(a: &[u8], b: &[u8], range: Range<usize>, mode: DataMode, signed: bool, tolerance: f64) -> Vec<(i64, f64)> {
        let w = mode.width();
        let cells = range.len() / w;
        let cell = |bytes: &[u8], at: usize| {
            let raw = decode(bytes, at, mode).unwrap();
            (raw, mode.number(raw, signed))
        };
        let mut found = Vec::new();
        for q in 0..=b.len() - cells * w {
            let off = (0..cells)
                .filter(|i| {
                    let ((raw, x), (other, y)) = (cell(a, range.start + i * w), cell(b, q + i * w));
                    let close = (x - y).abs() <= tolerance * x.abs().max(y.abs());
                    raw != other && !close
                })
                .count();
            if off <= (cells as f64 * MAY_DIFFER) as usize {
                found.push((q as i64 - range.start as i64, 1.0 - off as f64 / cells as f64));
            }
        }
        found
    }

    #[test]
    fn leaving_places_out_early_never_loses_one() {
        use DataMode::*;
        let mut next = numbers(3);
        let mut hits = 0;
        for round in 0..400 {
            let mode = [U8, U16HiLo, U16LoHi, U32HiLo, U32LoHi, F32HiLo, F32LoHi][round % 7];
            let (w, signed) = (mode.width(), round % 2 == 0);
            let tolerance = [0.0, 0.05, 0.2, 0.5, 0.95][round % 5];
            let cells = 3 + next() as usize % 40;
            // Few and awkward values, so that places are found, nearly found and not found.
            let odd = [f32::NAN, f32::INFINITY, f32::NEG_INFINITY, -0.0, 0.0, 1.5, -1.5, 1e30, 1e-40];
            let value = |out: &mut Vec<u8>, next: &mut dyn FnMut() -> u32| {
                let raw = match (mode.is_float(), next() % 4) {
                    (true, 0) => odd[next() as usize % odd.len()].to_bits(),
                    (true, _) => ((next() % 9) as f32).to_bits(),
                    (false, 0) => (next() % 7).wrapping_neg(),
                    (false, _) => 100 + next() % 90,
                };
                let at = out.len();
                out.resize(at + w, 0);
                mode.encode(raw, &mut out[at..]);
            };
            let mut a = vec![9; 5];
            (0..cells).for_each(|_| value(&mut a, &mut next));
            let mut b = vec![1; round % 4];
            for part in 0..6 {
                (0..cells / 2).for_each(|_| value(&mut b, &mut next));
                if part % 2 == 0 {
                    // The cells themselves, some of them changed.
                    let at = b.len();
                    b.extend_from_slice(&a[5..]);
                    for _ in 0..part * cells / 10 {
                        b[at + next() as usize % cells * w] ^= 0x15;
                    }
                }
            }
            let range = 5..5 + cells * w;
            let mut want = by_hand(&a, &b, range.clone(), mode, signed, tolerance);
            want.sort_by(|x, y| y.1.total_cmp(&x.1).then(x.0.unsigned_abs().cmp(&y.0.unsigned_abs())).then(x.0.cmp(&y.0)));
            want.truncate(MAX_FOUND);
            let got = find_cells(&a, &b, range, mode, signed, tolerance, 0);
            if Pattern::read(&a[5..], mode, signed, tolerance).is_none() {
                want.clear(); // too plain to place
            }
            assert_eq!(got.iter().map(|c| (c.offset, c.score)).collect::<Vec<_>>(), want, "round {round}: {mode:?}, {tolerance}");
            hits += got.len();
        }
        assert!(hits > 400, "the case needs places to find: {hits}");
    }

    #[test]
    fn a_long_selection_is_not_compared_at_every_byte_of_the_file() {
        // 500 cells of a 16-bit map, in a file of mixed data and erased flash.
        let mut next = numbers(1);
        let mut b: Vec<u8> = (0..1 << 20).map(|_| next() as u8).collect();
        b[0x80000..0xA0000].fill(0xFF);
        let a: Vec<u8> = (0..500u16).flat_map(|i| (900 + i * 41).to_be_bytes()).collect();
        b[0xC0001..0xC0001 + a.len()].copy_from_slice(&a);
        for tolerance in [0.0, 0.05, 0.2, 0.5] {
            let pattern = Pattern::read(&a, DataMode::U16HiLo, false, tolerance).unwrap();
            let mut search = Search { pattern, b: &b, start: 0, near: 0, found: Vec::new(), compared: 0 };
            assert!(search.run(None, &|| false));
            // Giving up after a fifth of the cells is 100 comparisons for each byte of the file.
            assert!(search.compared < b.len(), "{} comparisons at {tolerance}", search.compared);
            assert_eq!(search.best()[0], Candidate { offset: 0xC0001, score: 1.0 });
        }
    }

    #[test]
    fn a_search_stops_when_told_to() {
        let mut next = numbers(1);
        let b: Vec<u8> = (0..CHUNK * 8).map(|_| next() as u8).collect();
        let asked = std::cell::Cell::new(0);
        let stop = || {
            asked.set(asked.get() + 1);
            asked.get() > 2
        };
        let find = |stop: &dyn Fn() -> bool| find_cells_until(&b, &b, 64..128, DataMode::U8, false, 0.0, 0, None, stop);
        assert_eq!(find(&stop), None);
        assert_eq!(asked.get(), 3, "it does not go on to the end");
        assert_eq!(find(&|| false).unwrap()[0].offset, 0);
        asked.set(0);
        assert_eq!(crate::compare::best_offset_until(&b, &b, 512, 256, 0, b.len() as u64, &stop), None);
        assert_eq!(asked.get(), 3);
    }
}
