//! Checksum profiles: the blocks set up for one ECU file, kept under a name to
//! set up the next file of the same kind.
//!
//! A [`Profile`] holds what a user would otherwise enter again by hand: each
//! block's algorithm, covered ranges and where its checksum is stored. Blocks
//! that a multipoint table in the file lists can be kept as the place of that
//! table instead, and are then read from each file the profile is applied to.
//! A profile holds no byte of any file and names no project or memory.
//!
//! [`plan`] says, for one file, which blocks fit and whether each checksum is
//! right there. The offsets are fixed, so a profile suits one layout only, and
//! the [`Verdict`] says how likely it is that this file has it. Applying is
//! left to the caller: it adds [`Plan::blocks`] as ordinary blocks, the same as
//! entering them by hand, and writes no checksum.
//!
//! [`Profiles`] is the per-user file, and the layout of an exported one. It
//! fails closed: a file that cannot be read as what it should be, or that a
//! newer build wrote, is reported and never written over.

use std::ops::Range;
use std::path::Path;

use serde::{Deserialize, Serialize};

use super::{Algorithm, Block, Order, Original, Registry, Span, Status, Storage, read_multipoint_entry, verify};
use crate::limits::MAX_SMALL_FILE_BYTES;
use crate::project::fsio;
use crate::userfile::{Stamp, stamp};

pub const PROFILES_VERSION: u32 = 1;

/// Blocks one profile may make: more than any real file has, and few enough to list.
pub const MAX_PROFILE_BLOCKS: usize = 1024;

const MAX_NAME_CHARS: usize = 120;

/// What a profile was made for. A hint to sort a list by, never a condition.
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct MadeFor {
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub ecu_maker: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub ecu_model: String,
    /// Bytes in the file. 0 when not recorded.
    #[serde(default)]
    pub file_size: u64,
}

/// What a profile's [`MadeFor`] has in common with a file. The better match
/// is the greater: the same ECU counts for more than the same size.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub struct Likeness {
    pub ecu: bool,
    pub size: bool,
}

/// Letters and digits only, so "EDC17 C64" and "edc17c64" are the same.
fn plain(text: &str) -> String {
    text.chars().filter(|c| c.is_alphanumeric()).flat_map(char::to_lowercase).collect()
}

impl MadeFor {
    pub fn likeness(&self, file: &MadeFor) -> Likeness {
        let (maker, other_maker) = (plain(&self.ecu_maker), plain(&file.ecu_maker));
        let model = plain(&self.ecu_model);
        Likeness {
            // The model decides. A maker that only one side knows does not speak against it.
            ecu: !model.is_empty()
                && model == plain(&file.ecu_model)
                && (maker == other_maker || maker.is_empty() || other_maker.is_empty()),
            size: self.file_size != 0 && self.file_size == file.file_size,
        }
    }

    /// "Bosch EDC17C64 · 2 MB file", or as much of it as is known.
    pub fn label(&self) -> String {
        let ecu = format!("{} {}", self.ecu_maker.trim(), self.ecu_model.trim());
        let size = match self.file_size {
            0 => String::new(),
            n if n % (1 << 20) == 0 => format!("{} MB file", n >> 20),
            n if n % 1024 == 0 => format!("{} KB file", n >> 10),
            n => format!("{n} byte file"),
        };
        let parts: Vec<&str> = [ecu.trim(), size.as_str()].into_iter().filter(|p| !p.is_empty()).collect();
        if parts.is_empty() { "nothing recorded".into() } else { parts.join(" · ") }
    }
}

/// A block as it was entered, without the id and the memory it has in a project.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct BlockSetup {
    pub name: String,
    pub algorithm: Algorithm,
    pub ranges: Vec<Span>,
    pub storage: Storage,
    #[serde(default)]
    pub needs_original: bool,
}

impl BlockSetup {
    fn of(block: &Block) -> Self {
        BlockSetup {
            name: block.name.clone(),
            algorithm: block.algorithm.clone(),
            ranges: block.ranges.clone(),
            storage: block.storage.clone(),
            needs_original: block.needs_original,
        }
    }

    /// A new block of this setup. It names no memory: the caller says which.
    fn block(&self) -> Block {
        Block {
            id: new_id(),
            name: self.name.clone(),
            element_id: String::new(),
            algorithm: self.algorithm.clone(),
            ranges: self.ranges.clone(),
            storage: self.storage.clone(),
            needs_original: self.needs_original,
        }
    }
}

fn new_id() -> String {
    uuid::Uuid::new_v4().to_string()
}

/// Where a multipoint table is: its first `count` entries, at file offset
/// `address`, with addresses that count from `base`.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct TableRef {
    pub address: u64,
    pub count: u32,
    pub base: u32,
}

/// One entry of a profile.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase", tag = "kind")]
pub enum Item {
    Block(BlockSetup),
    /// The blocks the table lists in the file the profile is applied to, so
    /// that their ranges follow that file.
    MultipointTable(TableRef),
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Profile {
    pub name: String,
    #[serde(default)]
    pub made_for: MadeFor,
    pub items: Vec<Item>,
}

/// Whether two blocks check the same bytes the same way, whatever they are called.
fn same_setup(a: &Block, b: &Block) -> bool {
    a.algorithm == b.algorithm && a.ranges == b.ranges && a.storage == b.storage && a.needs_original == b.needs_original
}

/// The multipoint table in `bytes` whose first entries are exactly the blocks
/// `blocks` starts with, names included: a block the user renamed or changed
/// is one that was entered, not one the table lists.
fn table_at_head(blocks: &[Block], bytes: &[u8]) -> Option<TableRef> {
    let first = blocks.first()?;
    if first.algorithm != Algorithm::MULTIPOINT || !first.storage.with_complement {
        return None;
    }
    // An entry is its start address, its end address, then the sum the block stores.
    let at = usize::try_from(first.storage.offset).ok()?.checked_sub(8)?;
    let start = Order::Little.read(bytes.get(at..at.checked_add(4)?)?);
    let base = start.checked_sub(u32::try_from(first.ranges.first()?.start).ok()?)?;
    let listed = |(i, block): &(usize, &Block)| {
        read_multipoint_entry(bytes, at, *i, base).is_ok_and(|read| read.name == block.name && same_setup(&read, block))
    };
    let count = blocks.iter().enumerate().take(MAX_PROFILE_BLOCKS).take_while(listed).count();
    (count > 0).then_some(TableRef { address: at as u64, count: count as u32, base })
}

impl Profile {
    /// The profile of `blocks`, which were set up for the file `bytes`. With
    /// `tables`, blocks that are exactly what a multipoint table in `bytes`
    /// lists are kept as that table.
    pub fn capture(name: &str, made_for: MadeFor, blocks: &[Block], bytes: &[u8], tables: bool) -> Profile {
        let mut items = Vec::new();
        let mut rest = blocks;
        while let Some(first) = rest.first() {
            match table_at_head(rest, bytes).filter(|_| tables) {
                Some(table) => {
                    rest = &rest[table.count as usize..];
                    items.push(Item::MultipointTable(table));
                }
                None => {
                    rest = &rest[1..];
                    items.push(Item::Block(BlockSetup::of(first)));
                }
            }
        }
        Profile { name: name.trim().to_string(), made_for, items }
    }

    pub fn tables(&self) -> impl Iterator<Item = &TableRef> {
        self.items.iter().filter_map(|item| if let Item::MultipointTable(table) = item { Some(table) } else { None })
    }

    /// How many blocks it asks for: a table counts its entries.
    pub fn block_count(&self) -> usize {
        self.items
            .iter()
            .map(|item| match item {
                Item::Block(_) => 1,
                Item::MultipointTable(table) => table.count as usize,
            })
            .fold(0, usize::saturating_add)
    }

    pub fn validate(&self) -> Result<(), String> {
        let name = self.name.trim();
        if name.is_empty() {
            return Err("a profile needs a name".into());
        }
        if name.chars().count() > MAX_NAME_CHARS {
            return Err(format!("its name is longer than {MAX_NAME_CHARS} characters"));
        }
        if self.tables().any(|table| table.count == 0) {
            return Err("a table in it lists no entries".into());
        }
        match self.block_count() {
            0 => Err("it has no blocks".into()),
            n if n > MAX_PROFILE_BLOCKS => Err(format!("it has more than {MAX_PROFILE_BLOCKS} blocks")),
            _ => Ok(()),
        }
    }

    /// The blocks it asks for in `bytes`, each with a name, whether a table
    /// lists it, and the block or why its table entry cannot be read.
    fn candidates(&self, bytes: &[u8]) -> Vec<(String, bool, Result<Block, String>)> {
        let mut out = Vec::new();
        for item in &self.items {
            match item {
                Item::Block(setup) => out.push((setup.name.clone(), false, Ok(setup.block()))),
                Item::MultipointTable(table) => {
                    for i in 0..(table.count as usize).min(MAX_PROFILE_BLOCKS) {
                        let read = usize::try_from(table.address)
                            .map_err(|_| "the table address is too large".to_string())
                            .and_then(|at| read_multipoint_entry(bytes, at, i, table.base))
                            // An id of its own: the reader's depends only on the address.
                            .map(|block| Block { id: new_id(), ..block });
                        out.push((format!("multipoint {}", i + 1), true, read));
                    }
                }
            }
        }
        out
    }
}

// ---------------------------------------------------------------------------
// What a profile would do to one file.

/// The file a profile is tried on.
#[derive(Clone, Copy)]
pub struct Target<'a> {
    /// The file as it stands.
    pub bytes: &'a [u8],
    /// The untouched Original of the same memory, when there is one. The
    /// verdict is about it: an edit makes a right checksum wrong.
    pub untouched: Option<&'a [u8]>,
    /// For the blocks that need stock evidence.
    pub original: Original<'a>,
    /// The blocks the memory has already.
    pub existing: &'a [Block],
}

/// Whether a block can be added.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Fit {
    Fits,
    /// The memory has this block already. It is not added again.
    Known,
    /// Not added, and why.
    Refused(String),
}

/// One block a profile asks for, and what the file says about it.
#[derive(Clone, Debug, PartialEq)]
pub struct PlanRow {
    pub name: String,
    /// The block as it would be added. `None` when its table entry cannot be read.
    pub block: Option<Block>,
    /// A multipoint table in this file lists it.
    pub from_table: bool,
    pub fit: Fit,
    /// The checksum in the file as it stands. `None` when the block is refused.
    pub now: Option<Status>,
    /// The checksum in the untouched Original, when the file differs from it.
    pub untouched: Option<Status>,
}

impl PlanRow {
    /// The check the verdict goes by: the Original's where there is one.
    pub fn judged(&self) -> Option<&Status> {
        self.untouched.as_ref().or(self.now.as_ref())
    }
}

/// What can be said about a profile and a file before applying it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Verdict {
    /// Every block is already set up: there is nothing to add.
    Nothing,
    /// Every block fits and every checksum is right: very likely the right profile.
    AllCorrect { blocks: usize },
    /// No checksum is right: very likely the wrong profile. Applying it needs
    /// a clear extra confirmation.
    NoneCorrect { blocks: usize },
    /// Some are right. `wrong` counts the blocks that do not fit too;
    /// `unknown` could not be checked.
    Mixed { correct: usize, wrong: usize, unknown: usize },
    /// No block could be checked, so nothing is known.
    NotChecked { blocks: usize },
}

#[derive(Clone, Debug, PartialEq)]
pub struct Plan {
    pub rows: Vec<PlanRow>,
    /// The verdict is about the untouched Original, not only the file as it stands.
    pub has_original: bool,
    /// The file differs from its Original, so each row has both checks.
    pub changed: bool,
}

impl Plan {
    /// The blocks to add: those that fit and are not there yet.
    pub fn blocks(&self) -> Vec<Block> {
        self.rows.iter().filter(|row| row.fit == Fit::Fits).filter_map(|row| row.block.clone()).collect()
    }

    pub fn verdict(&self) -> Verdict {
        let (mut correct, mut wrong, mut unknown) = (0, 0, 0);
        for row in self.rows.iter().filter(|row| row.fit != Fit::Known) {
            match (&row.fit, row.judged()) {
                (Fit::Refused(_), _) | (_, Some(Status::Invalid { .. })) => wrong += 1,
                (_, Some(Status::Verified)) => correct += 1,
                _ => unknown += 1,
            }
        }
        let blocks = correct + wrong + unknown;
        match (correct, wrong) {
            _ if blocks == 0 => Verdict::Nothing,
            (_, 0) if correct == blocks => Verdict::AllCorrect { blocks },
            (0, 0) => Verdict::NotChecked { blocks },
            (0, _) => Verdict::NoneCorrect { blocks },
            _ => Verdict::Mixed { correct, wrong, unknown },
        }
    }
}

/// Whether `block` can be added to a file of `len` bytes. `taken` is the
/// checksum storage of the blocks that are there or go in before it, each with
/// words for whose it is.
fn fit_of(block: &Block, len: usize, existing: &[Block], taken: &[(Range<usize>, String)], registry: &Registry) -> Fit {
    let past = |what: String| Fit::Refused(format!("{what}, past the end of this file"));
    if block.ranges.is_empty() {
        return Fit::Refused("it covers no bytes".into());
    }
    for span in &block.ranges {
        if span.start >= span.end {
            return Fit::Refused("a covered range is empty or reversed".into());
        }
        if span.end > len as u64 {
            return past(format!("it covers {:X}–{:X}", span.start, span.end - 1));
        }
    }
    if block.covered_len() > len {
        return Fit::Refused("its ranges overlap and cover more bytes than the file holds".into());
    }
    // The width is not known while a routine is not installed: then only the first byte is asked for.
    let storage = block.storage_range(registry);
    let end = storage.as_ref().map_or(block.storage.offset.saturating_add(1), |r| r.end as u64);
    if end > len as u64 {
        return past(format!("its checksum is stored at {:X}", block.storage.offset));
    }
    if existing.iter().any(|other| same_setup(other, block)) {
        return Fit::Known;
    }
    // Two blocks that store into the same bytes cannot both be corrected.
    if let Some(storage) = &storage
        && let Some((_, whose)) = taken.iter().find(|(other, _)| other.start < storage.end && storage.start < other.end)
    {
        return Fit::Refused(format!("its checksum storage overlaps {whose}"));
    }
    Fit::Fits
}

/// What applying `profile` to the file would do, block by block. Nothing is
/// changed. A routine of `registry` is asked for each of its blocks, so this
/// can take as long as a check of the file does.
pub fn plan(profile: &Profile, target: &Target, registry: &Registry) -> Plan {
    let len = target.bytes.len();
    // An Original that equals the file is not a second view of it.
    let untouched = target.untouched.filter(|bytes| *bytes != target.bytes);
    let mut taken: Vec<(Range<usize>, String)> = target
        .existing
        .iter()
        .filter_map(|block| Some((block.storage_range(registry)?, format!("the block “{}” that is already set up", block.name))))
        .collect();
    let mut rows = Vec::new();
    for (name, from_table, candidate) in profile.candidates(target.bytes) {
        let block = match candidate {
            Ok(block) => block,
            Err(why) => {
                rows.push(PlanRow { name, block: None, from_table, fit: Fit::Refused(why), now: None, untouched: None });
                continue;
            }
        };
        let fit = fit_of(&block, len, target.existing, &taken, registry);
        let check = |bytes: &[u8]| verify(std::slice::from_ref(&block), bytes, target.original, registry).pop().map(|report| report.status);
        let (now, before) = match fit {
            Fit::Refused(_) => (None, None),
            _ => (check(target.bytes), untouched.and_then(check)),
        };
        if fit == Fit::Fits
            && let Some(storage) = block.storage_range(registry)
        {
            taken.push((storage, format!("“{name}” of this profile")));
        }
        rows.push(PlanRow { name, block: Some(block), from_table, fit, now, untouched: before });
    }
    Plan { rows, has_original: target.untouched.is_some(), changed: untouched.is_some() }
}

// ---------------------------------------------------------------------------
// The per-user file.

/// The saved profiles. Two never share a name.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Profiles {
    pub profiles: Vec<Profile>,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Stored {
    schema_version: u32,
    #[serde(default)]
    profiles: Vec<Profile>,
}

/// What an import added.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Imported {
    pub added: usize,
    /// Already there, whatever it is called.
    pub known: usize,
    /// Added under another name, because a different profile had the name.
    pub renamed: usize,
}

impl Profiles {
    pub fn from_bytes(bytes: &[u8]) -> Result<Profiles, String> {
        match stamp(bytes) {
            Stamp::Version(v) if v > PROFILES_VERSION => {
                return Err(format!("It was written by a newer version of LlandowEditor (format {v})."));
            }
            Stamp::Version(_) => {}
            Stamp::Unversioned | Stamp::Unreadable => return Err("It is not a file of checksum profiles.".into()),
        }
        let stored: Stored = serde_json::from_slice(bytes).map_err(|e| format!("It is damaged: {e}."))?;
        for profile in &stored.profiles {
            profile.validate().map_err(|e| format!("The profile “{}” is not valid: {e}.", profile.name))?;
        }
        Ok(Profiles { profiles: stored.profiles })
    }

    pub fn to_bytes(&self) -> Result<Vec<u8>, String> {
        let stored = Stored { schema_version: PROFILES_VERSION, profiles: self.profiles.clone() };
        let bytes = serde_json::to_vec_pretty(&stored).map_err(|e| e.to_string())?;
        if bytes.len() as u64 > MAX_SMALL_FILE_BYTES {
            return Err("The checksum profiles are too large to save.".into());
        }
        Ok(bytes)
    }

    /// The file at `path`; empty if there is none yet.
    pub fn read(path: &Path) -> Result<Profiles, String> {
        let failed = |why: String| format!("Cannot use {}. {why} It has been left as it is.", path.display());
        match fsio::read_bounded(path, MAX_SMALL_FILE_BYTES) {
            Ok(bytes) => Profiles::from_bytes(&bytes).map_err(failed),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Profiles::default()),
            Err(e) => Err(failed(format!("{e}."))),
        }
    }

    /// Change the file at `path` as it is now (another window may have saved
    /// since it was last read). Nothing is written if it cannot be read or
    /// `change` refuses.
    pub fn update<T>(path: &Path, change: impl FnOnce(&mut Profiles) -> Result<T, String>) -> Result<(Profiles, T), String> {
        let mut profiles = Profiles::read(path)?;
        let out = change(&mut profiles)?;
        let bytes = profiles.to_bytes()?;
        let save = || {
            if let Some(dir) = path.parent() {
                std::fs::create_dir_all(dir)?;
            }
            fsio::atomic_write(path, &bytes)
        };
        save().map_err(|e| format!("Could not save {}. {e}", path.display()))?;
        Ok((profiles, out))
    }

    fn at(&self, name: &str) -> Option<usize> {
        self.profiles.iter().position(|p| p.name == name)
    }

    /// The profiles with the ones made for a file like `file` first, each with
    /// what it has in common with it. A hint: every profile is listed.
    pub fn ordered_for(&self, file: &MadeFor) -> Vec<(&Profile, Likeness)> {
        let mut out: Vec<_> = self.profiles.iter().map(|p| (p, p.made_for.likeness(file))).collect();
        out.sort_by_key(|(_, likeness)| std::cmp::Reverse(*likeness));
        out
    }

    /// Save a new profile.
    pub fn add(&mut self, mut profile: Profile) -> Result<(), String> {
        profile.name = profile.name.trim().to_string();
        profile.validate().map_err(|e| format!("Not saved: {e}."))?;
        if self.at(&profile.name).is_some() {
            return Err(format!("There is already a profile named “{}”. Choose another name.", profile.name));
        }
        self.profiles.push(profile);
        Ok(())
    }

    pub fn rename(&mut self, old: &str, new: &str) -> Result<(), String> {
        let at = self.at(old).ok_or(format!("The profile “{old}” is no longer there."))?;
        let renamed = Profile { name: new.trim().to_string(), ..self.profiles[at].clone() };
        renamed.validate().map_err(|e| format!("Not renamed: {e}."))?;
        if self.at(&renamed.name).is_some_and(|other| other != at) {
            return Err(format!("There is already a profile named “{}”. Choose another name.", renamed.name));
        }
        self.profiles[at] = renamed;
        Ok(())
    }

    pub fn remove(&mut self, name: &str) -> Result<(), String> {
        let at = self.at(name).ok_or(format!("The profile “{name}” is no longer there."))?;
        self.profiles.remove(at);
        Ok(())
    }

    /// Add another file's profiles, never changing one that is already there.
    pub fn import(&mut self, from: &[Profile]) -> Imported {
        let mut out = Imported::default();
        for profile in from {
            if self.profiles.iter().any(|p| p.items == profile.items && p.made_for == profile.made_for) {
                out.known += 1;
                continue;
            }
            let mut profile = profile.clone();
            if self.at(&profile.name).is_some() {
                let base = profile.name.clone();
                let mut n = 2;
                while self.at(&profile.name).is_some() {
                    profile.name = format!("{base} {n}");
                    n += 1;
                }
                out.renamed += 1;
            }
            out.added += 1;
            self.profiles.push(profile);
        }
        out
    }
}

#[cfg(test)]
mod tests;
