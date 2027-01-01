//! The map list as a tree, and the changes it makes to packs.
//!
//! Packs hold folders (`/`-separated paths) and maps; a map's `folder` names
//! where it sits ("" is the pack's top). Everything here is plain data: the
//! list panel in `maps_ui` draws the rows and saves what these functions return,
//! through the undo history.

use std::collections::{BTreeSet, HashMap, HashSet};

use le_core::maps::{self, MapDef, Origin, Pack};

/// What the list marks a map with: its window is open, its
/// cells or axes differ from the original, it has a comment; it is a potential
/// map, found by a detector and not yet checked; and the flag the user gave it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Marks {
    pub favourite: bool,
    pub advanced: bool,
    pub open: bool,
    pub changed: bool,
    pub commented: bool,
    pub potential: bool,
    pub flag: Option<le_core::project::map_flags::Flag>,
}

impl Marks {
    pub fn any(self) -> bool {
        self.favourite || self.advanced || self.open || self.changed || self.commented || self.potential || self.flag.is_some()
    }

    /// "potential, open, changed, comment", for the tooltip and screen readers.
    pub fn describe(self) -> String {
        [
            (self.flag == Some(le_core::project::map_flags::Flag::ToCheck), "flagged to check"),
            (self.flag == Some(le_core::project::map_flags::Flag::Done), "flagged done"),
            (self.favourite, "favourite"),
            (self.advanced, "advanced"),
            (self.potential, "potential (not yet checked)"),
            (self.open, "open"),
            (self.changed, "changed"),
            (self.commented, "comment"),
        ]
        .iter()
        .filter(|(on, _)| *on)
        .map(|(_, t)| *t)
        .collect::<Vec<_>>()
        .join(", ")
    }
}

/// A copy of the map with the same layout right after it (MAP-2), in the same
/// pack and folder, placed after it in the list. `None` if there is no such map.
pub fn copy_to_next(pack: &Pack, map_id: &str) -> Option<(Pack, String)> {
    if pack.is_source() {
        return None;
    }
    let i = pack.maps.iter().position(|m| m.map_id == map_id)?;
    let next = pack.maps[i].next_copy();
    let id = next.map_id.clone();
    let mut after = pack.clone();
    after.maps.insert(i + 1, next);
    Some((after, id))
}

/// A map's place in the current pack list. A map ID alone is only unique
/// within its own pack, and duplicating a pack preserves those IDs.
pub type MapIndex = (usize, usize);

/// One line of the list.
#[derive(Clone, Debug, PartialEq)]
pub enum Row {
    /// Roots in the editor's tree. The flat pack browser omits these.
    Section {
        key: String,
        title: String,
        count: usize,
    },
    Diagnostics {
        depth: usize,
    },
    /// A pack: its index, switched on, and how many of its maps are shown.
    Pack {
        pi: usize,
        enabled: bool,
        count: usize,
    },
    /// A folder in a pack, `depth` levels in (1 = the pack's top).
    Folder {
        pi: usize,
        path: String,
        depth: usize,
        count: usize,
    },
    /// A map in a pack.
    Map {
        pi: usize,
        mi: usize,
        enabled: bool,
        depth: usize,
    },
    /// The list grouped by item type: one group of a pack.
    Group {
        pi: usize,
        kind: ItemKind,
        count: usize,
    },
}

/// What a map is, as TunerPro groups an XDF: single values, on/off bits, and
/// everything with more than one cell.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum ItemKind {
    Constant,
    Flag,
    Table,
}

impl ItemKind {
    pub const ALL: [ItemKind; 3] = [ItemKind::Constant, ItemKind::Flag, ItemKind::Table];

    pub fn of(m: &MapDef) -> ItemKind {
        if m.cells() > 1 {
            ItemKind::Table
        } else if m.bits.is_some_and(|b| b.width == 1) {
            ItemKind::Flag
        } else {
            ItemKind::Constant
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            ItemKind::Constant => "Constants",
            ItemKind::Flag => "Flags",
            ItemKind::Table => "Tables",
        }
    }

    /// The key it is folded under, beside the real folders' keys.
    pub fn fold_key(self, pack_id: &str) -> String {
        format!("{pack_id}/#{}", self.label())
    }
}

/// How the map list is arranged.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
pub enum ViewBy {
    /// The packs' own folders.
    #[default]
    Folders,
    /// Constants, Flags, Tables in each pack (TunerPro's "XDF item type").
    ItemType,
}

/// The rows grouped by item type, each group sorted by address.
pub fn rows_by_type(packs: &[(&Pack, bool)], keep: &dyn Fn(MapIndex) -> bool, folded: &HashSet<String>) -> Vec<Row> {
    let mut out = Vec::new();
    for (pi, (pack, enabled)) in packs.iter().enumerate() {
        let shown: Vec<usize> = (0..pack.maps.len()).filter(|&mi| keep((pi, mi))).collect();
        out.push(Row::Pack { pi, enabled: *enabled, count: shown.len() });
        if folded.contains(&pack.pack_id) {
            continue;
        }
        for kind in ItemKind::ALL {
            let mut of_kind: Vec<usize> = shown.iter().copied().filter(|&mi| ItemKind::of(&pack.maps[mi]) == kind).collect();
            if of_kind.is_empty() {
                continue;
            }
            out.push(Row::Group { pi, kind, count: of_kind.len() });
            if folded.contains(&kind.fold_key(&pack.pack_id)) {
                continue;
            }
            of_kind.sort_by_key(|&mi| (pack.maps[mi].address, mi));
            out.extend(of_kind.into_iter().map(|mi| Row::Map { pi, mi, enabled: *enabled, depth: 2 }));
        }
    }
    out
}

/// The key a folded folder is remembered by; a folded pack is its bare ID.
pub fn folder_key(pack_id: &str, path: &str) -> String {
    format!("{pack_id}/{path}")
}

pub fn parent(path: &str) -> &str {
    path.rsplit_once('/').map_or("", |(p, _)| p)
}

pub fn leaf(path: &str) -> &str {
    path.rsplit_once('/').map_or(path, |(_, l)| l)
}

fn join(parent: &str, leaf: &str) -> String {
    if parent.is_empty() { leaf.to_string() } else { format!("{parent}/{leaf}") }
}

fn inside(path: &str, folder: &str) -> bool {
    path == folder || path.starts_with(&format!("{folder}/"))
}

/// Every folder of a pack: those it names and those its maps sit in, with
/// their parents.
pub fn all_folders(pack: &Pack) -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    for f in pack.folders.iter().map(String::as_str).chain(pack.maps.iter().map(|m| m.folder.as_str())) {
        let mut p = f.trim_matches('/');
        while !p.is_empty() {
            out.insert(p.to_string());
            p = parent(p);
        }
    }
    out
}

/// The rows to show. `keep` is the filter; while it hides maps, folders with
/// nothing to show are left out.
///
/// A pack may hold very many folders, so the folders' children, the maps of
/// each folder and the count under each folder are worked out once, not
/// searched for again at every level.
pub fn rows(packs: &[(&Pack, bool)], keep: &dyn Fn(MapIndex) -> bool, filtering: bool, folded: &HashSet<String>) -> Vec<Row> {
    let mut out = Vec::new();
    for (pi, (pack, enabled)) in packs.iter().enumerate() {
        let shown: Vec<usize> = (0..pack.maps.len()).filter(|&mi| keep((pi, mi))).collect();
        out.push(Row::Pack { pi, enabled: *enabled, count: shown.len() });
        if folded.contains(&pack.pack_id) {
            continue;
        }
        let folders = all_folders(pack);
        // Each folder's subfolders (the set is sorted, so they stay sorted), each
        // folder's shown maps in list order, and the shown maps at or under each folder.
        let mut children: HashMap<&str, Vec<&String>> = HashMap::new();
        for f in &folders {
            children.entry(parent(f)).or_default().push(f);
        }
        let mut maps_in: HashMap<&str, Vec<usize>> = HashMap::new();
        let mut under: HashMap<&str, usize> = HashMap::new();
        for &mi in &shown {
            let at = pack.maps[mi].folder.trim_matches('/');
            maps_in.entry(at).or_default().push(mi);
            let mut p = at;
            while !p.is_empty() {
                *under.entry(p).or_default() += 1;
                p = parent(p);
            }
        }
        let tree = Tree { pi, pack, enabled: *enabled, children: &children, maps_in: &maps_in, under: &under, filtering, folded };
        tree.emit(&mut out, "", 0);
    }
    out
}

/// What `rows` needs to lay out one pack's folders.
struct Tree<'a> {
    pi: usize,
    pack: &'a Pack,
    enabled: bool,
    children: &'a HashMap<&'a str, Vec<&'a String>>,
    maps_in: &'a HashMap<&'a str, Vec<usize>>,
    under: &'a HashMap<&'a str, usize>,
    filtering: bool,
    folded: &'a HashSet<String>,
}

impl Tree<'_> {
    /// Depth-first: a folder's subfolders, then its maps.
    fn emit(&self, out: &mut Vec<Row>, here: &str, depth: usize) {
        for f in self.children.get(here).into_iter().flatten() {
            let count = self.under.get(f.as_str()).copied().unwrap_or(0);
            if self.filtering && count == 0 {
                continue;
            }
            out.push(Row::Folder { pi: self.pi, path: (*f).clone(), depth: depth + 1, count });
            if !self.folded.contains(&folder_key(&self.pack.pack_id, f)) {
                self.emit(out, f, depth + 1);
            }
        }
        for &mi in self.maps_in.get(here).into_iter().flatten() {
            out.push(Row::Map { pi: self.pi, mi, enabled: self.enabled, depth: depth + 1 });
        }
    }
}

/// The rows by the first algorithm: every folder counts its maps by scanning them
/// all, and every level scans every folder. Kept as the oracle for `rows`.
#[cfg(test)]
fn rows_by_scanning(packs: &[(&Pack, bool)], keep: &dyn Fn(MapIndex) -> bool, filtering: bool, folded: &HashSet<String>) -> Vec<Row> {
    let mut out = Vec::new();
    for (pi, (pack, enabled)) in packs.iter().enumerate() {
        let shown: Vec<usize> = (0..pack.maps.len()).filter(|&mi| keep((pi, mi))).collect();
        out.push(Row::Pack { pi, enabled: *enabled, count: shown.len() });
        if folded.contains(&pack.pack_id) {
            continue;
        }
        let folders = all_folders(pack);
        let count_in = |folder: &str| shown.iter().filter(|&&mi| inside(pack.maps[mi].folder.trim_matches('/'), folder)).count();
        // Depth-first: a folder's subfolders, then its maps.
        #[allow(clippy::too_many_arguments)]
        fn emit(
            out: &mut Vec<Row>,
            pi: usize,
            pack: &Pack,
            enabled: bool,
            here: &str,
            depth: usize,
            folders: &BTreeSet<String>,
            shown: &[usize],
            count_in: &dyn Fn(&str) -> usize,
            filtering: bool,
            folded: &HashSet<String>,
        ) {
            for f in folders.iter().filter(|f| parent(f) == here) {
                let count = count_in(f);
                if filtering && count == 0 {
                    continue;
                }
                out.push(Row::Folder { pi, path: f.clone(), depth: depth + 1, count });
                if !folded.contains(&folder_key(&pack.pack_id, f)) {
                    emit(out, pi, pack, enabled, f, depth + 1, folders, shown, count_in, filtering, folded);
                }
            }
            for &mi in shown.iter().filter(|&&mi| pack.maps[mi].folder.trim_matches('/') == here) {
                out.push(Row::Map { pi, mi, enabled, depth: depth + 1 });
            }
        }
        emit(&mut out, pi, pack, *enabled, "", 0, &folders, &shown, &count_in, filtering, folded);
    }
    out
}

/// A folder name not yet used under `parent`: "New folder", "New folder 2", …
pub fn add_folder(pack: &Pack, under: &str) -> (Pack, String) {
    let existing = all_folders(pack);
    let mut n = 1;
    let path = loop {
        let name = if n == 1 { "New folder".to_string() } else { format!("New folder {n}") };
        let path = join(under, &name);
        if !existing.contains(&path) {
            break path;
        }
        n += 1;
    };
    let mut p = pack.clone();
    p.folders.push(path.clone());
    (p, path)
}

/// Rename the last part of a folder's path; its subfolders and maps follow.
/// `None` when the name is empty, has a `/`, or is taken.
pub fn rename_folder(pack: &Pack, path: &str, name: &str) -> Option<Pack> {
    let name = name.trim();
    if name.is_empty() || name.contains('/') {
        return None;
    }
    let new = join(parent(path), name);
    if new == path {
        return Some(pack.clone());
    }
    if all_folders(pack).contains(&new) {
        return None;
    }
    let moved = |f: &str| if inside(f, path) { format!("{new}{}", &f[path.len()..]) } else { f.to_string() };
    let mut p = pack.clone();
    p.folders = p.folders.iter().map(|f| moved(f.trim_matches('/'))).collect();
    for m in &mut p.maps {
        m.folder = moved(m.folder.trim_matches('/'));
    }
    Some(p)
}

/// Remove a folder and its subfolders. Their maps move up to its parent.
pub fn delete_folder(pack: &Pack, path: &str) -> Pack {
    let up = parent(path).to_string();
    let mut p = pack.clone();
    p.folders.retain(|f| !inside(f.trim_matches('/'), path));
    for m in &mut p.maps {
        if inside(m.folder.trim_matches('/'), path) {
            m.folder = up.clone();
        }
    }
    p
}

/// Move a map to `folder` in `to` (the same pack, or another). Returns the
/// changed packs: one, or the old and the new. A map whose ID the other pack
/// already has gets a new one.
pub fn move_map(from: &Pack, map_id: &str, to: &Pack, folder: &str) -> Vec<Pack> {
    if from.is_source() || to.is_source() {
        return Vec::new();
    }
    let Some(map) = from.map(map_id).cloned() else { return Vec::new() };
    if from.pack_id == to.pack_id {
        let mut p = from.clone();
        if let Some(m) = p.maps.iter_mut().find(|m| m.map_id == map_id) {
            m.folder = folder.to_string();
        }
        return vec![p];
    }
    let mut old = from.clone();
    old.maps.retain(|m| m.map_id != map_id);
    let mut new = to.clone();
    let mut m = map;
    m.folder = folder.to_string();
    m.potential = false;
    if new.map(&m.map_id).is_some() {
        m.map_id = maps::new_id();
    }
    // The value table and the symbols the map names go with it (the old pack keeps its own).
    new.adopt_references(from, std::slice::from_mut(&mut m));
    new.maps.push(m);
    vec![old, new]
}

/// A copy of a map put in `folder` of `to`, with a new ID. In its own pack the
/// copy is named "… copy". Returns the changed pack and the copy's ID.
pub fn copy_map(from: &Pack, map_id: &str, to: &Pack, folder: &str) -> Option<(Pack, String)> {
    if to.is_source() {
        return None;
    }
    let mut m = from.map(map_id)?.clone();
    m.map_id = maps::new_id();
    m.folder = folder.to_string();
    if from.pack_id == to.pack_id {
        m.name = format!("{} copy", m.name);
    } else {
        m.potential = false;
    }
    let id = m.map_id.clone();
    let mut p = to.clone();
    // Into another pack, the value table it names is copied along (or an equal one there is used).
    if from.pack_id != to.pack_id {
        p.adopt_references(from, std::slice::from_mut(&mut m));
    }
    p.maps.push(m);
    Some((p, id))
}

/// A copy of a map beside it, named "… copy", with a new ID.
pub fn duplicate_map(pack: &Pack, map_id: &str) -> Option<(Pack, String)> {
    if pack.is_source() {
        return None;
    }
    let i = pack.maps.iter().position(|m| m.map_id == map_id)?;
    let mut m = pack.maps[i].clone();
    m.map_id = maps::new_id();
    m.name = format!("{} copy", m.name);
    let id = m.map_id.clone();
    let mut p = pack.clone();
    p.maps.insert(i + 1, m);
    Some((p, id))
}

/// A copy of a whole pack, as the user's own, with a new ID.
pub fn duplicate_pack(pack: &Pack) -> Pack {
    let mut p = pack.clone();
    p.pack_id = maps::new_id();
    p.name = format!("{} copy", pack.name);
    p.origin = Origin::User;
    p.owner = None;
    p.dismissed.clear();
    // Windows and keyboard focus also track map IDs. A personal copy must
    // remain independent when both packs are open.
    for map in &mut p.maps {
        map.map_id = maps::new_id();
    }
    p
}

/// How an incoming map meets the maps already in the target pack.
#[derive(Clone, Debug, PartialEq)]
pub enum Clash {
    /// Nothing in the way.
    None,
    /// The target has a map at the same address, size and data type (its name).
    Same(String),
    /// The target has a map of the same name somewhere else.
    Name,
    /// It shares bytes with a target map (its name).
    Overlap(String),
    /// The external ID or proposed replacement is ambiguous.
    Review(String),
}

/// What to do with one incoming map.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Choice {
    /// Add it as it is.
    Add,
    /// Add it as "name (source pack)".
    Rename,
    /// Leave it out; the target's map stays.
    Skip,
    /// Put it in place of the target's matching map.
    Replace,
}

/// One line of the merge preview.
#[derive(Clone, Debug)]
pub struct Incoming {
    pub map: MapDef,
    pub clash: Clash,
    pub choice: Choice,
    target_id: Option<String>,
}

/// The choices a clash allows, the first being the default.
pub fn choices(clash: &Clash) -> &'static [Choice] {
    match clash {
        Clash::None => &[Choice::Add, Choice::Skip],
        Clash::Same(_) => &[Choice::Skip, Choice::Replace, Choice::Add],
        Clash::Name => &[Choice::Rename, Choice::Add, Choice::Skip],
        Clash::Overlap(_) => &[Choice::Add, Choice::Skip],
        Clash::Review(_) => &[Choice::Skip, Choice::Add],
    }
}

impl Choice {
    pub fn label(self) -> &'static str {
        match self {
            Choice::Add => "Add",
            Choice::Rename => "Add renamed",
            Choice::Skip => "Leave out",
            Choice::Replace => "Replace target's",
        }
    }
}

fn same_place(a: &MapDef, b: &MapDef) -> bool {
    a.element_id == b.element_id && a.address == b.address && a.columns == b.columns && a.rows == b.rows && a.storage == b.storage
}

/// The preview of merging `source` into `target`: each of the source's maps
/// with what it meets and the default choice.
pub fn merge_plan(target: &Pack, source: &Pack) -> Vec<Incoming> {
    // A manual merge can replace a single definition in place. Never
    // relocate a map or infer an update from its name or external ID.
    let mut lines: Vec<_> = source
        .maps
        .iter()
        .map(|m| {
            let mut at_place = target.maps.iter().filter(|t| same_place(t, m));
            let mut target_id = None;
            let clash = if let Some(t) = at_place.next() {
                if at_place.next().is_some() {
                    Clash::Review("Multiple targets at the same address and shape".into())
                } else if !t.symbol.trim().is_empty() && !m.symbol.trim().is_empty() && t.symbol.trim() != m.symbol.trim() {
                    Clash::Review("Different IDs at the same address and shape".into())
                } else {
                    target_id = Some(t.map_id.clone());
                    Clash::Same(t.name.clone())
                }
            } else if target.maps.iter().any(|t| t.name.eq_ignore_ascii_case(&m.name)) {
                Clash::Name
            } else if let Some(t) = target.maps.iter().find(|t| maps::overlap(t, m).is_some()) {
                Clash::Overlap(t.name.clone())
            } else {
                Clash::None
            };
            Incoming { map: m.clone(), choice: choices(&clash)[0], clash, target_id }
        })
        .collect();
    let mut counts = HashMap::new();
    for id in lines.iter().filter_map(|line| line.target_id.clone()) {
        *counts.entry(id).or_insert(0) += 1;
    }
    for line in &mut lines {
        if line.target_id.as_ref().is_some_and(|id| counts[id] > 1) {
            line.target_id = None;
            line.clash = Clash::Review("Multiple incoming maps match the same target".into());
            line.choice = Choice::Skip;
        }
    }
    lines
}

/// The target after the merge, as the preview's choices say. Folders of both
/// packs are kept; an ID the target already has is replaced.
pub fn apply_merge(target: &Pack, source: &Pack, plan: &[Incoming]) -> Pack {
    let mut p = target.clone();
    for f in &source.folders {
        if !p.folders.contains(f) {
            p.folders.push(f.clone());
        }
    }
    for inc in plan {
        let mut m = inc.map.clone();
        if inc.choice == Choice::Skip {
            continue;
        }
        // The value table and symbols a merged map names come with it (an equal one in the target is used).
        p.adopt_references(source, std::slice::from_mut(&mut m));
        match inc.choice {
            Choice::Skip => continue,
            Choice::Rename => m.name = format!("{} ({})", m.name, source.name),
            Choice::Replace => {
                if let Some(slot) = p.maps.iter_mut().find(|t| inc.target_id.as_deref() == Some(&t.map_id)) {
                    m.map_id = slot.map_id.clone();
                    if m.symbol.trim().is_empty() {
                        m.symbol = slot.symbol.clone();
                    }
                    *slot = m;
                    continue;
                }
            }
            Choice::Add => {}
        }
        if p.map(&m.map_id).is_some() {
            m.map_id = maps::new_id();
        }
        p.maps.push(m);
    }
    // Beside the maps: symbols no source map names, and fault tables, come with
    // them when the target has none by that ID (what it has is never replaced).
    p.add_new_symbols(source);
    p.add_new_fault_tables(source);
    p
}

/// What a merge brings besides the selected maps.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Extras {
    /// Symbols that no source map names and the target does not have.
    pub symbols: usize,
    /// Fault tables the target does not have.
    pub fault_tables: usize,
    /// Fault tables the target has already: they stay as they are.
    pub fault_tables_kept: usize,
}

impl Extras {
    pub fn any(&self) -> bool {
        self.symbols + self.fault_tables + self.fault_tables_kept > 0
    }

    /// One line for the merge window, or nothing when there are none.
    pub fn text(&self) -> Option<String> {
        if !self.any() {
            return None;
        }
        let mut parts = Vec::new();
        if self.symbols > 0 {
            parts.push(format!("{} symbol{} no map uses", self.symbols, if self.symbols == 1 { "" } else { "s" }));
        }
        if self.fault_tables > 0 {
            parts.push(format!("{} fault table{}", self.fault_tables, if self.fault_tables == 1 { "" } else { "s" }));
        }
        let mut text = if parts.is_empty() { "Nothing else is added".to_string() } else { format!("Also added: {}", parts.join(" and ")) };
        if self.fault_tables_kept > 0 {
            text.push_str(&format!(
                "; {} fault table{} the pack has already {} left as {}",
                self.fault_tables_kept,
                if self.fault_tables_kept == 1 { "" } else { "s" },
                if self.fault_tables_kept == 1 { "is" } else { "are" },
                if self.fault_tables_kept == 1 { "it is" } else { "they are" }
            ));
        }
        text.push('.');
        Some(text)
    }
}

/// What [`apply_merge`] adds besides the maps, for the preview.
pub fn extras(target: &Pack, source: &Pack) -> Extras {
    let used = source.symbols_used(None);
    let symbols = source.symbols.iter().filter(|s| !used.contains(&s.id) && target.symbol(&s.id).is_none()).count();
    let have = |id: &str| target.fault_tables.iter().any(|t| t.id == id);
    let fault_tables = source.fault_tables.iter().filter(|t| !have(&t.id)).count();
    Extras { symbols, fault_tables, fault_tables_kept: source.fault_tables.len() - fault_tables }
}

#[cfg(test)]
mod tests;
