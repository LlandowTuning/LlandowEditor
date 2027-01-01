//! Runs of readable text in an image (SPEC3 HEX-12): part numbers, software
//! names and the like. Readable means plain printable ASCII, space to `~`.

use std::ops::Range;

/// The shortest run a caller may ask for, the usual one and the longest.
pub const MIN_TEXT_RUN: usize = 4;
pub const DEFAULT_TEXT_RUN: usize = 5;
pub const MAX_TEXT_RUN: usize = 64;

/// What [`text_runs`] found.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TextRuns {
    /// The bytes of each run, ascending.
    pub runs: Vec<Range<usize>>,
    /// More runs than the limit exist.
    pub truncated: bool,
}

/// Whether `byte` is a readable ASCII character.
pub fn is_readable(byte: u8) -> bool {
    byte == b' ' || byte.is_ascii_graphic()
}

/// Every longest run of at least `min_len` readable characters, at most `limit` of them.
pub fn text_runs(bytes: &[u8], min_len: usize, limit: usize) -> TextRuns {
    let min_len = min_len.max(1);
    let mut found = TextRuns::default();
    let mut at = 0;
    while let Some(skip) = bytes[at..].iter().position(|&b| is_readable(b)) {
        let start = at + skip;
        let end = bytes[start..].iter().position(|&b| !is_readable(b)).map_or(bytes.len(), |n| start + n);
        if end - start >= min_len {
            if found.runs.len() == limit {
                found.truncated = true;
                break;
            }
            found.runs.push(start..end);
        }
        at = end;
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nothing_readable_gives_nothing() {
        assert_eq!(text_runs(&[], 5, 10), TextRuns::default());
        assert_eq!(text_runs(&[0, 0xFF, 0x1F, 0x7F, 0x80], 1, 10), TextRuns::default());
    }

    #[test]
    fn runs_reach_both_ends_and_short_ones_are_left_out() {
        let bytes = b"BOSCH\0abcd\xFF0261 S04\x7F~end~";
        assert_eq!(text_runs(bytes, 5, 10).runs, [0..5, 11..19, 20..25]);
        assert_eq!(text_runs(bytes, 4, 10).runs, [0..5, 6..10, 11..19, 20..25]);
        assert_eq!(text_runs(bytes, 6, 10).runs, vec![11..19]);
        assert_eq!(text_runs(b"whole", 5, 10).runs, vec![0..5]);
    }

    #[test]
    fn the_limit_is_reported_only_when_more_exists() {
        let bytes = b"first\0second\0third\0abc";
        assert_eq!(text_runs(bytes, 5, 3), TextRuns { runs: vec![0..5, 6..12, 13..18], truncated: false });
        assert_eq!(text_runs(bytes, 5, 2), TextRuns { runs: vec![0..5, 6..12], truncated: true });
        assert_eq!(text_runs(bytes, 5, 0), TextRuns { runs: vec![], truncated: true });
    }
}
