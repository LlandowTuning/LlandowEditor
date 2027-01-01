//! The raw byte order of a pair of chip dumps is independent of how the
//! editor interprets words. Keep the two lengths even for contiguous dumps.

use serde::{Deserialize, Serialize};

use crate::limits::MAX_ELEMENT_BYTES;

#[derive(Debug, Default, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum Order {
    #[default]
    LowEven,
    HighEven,
    LowFirst,
    HighFirst,
}

impl Order {
    pub const ALL: [Self; 4] = [Self::LowEven, Self::HighEven, Self::LowFirst, Self::HighFirst];

    pub fn label(self) -> &'static str {
        match self {
            Self::LowEven => "Interleaved · LOW even, HIGH odd",
            Self::HighEven => "Interleaved · HIGH even, LOW odd",
            Self::LowFirst => "Contiguous · LOW then HIGH",
            Self::HighFirst => "Contiguous · HIGH then LOW",
        }
    }

    fn interleaved(self) -> bool {
        matches!(self, Self::LowEven | Self::HighEven)
    }

    fn high_first(self) -> bool {
        matches!(self, Self::HighEven | Self::HighFirst)
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ChipLayout {
    pub order: Order,
    pub low_len: usize,
    pub high_len: usize,
}

impl ChipLayout {
    pub fn size(self) -> Result<usize, &'static str> {
        if self.low_len == 0 || self.high_len == 0 {
            return Err("Both chip files must contain data.");
        }
        if self.order.interleaved() && self.low_len != self.high_len {
            return Err("Interleaved LOW and HIGH files must be the same size.");
        }
        self.low_len
            .checked_add(self.high_len)
            .filter(|&n| n <= MAX_ELEMENT_BYTES)
            .ok_or("The combined image exceeds the project size limit.")
    }

    /// Return at most `limit` bytes, so a live preview need not build a full image.
    pub fn combine(self, low: &[u8], high: &[u8], limit: usize) -> Result<Vec<u8>, &'static str> {
        let n = self.size()?.min(limit);
        if (self.low_len, self.high_len) != (low.len(), high.len()) {
            return Err("The chip sizes do not match the layout.");
        }
        let (a, b) = if self.order.high_first() { (high, low) } else { (low, high) };
        if self.order.interleaved() {
            let mut out = Vec::with_capacity(n);
            for (&x, &y) in a.iter().zip(b).take(n.div_ceil(2)) {
                out.extend_from_slice(&[x, y]);
            }
            out.truncate(n);
            Ok(out)
        } else {
            Ok(a.iter().chain(b).copied().take(n).collect())
        }
    }

    pub fn check_image(self, len: usize) -> Result<(), &'static str> {
        if self.size()? != len {
            return Err("The image size has changed. Restore the original length before splitting it.");
        }
        Ok(())
    }

    /// Always returns (LOW, HIGH), including for HIGH-first layouts.
    pub fn split(self, image: &[u8]) -> Result<(Vec<u8>, Vec<u8>), &'static str> {
        self.check_image(image.len())?;
        let high_first = self.order.high_first();
        let (a, b) = if self.order.interleaved() {
            (image.iter().step_by(2).copied().collect(), image.iter().skip(1).step_by(2).copied().collect())
        } else {
            let (a, b) = image.split_at(if high_first { self.high_len } else { self.low_len });
            (a.to_vec(), b.to_vec())
        };
        Ok(if high_first { (b, a) } else { (a, b) })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chip_round_trip_preserves_each_lane_and_the_original_split_point() {
        for (order, expected) in [
            (Order::LowEven, vec![1, 11, 2, 12, 3, 13]),
            (Order::HighEven, vec![11, 1, 12, 2, 13, 3]),
            (Order::LowFirst, vec![1, 2, 3, 11, 12]),
            (Order::HighFirst, vec![11, 12, 1, 2, 3]),
        ] {
            let low = [1, 2, 3];
            let high = &[11, 12, 13][..expected.len() - low.len()];
            let layout = ChipLayout { order, low_len: low.len(), high_len: high.len() };
            assert_eq!(layout.combine(&low, high, 3).unwrap(), expected[..3]);
            assert_eq!(layout.combine(&low, high, usize::MAX).unwrap(), expected);
            assert_eq!(layout.split(&expected).unwrap(), (low.to_vec(), high.to_vec()));
            let mut edited = expected;
            *edited.iter_mut().find(|v| **v == 12).unwrap() = 255;
            let (a, b) = layout.split(&edited).unwrap();
            assert_eq!(a, low);
            assert_eq!(b[1], 255);
            assert_eq!(layout.combine(&a, &b, usize::MAX).unwrap(), edited);
        }
    }

    #[test]
    fn chip_layout_rejects_missing_unequal_interleaved_oversize_and_resized_data() {
        for (low_len, high_len) in [(0, 0), (1, 2), (MAX_ELEMENT_BYTES, MAX_ELEMENT_BYTES), (usize::MAX, usize::MAX)] {
            let layout = ChipLayout { order: Order::LowEven, low_len, high_len };
            assert!(layout.size().is_err());
            assert!(layout.split(&[]).is_err());
        }
        let layout = ChipLayout { order: Order::LowFirst, low_len: 3, high_len: 1 };
        assert!(layout.split(&[0; 5]).is_err());
        assert!(layout.combine(&[0; 2], &[1; 2], 4).is_err());
    }
}
