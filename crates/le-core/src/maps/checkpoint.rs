//! A temporary point in the working image. Only the stored fields belong to
//! the checkpoint, so later edits to padding and neighbouring bits survive.

use super::{AxisDir, DataMode, Image, MapDef};
use crate::edit::{self, Proposal};

pub struct MapCheckpoint {
    definition: MapDef,
    values: Vec<u32>,
    axes: [Vec<u8>; 2],
}

impl MapCheckpoint {
    /// Capture raw fields, including float bit patterns, without going through
    /// the displayed conversion. Index and fixed axes have no bytes to save.
    pub fn capture(map: &MapDef, image: &Image) -> Result<Self, String> {
        map.validate(image.len())?;
        let mut values = Vec::with_capacity(map.cells());
        for r in 0..map.rows as usize {
            for c in 0..map.columns as usize {
                values.push(map.raw_at(image, r, c).ok_or("a checkpoint cell lies outside the file")?);
            }
        }
        let axes =
            [AxisDir::X, AxisDir::Y].map(|dir| map.axis_ranges(dir).into_iter().flat_map(|range| &image.data()[range]).copied().collect());
        Ok(Self { definition: map.clone(), values, axes })
    }

    /// A rename or a new comment is harmless. Never redirect saved values to
    /// other bytes, bits or breakpoints after a definition change.
    pub fn fits(&self, map: &MapDef) -> bool {
        let old = &self.definition;
        old.map_id == map.map_id
            && old.find_key() == map.find_key()
            && old.bits == map.bits
            && old.signed == map.signed
            && old.cell_stride == map.cell_stride
            && old.row_stride == map.row_stride
            && old.column_major == map.column_major
            && old.rows_reversed == map.rows_reversed
            && old.transpose == map.transpose
            && old.mirror_x == map.mirror_x
            && old.mirror_y == map.mirror_y
            && old.x_axis.source == map.x_axis.source
            && old.y_axis.source == map.y_axis.source
    }

    fn axis_changes<'a>(&'a self, dir: AxisDir, image: &'a Image) -> impl Iterator<Item = (usize, u32)> + 'a {
        let saved = &self.axes[match dir {
            AxisDir::X => 0,
            AxisDir::Y => 1,
        }];
        self.definition
            .axis_ranges(dir)
            .into_iter()
            .flatten()
            .zip(saved)
            .filter_map(move |(at, &byte)| (image.data().get(at) != Some(&byte)).then_some((at, u32::from(byte))))
    }

    /// Sorted, unique byte offsets for finding other maps that would see a
    /// breakpoint change. Exclude unchanged neighbours on partially shared axes.
    pub fn changed_axis_offsets(&self, image: &Image) -> Vec<usize> {
        let mut offsets: Vec<_> =
            [AxisDir::X, AxisDir::Y].into_iter().flat_map(|dir| self.axis_changes(dir, image).map(|(at, _)| at)).collect();
        offsets.sort_unstable();
        offsets.dedup();
        offsets
    }

    /// Propose a single ordinary undoable edit. All checks finish before any
    /// bytes are written, including for a map whose axes are shared.
    pub fn proposal(&self, map: &MapDef, image: &Image) -> Result<Proposal, String> {
        if !self.fits(map) {
            return Err("the map layout has changed since this checkpoint was set".into());
        }
        map.check_writable()?;
        let mut values = Vec::new();
        let cols = map.columns as usize;
        for (i, &raw) in self.values.iter().enumerate() {
            let (r, c) = (i / cols, i % cols);
            if map.raw_at(image, r, c).ok_or("a checkpoint cell lies outside the file")? != raw {
                if !map.bounds.is_none() && !map.bounds.contains(map.value_of(raw)) {
                    return Err(format!("the checkpoint value in row {}, column {} is outside this map's bounds", r + 1, c + 1));
                }
                values.push((map.cell_offset(r, c), raw));
            }
        }
        let cells = edit::propose_fields(image, map.storage, map.bits, &values, "values")?;
        // Combining the axes by byte also covers X and Y using the same
        // breakpoints. propose_fields coalesces duplicate offsets.
        let mut axes = Vec::new();
        for dir in [AxisDir::X, AxisDir::Y] {
            let start = axes.len();
            axes.extend(self.axis_changes(dir, image));
            if axes.len() != start {
                map.axis(dir).check_writable()?;
            }
        }
        let breaks = edit::propose_fields(image, DataMode::U8, None, &axes, "axes")?;
        edit::join(format!("restore checkpoint for {}", map.name), vec![cells, breaks])
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::maps::{AxisSource, BitField};

    fn axis(address: u64) -> AxisSource {
        AxisSource::Memory { address, storage: DataMode::U8, signed: false, factor: 1.0, offset: 0.0, formula: None }
    }

    #[test]
    fn restores_both_axes_and_only_the_maps_own_bits_in_one_step() {
        // X at 0..2. Each row starts with Y followed by two interleaved bit fields.
        let mut m = MapDef::new("Table", "e", 5, 2, 2, DataMode::U8);
        m.bits = Some(BitField { offset: 1, width: 3 });
        m.cell_stride = 1;
        m.row_stride = 1;
        m.x_axis.source = axis(0);
        m.y_axis.source = AxisSource::EmbeddedInRow { storage: DataMode::U8, signed: false, factor: 1.0, offset: 0.0, formula: None };
        let saved = vec![10, 20, 0, 0, 40, 2, 0, 4, 0, 60, 6, 0, 8, 0];
        let mut image = Image::with_baseline(vec![0; 14], saved).unwrap();
        let point = MapCheckpoint::capture(&m, &image).unwrap();
        assert!(point.proposal(&m, &image).unwrap().is_empty());
        image.write(0, &[0xf1; 14]);
        let p = point.proposal(&m, &image).unwrap();
        let mut history = edit::History::default();
        history.apply(&mut image, p);
        let restored = [10, 20, 0xf1, 0xf1, 40, 0xf3, 0xf1, 0xf5, 0xf1, 60, 0xf7, 0xf1, 0xf9, 0xf1];
        assert_eq!(image.data(), restored);
        assert_eq!(image.baseline(), [0; 14]);
        history.undo(&mut image).unwrap();
        assert_eq!(image.data(), [0xf1; 14]);
        history.redo(&mut image).unwrap();
        assert_eq!(image.data(), restored);
    }

    #[test]
    fn preserves_float_payloads_and_deduplicates_shared_axes() {
        let mut m = MapDef::new("Float", "e", 1, 1, 1, DataMode::F32HiLo);
        m.x_axis.source = axis(0);
        m.y_axis.source = axis(0);
        let mut image = Image::new(vec![12, 0x7f, 0xc0, 1, 2]);
        let point = MapCheckpoint::capture(&m, &image).unwrap();
        image.write(0, &[0; 5]);
        let p = point.proposal(&m, &image).unwrap();
        edit::History::default().apply(&mut image, p);
        assert_eq!(image.data(), image.baseline());
    }

    #[test]
    fn refuses_other_maps_layout_changes_and_forbidden_writes() {
        let mut m = MapDef::new("Curve", "e", 2, 2, 1, DataMode::U8);
        m.x_axis.source = axis(0);
        let mut image = Image::new(vec![1, 2, 3, 4, 5]);
        let point = MapCheckpoint::capture(&m, &image).unwrap();
        image.write(0, &[9; 5]);
        let mut changed = m.clone();
        changed.map_id = "other".into();
        assert!(!point.fits(&changed));
        changed = m.clone();
        changed.element_id = "other".into();
        assert!(!point.fits(&changed));
        changed = m.clone();
        changed.cell_stride = 1;
        assert!(point.proposal(&changed, &image).is_err());
        changed = m.clone();
        changed.x_axis.source = axis(1);
        assert!(point.proposal(&changed, &image).is_err());
        m.name = "Renamed".into();
        assert!(point.fits(&m));
        m.read_only = true;
        assert!(point.proposal(&m, &image).unwrap_err().contains("read-only"));
        m.read_only = false;
        m.bounds.max = Some(3.0);
        assert!(point.proposal(&m, &image).unwrap_err().contains("bounds"));
        assert_eq!(image.data(), [9; 5]);
    }
}
