//! Differences between the current bytes and a reference (SPEC3 HEX-9).
//!
//! [`Diffs`] is the sorted list of changed byte runs. Views use it to step
//! through differences (`E`/`V`/`N`/`L`), to list them, and to put ticks on the
//! overview bar. The reference is whatever bytes the image compares against:
//! the project's original now, any chosen version later.

use std::ops::Range;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Diffs {
    runs: Vec<Range<usize>>,
    bytes: usize,
}

impl Diffs {
    /// Compare `current` against `reference` (same length expected; the
    /// shorter decides). Equal stretches are skipped 64 bytes at a time.
    pub fn compute(current: &[u8], reference: &[u8]) -> Diffs {
        let len = current.len().min(reference.len());
        let mut runs: Vec<Range<usize>> = Vec::new();
        let mut bytes = 0;
        let mut at = 0;
        while at < len {
            if at + 64 <= len && current[at..at + 64] == reference[at..at + 64] {
                at += 64;
                continue;
            }
            let end = (at + 64).min(len);
            while at < end {
                if current[at] != reference[at] {
                    bytes += 1;
                    match runs.last_mut() {
                        Some(last) if last.end == at => last.end = at + 1,
                        _ => runs.push(at..at + 1),
                    }
                }
                at += 1;
            }
        }
        Diffs { runs, bytes }
    }

    /// Changed byte runs, sorted, none touching.
    pub fn runs(&self) -> &[Range<usize>] {
        &self.runs
    }

    pub fn len(&self) -> usize {
        self.runs.len()
    }

    pub fn is_empty(&self) -> bool {
        self.runs.is_empty()
    }

    /// Changed bytes in all.
    pub fn bytes(&self) -> usize {
        self.bytes
    }

    /// Index of the run holding `offset`, if any.
    pub fn index_at(&self, offset: usize) -> Option<usize> {
        let i = self.runs.partition_point(|r| r.end <= offset);
        self.runs.get(i).filter(|r| r.start <= offset).map(|_| i)
    }

    /// Index of the first run starting after `offset`, skipping the run that holds it.
    pub fn next(&self, offset: usize) -> Option<usize> {
        let i = self.runs.partition_point(|r| r.start <= offset);
        (i < self.runs.len()).then_some(i)
    }

    /// Index of the last run starting before the run that holds `offset` (or before `offset`).
    pub fn prev(&self, offset: usize) -> Option<usize> {
        let start = self.index_at(offset).map_or(offset, |i| self.runs[i].start);
        self.runs.partition_point(|r| r.start < start).checked_sub(1)
    }

    /// Index of the run whose start is nearest `offset`, among runs that
    /// overlap `within`.
    pub fn nearest(&self, offset: usize, within: Range<usize>) -> Option<usize> {
        let first = self.runs.partition_point(|r| r.end <= within.start);
        let last = self.runs.partition_point(|r| r.start < within.end);
        (first..last).min_by_key(|&i| self.runs[i].start.abs_diff(offset))
    }

    /// For each of `rows` equal slices of a `len`-byte image, whether it holds a difference.
    pub fn ticks(&self, len: usize, rows: usize) -> Vec<bool> {
        let mut out = vec![false; rows];
        if len == 0 || rows == 0 {
            return out;
        }
        for r in &self.runs {
            let (a, b) = (r.start * rows / len, (r.end - 1) * rows / len);
            for t in &mut out[a.min(rows - 1)..=b.min(rows - 1)] {
                *t = true;
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn runs_navigation_and_ticks() {
        let reference = vec![0u8; 1000];
        let mut current = reference.clone();
        for o in [5, 6, 7, 200, 202, 999] {
            current[o] = 1;
        }
        let d = Diffs::compute(&current, &reference);
        assert_eq!(d.runs(), &[5..8, 200..201, 202..203, 999..1000]);
        assert_eq!(d.bytes(), 6);
        assert_eq!(d.index_at(6), Some(0));
        assert_eq!(d.index_at(8), None);
        assert_eq!(d.next(0), Some(0));
        assert_eq!(d.next(6), Some(1), "from inside a run, next is the following run");
        assert_eq!(d.next(999), None);
        assert_eq!(d.prev(201), Some(1));
        assert_eq!(d.prev(200), Some(0), "from a run's start, previous is the run before");
        assert_eq!(d.prev(6), None);
        assert_eq!(d.prev(5000), Some(3));
        assert_eq!(d.nearest(203, 150..260), Some(2));
        assert_eq!(d.nearest(203, 300..900), None);
        let t = d.ticks(1000, 10);
        assert_eq!(t, vec![true, false, true, false, false, false, false, false, false, true]);
    }

    #[test]
    fn eight_mib_with_no_changes_is_quick_and_empty() {
        let a = crate::synthetic_image(8 << 20, 1);
        let start = std::time::Instant::now();
        let d = Diffs::compute(&a, &a);
        assert!(d.is_empty());
        // Generous: a debug build; release is about a millisecond.
        assert!(start.elapsed().as_millis() < 500);
    }
}
