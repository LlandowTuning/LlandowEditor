//! Preview physical edits or compare two code banks in logical table order.
//! Only map cells can be applied. Breakpoints, padding and unrelated bits stay put.

use super::{AxisDir, MapDef, overlap};
use crate::{
    Image, decode,
    edit::{self, Op, Proposal},
};

#[derive(Debug, Clone)]
pub struct Difference {
    pub row: usize,
    pub col: usize,
    /// Raw fields, without neighbouring bits. Keep exact float representations.
    pub before: u32,
    pub after: u32,
}

#[derive(Debug)]
pub struct Preview {
    pub changes: Vec<Difference>,
}

/// What an edit of one bank copy asks of another copy kept in step with it.
#[derive(Debug)]
pub struct Followed {
    /// The cells of this copy that take the edited copy's new values.
    pub preview: Preview,
    /// How many of those cells already differed from the edited copy.
    pub differed: usize,
}

fn coordinates(m: &MapDef) -> impl Iterator<Item = (usize, usize)> {
    (0..m.rows as usize).flat_map(move |r| (0..m.columns as usize).map(move |c| (r, c)))
}

impl Preview {
    /// Give `target` the values that `edit` writes into the same cells of
    /// `source`. Both must read their cells the same way, as for
    /// [`Preview::compare`]. An edit that writes anything but cells of `source`
    /// is refused: a breakpoint cannot follow, and half an edit must not.
    pub fn follow(source: &MapDef, edit: &Proposal, target: &MapDef, image: &Image) -> Result<Followed, String> {
        let apart = Self::compare(source, target, image)?;
        let mut parts: Vec<_> = edit.patches.iter().collect();
        parts.sort_by_key(|part| part.offset);
        let mut written = 0;
        let mut differed = 0;
        let mut changes = Vec::new();
        for (row, col) in coordinates(source) {
            let at = source.cell_offset(row, col);
            let index = parts.partition_point(|part| part.offset + part.after.len() <= at);
            let Some(part) = parts.get(index).filter(|part| part.offset <= at) else { continue };
            let after = decode(&part.after, at - part.offset, source.storage).map(|v| source.field(v)).ok_or("Incomplete cell")?;
            written += source.width();
            let before = target.raw_at(image, row, col).ok_or("Missing target cell")?;
            if before != after {
                differed += apart.changes.binary_search_by_key(&(row, col), |c| (c.row, c.col)).is_ok() as usize;
                changes.push(Difference { row, col, before, after });
            }
        }
        if written != parts.iter().map(|part| part.after.len()).sum::<usize>() {
            return Err("The change also writes breakpoints or other bytes outside the map's cells".into());
        }
        Ok(Followed { preview: Self { changes }, differed })
    }

    /// Use the ordinary map editor's conversion, rounding, limits and layout.
    pub fn edit(map: &MapDef, image: &Image, op: &Op) -> Result<Self, String> {
        map.validate(image.len())?;
        map.check_writable()?;
        let p = map.propose(image, coordinates(map), op)?;
        if p.clamped != 0 {
            return Err(format!("{} cells would exceed storage limits", p.clamped));
        }
        let mut changes = Vec::with_capacity(p.cells);
        for (row, col) in coordinates(map) {
            let at = map.cell_offset(row, col);
            let index = p.patches.partition_point(|part| part.offset + part.after.len() <= at);
            if let Some(part) = p.patches.get(index).filter(|part| part.offset <= at) {
                let read = |bytes| decode(bytes, at - part.offset, map.storage).map(|v| map.field(v)).ok_or("Incomplete cell");
                let before = read(&part.before)?;
                let after = read(&part.after)?;
                if !map.value_of(after).is_finite() {
                    return Err(format!("Invalid result at row {}, column {}", row + 1, col + 1));
                }
                changes.push(Difference { row, col, before, after });
            }
        }
        Ok(Self { changes })
    }

    /// Read in displayed order even when the second bank is stored differently.
    /// A one-to-one copy requires the same physical interpretation at both ends.
    pub fn compare(source: &MapDef, target: &MapDef, image: &Image) -> Result<Self, String> {
        Self::banks(source, target, image, false)
    }

    /// Carry the source's physical change over to the target's own Original.
    /// This is idempotent and intentionally ignores the display baseline.
    pub fn bank_delta(source: &MapDef, target: &MapDef, image: &Image) -> Result<Self, String> {
        Self::banks(source, target, image, true)
    }

    fn banks(source: &MapDef, target: &MapDef, image: &Image, relative: bool) -> Result<Self, String> {
        source.validate(image.len())?;
        target.validate(image.len())?;
        if source.element_id != target.element_id || source.rows != target.rows || source.columns != target.columns {
            return Err("Different file or dimensions".into());
        }
        if source.address == target.address || overlap(source, target).is_some() {
            return Err("Overlaps the source".into());
        }
        if source.storage != target.storage
            || source.signed != target.signed
            || source.bits.map(|b| b.width) != target.bits.map(|b| b.width)
            || source.factor != target.factor
            || source.offset != target.offset
            || source.pre_offset != target.pre_offset
            || source.reciprocal != target.reciprocal
            || source.formula != target.formula
            || source.unit.trim() != target.unit.trim()
            || source.value_texts != target.value_texts
            || source.value_table != target.value_table
            || source.table.0 != target.table.0
        {
            return Err("Different units, storage or conversion".into());
        }
        if relative && (!source.value_texts.is_empty() || source.value_table.is_some() || source.table.0.is_some()) {
            return Err("Named states cannot be synchronised by difference.".into());
        }
        for dir in [AxisDir::X, AxisDir::Y] {
            let values = source.axis_values(dir, image);
            if relative
                && (source.axis_values_in(dir, image.original()) != values || target.axis_values_in(dir, image.original()) != values)
            {
                return Err(format!("{} axis has moved since Original. Review the breakpoints first.", dir.label()));
            }
            if source.axis(dir).unit.trim() != target.axis(dir).unit.trim()
                || values.iter().any(|v| !v.is_finite())
                || values != target.axis_values(dir, image)
            {
                return Err(format!("{} breakpoints or units differ", dir.label()));
            }
        }
        let mut changes = Vec::new();
        for (row, col) in coordinates(target) {
            let before = target.raw_at(image, row, col).ok_or("Missing target cell")?;
            let mut after = source.raw_at(image, row, col).ok_or("Missing source cell")?;
            if relative {
                let original = |m: &MapDef| {
                    decode(image.original(), m.cell_offset(row, col), m.storage)
                        .map(|v| m.value_of(m.field(v)))
                        .filter(|v| v.is_finite())
                        .ok_or("Missing or invalid Original cell")
                };
                let delta = source.value_of(after) - original(source)?;
                if delta == 0. {
                    continue;
                }
                let requested = original(target)? + delta;
                if requested == target.value_of(before) {
                    continue;
                }
                let (field, clipped) = target.try_raw_for(requested)?;
                if clipped || !target.bounds.contains(target.value_of(field)) {
                    return Err(format!("Difference exceeds storage or bounds at row {}, column {}.", row + 1, col + 1));
                }
                after = field;
            }
            if before != after {
                changes.push(Difference { row, col, before, after });
            }
        }
        Ok(Self { changes })
    }

    /// Build only the chosen writes. Check incoming values against the target's
    /// own bounds, even if the source permits a wider range.
    pub fn proposal(&self, target: &MapDef, image: &Image, include: impl Fn(usize) -> bool) -> Result<Proposal, String> {
        target.validate(image.len())?;
        target.check_writable()?;
        let mut fields = Vec::new();
        for (i, cell) in self.changes.iter().enumerate() {
            if !include(i) {
                continue;
            }
            if cell.row >= target.rows as usize
                || cell.col >= target.columns as usize
                || target.raw_at(image, cell.row, cell.col) != Some(cell.before)
            {
                return Err("The target changed. Preview again.".into());
            }
            let shown = target.value_of(cell.after);
            if !shown.is_finite() || !target.bounds.contains(shown) {
                return Err(format!("Invalid or out of bounds at row {}, column {}", cell.row + 1, cell.col + 1));
            }
            fields.push((target.cell_offset(cell.row, cell.col), cell.after));
        }
        edit::propose_fields(image, target.storage, target.bits, &fields, &target.name)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        DataMode,
        maps::{AxisSource, BitField},
    };

    fn pair() -> (MapDef, MapDef) {
        let a = MapDef::new("Bank_1_torque", "e", 0, 2, 2, DataMode::U8);
        let b = MapDef::new("Torque (Code Bank 2)", "e", 8, 2, 2, DataMode::U8);
        (a, b)
    }

    #[test]
    fn bank_delta_preserves_offsets_and_ignores_the_display_reference() {
        let (a, mut b) = pair();
        let mut image = Image::new(vec![110, 100, 100, 100, 0, 0, 0, 0, 85, 91, 80, 80]);
        image.set_sources(&[100, 100, 100, 100, 0, 0, 0, 0, 80, 80, 80, 80], vec![0; 12], true);
        let plan = Preview::bank_delta(&a, &b, &image).unwrap();
        assert_eq!(plan.changes.len(), 1);
        assert_eq!((plan.changes[0].before, plan.changes[0].after), (85, 90));
        b.bounds.max = Some(89.);
        assert!(Preview::bank_delta(&a, &b, &image).is_err());
        b.bounds.max = None;
        let p = plan.proposal(&b, &image, |_| true).unwrap();
        let mut h = edit::History::default();
        h.apply(&mut image, p);
        assert_eq!(&image.data()[8..], &[90, 91, 80, 80]);
        assert!(Preview::bank_delta(&a, &b, &image).unwrap().changes.is_empty());
        h.undo(&mut image).unwrap();
        assert_eq!(&image.data()[8..], &[85, 91, 80, 80]);
    }

    #[test]
    fn selective_sync_preserves_other_bits_padding_and_logical_orientation() {
        let (mut a, mut b) = pair();
        a.bits = Some(BitField { width: 4, offset: 0 });
        b.bits = Some(BitField { width: 4, offset: 4 });
        b.rows_reversed = true;
        b.cell_stride = 1;
        let mut bytes = vec![0xb7; 16];
        bytes[..4].copy_from_slice(&[0x11, 0x22, 0x33, 0x44]);
        let mut image = Image::new(bytes.clone());
        let preview = Preview::compare(&a, &b, &image).unwrap();
        assert_eq!(preview.changes.len(), 4);
        let writes = preview.proposal(&b, &image, |i| i == 0 || i == 3).unwrap();
        edit::History::default().apply(&mut image, writes);
        bytes[12] = 0x17;
        bytes[10] = 0x47;
        assert_eq!(image.data(), &bytes);
        assert!(preview.proposal(&b, &image, |_| true).is_err(), "stale target");
    }

    #[test]
    fn incompatible_locked_clipped_and_out_of_bounds_writes_are_refused() {
        let (a, mut b) = pair();
        let image = Image::new(vec![10, 20, 30, 40, 0, 0, 0, 0, 1, 2, 3, 4]);
        let preview = Preview::compare(&a, &b, &image).unwrap();
        b.read_only = true;
        assert!(preview.proposal(&b, &image, |_| true).is_err());
        assert!(Preview::edit(&b, &image, &Op::Set(5.0)).is_err());
        b.read_only = false;
        assert!(Preview::edit(&b, &image, &Op::Add(300.0)).is_err());
        b.bounds.max = Some(20.0);
        assert!(preview.proposal(&b, &image, |_| true).is_err());
        assert!(preview.proposal(&b, &image, |i| i < 2).is_ok());
        b.factor = 2.0;
        assert!(Preview::compare(&a, &b, &image).is_err());
        b.factor = 1.0;
        b.x_axis.source = AxisSource::Fixed { values: vec![1.0, 2.0] };
        assert!(Preview::compare(&a, &b, &image).is_err());
        b.x_axis.source = AxisSource::Index;
        b.address = 1;
        assert!(Preview::compare(&a, &b, &image).is_err());
    }

    #[test]
    fn a_copy_follows_only_the_edited_cells_and_refuses_what_it_cannot_take() {
        let (a, mut b) = pair();
        // The copy already differs in two cells: one that is edited and one that is not.
        let image = Image::new(vec![10, 20, 30, 40, 0, 0, 0, 0, 10, 21, 30, 44]);
        let edit = a.propose(&image, [(0, 0), (0, 1)], &Op::Add(5.0)).unwrap();
        let followed = Preview::follow(&a, &edit, &b, &image).unwrap();
        let cells: Vec<_> = followed.preview.changes.iter().map(|c| (c.row, c.col, c.before, c.after)).collect();
        assert_eq!(cells, [(0, 0, 10, 15), (0, 1, 21, 25)]);
        assert_eq!(followed.differed, 1);
        let part = followed.preview.proposal(&b, &image, |_| true).unwrap();
        assert_eq!((part.patches[0].offset, part.patches[0].after.as_slice()), (8, &[15, 25][..]));

        // A cell the copy already holds is not written again.
        let same = a.propose(&image, [(1, 0)], &Op::Set(30.0)).unwrap();
        assert!(same.is_empty());
        let one = a.propose(&image, [(0, 0)], &Op::Set(11.0)).unwrap();
        let mut ahead = Image::new(image.data().to_vec());
        edit::History::default().apply(&mut ahead, Proposal::bytes(&image, 8, &[11], "copy first").unwrap());
        assert!(Preview::follow(&a, &one, &b, &ahead).unwrap().preview.changes.is_empty());

        // Bounds, a lock and another size belong to the copy, and a breakpoint cannot follow.
        b.bounds.max = Some(20.0);
        assert!(followed.preview.proposal(&b, &image, |_| true).unwrap_err().contains("out of bounds"));
        b.bounds.max = None;
        b.read_only = true;
        assert!(followed.preview.proposal(&b, &image, |_| true).unwrap_err().contains("read-only"));
        b.read_only = false;
        b.columns = 1;
        assert!(Preview::follow(&a, &edit, &b, &image).unwrap_err().contains("dimensions"));
        b.columns = 2;
        let outside = edit::join("with a breakpoint", vec![edit, Proposal::bytes(&image, 5, &[9], "breakpoint").unwrap()]).unwrap();
        assert!(Preview::follow(&a, &outside, &b, &image).unwrap_err().contains("outside the map's cells"));
    }

    #[test]
    fn batch_preview_uses_shown_values_through_a_strided_layout() {
        let (mut map, _) = pair();
        map.factor = 0.5;
        map.cell_stride = 1;
        map.mirror_x = true;
        let image = Image::new(vec![10, 5, 20, 6, 30, 7, 40, 8]);
        let preview = Preview::edit(&map, &image, &Op::Add(2.0)).unwrap();
        assert_eq!(preview.changes.len(), 4);
        assert_eq!(preview.changes[0].before, 20);
        assert_eq!(preview.changes[0].after, 24);
        let p = preview.proposal(&map, &image, |_| true).unwrap();
        assert_eq!(p.patches.iter().map(|part| part.offset).collect::<Vec<_>>(), [0, 2, 4, 6]);
    }
}
