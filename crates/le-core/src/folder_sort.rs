//! Sorting a folder of ECU binaries into projects: which files belong together
//! as one project, which of them is its Original, and why. Nothing here reads
//! a file or a folder: names, lengths, dates and a measure of equal bytes come
//! in and a proposal goes out. The user's changes to the proposal are made
//! here too.
//!
//! The rules, most trusted first. Each asks for equal lengths, because the
//! versions of a project are all as long as its Original.
//! 1. Files in the same subfolder belong together.
//! 2. Files of one folder with the same base name (`name.bin`, `name_mod.bin`,
//!    `name stage1.bin`, `name.ori`) belong together.
//! 3. Files whose bytes are mostly equal belong together, wherever they are.
//!
//! A rule places only the files that the rules before it left alone, so every
//! file has one reason and a less trusted rule never joins or splits what a
//! more trusted one made. Within a group the Original is the file its name
//! marks, else the oldest; a tie is left for the user to settle.

use std::collections::{BTreeMap, BTreeSet};

/// Rule 3: from this share of equal bytes, two files of one length are taken
/// for versions of one file. A tune changes some thousands of bytes in a file
/// of millions; another software version changes most of them.
pub const MOSTLY_EQUAL: f64 = 0.95;

/// Under this share of equal bytes two files of one length are taken for the
/// files of different cars, even in one subfolder.
pub const LITTLE_IN_COMMON: f64 = 0.5;

/// An estimate this far under [`MOSTLY_EQUAL`] is not worth measuring exactly.
const ESTIMATE_MARGIN: f64 = 0.10;

/// How many of a file's likeliest partners are measured exactly.
const MEASURED: usize = 3;

/// A file that could be an ECU binary.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Candidate {
    /// Relative to the chosen folder, with `/` between folders.
    pub name: String,
    /// In bytes.
    pub size: u64,
    /// When it was last changed, in Unix seconds, if the file system says.
    pub modified: Option<i64>,
}

impl Candidate {
    /// The folder the file is in; empty for the chosen folder itself.
    pub fn folder(&self) -> &str {
        self.name.rsplit_once('/').map_or("", |(folder, _)| folder)
    }

    /// The name without its folders.
    pub fn file(&self) -> &str {
        self.name.rsplit('/').next().unwrap_or(&self.name)
    }
}

/// How alike the bytes of two candidates of one length are: the share of equal
/// bytes at equal places, the measure of [`crate::compare::agreement`].
pub trait Content {
    /// A quick estimate, to find the pairs worth measuring.
    fn estimate(&mut self, a: usize, b: usize) -> f64;
    /// The share itself. `None` when it cannot be told, such as for a file
    /// that can no longer be read.
    fn share(&mut self, a: usize, b: usize) -> Option<f64>;
}

const SKETCH_BLOCKS: usize = 512;
const SKETCH_BLOCK: usize = 8;

/// Bytes from evenly spread places of an image, the same places for every
/// image of one length. Two sketches give an estimate of how alike their
/// images are without reading either again.
pub fn sketch(bytes: &[u8]) -> Vec<u8> {
    if bytes.len() <= SKETCH_BLOCKS * SKETCH_BLOCK {
        return bytes.to_vec();
    }
    let last = (bytes.len() - SKETCH_BLOCK) as u64;
    let mut out = Vec::with_capacity(SKETCH_BLOCKS * SKETCH_BLOCK);
    for block in 0..SKETCH_BLOCKS as u64 {
        let at = (block * last / (SKETCH_BLOCKS as u64 - 1)) as usize;
        out.extend_from_slice(&bytes[at..at + SKETCH_BLOCK]);
    }
    out
}

/// The share of equal bytes of two sketches of images of one length.
pub fn sketch_share(a: &[u8], b: &[u8]) -> f64 {
    if a.is_empty() || a.len() != b.len() {
        return 0.0;
    }
    a.iter().zip(b).filter(|(x, y)| x == y).count() as f64 / a.len() as f64
}

/// What a file's name says about its part in a project.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NameHint {
    Original,
    Modified,
}

const ORIGINAL_WORDS: [&str; 8] = ["ori", "orig", "original", "stock", "std", "standard", "oem", "virgin"];
const MODIFIED_WORDS: [&str; 17] = [
    "mod", "modified", "modded", "tuned", "tune", "tuning", "remap", "remapped", "stage", "dpf", "egr", "adblue", "dtc", "immo", "off",
    "delete", "vmax",
];
/// Short forms of "stage" that count only with a number: `st1`, `stg2`.
const STAGE_WORDS: [&str; 2] = ["st", "stg"];

/// The words of a name, in lower case.
fn words(text: &str) -> impl Iterator<Item = String> + '_ {
    text.split(|c: char| !c.is_alphanumeric()).filter(|word| !word.is_empty()).map(str::to_lowercase)
}

/// A hint word may carry a number: `mod2`, `stage1`.
fn word_hint(word: &str) -> Option<NameHint> {
    let plain = word.trim_end_matches(|c: char| c.is_ascii_digit());
    if plain.is_empty() {
        None
    } else if ORIGINAL_WORDS.contains(&plain) {
        Some(NameHint::Original)
    } else if MODIFIED_WORDS.contains(&plain) || (plain.len() < word.len() && STAGE_WORDS.contains(&plain)) {
        Some(NameHint::Modified)
    } else {
        None
    }
}

/// The name before its ending, and the ending in lower case.
fn split_ending(file: &str) -> (&str, String) {
    match file.rsplit_once('.') {
        Some((stem, ending)) if !stem.is_empty() => (stem, ending.to_lowercase()),
        _ => (file, String::new()),
    }
}

/// What the name of a file says: a word such as `ori`, `stock`, `mod` or
/// `stage1`, or the ending `.ori` or `.mod`. A name that says both is a
/// modified file made from an original.
pub fn name_hint(file: &str) -> Option<NameHint> {
    let (stem, ending) = split_ending(file);
    let hints: Vec<NameHint> = words(stem).filter_map(|word| word_hint(&word)).collect();
    if hints.contains(&NameHint::Modified) || ending == "mod" {
        Some(NameHint::Modified)
    } else if hints.contains(&NameHint::Original) || ending == "ori" {
        Some(NameHint::Original)
    } else {
        None
    }
}

/// The words of a file's name that say which file it is: without the ending,
/// the hint words and the number of a stage. Empty for a name such as
/// `ori.bin` that says nothing else.
pub fn base_name(file: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut after_stage = false;
    for word in words(split_ending(file).0) {
        let number = word.bytes().all(|b| b.is_ascii_digit());
        if word_hint(&word).is_none() && !(after_stage && number) {
            out.push(word.clone());
        }
        after_stage = word == "stage";
    }
    out
}

/// Why a file is where the proposal puts it.
#[derive(Clone, Debug, PartialEq)]
pub enum Why {
    /// Rule 1.
    SameFolder,
    /// Rule 2, with the base name the files share.
    SameName(String),
    /// Rule 3: the share of its bytes that equal those of the file `with`.
    SameContent { with: usize, share: f64 },
    /// Rule 1 would have put it beside the file `from`, but their bytes have
    /// little in common.
    Apart { from: usize },
    /// No rule found a partner for it.
    Alone,
    /// The user put it there.
    ByUser,
}

impl Why {
    pub fn text(&self, files: &[Candidate]) -> String {
        match self {
            Why::SameFolder => "same folder and length".into(),
            Why::SameName(base) => format!("same name “{base}” and length"),
            Why::SameContent { with, share } => {
                // Rounded down, so that a file with one changed byte does not read as identical.
                let percent = (share * 1000.0).floor() / 10.0;
                format!("{percent:.1}% of its bytes equal {}", files[*with].name)
            }
            Why::Apart { from } => format!("same folder and length as {}, but little in common with it", files[*from].file()),
            Why::Alone => "no other file fits it".into(),
            Why::ByUser => "placed by you".into(),
        }
    }
}

/// How the Original of a group was chosen.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Chosen {
    /// The group has one file.
    Only,
    /// Its name says so.
    Named,
    /// Every other file is named as modified.
    NotModified,
    /// The oldest of all the files.
    Oldest,
    /// The oldest of the files whose names allow it.
    OldestLikely,
    /// Names and dates leave more than one file: the user has to choose.
    Unclear,
    ByUser,
}

impl Chosen {
    pub fn text(self) -> &'static str {
        match self {
            Chosen::Only => "the only file",
            Chosen::Named => "its name says original",
            Chosen::NotModified => "the only file not named as modified",
            Chosen::Oldest => "the oldest file",
            Chosen::OldestLikely => "the oldest of the files whose names fit",
            Chosen::Unclear => "names and dates do not say which file is the Original",
            Chosen::ByUser => "chosen by you",
        }
    }
}

/// Rule 4: the Original among `members`, and how it was found.
pub fn choose_original(files: &[Candidate], members: &[usize]) -> (Option<usize>, Chosen) {
    if let [only] = members {
        return (Some(*only), Chosen::Only);
    }
    let hinted =
        |hint: Option<NameHint>| -> Vec<usize> { members.iter().copied().filter(|&i| name_hint(files[i].file()) == hint).collect() };
    let named = hinted(Some(NameHint::Original));
    let plain = hinted(None);
    let (pool, one, oldest) = if !named.is_empty() {
        (named, Chosen::Named, Chosen::OldestLikely)
    } else if !plain.is_empty() && plain.len() < members.len() {
        (plain, Chosen::NotModified, Chosen::OldestLikely)
    } else {
        (members.to_vec(), Chosen::Oldest, Chosen::Oldest)
    };
    if let [only] = pool.as_slice() {
        return (Some(*only), one);
    }
    // A file without a date could be older than any other.
    let Some(dates) = pool.iter().map(|&i| files[i].modified).collect::<Option<Vec<i64>>>() else { return (None, Chosen::Unclear) };
    let first = dates.iter().copied().min().unwrap_or_default();
    let mut at_first = pool.iter().zip(&dates).filter(|(_, date)| **date == first).map(|(&i, _)| i);
    match (at_first.next(), at_first.next()) {
        (Some(file), None) => (Some(file), oldest),
        _ => (None, Chosen::Unclear),
    }
}

/// One proposed project.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Group {
    /// The files, in name order.
    pub members: Vec<usize>,
    /// `None`: the user has to choose it.
    pub original: Option<usize>,
    pub chosen: Chosen,
}

impl Group {
    fn of(files: &[Candidate], mut members: Vec<usize>) -> Self {
        members.sort_by(|&a, &b| files[a].name.cmp(&files[b].name));
        let (original, chosen) = choose_original(files, &members);
        Self { members, original, chosen }
    }

    /// The files that become versions.
    pub fn versions(&self) -> impl Iterator<Item = usize> + '_ {
        self.members.iter().copied().filter(|&file| Some(file) != self.original)
    }
}

/// How the candidates become projects. Every candidate is in exactly one
/// group or left out.
#[derive(Clone, Debug, PartialEq)]
pub struct Proposal {
    pub groups: Vec<Group>,
    /// For every candidate, why it is where it is.
    pub why: Vec<Why>,
    /// Candidates the user took out of the import.
    pub left_out: Vec<usize>,
}

/// Each file is its own root until a rule joins it to another.
fn root_of(joined: &mut [usize], mut file: usize) -> usize {
    while joined[file] != file {
        joined[file] = joined[joined[file]];
        file = joined[file];
    }
    file
}

/// What rules 1 and 2 have put together so far.
struct Sorted {
    groups: Vec<Vec<usize>>,
    /// For each file, the group it is in.
    placed: Vec<Option<usize>>,
    why: Vec<Why>,
}

impl Sorted {
    fn place(&mut self, members: Vec<usize>, reason: Why) {
        for &file in &members {
            self.placed[file] = Some(self.groups.len());
            self.why[file] = reason.clone();
        }
        self.groups.push(members);
    }
}

/// Sort `files` into projects. `subfolders` turns rule 1 on: without it, the
/// files of a subfolder are sorted by name and content like those of the
/// chosen folder itself.
pub fn propose(files: &[Candidate], subfolders: bool, content: &mut dyn Content) -> Proposal {
    let mut sorted = Sorted { groups: Vec::new(), placed: vec![None; files.len()], why: vec![Why::Alone; files.len()] };

    if subfolders {
        let mut together: BTreeMap<(&str, u64), Vec<usize>> = BTreeMap::new();
        for (i, file) in files.iter().enumerate().filter(|(_, file)| !file.folder().is_empty()) {
            together.entry((file.folder(), file.size)).or_default().push(i);
        }
        for members in together.into_values().filter(|members| members.len() > 1) {
            // Dumps of different cars can share a folder and a length. A file
            // that has little in common with the group's Original is left to
            // the later rules, and says why if they find nothing for it.
            let mut stay = members;
            if let (Some(original), _) = choose_original(files, &stay) {
                let alike = |file: &usize| *file == original || content.estimate(*file, original) >= LITTLE_IN_COMMON;
                let (like, apart): (Vec<usize>, Vec<usize>) = stay.into_iter().partition(alike);
                for file in apart {
                    sorted.why[file] = Why::Apart { from: original };
                }
                stay = like;
            }
            if stay.len() > 1 {
                sorted.place(stay, Why::SameFolder);
            }
        }
    }

    let mut named: BTreeMap<(&str, u64), Vec<(usize, Vec<String>)>> = BTreeMap::new();
    for (i, file) in files.iter().enumerate().filter(|(i, _)| sorted.placed[*i].is_none()) {
        let base = base_name(file.file());
        if !base.is_empty() {
            named.entry((file.folder(), file.size)).or_default().push((i, base));
        }
    }
    for bucket in named.into_values() {
        let bases: BTreeSet<&[String]> = bucket.iter().map(|(_, base)| base.as_slice()).collect();
        let mut by_root: BTreeMap<&[String], Vec<usize>> = BTreeMap::new();
        for (i, base) in &bucket {
            // `golf` is the base of `golf v2` and of `golf final` as well.
            let root = (1..base.len()).map(|n| &base[..n]).find(|start| bases.contains(start)).unwrap_or(base);
            by_root.entry(root).or_default().push(*i);
        }
        for (root, members) in by_root.into_iter().filter(|(_, members)| members.len() > 1) {
            sorted.place(members, Why::SameName(root.join(" ")));
        }
    }

    // Rule 3. Each file still alone points at the file most like it. Files
    // that point at each other, or at a file of a group, end up together. A
    // file points at one other only, so two groups are never joined this way.
    let mut by_size: BTreeMap<u64, Vec<usize>> = BTreeMap::new();
    for (i, file) in files.iter().enumerate() {
        by_size.entry(file.size).or_default().push(i);
    }
    let Sorted { mut groups, placed, mut why } = sorted;
    let mut joined: Vec<usize> = (0..files.len()).collect();
    for members in &groups {
        for &file in members {
            joined[file] = members[0];
        }
    }
    let alone: Vec<usize> = (0..files.len()).filter(|&file| placed[file].is_none()).collect();
    for &file in &alone {
        let mut likely: Vec<(f64, usize)> = by_size[&files[file].size]
            .iter()
            .filter(|&&other| other != file)
            .map(|&other| (content.estimate(file, other), other))
            .filter(|(estimate, _)| *estimate >= MOSTLY_EQUAL - ESTIMATE_MARGIN)
            .collect();
        likely.sort_by(|a, b| b.0.total_cmp(&a.0).then(a.1.cmp(&b.1)));
        let mut best: Option<(usize, f64)> = None;
        for &(_, other) in likely.iter().take(MEASURED) {
            if let Some(share) = content.share(file, other)
                && share >= MOSTLY_EQUAL
                && best.is_none_or(|(_, most)| share > most)
            {
                best = Some((other, share));
            }
        }
        if let Some((with, share)) = best {
            why[file] = Why::SameContent { with, share };
            // The other file may have looked at likelier partners only.
            if matches!(why[with], Why::Alone | Why::Apart { .. }) {
                why[with] = Why::SameContent { with: file, share };
            }
            let (from, to) = (root_of(&mut joined, file), root_of(&mut joined, with));
            joined[from] = to;
        }
    }
    let mut clusters: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
    for file in alone {
        clusters.entry(root_of(&mut joined, file)).or_default().push(file);
    }
    for (root, members) in clusters {
        match placed[root] {
            Some(group) => groups[group].extend(members),
            None => groups.push(members),
        }
    }

    let mut groups: Vec<Group> = groups.into_iter().map(|members| Group::of(files, members)).collect();
    groups.sort_by(|a, b| files[a.members[0]].name.cmp(&files[b.members[0]].name));
    Proposal { groups, why, left_out: Vec::new() }
}

impl Proposal {
    /// The group a file is in, if it is not left out.
    pub fn group_of(&self, file: usize) -> Option<usize> {
        self.groups.iter().position(|group| group.members.contains(&file))
    }

    /// Take a file out of wherever it is. A group that loses its Original
    /// gets another by rule 4; a group that loses its last file goes.
    /// Returns where the group was.
    fn take(&mut self, files: &[Candidate], file: usize) -> Option<usize> {
        self.left_out.retain(|&other| other != file);
        let at = self.group_of(file)?;
        let group = &mut self.groups[at];
        group.members.retain(|&other| other != file);
        if group.members.is_empty() {
            self.groups.remove(at);
        } else if group.original == Some(file) {
            (group.original, group.chosen) = choose_original(files, &group.members);
        }
        Some(at)
    }

    pub fn make_original(&mut self, file: usize) {
        if let Some(at) = self.group_of(file) {
            self.groups[at].original = Some(file);
            self.groups[at].chosen = Chosen::ByUser;
        }
    }

    /// Move a file into the project that holds `beside`.
    pub fn move_beside(&mut self, files: &[Candidate], file: usize, beside: usize) -> Result<(), String> {
        let (from, to) = (&files[file], &files[beside]);
        if from.size != to.size {
            return Err(format!(
                "A version must be as long as its Original: {} has {} bytes and {} has {}.",
                from.name, from.size, to.name, to.size
            ));
        }
        let Some(target) = self.group_of(beside) else { return Err(format!("{} is left out of the import.", to.name)) };
        if self.groups[target].members.contains(&file) {
            return Ok(());
        }
        self.take(files, file);
        let Some(target) = self.group_of(beside) else { return Ok(()) };
        let group = &mut self.groups[target];
        group.members.push(file);
        group.members.sort_by(|&a, &b| files[a].name.cmp(&files[b].name));
        self.why[file] = Why::ByUser;
        Ok(())
    }

    /// Make a file a project of its own, listed after the one it leaves.
    pub fn own_project(&mut self, files: &[Candidate], file: usize) {
        if self.group_of(file).is_some_and(|at| self.groups[at].members.len() == 1) {
            return;
        }
        // The group it leaves had other files, so it is still where it was.
        let at = self.take(files, file).map_or(self.groups.len(), |left| left + 1);
        self.groups.insert(at.min(self.groups.len()), Group { members: vec![file], original: Some(file), chosen: Chosen::Only });
        self.why[file] = Why::ByUser;
    }

    /// Take a file out of the import. [`Self::own_project`] brings it back.
    pub fn leave_out(&mut self, files: &[Candidate], file: usize) {
        self.take(files, file);
        self.left_out.push(file);
        self.why[file] = Why::ByUser;
    }
}

#[cfg(test)]
mod tests;
