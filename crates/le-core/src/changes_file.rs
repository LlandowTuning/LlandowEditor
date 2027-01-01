//! Saved changes as a file: a set of edits written out, carried to another PC
//! or project, and applied where the same bytes sit at the same addresses.
//!
//! The file is an ordinary definition file (`.ltdef`, [`crate::ltdef`]) with no
//! maps and one patch: per run of changed bytes the address, the bytes from
//! before and the new bytes. Its `target` holds the length and SHA-256 of the
//! file the changes were made from, its definition the name and the note, and
//! the patch's description the names of the maps the changes lie in. So nothing
//! here is a format of its own, and a definition exported from a pack that has
//! patches can be applied the same way.
//!
//! Applying never searches for a place: each run is judged at its own address
//! ([`Fit`]), and only a run that holds exactly the bytes from before is ever
//! written. There is no way to force one that does not.

use std::ops::Range;

use crate::Image;
use crate::edit::{self, Proposal};
use crate::ltdef::{self, Target};
use crate::maps::{Origin, Pack};
use crate::patches::{PatchDef, PatchEntry};
use crate::project::fsio::sha256_hex;

/// What the patch's description starts with when it lists map names.
const MAPS_PREFIX: &str = "Maps: ";
/// Map names listed in the file before "and n more".
const MAX_MAP_NAMES: usize = 200;

/// The runs of bytes where `data` differs from `base`, inside `within` (the
/// whole file when empty), each with the bytes of both. Stretches are joined
/// over a few unchanged bytes only when there would otherwise be more runs
/// than a patch may hold.
pub fn runs(data: &[u8], base: &[u8], within: &[Range<usize>]) -> Vec<PatchEntry> {
    let len = data.len().min(base.len());
    let mut within: Vec<Range<usize>> = if within.is_empty() { vec![0..len] } else { within.to_vec() };
    within.sort_by_key(|r| r.start);
    let mut gap = 1;
    loop {
        let mut found: Vec<Range<usize>> = Vec::new();
        for r in &within {
            // Ranges may overlap: never walk a byte twice.
            let from = r.start.max(found.last().map_or(0, |l| l.end));
            for at in from..r.end.min(len) {
                if data[at] == base[at] {
                    continue;
                }
                match found.last_mut() {
                    Some(last) if at - last.end < gap => last.end = at + 1,
                    _ => found.push(at..at + 1),
                }
            }
        }
        if found.len() <= crate::limits::MAX_PATCH_ENTRIES {
            return found
                .into_iter()
                .map(|r| PatchEntry { address: r.start as u64, original: base[r.clone()].to_vec(), patched: data[r].to_vec() })
                .collect();
        }
        gap *= 4;
    }
}

/// The text of a changes file: `entries` (from [`runs`]) made from the file
/// whose bytes are `base`, under `name`, with the user's `note` and the names
/// of the maps the changes lie in.
pub fn write(name: &str, note: &str, map_names: &[String], base: &[u8], entries: Vec<PatchEntry>) -> Result<String, String> {
    let name = name.trim();
    if name.is_empty() {
        return Err("Give the changes a name.".into());
    }
    if note.len() > crate::limits::MAX_TEXT_BYTES {
        return Err("The note is too long.".into());
    }
    let mut patch = PatchDef::new(name, "", entries);
    if !map_names.is_empty() {
        let mut text = format!("{MAPS_PREFIX}{}", map_names.iter().take(MAX_MAP_NAMES).cloned().collect::<Vec<_>>().join(", "));
        if map_names.len() > MAX_MAP_NAMES {
            text.push_str(&format!(" and {} more", map_names.len() - MAX_MAP_NAMES));
        }
        // Names are for display: a list too long for the file is cut, not refused.
        let mut end = text.len().min(crate::limits::MAX_TEXT_BYTES);
        while !text.is_char_boundary(end) {
            end -= 1;
        }
        text.truncate(end);
        patch.description = text;
    }
    patch.validate(base.len()).map_err(|e| if patch.entries.is_empty() { "Nothing there has changed.".to_string() } else { e })?;
    let mut pack = Pack::new(name, Origin::User);
    pack.description = note.trim().to_string();
    pack.patches.push(patch);
    let target = Target { length: base.len() as u64, sha256: sha256_hex(base), ..Target::default() };
    let text = ltdef::write(&pack, None, target, None);
    if text.len() as u64 > crate::limits::MAX_DEFINITION_BYTES {
        return Err("There are too many changed bytes for one file. Save a selection of them instead.".into());
    }
    Ok(text)
}

/// One run of a changes file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Run {
    /// Which patch of the file it belongs to (its position in [`ChangesFile::patches`]).
    pub patch: usize,
    pub entry: PatchEntry,
}

/// A changes file, read and checked, not yet compared with any file.
#[derive(Clone, Debug, PartialEq)]
pub struct ChangesFile {
    pub name: String,
    pub note: String,
    /// Length and SHA-256 (hex, may be empty) of the file the changes were made from.
    pub made_from_length: u64,
    pub made_from_sha256: String,
    /// Name and description of each patch in the file; a file saved from the
    /// changes list has one.
    pub patches: Vec<(String, String)>,
    pub runs: Vec<Run>,
    /// Things to tell the user: a file from a newer build, for one.
    pub notes: Vec<String>,
}

/// Where one run stands in a file.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fit {
    /// The file holds the bytes from before there: the run can be applied.
    Fits,
    /// The file already holds the new bytes.
    Applied,
    /// The file holds something else. Never written.
    Differs,
    /// The run lies past the end of the file.
    Outside,
    /// The run does not say which bytes it replaces, so it cannot be checked. Never written.
    Unchecked,
}

impl Fit {
    pub fn label(self) -> &'static str {
        match self {
            Fit::Fits => "fits",
            Fit::Applied => "already applied",
            Fit::Differs => "does not fit",
            Fit::Outside => "outside the file",
            Fit::Unchecked => "cannot be checked",
        }
    }
}

/// Where `entry` stands in a file of bytes `data`.
pub fn fit(entry: &PatchEntry, data: &[u8]) -> Fit {
    let Some(now) = data.get(entry.range()) else { return Fit::Outside };
    if now == entry.patched.as_slice() {
        Fit::Applied
    } else if entry.original.is_empty() {
        Fit::Unchecked
    } else if now == entry.original.as_slice() {
        Fit::Fits
    } else {
        Fit::Differs
    }
}

/// Read a changes file. Fails closed: a file that is too large, is not a
/// definition this build reads, holds no changes, or has a run that breaks the
/// rules is refused whole.
pub fn read(bytes: &[u8]) -> Result<ChangesFile, String> {
    let parsed = ltdef::parse(bytes)?;
    let file = parsed.file;
    if file.patches.is_empty() {
        return Err("this definition file holds no saved changes".into());
    }
    if file.patches.len() > crate::limits::MAX_PATCHES {
        return Err("it holds more patches than a file may".into());
    }
    let mut runs = Vec::new();
    let mut patches = Vec::new();
    for (i, p) in file.patches.into_iter().enumerate() {
        if p.entries.is_empty() {
            return Err(format!("\"{}\" changes no bytes", p.name));
        }
        for e in &p.entries {
            if e.patched.is_empty() || (!e.original.is_empty() && e.original.len() != e.patched.len()) {
                return Err(format!("the run at {:X} of \"{}\" is not valid", e.address, p.name));
            }
        }
        if runs.len() + p.entries.len() > crate::limits::MAX_PATCH_ENTRIES {
            return Err(format!("it holds more than the {} runs allowed", crate::limits::MAX_PATCH_ENTRIES));
        }
        runs.extend(p.entries.into_iter().map(|entry| Run { patch: i, entry }));
        patches.push((p.name, p.description));
    }
    runs.sort_by_key(|r| r.entry.address);
    Ok(ChangesFile {
        name: file.definition.name,
        note: file.definition.description,
        made_from_length: file.target.length,
        made_from_sha256: file.target.sha256.to_ascii_lowercase(),
        patches,
        runs,
        notes: parsed.notes,
    })
}

impl ChangesFile {
    /// Where every run stands in `data`, in the order of [`ChangesFile::runs`].
    pub fn fits(&self, data: &[u8]) -> Vec<Fit> {
        self.runs.iter().map(|r| fit(&r.entry, data)).collect()
    }

    /// Why nothing of the file may be applied to a file of `len` bytes: it was
    /// made from a file of another length, and not every run finds its bytes.
    pub fn refusal(&self, len: usize, fits: &[Fit]) -> Option<String> {
        if self.made_from_length == len as u64 || fits.iter().all(|f| matches!(f, Fit::Fits | Fit::Applied)) {
            return None;
        }
        Some(format!(
            "These changes were made from a file of {} bytes and this one has {len}. They can only be applied where every run fits.",
            self.made_from_length
        ))
    }

    /// The ticked runs as one change. Only runs that fit are written: a ticked
    /// run that is already applied changes nothing, and one in any other state
    /// refuses the whole change, so nothing is written on a review that is out of date.
    pub fn propose(&self, image: &Image, ticked: &[bool]) -> Result<Proposal, String> {
        let fits = self.fits(image.data());
        if let Some(why) = self.refusal(image.len(), &fits) {
            return Err(why);
        }
        let mut parts = Vec::new();
        for ((run, fit), _) in self.runs.iter().zip(&fits).zip(ticked).filter(|(_, on)| **on) {
            match fit {
                Fit::Fits => parts.push(Proposal::bytes(image, run.entry.range().start, &run.entry.patched, "")?),
                Fit::Applied => {}
                _ => {
                    return Err(format!(
                        "The run at {:X} no longer fits: the file has changed since the review. Nothing was written.",
                        run.entry.address
                    ));
                }
            }
        }
        edit::join(format!("apply changes {}", self.name), parts)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::edit::History;

    fn stock() -> Vec<u8> {
        (0u8..64).collect()
    }

    /// The stock file with three stretches changed, and the changes file made of them.
    fn saved() -> (Image, String) {
        let mut tuned = stock();
        tuned[4..6].copy_from_slice(&[0xA0, 0xA1]);
        tuned[20] = 0xB0;
        tuned[40..43].copy_from_slice(&[0xC0, 0xC1, 0xC2]);
        let image = Image::with_baseline(stock(), tuned).unwrap();
        let entries = runs(image.data(), image.baseline(), &[]);
        assert_eq!(entries.len(), 3);
        let text = write("Stage 1", "boost and fuel", &["Boost".to_string(), "Fuel".to_string()], image.baseline(), entries).unwrap();
        (image, text)
    }

    #[test]
    fn saved_changes_applied_to_a_fresh_copy_give_the_same_bytes_and_one_undo_takes_them_back() {
        let (tuned, text) = saved();
        let file = read(text.as_bytes()).unwrap();
        assert_eq!((file.name.as_str(), file.note.as_str()), ("Stage 1", "boost and fuel"));
        assert_eq!((file.made_from_length, file.made_from_sha256.clone()), (64, sha256_hex(&stock())));
        assert_eq!(file.patches[0].1, "Maps: Boost, Fuel");

        let mut fresh = Image::new(stock());
        let fits = file.fits(fresh.data());
        assert_eq!(fits, [Fit::Fits; 3]);
        let mut history = History::default();
        let change = file.propose(&fresh, &[true; 3]).unwrap();
        history.apply(&mut fresh, change);
        assert_eq!(fresh.data(), tuned.data());
        assert_eq!(file.fits(fresh.data()), [Fit::Applied; 3]);
        assert!(file.propose(&fresh, &[true; 3]).unwrap().is_empty(), "applying again writes nothing");
        history.undo(&mut fresh);
        assert_eq!(fresh.data(), stock(), "one undo takes all of it back");

        // Only the ticked runs are written.
        let change = file.propose(&fresh, &[false, true, false]).unwrap();
        history.apply(&mut fresh, change);
        assert_eq!((fresh.data()[4], fresh.data()[20], fresh.data()[40]), (4, 0xB0, 40));
    }

    #[test]
    fn a_run_whose_original_bytes_are_not_there_does_not_fit_and_is_never_written() {
        let (_, text) = saved();
        let file = read(text.as_bytes()).unwrap();
        let mut other = stock();
        other[21] = 0xEE; // beside the second run: it still fits
        other[41] = 0xEE; // inside the third run: it does not
        let mut image = Image::new(other.clone());
        let fits = file.fits(image.data());
        assert_eq!(fits, [Fit::Fits, Fit::Fits, Fit::Differs]);
        assert!(file.propose(&image, &[true; 3]).unwrap_err().contains("no longer fits"));
        assert_eq!(image.data(), other);
        let change = file.propose(&image, &[true, true, false]).unwrap();
        History::default().apply(&mut image, change);
        assert_eq!(&image.data()[40..43], &[40, 0xEE, 42], "the run that does not fit is left as it was");
        assert_eq!(image.data()[20], 0xB0);

        // A file of another length is refused unless every run fits.
        let mut longer = other;
        longer.push(0);
        let image = Image::new(longer);
        assert!(file.propose(&image, &[true, true, false]).unwrap_err().contains("64 bytes"));
        let mut longer = stock();
        longer.push(0);
        assert_eq!(file.propose(&Image::new(longer), &[true; 3]).unwrap().patches.len(), 3);
        // Past the end, and a run that does not say what it replaces.
        let short = Image::new(stock()[..41].to_vec());
        assert_eq!(file.fits(short.data())[2], Fit::Outside);
        assert_eq!(fit(&PatchEntry { address: 0, original: Vec::new(), patched: vec![9] }, &stock()), Fit::Unchecked);
    }

    #[test]
    fn a_file_without_changes_or_with_a_bad_run_is_refused() {
        let (_, text) = saved();
        let mut v: serde_json::Value = serde_json::from_str(&text).unwrap();
        v["patches"][0]["entries"][0]["original"] = serde_json::json!([1]);
        assert!(read(v.to_string().as_bytes()).unwrap_err().contains("not valid"));
        v["patches"] = serde_json::json!([]);
        assert!(read(v.to_string().as_bytes()).unwrap_err().contains("no saved changes"));
        assert!(read(b"{\"format\":\"other\"}").is_err());
    }
}
