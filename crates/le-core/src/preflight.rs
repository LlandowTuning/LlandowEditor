//! Read-only checks of the proposed file against the project's Original.
//! The grid can have a different comparison baseline. Only the enabled
//! definitions for the exported element explain differences in this report.

use std::collections::BTreeMap;

pub mod bad_read;
mod coverage;
pub mod mirrors;
use crate::checksum::Registry;
use crate::decode;
use crate::maps::{AxisDir, Domain, MapDef};
use crate::project::Project;
pub use coverage::{Coverage, CoverageChanges};

/// Bound the detail kept even for a whole-file replacement. Counts are exact.
const MAX_EXAMPLES: usize = 20;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Finding {
    InvalidDefinition,
    NonFinite,
    OutsideBounds,
    AxisOrder,
    ReadOnly,
    StorageLimit,
    LargeChange,
    PotentialMap,
    Unmapped,
    OutsideChecksum,
    MirrorDivergence,
    MirrorUnchecked,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Group {
    pub count: usize,
    /// File offset and description. A bad definition can have no valid offset.
    pub examples: Vec<(Option<usize>, String)>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Review {
    pub changed_bytes: usize,
    pub changed_maps: usize,
    pub unmapped_bytes: usize,
    pub coverage: Option<CoverageChanges>,
    pub findings: BTreeMap<Finding, Group>,
}

impl Review {
    fn note(&mut self, kind: Finding, at: Option<usize>, detail: impl FnOnce() -> String) {
        let group = self.findings.entry(kind).or_default();
        group.count += 1;
        if group.examples.len() < MAX_EXAMPLES {
            group.examples.push((at, detail()));
        }
    }
}

/// Check the exact bytes to be written, including any pending grid edits.
pub fn review(project: &Project, bytes: &[u8]) -> Result<Review, String> {
    review_with_registry(project, bytes, &Registry::empty())
}

pub fn review_with_registry(project: &Project, bytes: &[u8], registry: &Registry) -> Result<Review, String> {
    let settings = crate::project::checksums::load(project.root()).map_err(|e| format!("Cannot read checksum settings. {e}"))?;
    let blocks =
        settings.blocks_in(&project.active_element().element_id, &project.manifest().elements[0].element_id).cloned().collect::<Vec<_>>();
    review_with_blocks(project, bytes, &blocks, registry)
}

/// Use the same block snapshot and provider widths as checksum verification.
pub fn review_with_blocks(
    project: &Project,
    bytes: &[u8],
    blocks: &[crate::checksum::Block],
    registry: &Registry,
) -> Result<Review, String> {
    let index = project.active_index();
    review_images(
        project,
        index,
        |i| if i == index { Some(bytes) } else { project.working(i) },
        blocks,
        registry,
        mirrors::Rules::read(project).as_ref(),
    )
}

/// Review a coherent set of candidate images. The caller supplies *all*
/// memory contents, so a saved image cannot silently borrow a draft peer.
pub fn review_images<'a>(
    project: &Project,
    index: usize,
    memory: impl Fn(usize) -> Option<&'a [u8]>,
    blocks: &[crate::checksum::Block],
    registry: &Registry,
    rules: Result<&mirrors::Rules, &String>,
) -> Result<Review, String> {
    let bytes = memory(index).ok_or("The candidate memory is missing.")?;
    let original = project.original(index).ok_or("The project has no Original.")?;
    if original.len() != bytes.len() {
        return Err("The file and Original have different lengths.".into());
    }
    let element = &project.manifest().elements[index].element_id;
    let maps = project.pack_list().filter(|(_, on)| *on).flat_map(|(pack, _)| &pack.maps).filter(|m| &m.element_id == element);
    let mut report = scan(original, bytes, maps);
    report.findings.extend(mirrors::check_images(project, index, &memory, rules).findings);
    if let Some(coverage) = Coverage::new(blocks, bytes.len(), registry) {
        coverage.annotate(&mut report, original, bytes);
    }
    Ok(report)
}

fn scan<'a>(original: &[u8], bytes: &[u8], maps: impl Iterator<Item = &'a MapDef>) -> Review {
    let mut report = Review::default();
    if original == bytes {
        return report;
    }
    // Clear only the bits explained by a definition. With overlapping maps
    // each still checks the actual file, independent of the pack order.
    let mut unknown: Vec<u8> = original.iter().zip(bytes).map(|(a, b)| a ^ b).collect();
    report.changed_bytes = unknown.iter().filter(|&&b| b != 0).count();
    for map in maps {
        if let Err(why) = map.validate(bytes.len()) {
            report.note(Finding::InvalidDefinition, None, || format!("{} · {why}", map.name));
            continue;
        }
        let mut first = report.check_cells(map, original, bytes, &mut unknown);
        for dir in [AxisDir::X, AxisDir::Y] {
            let point = report.check_axis(map, dir, original, bytes, &mut unknown);
            first = first.or(point);
        }
        if let Some(at) = first {
            report.changed_maps += 1;
            if map.read_only {
                report.note(Finding::ReadOnly, Some(at), || map.name.clone());
            }
            if map.potential {
                report.note(Finding::PotentialMap, Some(at), || map.name.clone());
            }
        }
    }
    // Count runs without allocating a range per change in a fragmented file.
    let mut at = 0;
    while at < unknown.len() {
        if unknown[at] == 0 {
            at += 1;
            continue;
        }
        let start = at;
        while at < unknown.len() && unknown[at] != 0 {
            at += 1;
        }
        report.unmapped_bytes += at - start;
        report.note(Finding::Unmapped, Some(start), || {
            if at == start + 1 {
                format!("{:02X} → {:02X} · unmapped bit mask 0x{:02X}", original[start], bytes[start], unknown[start])
            } else {
                format!("through 0x{:08X} · {} bytes", at - 1, at - start)
            }
        });
    }
    report
}

impl Review {
    // Validation in scan covers every offset in the two equal-length images.
    fn check_cells(&mut self, map: &MapDef, original: &[u8], bytes: &[u8], unknown: &mut [u8]) -> Option<usize> {
        let mut first = None;
        let extent = map.extent();
        if original[extent.clone()] == bytes[extent] {
            return None;
        }
        let mut mask = [0xff; 4];
        if let Some(bits) = map.bits {
            map.storage.encode(bits.mask(), &mut mask[..map.width()]);
        }
        for row in 0..map.rows as usize {
            for col in 0..map.columns as usize {
                let at = map.cell_offset(row, col);
                let before = map.field(decode(original, at, map.storage).unwrap());
                let after = map.field(decode(bytes, at, map.storage).unwrap());
                if before == after {
                    continue;
                }
                first.get_or_insert(at);
                for i in 0..map.width() {
                    unknown[at + i] &= !mask[i];
                }
                let shown = map.value_of(after);
                let name = || format!("{} · row {}, column {}", map.name, row + 1, col + 1);
                if shown.is_finite() && !map.bounds.contains(shown) {
                    self.note(Finding::OutsideBounds, Some(at), || format!("{} · {shown} outside {}", name(), map.bounds.label()));
                }
                let stored = |raw| map.storage.number(raw, map.signed);
                self.check_number(at, name, map.domain(), (stored(before), stored(after)), (map.value_of(before), shown));
            }
        }
        first
    }

    fn check_axis(&mut self, map: &MapDef, dir: AxisDir, original: &[u8], bytes: &[u8], unknown: &mut [u8]) -> Option<usize> {
        let axis = map.axis(dir);
        let view = axis.view()?;
        if !map.axis_ranges(dir).into_iter().any(|r| original[r.clone()] != bytes[r]) {
            return None;
        }
        let mut first = None;
        let values = map.axis_values_in(dir, bytes);
        let previous = map.axis_values_in(dir, original);
        for i in 0..map.axis_len(dir) {
            // The map and both stored axes have passed placement validation.
            let at = map.axis_offset(dir, i).unwrap();
            let before = decode(original, at, view.mode).unwrap();
            let after = decode(bytes, at, view.mode).unwrap();
            let shown = values[i];
            if before != after || (axis.cumulative() && shown != previous[i]) {
                first.get_or_insert(at);
                unknown[at..at + view.mode.width()].fill(0);
                let name = || format!("{} · {} axis, point {}", map.name, dir.label(), i + 1);
                let stored = |raw| view.mode.number(raw, view.signed);
                self.check_number(at, name, axis.domain().unwrap(), (stored(before), stored(after)), (previous[i], shown));
            }
        }
        if values.len() > 1 && values.iter().all(|v| v.is_finite()) {
            let rising = values[1] > values[0];
            if let Some(i) = values.windows(2).position(|w| w[0] == w[1] || (w[1] > w[0]) != rising) {
                // Link to an edited breakpoint even when its untouched neighbour
                // is the first point out of order.
                let changed = [i, i + 1].into_iter().filter_map(|n| map.axis_offset(dir, n)).find(|&at| {
                    let range = at..at + view.mode.width();
                    original[range.clone()] != bytes[range]
                });
                self.note(Finding::AxisOrder, changed.or(first), || {
                    format!("{} · {} axis, points {} and {} · {} → {}", map.name, dir.label(), i + 1, i + 2, values[i], values[i + 1])
                });
            }
        }
        first
    }

    fn check_number(&mut self, at: usize, name: impl Fn() -> String, domain: Domain, (old, new): (f64, f64), (before, after): (f64, f64)) {
        if !new.is_finite() || !after.is_finite() {
            self.note(Finding::NonFinite, Some(at), || format!("{} · stored {new}, shown {after}", name()));
        }
        // Both possible values of a one-bit flag are storage limits.
        let (limit, half_span) = match domain {
            Domain::Int { lo, hi } if hi - lo == 1 => return,
            Domain::Int { lo, hi } => (new == lo as f64 || new == hi as f64, (new - old).abs() >= (hi - lo) as f64 / 2.0),
            Domain::F32 => (new.abs() == f32::MAX as f64, false),
        };
        if limit {
            self.note(Finding::StorageLimit, Some(at), || format!("{} · stored {old} → {new}", name()));
        }
        // Percentage changes have no meaning at zero. A jump across at least
        // half the integer storage range is still worth reviewing there.
        if half_span || (before.is_finite() && after.is_finite() && before != 0.0 && (after - before).abs() >= before.abs() * 0.5) {
            self.note(Finding::LargeChange, Some(at), || format!("{} · {before} → {after}", name()));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::DataMode;
    use crate::maps::{AxisSource, BitField};

    #[test]
    fn checks_new_limits_and_shown_changes_without_reporting_existing_issues() {
        let mut m = MapDef::new("Pressure", "e", 0, 5, 1, DataMode::U8);
        m.factor = 2.0;
        m.offset = -100.0;
        m.bounds.max = Some(120.0);
        m.read_only = true;
        m.potential = true;
        let original = [100, 255, 80, 150, 50];
        let identical = scan(&original, &original, [&m].into_iter());
        assert_eq!(identical.changed_bytes, 0);
        assert!(identical.findings.is_empty());
        // 100 → 150 in shown units, untouched 255, a small edit, new 255,
        // and a jump across half of storage from a shown value of zero.
        let r = scan(&original, &[125, 255, 81, 255, 180], [&m].into_iter());
        assert_eq!((r.changed_bytes, r.changed_maps, r.unmapped_bytes), (4, 1, 0));
        assert_eq!(r.findings[&Finding::OutsideBounds].count, 3);
        assert_eq!(r.findings[&Finding::LargeChange].count, 3);
        assert_eq!(r.findings[&Finding::StorageLimit].count, 1);
        assert_eq!(r.findings[&Finding::StorageLimit].examples[0].0, Some(3));
        assert_eq!(r.findings[&Finding::ReadOnly].count, 1);
        assert_eq!(r.findings[&Finding::PotentialMap].count, 1);
    }

    #[test]
    fn only_the_bits_owned_by_enabled_fields_are_explained() {
        let mut m = MapDef::new("Trim", "e", 0, 2, 1, DataMode::U16HiLo);
        m.bits = Some(BitField { width: 4, offset: 8 });
        m.signed = true;
        m.cell_stride = 1;
        let mut flag = m.clone();
        flag.bits = Some(BitField { width: 1, offset: 15 });
        let before = [0; 5];
        // Signed four-bit minimum and an unrelated flag in byte zero, then a
        // padding byte, an unrelated bit in the second word and a loose byte.
        let after = [0x88, 0, 1, 0x40, 1];
        let r = scan(&before, &after, [&m].into_iter());
        assert_eq!((r.changed_maps, r.unmapped_bytes, r.findings[&Finding::Unmapped].count), (1, 4, 2));
        assert!(r.findings[&Finding::Unmapped].examples[0].1.contains("0x80"));
        assert!(r.findings[&Finding::StorageLimit].examples[0].1.contains("→ -8"));
        let r = scan(&before, &after, [&flag, &m].into_iter());
        assert_eq!((r.changed_maps, r.unmapped_bytes), (2, 3));
        assert_eq!(r.findings[&Finding::StorageLimit].count, 1);
        assert_eq!(r.findings[&Finding::LargeChange].count, 1);
        let flag_only = scan(&before, &[0x80, 0, 0, 0, 0], [&m].into_iter());
        assert_eq!((flag_only.changed_maps, flag_only.unmapped_bytes), (0, 1));
    }

    #[test]
    fn counts_shared_and_embedded_axis_edits_and_accepts_descending_breakpoints() {
        let mut m = MapDef::new("Table", "e", 4, 3, 2, DataMode::U8);
        m.row_stride = 1;
        m.x_axis.source = AxisSource::Memory { address: 0, storage: DataMode::U8, signed: false, factor: 1.0, offset: 0.0, formula: None };
        m.y_axis.source = AxisSource::EmbeddedInRow { storage: DataMode::U8, signed: false, factor: 1.0, offset: 0.0, formula: None };
        let mut shared = MapDef::new("Curve", "e", 11, 3, 1, DataMode::U8);
        shared.x_axis = m.x_axis.clone();
        shared.mirror_x = true;
        let original = [30, 20, 10, 9, 1, 2, 3, 8, 4, 5, 6, 7, 8, 9];
        let mut bytes = original;
        bytes[1] = 21;
        let r = scan(&original, &bytes, [&m, &shared].into_iter());
        assert_eq!((r.changed_bytes, r.changed_maps, r.unmapped_bytes), (1, 2, 0));
        assert!(r.findings.is_empty());
        bytes[1] = 255;
        bytes[7] = 9;
        let r = scan(&original, &bytes, [&m, &shared].into_iter());
        assert_eq!(r.unmapped_bytes, 0);
        assert_eq!(r.findings[&Finding::AxisOrder].count, 3);
        assert_eq!(r.findings[&Finding::AxisOrder].examples[0].0, Some(1), "the link goes to the changed point");
        assert_eq!(r.findings[&Finding::StorageLimit].count, 2);
        assert!(r.findings[&Finding::AxisOrder].examples.iter().any(|(at, name)| *at == Some(7) && name.contains("Y axis")));
    }

    #[test]
    fn detects_invalid_and_non_finite_values_without_accessing_invalid_addresses() {
        let mut pole = MapDef::new("Reciprocal", "e", 0, 1, 1, DataMode::U8);
        pole.reciprocal = true;
        let floats = MapDef::new("Float", "e", 1, 2, 1, DataMode::F32LoHi);
        let invalid = MapDef::new("Bad", "e", u64::MAX, 2, 2, DataMode::U8);
        let mut bytes = [0; 9];
        bytes[1..5].copy_from_slice(&f32::NAN.to_le_bytes());
        bytes[5..].copy_from_slice(&f32::MAX.to_le_bytes());
        let r = scan(&[1; 9], &bytes, [&pole, &floats, &invalid].into_iter());
        assert_eq!(r.findings[&Finding::InvalidDefinition].count, 1);
        assert_eq!(r.findings[&Finding::NonFinite].count, 2);
        assert_eq!(r.findings[&Finding::StorageLimit].count, 2);
    }

    #[test]
    fn a_fragmented_file_keeps_bounded_examples_and_exact_totals() {
        let bytes = [0, 1].repeat(1000);
        let r = scan(&vec![0; bytes.len()], &bytes, std::iter::empty());
        assert_eq!((r.changed_bytes, r.unmapped_bytes), (1000, 1000));
        assert_eq!(r.findings[&Finding::Unmapped].count, 1000);
        assert_eq!(r.findings[&Finding::Unmapped].examples.len(), MAX_EXAMPLES);
    }
}
