//! What a group of cells adds up to: the figures the status bar shows for a
//! selection.

use std::ops::Range;

use crate::DataMode;

/// Figures over some cells, as stored numbers: no factor or offset applied.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Stats {
    /// Cells that hold a number.
    pub cells: usize,
    /// Float cells that hold none (NaN or infinity), left out of every figure
    /// but the byte sum.
    pub not_numbers: usize,
    /// Raw cells with the smallest and the largest number.
    pub min: u32,
    pub max: u32,
    /// Exact for integer cells while it stays under 2^53.
    pub sum: f64,
    /// Every byte added up, whatever the cells mean.
    pub byte_sum: u64,
}

impl Stats {
    /// Read `ranges` of `data` as whole cells of `mode`. Bytes left over at the
    /// end of a range count only in the byte sum. Ranges past the end are skipped.
    pub fn of(data: &[u8], ranges: &[Range<usize>], mode: DataMode, signed: bool) -> Stats {
        let mut out = Stats::default();
        let (mut low, mut high) = (u32::MAX, u32::MIN);
        // Whole numbers are added up as such, so that no cell is rounded away.
        let (mut whole, mut float) = (0i64, 0f64);
        for bytes in ranges.iter().filter_map(|r| data.get(r.clone())) {
            out.byte_sum += bytes.iter().map(|&b| u64::from(b)).sum::<u64>();
            for cell in bytes.chunks_exact(mode.width()) {
                let Some(raw) = crate::decode(cell, 0, mode) else { continue };
                let number = mode.number(raw, signed);
                if !number.is_finite() {
                    out.not_numbers += 1;
                    continue;
                }
                out.cells += 1;
                if mode.is_float() {
                    float += number;
                } else {
                    whole += number as i64;
                }
                let key = mode.order_key(raw, signed);
                low = low.min(key);
                high = high.max(key);
            }
        }
        if out.cells > 0 {
            out.min = mode.from_order_key(low, signed);
            out.max = mode.from_order_key(high, signed);
            out.sum = if mode.is_float() { float } else { whole as f64 };
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn width_sign_and_byte_order_decide_the_numbers() {
        let data = [0xFF, 0xFE, 0x00, 0x05, 0x01, 0x00];
        let all = std::slice::from_ref(&(0..6));
        let s = Stats::of(&data, all, DataMode::U8, false);
        assert_eq!((s.cells, s.min, s.max, s.sum, s.byte_sum), (6, 0, 0xFF, 515.0, 515));
        let s = Stats::of(&data, all, DataMode::U16HiLo, true);
        assert_eq!((s.cells, s.min, s.max, s.sum, s.byte_sum), (3, 0xFFFE, 0x0100, 259.0, 515), "-2, 5 and 256");
        let s = Stats::of(&data, all, DataMode::U16LoHi, false);
        assert_eq!((s.min, s.max, s.sum), (0x0001, 0xFEFF, (0xFEFF + 0x0500 + 1) as f64));
    }

    #[test]
    fn separate_ranges_add_up_and_odd_ends_count_as_bytes_only() {
        let data = [1, 2, 3, 4, 5, 6, 7, 8];
        let s = Stats::of(&data, &[0..2, 4..7, 6..99], DataMode::U16HiLo, false);
        assert_eq!((s.cells, s.sum, s.byte_sum), (2, (0x0102 + 0x0506) as f64, 1 + 2 + 5 + 6 + 7));
        assert_eq!(Stats::of(&data, &[], DataMode::U8, false), Stats::default());
    }

    #[test]
    fn cells_that_are_not_numbers_are_left_out() {
        let data: Vec<u8> = [1.5f32, f32::NAN, -2.0, f32::INFINITY].iter().flat_map(|f| f.to_be_bytes()).collect();
        let s = Stats::of(&data, std::slice::from_ref(&(0..16)), DataMode::F32HiLo, false);
        assert_eq!((s.cells, s.not_numbers, s.sum), (2, 2, -0.5));
        assert_eq!((f32::from_bits(s.min), f32::from_bits(s.max)), (-2.0, 1.5));
    }
}
