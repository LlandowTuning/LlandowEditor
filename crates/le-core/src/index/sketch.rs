//! Content sketches: a few bytes that stand for an image when the library
//! looks for images like it, so that no image has to be read to pick the
//! candidates.
//!
//! A sketch only picks candidates. The figure a user sees comes from comparing
//! the bytes themselves ([`crate::compare::agreement`]), and a sketch never
//! says that two images are the same: the SHA-256 does that. Nothing is ever
//! copied or imported on the strength of a sketch.
//!
//! Each sketch has a kind number. A cache keeps a list of sketches per image,
//! so a later kind (one that survives a shift, say) sits beside this one, and
//! an image that lacks a kind this build makes is simply read once more.
//!
//! # Kind 1: same-offset blocks ([`SAME_OFFSET`])
//!
//! Made for the measure the similar-images search shows: the share of bytes
//! that are equal at the same offsets. It is [`BYTES`] (256) bytes whatever
//! the image's length, and is worked out from the image's bytes alone, so it
//! is the same on every machine and in every build:
//!
//! 1. The block length `B` is the smallest power of two with
//!    `B * 128 >= length` ([`block_len`]): 1 for an image of up to 128 bytes,
//!    32 KiB for one of 4 MiB.
//! 2. Block `i`, for `i` from 0 to 127, is the bytes from `i * B` up to but
//!    not including `(i + 1) * B`, cut off at the end of the image.
//! 3. Byte `2 * i` of the sketch is the block's digest: the 64-bit FNV-1a hash
//!    of the block's bytes (offset basis `0xcbf29ce484222325`, prime
//!    `0x100000001b3`), folded to one byte by XOR of its eight bytes.
//! 4. Byte `2 * i + 1` is the block's sample: the byte at offset
//!    `i * B + ((((i + 1) * 0x9E3779B97F4A7C15) mod 2^64) >> 32) mod B`, or the
//!    last byte of the image when that offset lies past its end.
//! 5. A block that starts at or past the end of the image has digest 0 and
//!    sample 0.
//!
//! The digest notices any change in a block, however small. The sample says
//! roughly how much of a changed block is still equal: over many changed
//! blocks, the share of equal samples is the share of equal bytes. Together
//! they put images of the same software with a few changed maps first, in
//! order of how many blocks the changes touch, and rank everything else by
//! about how much of it is equal ([`estimate`]).
//!
//! Two sketches can be compared when their images have the same block length,
//! which holds for equal lengths and for lengths between the same two powers
//! of two. An image of another size class has no estimate and is ranked last.

use std::ops::Range;

/// The kind number of the same-offset block sketch. Stored with each sketch:
/// never reuse a number for another definition.
pub const SAME_OFFSET: u32 = 1;

/// Blocks in a same-offset sketch.
pub const BLOCKS: usize = 128;

/// Bytes in a same-offset sketch: a digest and a sample per block.
pub const BYTES: usize = 2 * BLOCKS;

/// What [`estimate`] counts for each byte of a block that agrees in full.
pub const FULL: u64 = 16;

/// What it counts for a byte of a block that changed but whose sample is
/// still equal: nearly a whole, so that such a block ranks under an untouched
/// one and far above one whose sample differs too.
const TOUCHED: u64 = 15;

/// The sketch kinds this build makes for every image.
pub const KINDS: [u32; 1] = [SAME_OFFSET];

/// The block length of the same-offset sketch of an image of `length` bytes.
pub fn block_len(length: u64) -> u64 {
    length.div_ceil(BLOCKS as u64).max(1).next_power_of_two()
}

/// The same-offset sketch (kind [`SAME_OFFSET`]) of an image. See the module
/// text for its exact definition.
pub fn same_offset(image: &[u8]) -> [u8; BYTES] {
    let mut out = [0u8; BYTES];
    let block = block_len(image.len() as u64) as usize;
    for (i, bytes) in image.chunks(block).enumerate() {
        let mut hash = 0xcbf2_9ce4_8422_2325u64;
        for &b in bytes {
            hash = (hash ^ u64::from(b)).wrapping_mul(0x0000_0100_0000_01b3);
        }
        out[2 * i] = hash.to_le_bytes().iter().fold(0, |folded, b| folded ^ b);
        let within = ((i as u64 + 1).wrapping_mul(0x9E37_79B9_7F4A_7C15) >> 32) as usize % block;
        out[2 * i + 1] = bytes.get(within).copied().unwrap_or(image[image.len() - 1]);
    }
    out
}

/// How alike two images are over `range` of the reference, going by their
/// same-offset sketches alone: higher is more alike, and
/// `FULL * range length` means that every block the range touches agrees.
///
/// Each byte of the range counts [`FULL`] when its block has the same digest
/// and sample in both sketches, a little less when only the sample is the
/// same, and nothing otherwise. The result ranks candidates; it is not the
/// share of equal bytes and is never shown as one.
///
/// `None` when the two cannot be compared: a sketch of the wrong size, images
/// with different block lengths, an empty range, a range that reaches past
/// the reference, or a candidate shorter than the range's end.
pub fn estimate(reference: &[u8], reference_len: u64, candidate: &[u8], candidate_len: u64, range: Range<u64>) -> Option<u64> {
    let block = block_len(reference_len);
    if reference.len() != BYTES
        || candidate.len() != BYTES
        || block != block_len(candidate_len)
        || range.start >= range.end
        || range.end > reference_len
        || range.end > candidate_len
    {
        return None;
    }
    let mut total = 0;
    for i in (range.start / block)..=((range.end - 1) / block) {
        let at = 2 * i as usize;
        let covered = range.end.min((i + 1) * block) - range.start.max(i * block);
        let same_sample = reference[at + 1] == candidate[at + 1];
        total += covered
            * match (reference[at] == candidate[at], same_sample) {
                (true, true) => FULL,
                (false, true) => TOUCHED,
                (_, false) => 0,
            };
    }
    Some(total)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::compare::agreement;

    /// Bytes that look like nothing in particular, the same on every run.
    pub(crate) fn noise(len: usize, seed: u64) -> Vec<u8> {
        let mut state = seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1;
        (0..len)
            .map(|_| {
                state ^= state << 13;
                state ^= state >> 7;
                state ^= state << 17;
                (state >> 24) as u8
            })
            .collect()
    }

    #[test]
    fn a_sketch_depends_only_on_the_bytes_and_one_changed_block_changes_one_digest() {
        let image = noise(0x2_0000, 7);
        let sketch = same_offset(&image);
        assert_eq!(sketch, same_offset(&image.clone()), "equal images have equal sketches");
        // The numbers themselves are part of the stored format: a change here
        // needs a new kind number, not a new meaning for this one.
        assert_eq!(block_len(0x2_0000), 0x400);
        assert_eq!(&same_offset(b"abc")[..8], &[0xBB, b'a', 0x8C, b'b', 0xC4, b'c', 0, 0]);
        assert_eq!((block_len(0), block_len(128), block_len(129), block_len(4 << 20)), (1, 1, 2, 32 << 10));
        assert_eq!(same_offset(&[]), [0; BYTES]);

        let mut changed = image.clone();
        changed[5 * 0x400 + 9] ^= 0x40;
        let other = same_offset(&changed);
        let differing: Vec<usize> = (0..BYTES).filter(|&i| sketch[i] != other[i]).collect();
        assert!(differing == [10] || differing == [10, 11], "only block 5 differs: {differing:?}");
        // A shorter last block is hashed as far as it goes and sampled inside itself.
        let short = same_offset(&image[..0x1_FF01]);
        assert_eq!(short[..2 * 127], sketch[..2 * 127]);
        assert_ne!(short[2 * 127], sketch[2 * 127]);
    }

    #[test]
    fn the_estimate_orders_a_family_of_images_as_the_real_measure_does() {
        let len = 0x4_0000;
        let reference = noise(len, 1);
        let touch = |blocks: usize, bytes_per_block: usize| {
            let mut image = reference.clone();
            for b in 0..blocks {
                for k in 0..bytes_per_block {
                    image[(3 + 2 * b) * 0x800 + 5 * k] ^= 0xFF;
                }
            }
            image
        };
        // From nearest to furthest: a few changed bytes, more maps changed,
        // half the file replaced, another program of the same size.
        let mut half = reference.clone();
        half[len / 2..].copy_from_slice(&noise(len / 2, 2));
        let family = [touch(1, 4), touch(6, 40), touch(30, 300), half, noise(len, 3)];
        let whole = 0..len as u64;
        let sketch = same_offset(&reference);
        let estimates: Vec<u64> =
            family.iter().map(|image| estimate(&sketch, len as u64, &same_offset(image), len as u64, whole.clone()).unwrap()).collect();
        let real: Vec<f64> = family.iter().map(|image| agreement(&reference, image, 0..len, 0)).collect();
        assert!(real.windows(2).all(|w| w[0] > w[1]), "{real:?}");
        assert!(estimates.windows(2).all(|w| w[0] > w[1]), "{estimates:?}");
        assert_eq!(estimate(&sketch, len as u64, &sketch, len as u64, whole.clone()), Some(FULL * len as u64));

        // Inside a range only the blocks it touches count, each by its share.
        let near = same_offset(&touch(1, 4));
        assert_eq!(estimate(&sketch, len as u64, &near, len as u64, 0..0x1800), Some(FULL * 0x1800));
        let across = estimate(&sketch, len as u64, &near, len as u64, 0x1000..0x2800).unwrap();
        assert_eq!(across, FULL * 0x1000 + TOUCHED * 0x800, "the changed block between two untouched ones");

        // No estimate across size classes, past either end or for no bytes.
        let double = same_offset(&noise(2 * len, 1));
        assert_eq!(estimate(&sketch, len as u64, &double, 2 * len as u64, whole.clone()), None);
        assert_eq!(estimate(&sketch, len as u64, &sketch, len as u64, 0..len as u64 + 1), None);
        assert_eq!(estimate(&sketch, len as u64, &sketch, len as u64 - 1, whole), None);
        assert_eq!(estimate(&sketch, len as u64, &sketch, len as u64, 4..4), None);
        assert_eq!(estimate(&sketch[1..], len as u64, &sketch, len as u64, 0..4), None);
    }
}
