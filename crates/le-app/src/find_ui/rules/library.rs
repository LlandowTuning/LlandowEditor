//! The saved searches on disk: one JSON file in the settings folder that maps
//! each name to its search, with its folder and note. Either may be empty, or
//! missing in a file of LlandowEditor 0.0.11; the next save writes them all. A
//! file in any other shape is refused and left alone.
//!
//! An exported library is a separate, marked file. Importing treats it as
//! untrusted: its size and every text in it are bounded, and nothing is saved
//! before the names that are already taken have been reviewed.
use super::Rule;
use le_core::{limits::MAX_SMALL_FILE_BYTES, project::fsio};
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, path::Path};

pub(super) type Rules = BTreeMap<String, Rule>;

/// What marks an exported file, and the only version this build writes or reads.
const FORMAT: &str = "llandoweditor-saved-searches";
const VERSION: u32 = 1;
const MAX_SEARCHES: usize = 5_000;
const MAX_NAME_BYTES: usize = 256;
const MAX_FOLDER_BYTES: usize = 1_024;
/// The tree is drawn by recursion, so its depth is bounded.
const MAX_DEPTH: usize = 8;
const MAX_NOTE_BYTES: usize = 4_096;
const MAX_QUERY_BYTES: usize = 64 * 1024;

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Exported {
    format: String,
    version: u32,
    searches: Rules,
}

/// Read before the rest, so a newer file is named as such.
#[derive(Deserialize)]
struct Header {
    format: String,
    version: u32,
}

pub(super) fn read(path: &Path) -> Result<Rules, String> {
    match fsio::read_bounded(path, MAX_SMALL_FILE_BYTES) {
        Ok(bytes) => serde_json::from_slice(&bytes).map_err(|e| {
            format!("Cannot read the saved searches. The file is damaged. Move it away to start a new library: {} ({e})", path.display())
        }),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Rules::default()),
        Err(e) => Err(e.to_string()),
    }
}

fn write(path: &Path, rules: &Rules) -> Result<(), String> {
    if rules.len() > MAX_SEARCHES {
        return Err(format!("The library holds at most {MAX_SEARCHES} saved searches."));
    }
    let bytes = serde_json::to_vec_pretty(rules).map_err(|e| e.to_string())?;
    if bytes.len() as u64 > MAX_SMALL_FILE_BYTES {
        return Err("The saved searches exceed the settings file size limit.".into());
    }
    std::fs::create_dir_all(path.parent().ok_or("Missing settings folder.")?).map_err(|e| e.to_string())?;
    fsio::atomic_write(path, &bytes).map_err(|e| e.to_string())
}

fn clean_name(name: &str) -> Result<&str, String> {
    let name = name.trim();
    if name.is_empty() || name.len() > MAX_NAME_BYTES {
        return Err("Enter a search name up to 256 bytes long.".into());
    }
    if name.chars().any(char::is_control) {
        return Err("A search name cannot contain control characters.".into());
    }
    Ok(name)
}

/// A folder path as it is kept: parts between slashes, trimmed, none empty.
pub(super) fn clean_folder(folder: &str) -> Result<String, String> {
    let parts: Vec<_> = folder.split('/').map(str::trim).filter(|p| !p.is_empty()).collect();
    let path = parts.join("/");
    if parts.len() > MAX_DEPTH || path.len() > MAX_FOLDER_BYTES {
        return Err(format!("A folder path has at most {MAX_DEPTH} levels and {MAX_FOLDER_BYTES} bytes."));
    }
    if path.chars().any(char::is_control) {
        return Err("A folder name cannot contain control characters.".into());
    }
    Ok(path)
}

pub(super) fn clean_note(note: &str) -> Result<String, String> {
    let note = note.trim();
    if note.len() > MAX_NOTE_BYTES {
        return Err(format!("A note is at most {MAX_NOTE_BYTES} bytes long."));
    }
    Ok(note.to_owned())
}

/// Add a search under a new name.
pub(super) fn save(path: &Path, name: &str, mut rule: Rule) -> Result<Rules, String> {
    let name = clean_name(name)?;
    rule.folder = clean_folder(&rule.folder)?;
    rule.note = clean_note(&rule.note)?;
    let mut rules = read(path)?;
    if rules.contains_key(name) {
        return Err("That name is already used. Choose a new search name.".into());
    }
    rules.insert(name.to_owned(), rule);
    write(path, &rules)?;
    Ok(rules)
}

/// Move a saved search to another folder and change its note.
pub(super) fn describe(path: &Path, name: &str, folder: &str, note: &str) -> Result<Rules, String> {
    let (folder, note) = (clean_folder(folder)?, clean_note(note)?);
    let mut rules = read(path)?;
    let rule = rules.get_mut(name.trim()).ok_or("That search is no longer in the library.")?;
    (rule.folder, rule.note) = (folder, note);
    write(path, &rules)?;
    Ok(rules)
}

fn in_folder(rule: &Rule, folder: &str) -> bool {
    rule.folder.strip_prefix(folder).is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
}

/// The file for the whole library, or for one folder and the folders in it.
pub(super) fn export(rules: &Rules, folder: Option<&str>) -> Result<Vec<u8>, String> {
    let searches: Rules =
        rules.iter().filter(|(_, r)| folder.is_none_or(|f| in_folder(r, f))).map(|(n, r)| (n.clone(), r.clone())).collect();
    if searches.is_empty() {
        return Err("There are no saved searches to export.".into());
    }
    serde_json::to_vec_pretty(&Exported { format: FORMAT.into(), version: VERSION, searches }).map_err(|e| e.to_string())
}

/// Every folder, with the folders above it, in order.
pub(super) fn folders(rules: &Rules) -> std::collections::BTreeSet<String> {
    let mut all = std::collections::BTreeSet::new();
    for rule in rules.values().filter(|r| !r.folder.is_empty()) {
        for (at, _) in rule.folder.match_indices('/').take(MAX_DEPTH) {
            all.insert(rule.folder[..at].to_owned());
        }
        all.insert(rule.folder.clone());
    }
    all
}

/// One folder of the list.
#[derive(Default)]
pub(super) struct Tree<'a> {
    pub folders: BTreeMap<&'a str, Tree<'a>>,
    pub searches: Vec<(&'a str, &'a Rule)>,
}

/// The searches that hold every word of `filter`, by folder.
pub(super) fn tree<'a>(rules: &'a Rules, filter: &str) -> Tree<'a> {
    let filter = filter.to_lowercase();
    let mut root = Tree::default();
    for (name, rule) in rules {
        if !filter.trim().is_empty() {
            let text = [name, &rule.folder, &rule.note, &rule.query.text, &rule.replacement].map(|s| s.to_lowercase());
            if !filter.split_whitespace().all(|word| text.iter().any(|t| t.contains(word))) {
                continue;
            }
        }
        let mut at = &mut root;
        for part in rule.folder.splitn(MAX_DEPTH, '/').filter(|p| !p.is_empty()) {
            at = at.folders.entry(part).or_default();
        }
        at.searches.push((name, rule));
    }
    root
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Clash {
    /// The name is free.
    New,
    /// The library holds this very search under this name.
    Same,
    /// The name belongs to a different search.
    Taken,
}

pub(super) struct Item {
    pub name: String,
    pub rule: Rule,
    pub clash: Clash,
    /// For a taken name: keep both, the imported one under a new name.
    pub keep_both: bool,
}

/// An imported file, checked and compared with the library, before it is saved.
pub(super) struct Review {
    pub items: Vec<Item>,
}

fn check(name: &str, rule: &mut Rule) -> Result<(), String> {
    if clean_name(name)? != name {
        return Err("The name has spaces around it.".into());
    }
    rule.folder = clean_folder(&rule.folder)?;
    rule.note = clean_note(&rule.note)?;
    let range = rule.range.iter().flat_map(|(a, b)| [a, b]).all(|s| s.len() <= 64);
    if rule.query.text.len() > MAX_QUERY_BYTES || rule.replacement.len() > MAX_QUERY_BYTES || rule.unit.len() > MAX_NAME_BYTES || !range {
        return Err("A text in it is too long.".into());
    }
    if rule.query.run_min > 4096 {
        return Err("Its shortest run is out of range.".into());
    }
    Ok(())
}

impl Review {
    pub fn open(path: &Path, library: &Rules) -> Result<Self, String> {
        let bytes = fsio::read_bounded(path, MAX_SMALL_FILE_BYTES).map_err(|e| format!("Cannot read that file. {e}"))?;
        Self::of(&bytes, library)
    }

    pub fn of(bytes: &[u8], library: &Rules) -> Result<Self, String> {
        let header: Header = serde_json::from_slice(bytes).map_err(|_| "That file is not an exported search library.")?;
        if header.format != FORMAT {
            return Err("That file is not an exported search library.".into());
        }
        if header.version != VERSION {
            return Err("That file needs a different version of LlandowEditor.".into());
        }
        let file: Exported = serde_json::from_slice(bytes).map_err(|e| format!("The search library cannot be read. {e}"))?;
        if file.searches.is_empty() {
            return Err("That file holds no saved searches.".into());
        }
        if file.searches.len() > MAX_SEARCHES {
            return Err(format!("That file holds more than {MAX_SEARCHES} saved searches."));
        }
        let mut items = Vec::with_capacity(file.searches.len());
        for (name, mut rule) in file.searches {
            check(&name, &mut rule).map_err(|e| format!("\"{}\" cannot be imported. {e}", name.chars().take(60).collect::<String>()))?;
            let clash = match library.get(&name) {
                None => Clash::New,
                Some(mine) if *mine == rule => Clash::Same,
                Some(_) => Clash::Taken,
            };
            items.push(Item { name, rule, clash, keep_both: false });
        }
        Ok(Self { items })
    }

    pub fn count(&self, clash: Clash) -> usize {
        self.items.iter().filter(|i| i.clash == clash).count()
    }

    /// Add the reviewed searches in one write. The library is read again: a
    /// name another window took since the review also gets a new name.
    pub fn apply(&self, path: &Path) -> Result<(Rules, String), String> {
        let mut rules = read(path)?;
        let (mut added, mut renamed, mut skipped) = (0, 0, 0);
        for item in &self.items {
            let name = match rules.get(&item.name) {
                None => item.name.clone(),
                Some(mine) if *mine == item.rule => {
                    skipped += 1;
                    continue;
                }
                Some(_) if item.clash == Clash::Taken && !item.keep_both => {
                    skipped += 1;
                    continue;
                }
                Some(_) => {
                    renamed += 1;
                    self.free_name(&item.name, &rules)
                }
            };
            added += 1;
            rules.insert(name, item.rule.clone());
        }
        if added > 0 {
            write(path, &rules)?;
        }
        Ok((rules, format!("{added} imported, {renamed} of them under a new name. {skipped} skipped.")))
    }

    /// A numbered name that neither the library nor the rest of the file uses.
    fn free_name(&self, name: &str, rules: &Rules) -> String {
        (2..)
            .map(|n| {
                let tail = format!(" ({n})");
                let mut end = name.len().min(MAX_NAME_BYTES - tail.len());
                while !name.is_char_boundary(end) {
                    end -= 1;
                }
                format!("{}{tail}", name[..end].trim_end())
            })
            .find(|n| !rules.contains_key(n) && self.items.binary_search_by(|i| i.name.as_str().cmp(n)).is_err())
            .expect("the library is finite")
    }
}
