//! Validated resize bounds shared by data and metadata transformations.

use std::ops::Range;

use super::{Error, Resize};
use crate::project::MAX_ELEMENT_BYTES;

/// Where the old bytes go.
#[derive(Clone, Copy, Debug)]
pub(super) struct Geometry {
    pub(super) old_len: u64,
    pub(super) new_len: u64,
    cut_front: u64,
    cut_back: u64,
    add_front: u64,
    fill: u8,
}

impl Geometry {
    pub(super) fn new(old_len: u64, r: Resize) -> Result<Self, Error> {
        if r.front == 0 && r.back == 0 {
            return Err(Error::VersionRefused("the size does not change: no bytes are added or cut".into()));
        }
        let part = |n: i64| (if n < 0 { n.unsigned_abs() } else { 0 }, if n > 0 { n as u64 } else { 0 });
        let ((cut_front, add_front), (cut_back, _)) = (part(r.front), part(r.back));
        let kept = i128::from(old_len) - i128::from(cut_front) - i128::from(cut_back);
        if kept <= 0 {
            return Err(Error::VersionRefused(format!(
                "cutting {cut_front} bytes at the start and {cut_back} at the end leaves nothing of the {old_len} bytes"
            )));
        }
        let new_len = i128::from(old_len) + i128::from(r.front) + i128::from(r.back);
        if new_len > MAX_ELEMENT_BYTES as i128 {
            return Err(Error::TooLarge { len: u64::try_from(new_len).unwrap_or(u64::MAX) });
        }
        Ok(Geometry { old_len, new_len: new_len as u64, cut_front, cut_back, add_front, fill: r.fill })
    }

    /// The old bytes that stay.
    pub(super) fn kept(&self) -> Range<u64> {
        self.cut_front..self.old_len - self.cut_back
    }

    /// Where old offset `o`, which must be kept, lands.
    pub(super) fn shift(&self, o: u64) -> u64 {
        o - self.cut_front + self.add_front
    }

    /// Old range `start..end` moved, if all of it is kept.
    pub(super) fn moved(&self, start: u64, end: u64) -> Option<Range<u64>> {
        let k = self.kept();
        (start >= k.start && end <= k.end && start <= end).then(|| self.shift(start)..self.shift(end))
    }

    /// Old range `start..end` cut down to what is kept, then moved; `None`
    /// when nothing of it is kept.
    pub(super) fn clipped(&self, start: u64, end: u64) -> Option<Range<u64>> {
        let k = self.kept();
        let (s, e) = (start.max(k.start), end.min(k.end));
        (s < e).then(|| self.shift(s)..self.shift(e))
    }

    pub(super) fn apply(&self, old: &[u8]) -> Vec<u8> {
        let k = self.kept();
        let mut out = Vec::with_capacity(self.new_len as usize);
        out.resize(self.add_front as usize, self.fill);
        out.extend_from_slice(&old[k.start as usize..k.end as usize]);
        out.resize(self.new_len as usize, self.fill);
        out
    }

    /// The signed offset needed by file layouts. Both terms are bounded by
    /// MAX_ELEMENT_BYTES once the resize passes validation.
    pub(super) fn front(&self) -> i64 {
        self.add_front as i64 - self.cut_front as i64
    }

    pub(super) fn moves(&self) -> bool {
        self.add_front != self.cut_front
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn geo(len: u64, front: i64, back: i64) -> Result<Geometry, Error> {
        Geometry::new(len, Resize { front, back, fill: 0xEE })
    }

    #[test]
    fn bytes_are_added_and_cut() {
        let old: Vec<u8> = (0..10).collect();
        assert_eq!(geo(10, 2, 0).unwrap().apply(&old), [&[0xEE, 0xEE][..], &old].concat());
        assert_eq!(geo(10, 0, 3).unwrap().apply(&old), [&old[..], &[0xEE; 3]].concat());
        assert_eq!(geo(10, -3, -2).unwrap().apply(&old), old[3..8].to_vec());
        assert_eq!(geo(10, -1, 2).unwrap().apply(&old), [&old[1..], &[0xEE; 2][..]].concat());
    }

    #[test]
    fn offsets_move_or_are_cut() {
        let g = geo(100, -10, -10).unwrap();
        assert_eq!(g.moved(10, 20), Some(0..10));
        assert_eq!(g.moved(9, 20), None);
        assert_eq!(g.moved(80, 91), None);
        assert_eq!(g.clipped(5, 20), Some(0..10));
        assert_eq!(g.clipped(0, 10), None);
        let g = geo(100, 16, 0).unwrap();
        assert_eq!(g.moved(0, 4), Some(16..20));
        assert!(g.moves());
        assert!(!geo(100, 0, 5).unwrap().moves());
    }

    #[test]
    fn sizes_that_are_refused() {
        assert!(matches!(geo(10, 0, 0), Err(Error::VersionRefused(_))));
        assert!(matches!(geo(10, -5, -5), Err(Error::VersionRefused(_))));
        assert!(matches!(geo(10, -20, 15), Err(Error::VersionRefused(_))));
        assert!(matches!(geo(10, i64::MAX, 0), Err(Error::TooLarge { .. })));
        assert!(matches!(geo(10, i64::MIN, 0), Err(Error::VersionRefused(_))));
        assert!(geo(MAX_ELEMENT_BYTES as u64 - 1, 1, 0).is_ok());
        assert!(matches!(geo(MAX_ELEMENT_BYTES as u64, 0, 1), Err(Error::TooLarge { .. })));
    }
}
