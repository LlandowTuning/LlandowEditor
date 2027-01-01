//! LlandowEditor core — UI-independent binary handling (SPEC3 TEC-1).
//!
//! Spike scope: an in-memory image with an untouched baseline, cell decoding in
//! the shared data modes (HEX-2), in-place byte edits (VER-3 length invariant),
//! and exact-pattern find-all (HEX-12).

pub mod address;
pub mod changes_file;
pub mod checksum;
pub mod compare;
pub mod csv_text;
pub mod diff;
pub mod edit;
pub mod expr;
pub mod faults;
pub mod find;
pub mod folder_sort;
pub mod formats;
pub mod index;
pub mod inspect;
pub mod languages;
pub mod library_backup;
pub mod limits;
pub mod ltdef;
pub mod maps;
pub mod notes;
pub mod overview;
pub mod pack_io;
pub mod patches;
pub mod preflight;
pub mod project;
pub mod provenance;
pub mod selection;
pub mod stats;
pub mod strings;
pub mod symbols;
pub mod transfer;
pub mod valuetable;
pub mod view;

/// The version rule for per-user files, shared with the Analyser.
pub use le_files::userfile;

use memchr::memmem;

/// How a cell is read from the image (SPEC3 HEX-2).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum DataMode {
    U8,
    /// 16-bit, high byte first (Motorola).
    U16HiLo,
    /// 16-bit, low byte first (Intel).
    U16LoHi,
    U32HiLo,
    U32LoHi,
    /// IEEE 754 single precision, high byte first.
    F32HiLo,
    F32LoHi,
}

impl DataMode {
    /// Bytes per cell.
    pub fn width(self) -> usize {
        match self {
            DataMode::U8 => 1,
            DataMode::U16HiLo | DataMode::U16LoHi => 2,
            DataMode::U32HiLo | DataMode::U32LoHi | DataMode::F32HiLo | DataMode::F32LoHi => 4,
        }
    }

    pub fn is_float(self) -> bool {
        matches!(self, DataMode::F32HiLo | DataMode::F32LoHi)
    }

    /// High byte first. 8-bit counts as both.
    pub fn is_hilo(self) -> bool {
        !matches!(self, DataMode::U16LoHi | DataMode::U32LoHi | DataMode::F32LoHi)
    }

    /// The top bit of a cell.
    pub fn sign_bit(self) -> u32 {
        1u32 << (self.width() * 8 - 1)
    }

    /// The number a raw cell holds: an integer, signed if asked, or a float.
    #[inline]
    pub fn number(self, raw: u32, signed: bool) -> f64 {
        if self.is_float() {
            f32::from_bits(raw) as f64
        } else if signed {
            let shift = 32 - self.width() as u32 * 8;
            (((raw << shift) as i32) >> shift) as f64
        } else {
            raw as f64
        }
    }

    /// Smallest and largest integer a cell holds. Not meaningful for floats.
    pub fn int_range(self, signed: bool) -> (i64, i64) {
        let bits = self.width() as u32 * 8;
        if signed { (-(1i64 << (bits - 1)), (1i64 << (bits - 1)) - 1) } else { (0, (1i64 << bits) - 1) }
    }

    /// Write `raw` into `out` (exactly `width()` bytes) in this mode's byte order.
    pub fn encode(self, raw: u32, out: &mut [u8]) {
        match self.width() {
            1 => out[0] = raw as u8,
            2 if self.is_hilo() => out.copy_from_slice(&(raw as u16).to_be_bytes()),
            2 => out.copy_from_slice(&(raw as u16).to_le_bytes()),
            _ if self.is_hilo() => out.copy_from_slice(&raw.to_be_bytes()),
            _ => out.copy_from_slice(&raw.to_le_bytes()),
        }
    }

    /// A key that sorts as the numbers do, so a min/max over keys is a min/max
    /// over values. Floats use the IEEE total order.
    #[inline]
    pub fn order_key(self, raw: u32, signed: bool) -> u32 {
        if self.is_float() {
            // Negative: flip every bit; positive: set the top bit. Branch-free so a
            // whole-file reduction stays fast.
            raw ^ (((raw as i32) >> 31) as u32 | 0x8000_0000)
        } else if signed {
            raw ^ self.sign_bit()
        } else {
            raw
        }
    }

    /// The raw cell for an `order_key`.
    #[inline]
    pub fn from_order_key(self, key: u32, signed: bool) -> u32 {
        if self.is_float() {
            key ^ (!(((key as i32) >> 31) as u32) | 0x8000_0000)
        } else if signed {
            key ^ self.sign_bit()
        } else {
            key
        }
    }

    /// Hex digits per cell.
    pub fn hex_digits(self) -> usize {
        self.width() * 2
    }

    pub fn label(self) -> &'static str {
        match self {
            DataMode::U8 => "8-bit",
            DataMode::U16HiLo => "16-bit HiLo",
            DataMode::U16LoHi => "16-bit LoHi",
            DataMode::U32HiLo => "32-bit HiLo",
            DataMode::U32LoHi => "32-bit LoHi",
            DataMode::F32HiLo => "float HiLo",
            DataMode::F32LoHi => "float LoHi",
        }
    }

    /// Next width, keeping the byte order: 8 → 16 → 32 → float → 8.
    pub fn next_width(self) -> DataMode {
        match self {
            DataMode::U8 => DataMode::U16HiLo,
            DataMode::U16HiLo => DataMode::U32HiLo,
            DataMode::U16LoHi => DataMode::U32LoHi,
            DataMode::U32HiLo => DataMode::F32HiLo,
            DataMode::U32LoHi => DataMode::F32LoHi,
            DataMode::F32HiLo | DataMode::F32LoHi => DataMode::U8,
        }
    }

    /// The mode with this width (1, 2, 4) or float, in the given byte order.
    pub fn of(width: usize, float: bool, hilo: bool) -> DataMode {
        match (width, float, hilo) {
            (_, true, true) => DataMode::F32HiLo,
            (_, true, false) => DataMode::F32LoHi,
            (1, ..) => DataMode::U8,
            (2, _, true) => DataMode::U16HiLo,
            (2, _, false) => DataMode::U16LoHi,
            (_, _, true) => DataMode::U32HiLo,
            (_, _, false) => DataMode::U32LoHi,
        }
    }

    /// Same width, other byte order. No effect on 8-bit.
    pub fn swap_order(self) -> DataMode {
        match self {
            DataMode::U8 => DataMode::U8,
            DataMode::U16HiLo => DataMode::U16LoHi,
            DataMode::U16LoHi => DataMode::U16HiLo,
            DataMode::U32HiLo => DataMode::U32LoHi,
            DataMode::U32LoHi => DataMode::U32HiLo,
            DataMode::F32HiLo => DataMode::F32LoHi,
            DataMode::F32LoHi => DataMode::F32HiLo,
        }
    }
}

/// One element's bytes plus the baseline they are compared against.
///
/// The length never changes after construction: edits replace bytes in place.
pub struct Image {
    baseline: Vec<u8>,
    // Share storage with the baseline until a temporary comparison diverges.
    original: Option<Vec<u8>>,
    has_reference: bool,
    data: Vec<u8>,
    /// Count of bytes that differ from the baseline, kept current by `set_byte`.
    changed: usize,
    /// Bumped by every edit, so views can tell when cached summaries are stale.
    revision: u64,
    /// The reference is paused: the image reads as its own baseline until it is shown again.
    paused: bool,
}

impl Image {
    pub fn new(bytes: Vec<u8>) -> Self {
        Self { baseline: bytes.clone(), original: None, has_reference: false, data: bytes, changed: 0, revision: 0, paused: false }
    }

    /// Current bytes compared against a different baseline, such as a
    /// project's working copy against its original. Same length required.
    pub fn with_baseline(baseline: Vec<u8>, data: Vec<u8>) -> Option<Self> {
        if baseline.len() != data.len() {
            return None;
        }
        let changed = baseline.iter().zip(&data).filter(|(a, b)| a != b).count();
        Some(Self { baseline, original: None, has_reference: false, data, changed, revision: 0, paused: false })
    }

    pub fn len(&self) -> usize {
        self.data.len()
    }

    pub fn is_empty(&self) -> bool {
        self.data.is_empty()
    }

    pub fn data(&self) -> &[u8] {
        &self.data
    }

    /// What differences are shown against. While the reference is paused this
    /// is the data itself, so that nothing reads as changed.
    pub fn baseline(&self) -> &[u8] {
        if self.paused { &self.data } else { &self.baseline }
    }

    /// The marked Original (opening bytes for a standalone file). A temporary
    /// display reference never becomes the restore source for this action.
    pub fn original(&self) -> &[u8] {
        self.original.as_deref().unwrap_or(&self.baseline)
    }

    pub fn read_original(&self, offset: usize, mode: DataMode) -> Option<u32> {
        decode(self.original(), offset, mode)
    }

    /// Only an explicitly selected, successfully loaded reference is writable
    /// via Restore reference. The no-comparison display also has a baseline.
    pub fn reference(&self) -> Option<&[u8]> {
        self.has_reference.then_some(&self.baseline)
    }

    /// How to describe the comparison bytes when showing values or deltas.
    /// A pause is named, because the values shown are then the current ones.
    pub fn baseline_label(&self) -> &'static str {
        match (self.has_reference, self.original.is_some(), self.paused) {
            (true, _, false) => "Reference",
            (true, _, true) => "Reference (paused)",
            (false, true, false) => "Baseline",
            (false, true, true) => "Baseline (paused)",
            (false, false, false) => "Original",
            (false, false, true) => "Original (paused)",
        }
    }

    /// Stop showing differences from the baseline for a while, or show them
    /// again. The reference, the marked Original and the count of changed
    /// bytes are kept as they are, so the same comparison comes back. Returns
    /// false if nothing changed.
    pub fn pause_reference(&mut self, paused: bool) -> bool {
        if self.paused == paused {
            return false;
        }
        self.paused = paused;
        self.revision += 1;
        true
    }

    pub fn reference_paused(&self) -> bool {
        self.paused
    }

    /// Set the marked Original and the displayed baseline independently. The
    /// baseline can be the live data for a comparison with reference set to None.
    pub fn set_sources(&mut self, original: &[u8], baseline: Vec<u8>, has_reference: bool) -> bool {
        if original.len() != self.len() || baseline.len() != self.len() {
            return false;
        }
        if self.has_reference == has_reference && self.baseline == baseline && self.original() == original {
            return false;
        }
        self.original = (original != baseline).then(|| original.to_vec());
        self.baseline = baseline;
        self.has_reference = has_reference;
        self.changed = self.baseline.iter().zip(&self.data).filter(|(a, b)| a != b).count();
        self.revision += 1;
        true
    }

    /// Remeasure the same working bytes without allocating another working
    /// copy. An unchanged or incompatible reference leaves all caches valid.
    pub fn replace_baseline(&mut self, baseline: Vec<u8>) -> bool {
        if baseline.len() != self.len() || baseline == self.baseline {
            return false;
        }
        self.changed = baseline.iter().zip(&self.data).filter(|(a, b)| a != b).count();
        let previous = std::mem::replace(&mut self.baseline, baseline);
        let original = self.original.take().unwrap_or(previous);
        self.original = (original != self.baseline).then_some(original);
        self.has_reference = true;
        self.revision += 1;
        true
    }

    /// Decode the cell starting at `offset`. `None` if it would run past the end.
    #[inline]
    pub fn read(&self, offset: usize, mode: DataMode) -> Option<u32> {
        decode(&self.data, offset, mode)
    }

    /// The same cell in the baseline.
    #[inline]
    pub fn read_baseline(&self, offset: usize, mode: DataMode) -> Option<u32> {
        decode(self.baseline(), offset, mode)
    }

    /// True if any byte of the cell differs from the baseline.
    #[inline]
    pub fn is_changed(&self, offset: usize, width: usize) -> bool {
        match (self.data.get(offset..offset + width), self.baseline.get(offset..offset + width)) {
            (Some(a), Some(b)) => !self.paused && a != b,
            _ => false,
        }
    }

    /// Replace one byte in place. Returns the previous value, or `None` if out of range.
    pub fn set_byte(&mut self, offset: usize, value: u8) -> Option<u8> {
        let base = *self.baseline.get(offset)?;
        let slot = self.data.get_mut(offset)?;
        let old = std::mem::replace(slot, value);
        self.revision += 1;
        match (old != base, value != base) {
            (false, true) => self.changed += 1,
            (true, false) => self.changed -= 1,
            _ => {}
        }
        Some(old)
    }

    /// Replace bytes in place. Returns false, changing nothing, if they run past the end.
    pub fn write(&mut self, offset: usize, bytes: &[u8]) -> bool {
        if offset.checked_add(bytes.len()).is_none_or(|end| end > self.data.len()) {
            return false;
        }
        for (i, &b) in bytes.iter().enumerate() {
            self.set_byte(offset + i, b);
        }
        true
    }

    /// Offsets of every occurrence of `pattern`, overlapping matches included.
    pub fn find_all(&self, pattern: &[u8]) -> Vec<usize> {
        if pattern.is_empty() {
            return Vec::new();
        }
        let finder = memmem::Finder::new(pattern);
        let mut hits = Vec::new();
        let mut start = 0;
        while let Some(pos) = finder.find(&self.data[start..]) {
            hits.push(start + pos);
            start += pos + 1;
        }
        hits
    }

    /// Changes on every successful edit.
    pub fn revision(&self) -> u64 {
        self.revision
    }

    /// Move the revision on to at least `to`: an image put in place of
    /// another must not look unchanged to caches keyed by revision.
    pub fn bump_revision(&mut self, to: u64) {
        self.revision = self.revision.max(to);
    }

    /// Number of bytes that differ from the reference or Original the image is
    /// measured against. O(1). A pause hides differences but not this count:
    /// it also answers whether a file has edits that are not saved.
    pub fn changed_bytes(&self) -> usize {
        self.changed
    }
}

#[inline]
pub fn decode(bytes: &[u8], offset: usize, mode: DataMode) -> Option<u32> {
    let cell = bytes.get(offset..offset.checked_add(mode.width())?)?;
    Some(match mode {
        DataMode::U8 => cell[0] as u32,
        DataMode::U16HiLo => u16::from_be_bytes([cell[0], cell[1]]) as u32,
        DataMode::U16LoHi => u16::from_le_bytes([cell[0], cell[1]]) as u32,
        DataMode::U32HiLo | DataMode::F32HiLo => u32::from_be_bytes([cell[0], cell[1], cell[2], cell[3]]),
        DataMode::U32LoHi | DataMode::F32LoHi => u32::from_le_bytes([cell[0], cell[1], cell[2], cell[3]]),
    })
}

/// Smallest and largest cell value in each of `buckets` equal slices of `cells`
/// cells starting at byte `start`. This is what a plot needs to draw a long
/// range in a few hundred pixel columns without losing spikes.
///
/// `buckets` is reduced to `cells` if larger, so every bucket holds at least one
/// cell. Buckets that would start past the end of `bytes` are left out.
///
/// Values are raw cells; smallest and largest are by number, so `signed`
/// matters. Floating-point buckets ignore non-finite samples and return
/// a NaN pair for a gap containing no finite values.
pub fn min_max_buckets(bytes: &[u8], start: usize, cells: usize, mode: DataMode, signed: bool, buckets: usize) -> Vec<(u32, u32)> {
    let w = mode.width();
    // The first sample sets the alignment, even when it starts mid-word.
    let available = bytes.len().saturating_sub(start) / w;
    let buckets = buckets.min(cells);
    let mut out = Vec::with_capacity(buckets.min(available));
    for b in 0..buckets {
        let first = b * cells / buckets;
        if first >= available {
            break;
        }
        let end = ((b + 1) * cells / buckets).min(available);
        let slice = &bytes[start + first * w..start + end * w];
        let fold = |it: &mut dyn Iterator<Item = u32>| it.fold((u32::MAX, 0u32), |(lo, hi), v| (lo.min(v), hi.max(v)));
        out.push(match mode {
            // Kept as a plain byte fold so the compiler can vectorise it.
            DataMode::U8 if !signed => {
                let (lo, hi) = slice.iter().fold((u8::MAX, 0u8), |(lo, hi), &v| (lo.min(v), hi.max(v)));
                (lo as u32, hi as u32)
            }
            DataMode::U8 => {
                let (lo, hi) = slice.iter().fold((i8::MAX, i8::MIN), |(lo, hi), &v| (lo.min(v as i8), hi.max(v as i8)));
                (lo as u8 as u32, hi as u8 as u32)
            }
            // Integers fold in their own type so the loops stay simple enough to vectorise.
            DataMode::U16HiLo if !signed => fold16(slice, |c| u16::from_be_bytes([c[0], c[1]])),
            DataMode::U16LoHi if !signed => fold16(slice, |c| u16::from_le_bytes([c[0], c[1]])),
            DataMode::U16HiLo => fold16s(slice, |c| i16::from_be_bytes([c[0], c[1]])),
            DataMode::U16LoHi => fold16s(slice, |c| i16::from_le_bytes([c[0], c[1]])),
            DataMode::U32HiLo if !signed => {
                fold(&mut slice.as_chunks::<4>().0.iter().map(|c| u32::from_be_bytes([c[0], c[1], c[2], c[3]])))
            }
            DataMode::U32LoHi if !signed => {
                fold(&mut slice.as_chunks::<4>().0.iter().map(|c| u32::from_le_bytes([c[0], c[1], c[2], c[3]])))
            }
            DataMode::U32HiLo => fold32s(slice, |c| i32::from_be_bytes([c[0], c[1], c[2], c[3]])),
            DataMode::U32LoHi => fold32s(slice, |c| i32::from_le_bytes([c[0], c[1], c[2], c[3]])),
            DataMode::F32HiLo | DataMode::F32LoHi => {
                let hilo = mode == DataMode::F32HiLo;
                let raw = |c: &[u8]| {
                    let b = [c[0], c[1], c[2], c[3]];
                    if hilo { u32::from_be_bytes(b) } else { u32::from_le_bytes(b) }
                };
                let mut finite = slice
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .map(|c| raw(c))
                    .filter(|&bits| f32::from_bits(bits).is_finite())
                    .map(|bits| mode.order_key(bits, false));
                let (lo, hi) = fold(&mut finite);
                if lo > hi {
                    (f32::NAN.to_bits(), f32::NAN.to_bits())
                } else {
                    (mode.from_order_key(lo, false), mode.from_order_key(hi, false))
                }
            }
        });
    }
    out
}

fn fold16(slice: &[u8], read: impl Fn(&[u8; 2]) -> u16) -> (u32, u32) {
    let (lo, hi) = slice.as_chunks::<2>().0.iter().map(read).fold((u16::MAX, 0u16), |(lo, hi), v| (lo.min(v), hi.max(v)));
    (lo as u32, hi as u32)
}

fn fold16s(slice: &[u8], read: impl Fn(&[u8; 2]) -> i16) -> (u32, u32) {
    let (lo, hi) = slice.as_chunks::<2>().0.iter().map(read).fold((i16::MAX, i16::MIN), |(lo, hi), v| (lo.min(v), hi.max(v)));
    (lo as u16 as u32, hi as u16 as u32)
}

fn fold32s(slice: &[u8], read: impl Fn(&[u8; 4]) -> i32) -> (u32, u32) {
    let (lo, hi) = slice.as_chunks::<4>().0.iter().map(read).fold((i32::MAX, i32::MIN), |(lo, hi), v| (lo.min(v), hi.max(v)));
    (lo as u32, hi as u32)
}

/// Deterministic stand-in for an ECU image: blocks of code-like noise, erased
/// flash (0xFF), zero padding and smooth 16-bit HiLo tables. Used as the spike's
/// performance fixture so no customer binary is needed.
pub fn synthetic_image(len: usize, seed: u64) -> Vec<u8> {
    let mut out = vec![0u8; len];
    let mut state = seed | 1;
    let mut next = move || {
        // xorshift64*
        state ^= state >> 12;
        state ^= state << 25;
        state ^= state >> 27;
        state.wrapping_mul(0x2545_F491_4F6C_DD1D)
    };

    let mut pos = 0;
    while pos < len {
        let kind = next() % 8;
        let block = (4096 + (next() % 60_000) as usize).min(len - pos);
        let chunk = &mut out[pos..pos + block];
        match kind {
            0..=2 => {
                for b in chunk.iter_mut() {
                    *b = (next() >> 24) as u8;
                }
            }
            3 => chunk.fill(0xFF),
            4 => chunk.fill(0x00),
            _ => {
                // 16-column tables of 16-bit HiLo values rising along rows and columns.
                let base = (next() % 20_000) as u32;
                let step_col = 20 + (next() % 200) as u32;
                let step_row = 5 + (next() % 90) as u32;
                for (i, pair) in chunk.as_chunks_mut::<2>().0.iter_mut().enumerate() {
                    let col = (i % 16) as u32;
                    let row = ((i / 16) % 16) as u32;
                    let v = (base + col * step_col + row * step_row).min(0xFFFF) as u16;
                    pair.copy_from_slice(&v.to_be_bytes());
                }
            }
        }
        pos += block;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decodes_every_mode() {
        let img = Image::new(vec![0x12, 0x34, 0x56, 0x78, 0x9A]);
        assert_eq!(img.read(0, DataMode::U8), Some(0x12));
        assert_eq!(img.read(0, DataMode::U16HiLo), Some(0x1234));
        assert_eq!(img.read(0, DataMode::U16LoHi), Some(0x3412));
        assert_eq!(img.read(1, DataMode::U32HiLo), Some(0x3456_789A));
        assert_eq!(img.read(1, DataMode::U32LoHi), Some(0x9A78_5634));
        // Odd offsets are legal; running off the end is not.
        assert_eq!(img.read(3, DataMode::U16HiLo), Some(0x789A));
        assert_eq!(img.read(4, DataMode::U16HiLo), None);
        assert_eq!(img.read(2, DataMode::U32HiLo), None);
        assert_eq!(img.read(usize::MAX, DataMode::U32HiLo), None);
    }

    #[test]
    fn edits_keep_length_and_track_changes() {
        let mut img = Image::new(vec![1, 2, 3, 4]);
        assert_eq!(img.set_byte(2, 9), Some(3));
        assert_eq!(img.set_byte(4, 9), None);
        assert_eq!(img.len(), 4);
        assert_eq!(img.data(), &[1, 2, 9, 4]);
        assert_eq!(img.baseline(), &[1, 2, 3, 4]);
        assert!(img.is_changed(2, 1));
        assert!(img.is_changed(2, 2));
        assert!(!img.is_changed(0, 2));
        assert!(!img.is_changed(3, 2), "a cell past the end is not 'changed'");
        assert_eq!(img.changed_bytes(), 1);
        // Writing the baseline value back clears the difference.
        img.set_byte(2, 7);
        assert_eq!(img.changed_bytes(), 1, "changing a changed byte again counts once");
        img.set_byte(2, 3);
        assert_eq!(img.changed_bytes(), 0);
        assert_eq!(img.revision(), 3, "three edits landed; the out-of-range one did not");
    }

    #[test]
    fn with_baseline_counts_existing_differences() {
        let img = Image::with_baseline(vec![1, 2, 3], vec![1, 9, 9]).unwrap();
        assert_eq!(img.changed_bytes(), 2);
        assert_eq!(img.baseline(), &[1, 2, 3]);
        assert!(Image::with_baseline(vec![1], vec![1, 2]).is_none());
    }

    #[test]
    fn remeasuring_keeps_working_bytes_and_changes_revision_only_for_a_new_reference() {
        let mut image = Image::new(vec![1, 2, 3]);
        image.set_byte(0, 8);
        let revision = image.revision();
        assert!(!image.replace_baseline(vec![1, 2]));
        assert!(!image.replace_baseline(vec![1, 2, 3]));
        assert_eq!(image.revision(), revision);
        assert!(image.replace_baseline(vec![8, 0, 0]));
        assert_eq!(image.revision(), revision + 1);
        assert_eq!(image.data(), &[8, 2, 3]);
        assert_eq!(image.changed_bytes(), 2);
        image.set_byte(2, 0);
        assert_eq!(image.changed_bytes(), 1);
    }

    #[test]
    fn a_paused_reference_hides_differences_and_comes_back_unchanged() {
        let mut image = Image::new(vec![1, 2, 3, 4]);
        assert!(image.set_sources(&[1, 2, 3, 4], vec![1, 9, 9, 4], true));
        let revision = image.revision();
        assert!(image.pause_reference(true));
        assert!(!image.pause_reference(true), "pausing twice changes nothing");
        assert!(image.revision() > revision, "caches keyed by revision start again");
        assert_eq!(image.baseline(), image.data());
        assert!(!image.is_changed(1, 2));
        assert_eq!(image.read_baseline(1, DataMode::U8), Some(2));
        assert_eq!(image.baseline_label(), "Reference (paused)");
        assert_eq!(image.changed_bytes(), 2, "the count still tells that the file differs");
        // An edit and a new reference made during the pause are both there afterwards.
        image.set_byte(0, 7);
        assert!(image.set_sources(&[1, 2, 3, 4], vec![1, 9, 3, 4], true));
        assert_eq!(image.original(), &[1, 2, 3, 4]);
        assert!(image.pause_reference(false));
        assert_eq!(image.baseline(), &[1, 9, 3, 4]);
        assert_eq!(image.reference(), Some(&[1, 9, 3, 4][..]));
        assert_eq!(image.baseline_label(), "Reference");
        assert!(image.is_changed(0, 2));
        assert_eq!(image.changed_bytes(), 2);
    }

    #[test]
    fn find_all_includes_overlaps() {
        let img = Image::new(vec![0xAA, 0xAA, 0xAA, 0x01, 0xAA, 0xAA]);
        assert_eq!(img.find_all(&[0xAA, 0xAA]), vec![0, 1, 4]);
        assert_eq!(img.find_all(&[0x01]), vec![3]);
        assert!(img.find_all(&[]).is_empty());
        assert!(img.find_all(&[0x02]).is_empty());
    }

    #[test]
    fn synthetic_image_is_deterministic_and_sized() {
        let a = synthetic_image(1 << 20, 7);
        let b = synthetic_image(1 << 20, 7);
        let c = synthetic_image(1 << 20, 8);
        assert_eq!(a.len(), 1 << 20);
        assert_eq!(a, b);
        assert_ne!(a, c);
    }

    #[test]
    fn min_max_buckets_keep_spikes() {
        let mut bytes = vec![10u8; 1000];
        bytes[437] = 200;
        bytes[438] = 3;
        let b = min_max_buckets(&bytes, 0, 1000, DataMode::U8, false, 10);
        assert_eq!(b.len(), 10);
        assert_eq!(b[4], (3, 200), "a one-cell spike survives a 100:1 reduction");
        assert!(b.iter().enumerate().all(|(i, &v)| i == 4 || v == (10, 10)));
        // One bucket per cell when there are more buckets than cells.
        let b = min_max_buckets(&bytes, 436, 4, DataMode::U8, false, 50);
        assert_eq!(b, vec![(10, 10), (200, 200), (3, 3), (10, 10)]);
    }

    #[test]
    fn min_max_buckets_keeps_the_last_complete_cell_at_a_shifted_origin() {
        let bytes = [0xFF, 1, 2, 3, 4, 5, 6, 7, 8];
        let words = min_max_buckets(&bytes, 1, 4, DataMode::U16LoHi, false, 2);
        assert_eq!(words, [(0x0201, 0x0403), (0x0605, 0x0807)]);
        let dwords = min_max_buckets(&bytes, 1, 3, DataMode::U32HiLo, false, 3);
        assert_eq!(dwords, [(0x01020304, 0x01020304), (0x05060708, 0x05060708)]);
        assert_eq!(min_max_buckets(&bytes[..8], 1, 2, DataMode::U32HiLo, false, 2), [dwords[0]]);
    }

    #[test]
    fn min_max_buckets_decode_and_stop_at_the_end() {
        let bytes = [0x00, 0x01, 0x02, 0x00, 0xFF, 0xFE, 0x00, 0x05, 0x99];
        let hilo = min_max_buckets(&bytes, 0, 4, DataMode::U16HiLo, false, 2);
        assert_eq!(hilo, vec![(0x0001, 0x0200), (0x0005, 0xFFFE)]);
        let lohi = min_max_buckets(&bytes, 0, 4, DataMode::U16LoHi, false, 2);
        assert_eq!(lohi, vec![(0x0002, 0x0100), (0x0500, 0xFEFF)]);
        // Asking for more cells than exist returns only the buckets that have data,
        // and the odd trailing byte is never read as half a cell.
        let over = min_max_buckets(&bytes, 4, 8, DataMode::U16HiLo, false, 8);
        assert_eq!(over, vec![(0xFFFE, 0xFFFE), (0x0005, 0x0005)]);
        assert!(min_max_buckets(&bytes, 100, 8, DataMode::U8, false, 4).is_empty());
        assert!(min_max_buckets(&bytes, 0, 0, DataMode::U8, false, 4).is_empty());
    }

    #[test]
    fn signed_and_float_buckets_order_by_number() {
        // 0xFF is -1 signed: the smallest, not the largest.
        let bytes = [0x05, 0xFF, 0x80, 0x7F];
        assert_eq!(min_max_buckets(&bytes, 0, 4, DataMode::U8, false, 1), vec![(0x05, 0xFF)]);
        assert_eq!(min_max_buckets(&bytes, 0, 4, DataMode::U8, true, 1), vec![(0x80, 0x7F)]);
        let words = [0xFF, 0xFE, 0x00, 0x03];
        assert_eq!(min_max_buckets(&words, 0, 2, DataMode::U16HiLo, true, 1), vec![(0xFFFE, 0x0003)]);
        let mut floats = Vec::new();
        for v in [1.5f32, -2.25, 0.0, 1e6] {
            floats.extend_from_slice(&v.to_be_bytes());
        }
        let b = min_max_buckets(&floats, 0, 4, DataMode::F32HiLo, false, 1);
        assert_eq!((f32::from_bits(b[0].0), f32::from_bits(b[0].1)), (-2.25, 1e6));
    }

    #[test]
    fn numbers_and_encoding() {
        assert_eq!(DataMode::U8.number(0xFF, true), -1.0);
        assert_eq!(DataMode::U8.number(0xFF, false), 255.0);
        assert_eq!(DataMode::U16LoHi.number(0x8000, true), -32768.0);
        assert_eq!(DataMode::U32HiLo.number(0xFFFF_FFFF, true), -1.0);
        assert_eq!(DataMode::F32LoHi.number(1.5f32.to_bits(), true), 1.5);
        assert_eq!(DataMode::U16HiLo.int_range(true), (-32768, 32767));
        assert_eq!(DataMode::U32LoHi.int_range(false), (0, 0xFFFF_FFFF));
        for mode in
            [DataMode::U8, DataMode::U16HiLo, DataMode::U16LoHi, DataMode::U32HiLo, DataMode::U32LoHi, DataMode::F32HiLo, DataMode::F32LoHi]
        {
            let bytes = [0x12, 0x34, 0x56, 0x78];
            let raw = decode(&bytes, 0, mode).unwrap();
            let mut out = vec![0; mode.width()];
            mode.encode(raw, &mut out);
            assert_eq!(out, bytes[..mode.width()], "{mode:?} decodes and encodes to the same bytes");
            for signed in [false, true] {
                assert_eq!(mode.from_order_key(mode.order_key(raw, signed), signed), raw);
            }
        }
    }

    #[test]
    fn mode_cycles() {
        assert_eq!(DataMode::U8.next_width().next_width().next_width().next_width(), DataMode::U8);
        assert_eq!(DataMode::U32LoHi.next_width(), DataMode::F32LoHi);
        assert_eq!(DataMode::F32HiLo.swap_order(), DataMode::F32LoHi);
        assert_eq!(DataMode::of(2, false, false), DataMode::U16LoHi);
        assert_eq!(DataMode::of(4, true, true), DataMode::F32HiLo);
        assert_eq!(DataMode::U16LoHi.next_width(), DataMode::U32LoHi);
        assert_eq!(DataMode::U16HiLo.swap_order().swap_order(), DataMode::U16HiLo);
        assert_eq!(DataMode::U8.swap_order(), DataMode::U8);
    }
}
