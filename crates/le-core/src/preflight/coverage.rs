//! Classify changed bytes by configured spans, independently of map validity
//! and checksum verdicts. A storage byte counts once even when blocks overlap.

use super::{Finding, Review};
use crate::checksum::{self, Block, Registry};
use crate::selection::merge;
use std::ops::Range;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CoverageChanges {
    pub covered: usize,
    pub uncovered: usize,
    pub storage: usize,
    /// A missing provider or an invalid range makes storage attribution provisional.
    pub uncertain: bool,
}

pub struct Coverage {
    gaps: Vec<Range<usize>>,
    storage: Vec<Range<usize>>,
    uncertain: bool,
}

fn contains(spans: &[Range<usize>], at: usize) -> bool {
    spans.get(spans.partition_point(|r| r.end <= at)).is_some_and(|r| r.contains(&at))
}

impl Coverage {
    pub fn new(blocks: &[Block], len: usize, registry: &Registry) -> Option<Self> {
        if blocks.is_empty() {
            return None;
        }
        let mut storage = Vec::new();
        let mut uncertain = false;
        for block in blocks {
            uncertain |= block.ranges.is_empty() || block.ranges.iter().any(|r| r.start >= r.end || r.end > len as u64);
            match block.storage_range(registry) {
                Some(r) if !r.is_empty() && r.end <= len => storage.push(r),
                _ => uncertain = true,
            }
        }
        let storage = merge(storage);
        let mut gaps = Vec::new();
        for r in checksum::uncovered(blocks, len).into_iter().filter(|r| !r.is_empty()) {
            let mut at = r.start;
            for stored in &storage[storage.partition_point(|s| s.end <= at)..] {
                if stored.start >= r.end {
                    break;
                }
                if at < stored.start {
                    gaps.push(at..stored.start);
                }
                at = stored.end;
            }
            if at < r.end {
                gaps.push(at..r.end);
            }
        }
        Some(Self { gaps, storage, uncertain })
    }

    /// First byte in the selected interval outside known spans and storage.
    pub fn first_uncovered(&self, range: Range<usize>) -> Option<usize> {
        let gap = self.gaps.get(self.gaps.partition_point(|g| g.end <= range.start))?;
        let at = gap.start.max(range.start);
        (at < range.end).then_some(at)
    }

    pub fn uncertain(&self) -> bool {
        self.uncertain
    }

    pub(super) fn annotate(&self, report: &mut Review, original: &[u8], bytes: &[u8]) {
        let mut changes = CoverageChanges { uncertain: self.uncertain, ..Default::default() };
        if report.changed_bytes > 0 {
            for (at, (&a, &b)) in original.iter().zip(bytes).enumerate().filter(|(_, (a, b))| a != b) {
                if contains(&self.storage, at) {
                    changes.storage += 1;
                } else if contains(&self.gaps, at) {
                    changes.uncovered += 1;
                    report.note(Finding::OutsideChecksum, Some(at), || format!("{a:02X} → {b:02X}"));
                } else {
                    changes.covered += 1;
                }
            }
        }
        report.coverage = Some(changes);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::checksum::{Algorithm, Complement, Order, Storage, SumSpec};
    use crate::{DataMode, maps::MapDef};

    fn block() -> Block {
        Block::new(
            "Sum",
            Algorithm::Sum(SumSpec::new(1, 8, Complement::None, Order::Big)),
            std::iter::once(2..5).collect(),
            Storage { offset: 8, order: Order::Big, with_complement: false },
        )
    }

    #[test]
    fn verified_sum_still_flags_one_mapped_change_outside_coverage() {
        let map = MapDef::new("Pressure", "e", 6, 1, 1, DataMode::U8);
        let mut original = [10; 16];
        original[8] = 30;
        let mut bytes = original;
        bytes[6] = 11;
        let blocks = [block()];
        let registry = Registry::empty();
        assert_eq!(checksum::verify(&blocks, &bytes, Default::default(), &registry)[0].status, checksum::Status::Verified);
        let mut report = super::super::scan(&original, &bytes, std::iter::once(&map));
        Coverage::new(&blocks, 16, &registry).unwrap().annotate(&mut report, &original, &bytes);
        assert_eq!(report.coverage.unwrap(), CoverageChanges { uncovered: 1, ..Default::default() });
        assert_eq!(report.findings.len(), 1);
        assert_eq!(report.findings[&Finding::OutsideChecksum].examples[0].0, Some(6));
    }

    #[test]
    fn merged_storage_and_data_are_disjoint_even_for_overlaps() {
        let a = block();
        let mut b = a.clone();
        b.storage.with_complement = true;
        b.ranges = vec![(3..6).into(), (8..9).into()];
        let coverage = Coverage::new(&[a, b], 16, &Registry::empty()).unwrap();
        assert_eq!(coverage.first_uncovered(2..6), None);
        assert_eq!(coverage.first_uncovered(4..8), Some(6));
        assert_eq!(coverage.first_uncovered(8..10), None);
        assert_eq!(coverage.first_uncovered(9..11), Some(10));
        let mut report = Review { changed_bytes: 16, ..Default::default() };
        coverage.annotate(&mut report, &[0; 16], &[1; 16]);
        assert_eq!(report.coverage.unwrap(), CoverageChanges { covered: 4, uncovered: 10, storage: 2, uncertain: false });
        assert_eq!(report.findings[&Finding::OutsideChecksum].count, 10);
    }

    #[test]
    fn absent_or_unsized_storage_is_never_confirmed() {
        let registry = Registry::empty();
        assert!(Coverage::new(&[], 16, &registry).is_none());
        let mut a = block();
        a.storage.offset = u64::MAX;
        assert!(Coverage::new(&[a], 16, &registry).unwrap().uncertain());
        let mut b = block();
        b.algorithm = Algorithm::Routine { id: "missing".into(), params: serde_json::Value::Null };
        assert!(Coverage::new(&[b], 16, &registry).unwrap().uncertain());
    }
}
