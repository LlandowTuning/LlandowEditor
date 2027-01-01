//! A map's definition moved to other bytes, with its axes.

use super::{AxisDir, AxisSource, MapDef, new_id};

impl MapDef {
    /// The map `by` bytes further on (or back), with every axis read from the
    /// file moved as far, so they keep their distance. Refused when any part
    /// would lie outside a file of `len` bytes. A map still named after its
    /// address takes the new one.
    pub fn moved_by(&self, by: i64, len: usize) -> Result<MapDef, String> {
        let shift = |address: u64| address.checked_add_signed(by).ok_or_else(|| "it would start before the file".to_string());
        let mut m = self.clone();
        m.address = shift(self.address)?;
        for dir in [AxisDir::X, AxisDir::Y] {
            if let AxisSource::Memory { address, .. } = &mut m.axis_mut(dir).source {
                *address = shift(*address).map_err(|_| format!("its {} axis would start before the file", dir.label()))?;
            }
        }
        if let Some(head) = self.name.strip_suffix(&format!("{:X}", self.address)).filter(|h| h.ends_with(' ')) {
            m.name = format!("{head}{:X}", m.address);
        }
        m.validate(len)?;
        Ok(m)
    }

    /// A copy of the map there instead: a new ID, and the next name unless it
    /// is named after its address.
    pub fn copied_by(&self, by: i64, len: usize) -> Result<MapDef, String> {
        let mut m = self.moved_by(by, len)?;
        let next = self.next_copy();
        if m.name == self.name {
            m.name = next.name;
        }
        (m.map_id, m.symbol, m.evidence) = (new_id(), next.symbol, None);
        Ok(m)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::DataMode;

    fn map() -> MapDef {
        let mut m = MapDef::new("Boost 1", "e", 0x200, 4, 2, DataMode::U16HiLo);
        m.symbol = "KF1".into();
        let axis = |address| AxisSource::Memory { address, storage: DataMode::U8, signed: false, factor: 1.0, offset: 0.0, formula: None };
        (m.x_axis.source, m.y_axis.source) = (axis(0x1F0), axis(0x220));
        m
    }

    fn places(m: &MapDef) -> (u64, usize, usize) {
        (m.address, m.axis_ranges(AxisDir::X)[0].start, m.axis_ranges(AxisDir::Y)[0].start)
    }

    #[test]
    fn a_moved_map_takes_its_axes_along() {
        let m = map();
        let moved = m.moved_by(0x40, 0x1000).unwrap();
        assert_eq!(places(&moved), (0x240, 0x230, 0x260));
        assert_eq!((&moved.map_id, &moved.name, &moved.symbol), (&m.map_id, &m.name, &m.symbol));
        assert_eq!(moved.moved_by(-0x40, 0x1000).unwrap(), m, "and back");
    }

    #[test]
    fn a_copy_is_a_new_map_with_the_next_name() {
        let m = map();
        let copy = m.copied_by(-0x100, 0x1000).unwrap();
        assert_eq!(places(&copy), (0x100, 0xF0, 0x120));
        assert_eq!((copy.name.as_str(), copy.symbol.as_str()), ("Boost 2", "KF2"));
        assert_ne!(copy.map_id, m.map_id);
        let named = MapDef::new("Map at 200", "e", 0x200, 1, 1, DataMode::U8);
        assert_eq!(named.copied_by(0x10, 0x1000).unwrap().name, "Map at 210");
        assert_eq!(named.moved_by(0x10, 0x1000).unwrap().name, "Map at 210");
    }

    #[test]
    fn nothing_moves_off_either_end_of_the_file() {
        let m = map();
        assert!(m.moved_by(-0x201, 0x1000).unwrap_err().contains("before the file"));
        assert!(m.moved_by(-0x1F8, 0x1000).unwrap_err().contains("X axis"), "the map fits, its axis does not");
        assert!(m.moved_by(-0x1F0, 0x1000).is_ok());
        assert!(m.moved_by(0xDDE, 0x1000).is_ok(), "the Y axis ends the file");
        assert!(m.moved_by(0xDDF, 0x1000).is_err());
        assert!(m.moved_by(i64::MAX, 0x1000).is_err() && m.moved_by(i64::MIN, 0x1000).is_err());
    }
}
