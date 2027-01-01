//! Definition patches: named byte changes kept in a map pack, that can be
//! applied to a file and taken off again (as TunerPro's XDF patches).
//!
//! A patch is one or more runs of bytes in one element. Each run has the bytes
//! it writes (`patched`) and, where the definition knows them, the bytes it
//! expects to find before it (`original`). A run without `original` takes the
//! project's original file as what removing it puts back.
//!
//! Applying and removing go the same way as every other edit: they give a
//! [`Proposal`] that the caller previews and applies as one undo step. A patch
//! whose bytes are neither original nor patched (another patch, a different
//! software version, a hand edit) is refused unless forced, so it is never
//! written over something it was not made for.

use std::ops::Range;

use serde::{Deserialize, Serialize};

use crate::Image;
use crate::edit::{self, Proposal};

/// One run of bytes a patch writes.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PatchEntry {
    pub address: u64,
    /// What should be there before the patch; empty when the definition does
    /// not say, and the project's original file is used instead.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub original: Vec<u8>,
    pub patched: Vec<u8>,
}

impl PatchEntry {
    pub fn range(&self) -> Range<usize> {
        // A hostile address must not wrap: past the end of every file instead.
        let start = usize::try_from(self.address).unwrap_or(usize::MAX);
        start..start.saturating_add(self.patched.len())
    }

    /// The bytes removing the patch puts back.
    fn unpatched<'a>(&'a self, image: &'a Image) -> Option<&'a [u8]> {
        if self.original.is_empty() { image.original().get(self.range()) } else { Some(&self.original) }
    }

    fn state(&self, image: &Image) -> PatchState {
        let Some(now) = image.data().get(self.range()) else { return PatchState::Outside };
        if now == self.patched.as_slice() {
            PatchState::Applied
        } else if self.unpatched(image) == Some(now) {
            PatchState::Off
        } else {
            PatchState::Other
        }
    }
}

/// A named patch in a pack.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PatchDef {
    pub patch_id: String,
    pub name: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub description: String,
    pub element_id: String,
    pub entries: Vec<PatchEntry>,
}

/// Where a patch stands in a file.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PatchState {
    /// Every run holds the patched bytes.
    Applied,
    /// Every run holds the bytes from before the patch.
    Off,
    /// Some runs are applied and the rest are off.
    Partial,
    /// Some run holds bytes that are neither: the patch was not made for this file as it is now.
    Other,
    /// Some run lies past the end of the file.
    Outside,
}

impl PatchState {
    pub fn label(self) -> &'static str {
        match self {
            PatchState::Applied => "applied",
            PatchState::Off => "not applied",
            PatchState::Partial => "partly applied",
            PatchState::Other => "bytes differ",
            PatchState::Outside => "past the end of the file",
        }
    }
}

impl PatchDef {
    pub fn new(name: &str, element_id: &str, entries: Vec<PatchEntry>) -> PatchDef {
        PatchDef {
            patch_id: crate::maps::new_id(),
            name: name.to_string(),
            description: String::new(),
            element_id: element_id.to_string(),
            entries,
        }
    }

    /// Bytes the patch writes, over all its runs.
    pub fn size(&self) -> usize {
        self.entries.iter().map(|e| e.patched.len()).sum()
    }

    pub fn state(&self, image: &Image) -> PatchState {
        let (mut applied, mut off) = (0, 0);
        for e in &self.entries {
            match e.state(image) {
                PatchState::Applied => applied += 1,
                PatchState::Off => off += 1,
                s => return s,
            }
        }
        match (applied, off) {
            (_, 0) => PatchState::Applied,
            (0, _) => PatchState::Off,
            _ => PatchState::Partial,
        }
    }

    /// Write the patched bytes. Runs that already hold them are left out.
    /// Refused where a run holds bytes that are neither, unless `force`.
    pub fn propose_apply(&self, image: &Image, force: bool) -> Result<Proposal, String> {
        self.propose(image, force, true)
    }

    /// Put back the bytes from before the patch.
    pub fn propose_remove(&self, image: &Image, force: bool) -> Result<Proposal, String> {
        self.propose(image, force, false)
    }

    fn propose(&self, image: &Image, force: bool, apply: bool) -> Result<Proposal, String> {
        self.validate(image.len())?;
        let mut parts = Vec::new();
        for e in &self.entries {
            if e.state(image) == PatchState::Other && !force {
                return Err(format!(
                    "the bytes at {:X} are neither the original nor the patched ones; this patch may not be for this file",
                    e.address
                ));
            }
            let bytes = if apply { e.patched.clone() } else { e.unpatched(image).ok_or("past the end of the file")?.to_vec() };
            parts.push(Proposal::bytes(image, e.address as usize, &bytes, "")?);
        }
        edit::join(format!("{} patch {}", if apply { "apply" } else { "remove" }, self.name), parts)
    }

    /// Every run has bytes to write, `original` (when given) the same length,
    /// inside a file of `len` bytes, and no two runs overlap.
    pub fn validate(&self, len: usize) -> Result<(), String> {
        if self.entries.is_empty() {
            return Err(format!("patch {} changes no bytes", self.name));
        }
        if self.entries.len() > crate::limits::MAX_PATCH_ENTRIES {
            return Err(format!(
                "patch {} has {} runs, more than the {} allowed",
                self.name,
                self.entries.len(),
                crate::limits::MAX_PATCH_ENTRIES
            ));
        }
        if self.name.len() > crate::limits::MAX_NAME_BYTES || self.description.len() > crate::limits::MAX_TEXT_BYTES {
            return Err(format!("patch {}: its name or description is too long", self.name));
        }
        let mut ranges: Vec<Range<usize>> = Vec::new();
        for e in &self.entries {
            if e.patched.is_empty() {
                return Err(format!("patch {}: a run at {:X} has no bytes", self.name, e.address));
            }
            if !e.original.is_empty() && e.original.len() != e.patched.len() {
                return Err(format!(
                    "patch {}: the run at {:X} has {} original bytes for {} patched",
                    self.name,
                    e.address,
                    e.original.len(),
                    e.patched.len()
                ));
            }
            if e.range().end > len {
                return Err(format!("patch {}: the run at {:X} goes past the end of the file", self.name, e.address));
            }
            ranges.push(e.range());
        }
        ranges.sort_by_key(|r| r.start);
        if ranges.windows(2).any(|w| w[0].end > w[1].start) {
            return Err(format!("patch {}: two runs overlap", self.name));
        }
        Ok(())
    }

    /// A patch of what has changed from the original file, inside `within`
    /// (the whole file when empty): one run per stretch of changed bytes,
    /// stretches fewer than `join_gap` unchanged bytes apart made one.
    pub fn from_changes(name: &str, element_id: &str, image: &Image, within: &[Range<usize>], join_gap: usize) -> Result<PatchDef, String> {
        let (data, base) = (image.data(), image.original());
        let whole = 0..data.len().min(base.len());
        let within = if within.is_empty() { std::slice::from_ref(&whole) } else { within };
        let mut runs: Vec<Range<usize>> = Vec::new();
        for r in within {
            let end = r.end.min(data.len()).min(base.len());
            for at in r.start..end {
                if data[at] == base[at] {
                    continue;
                }
                match runs.last_mut() {
                    Some(last) if at - last.end < join_gap.max(1) => last.end = at + 1,
                    _ => runs.push(at..at + 1),
                }
            }
        }
        if runs.is_empty() {
            return Err("nothing there differs from the original".into());
        }
        let entries = runs
            .into_iter()
            .map(|r| PatchEntry { address: r.start as u64, original: base[r.clone()].to_vec(), patched: data[r].to_vec() })
            .collect();
        Ok(PatchDef::new(name, element_id, entries))
    }
}

/// A BinToolz patch file (`.btp`, Switchleg1's BinToolz for Simos), read
/// into a [`PatchDef`]. The file holds the software code and size of the file
/// it was made for, and runs of original and patched bytes at file offsets.
#[derive(Clone, Debug, PartialEq)]
pub struct Btp {
    /// The software code the patch was made for, e.g. `SCG00A05`.
    pub soft_code: String,
    /// The size of the file it was made for.
    pub file_size: u64,
    pub patch: PatchDef,
}

/// What a `.btp` starts with.
pub const BTP_MAGIC: &str = "BinToolz Patch";
const BTP_HEADER: usize = 100;

/// CRC-32 (IEEE, as zlib's).
fn crc32(bytes: &[u8]) -> u32 {
    let mut crc = 0xFFFF_FFFFu32;
    for &b in bytes {
        crc ^= b as u32;
        for _ in 0..8 {
            crc = if crc & 1 != 0 { (crc >> 1) ^ 0xEDB8_8320 } else { crc >> 1 };
        }
    }
    !crc
}

impl Btp {
    /// The bytes of a `.btp` for `patch`, made for software `soft_code` and a
    /// file the size of `image` (whose original gives runs without their own
    /// original bytes).
    pub fn write(patch: &PatchDef, soft_code: &str, image: &Image) -> Result<Vec<u8>, String> {
        patch.validate(image.len())?;
        let mut body = Vec::new();
        for e in &patch.entries {
            let original = e.unpatched(image).ok_or("a run lies past the end of the file")?;
            body.extend_from_slice(&(e.address as u32).to_le_bytes());
            body.extend_from_slice(&(e.patched.len() as u32).to_le_bytes());
            body.extend_from_slice(original);
            body.extend_from_slice(&e.patched);
        }
        let mut out = vec![0u8; BTP_HEADER];
        out[..19].copy_from_slice(b"BinToolz Patch v1.1");
        for (i, b) in soft_code.bytes().take(8).enumerate() {
            out[20 + i] = b;
        }
        out[28..32].copy_from_slice(&(patch.entries.len() as u32).to_le_bytes());
        out[32..36].copy_from_slice(&crc32(&body).to_le_bytes());
        out[36..40].copy_from_slice(&(image.len() as u32).to_le_bytes());
        out.extend(body);
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::edit::History;

    #[test]
    fn patch_preimages_use_marked_original_even_when_the_reference_hides_changes() {
        let mut image = Image::with_baseline(vec![80], vec![84]).unwrap();
        for reference in [90, 84] {
            image.set_sources(&[80], vec![reference], true);
            let mut patch = PatchDef::from_changes("base", "e", &image, &[], 1).unwrap();
            assert_eq!(patch.entries[0].original, [80]);
            assert_eq!(patch.entries[0].patched, [84]);
            patch.entries[0].original.clear();
            assert_eq!(patch.propose_remove(&image, false).unwrap().patches[0].after, [80]);
            patch.entries[0].original = vec![79];
            assert_eq!(patch.propose_remove(&image, false).unwrap().patches[0].after, [79]);
        }
    }

    #[test]
    fn crc_is_zlibs() {
        assert_eq!(crc32(b"123456789"), 0xCBF4_3926);
    }

    #[test]
    fn a_btp_writes_original_bytes_and_crc() {
        let mut img = Image::new((0u8..64).collect());
        img.write(40, b"SCG00A05");
        let img = Image::new(img.data().to_vec());
        let p = PatchDef::new(
            "x",
            "e",
            vec![
                PatchEntry { address: 4, original: vec![4, 5], patched: vec![0xAA, 0xBB] },
                PatchEntry { address: 10, original: Vec::new(), patched: vec![0xCC] },
            ],
        );
        let bytes = Btp::write(&p, "SCG00A05", &img).unwrap();
        assert_eq!(&bytes[..20], b"BinToolz Patch v1.1\0");
        assert_eq!(bytes.len(), 100 + (8 + 4) + (8 + 2));
        assert_eq!(&bytes[bytes.len() - 2..], &[10, 0xCC]);
        assert_eq!(crc32(&bytes[100..]), u32::from_le_bytes(bytes[32..36].try_into().unwrap()));
    }

    fn image() -> Image {
        Image::new((0u8..32).collect())
    }

    #[test]
    fn apply_and_remove_track_the_state_and_undo() {
        let mut img = image();
        let mut h = History::default();
        let p = PatchDef::new(
            "immo",
            "e",
            vec![
                PatchEntry { address: 4, original: vec![4, 5], patched: vec![0xAA, 0xBB] },
                PatchEntry { address: 10, original: Vec::new(), patched: vec![0xCC] },
            ],
        );
        assert_eq!(p.state(&img), PatchState::Off);
        let on = p.propose_apply(&img, false).unwrap();
        assert_eq!((on.label.as_str(), on.cells), ("apply patch immo", 2));
        h.apply(&mut img, on);
        assert_eq!((&img.data()[4..6], img.data()[10]), (&[0xAA, 0xBB][..], 0xCC));
        assert_eq!(p.state(&img), PatchState::Applied);
        assert!(p.propose_apply(&img, false).unwrap().is_empty(), "applying again changes nothing");
        let x = p.propose_remove(&img, false).unwrap();
        h.apply(&mut img, x);
        assert_eq!(img.data(), image().data(), "the run without original bytes takes the original file's");
        h.undo(&mut img);
        assert_eq!(p.state(&img), PatchState::Applied);
        // One run put back by hand: partly applied.
        let x = Proposal::bytes(&img, 10, &[10], "").unwrap();
        h.apply(&mut img, x);
        assert_eq!(p.state(&img), PatchState::Partial);
    }

    #[test]
    fn bytes_it_was_not_made_for_are_refused_unless_forced() {
        let mut img = image();
        let p = PatchDef::new("p", "e", vec![PatchEntry { address: 0, original: vec![9, 9], patched: vec![1, 2] }]);
        assert_eq!(p.state(&img), PatchState::Other);
        assert!(p.propose_apply(&img, false).is_err());
        let x = p.propose_apply(&img, true).unwrap();
        History::default().apply(&mut img, x);
        assert_eq!(&img.data()[..2], &[1, 2]);
        let far = PatchDef::new("far", "e", vec![PatchEntry { address: 31, original: Vec::new(), patched: vec![1, 2] }]);
        assert_eq!(far.state(&img), PatchState::Outside);
        assert!(far.propose_apply(&img, true).is_err());
    }

    #[test]
    fn validate_catches_bad_runs() {
        let run = |address, original: Vec<u8>, patched: Vec<u8>| PatchEntry { address, original, patched };
        assert!(PatchDef::new("p", "e", vec![]).validate(32).is_err());
        assert!(PatchDef::new("p", "e", vec![run(0, vec![], vec![])]).validate(32).is_err());
        assert!(PatchDef::new("p", "e", vec![run(0, vec![1], vec![1, 2])]).validate(32).is_err());
        assert!(PatchDef::new("p", "e", vec![run(0, vec![], vec![1, 2]), run(1, vec![], vec![3])]).validate(32).is_err());
        assert!(PatchDef::new("p", "e", vec![run(0, vec![], vec![1, 2]), run(2, vec![], vec![3])]).validate(32).is_ok());
    }

    #[test]
    fn a_patch_is_made_from_the_changes() {
        let mut img = image();
        let mut h = History::default();
        for (at, b) in [(2usize, 0xF0u8), (3, 0xF1), (6, 0xF2), (20, 0xF3)] {
            let x = Proposal::bytes(&img, at, &[b], "").unwrap();
            h.apply(&mut img, x);
        }
        let all = PatchDef::from_changes("all", "e", &img, &[], 1).unwrap();
        let runs: Vec<(u64, Vec<u8>, Vec<u8>)> = all.entries.iter().map(|e| (e.address, e.original.clone(), e.patched.clone())).collect();
        assert_eq!(runs, vec![(2, vec![2, 3], vec![0xF0, 0xF1]), (6, vec![6], vec![0xF2]), (20, vec![20], vec![0xF3])]);
        let joined = PatchDef::from_changes("j", "e", &img, &[0..10], 4).unwrap();
        assert_eq!(joined.entries.len(), 1, "gaps under 4 bytes join, and byte 20 is outside");
        assert_eq!((joined.entries[0].address, joined.entries[0].patched.clone()), (2, vec![0xF0, 0xF1, 4, 5, 0xF2]));
        assert_eq!(joined.state(&img), PatchState::Applied);
        assert!(PatchDef::from_changes("none", "e", &img, &[8..16], 1).is_err());
        let back: PatchDef = serde_json::from_str(&serde_json::to_string(&all).unwrap()).unwrap();
        assert_eq!(back, all);
    }
}
