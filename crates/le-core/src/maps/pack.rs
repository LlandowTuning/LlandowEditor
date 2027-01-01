use super::*;

/// Where a pack's maps came from when they were imported from another kind of
/// file (a WinOLS CSV, or a KP, A2L or XDF converted by the service), and what
/// that import could not carry over. Kept with the pack so the report is not
/// shown once and lost; it travels in an exported definition (`ltdef`).
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct PackSource {
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub format: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub file_name: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub title: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub author: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub version: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub imported_at: String,
    /// Settings the import did not carry over, with how many maps had them.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub losses: Vec<SourceLoss>,
    /// Maps the import left out, with the reason.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub skipped: Vec<SourceSkip>,
    /// For a definition a plugin or extension converted: which provider, which
    /// version of it and which contract. The converter never wrote the pack:
    /// what it gave went through the ordinary reader.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub converter: Option<crate::provenance::ProviderRecord>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct SourceLoss {
    pub what: String,
    pub count: usize,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct SourceSkip {
    pub name: String,
    #[serde(default)]
    pub reason: String,
}

impl PackSource {
    pub fn is_empty(&self) -> bool {
        *self == PackSource::default()
    }
}

/// How file offsets relate to the addresses the processor uses, and where its
/// RAM is (`ltdef` section 5). The editor keeps it with the pack and writes it
/// back out; the element's own regions (`project.json`) are what it shows.
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Memory {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub regions: Vec<MemoryRegion>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub ram: Vec<RamRange>,
}

/// Bytes of the file that sit at a processor address.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct MemoryRegion {
    #[serde(default)]
    pub name: String,
    pub file_offset: u64,
    pub cpu_address: u64,
    pub length: u64,
}

/// A range of processor addresses with no bytes in the file.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct RamRange {
    #[serde(default)]
    pub name: String,
    pub cpu_address: u64,
    pub length: u64,
}

impl Memory {
    pub fn is_empty(&self) -> bool {
        self.regions.is_empty() && self.ram.is_empty()
    }

    /// Regions must not overlap, in the file or in processor addresses.
    pub fn validate(&self) -> Result<(), String> {
        let end = |start: u64, length: u64| {
            start.checked_add(length).ok_or_else(|| "a memory range runs past the end of the address space".to_string())
        };
        let mut files: Vec<(u64, u64)> = Vec::new();
        let mut cpus: Vec<(u64, u64)> = Vec::new();
        for r in &self.regions {
            files.push((r.file_offset, end(r.file_offset, r.length)?));
            cpus.push((r.cpu_address, end(r.cpu_address, r.length)?));
        }
        for r in &self.ram {
            cpus.push((r.cpu_address, end(r.cpu_address, r.length)?));
        }
        for (what, mut spans) in [("in the file", files), ("in processor addresses", cpus)] {
            spans.retain(|(a, b)| b > a);
            spans.sort_unstable();
            if spans.windows(2).any(|w| w[1].0 < w[0].1) {
                return Err(format!("memory regions overlap {what}"));
            }
        }
        Ok(())
    }
}

fn no_memory(m: &Option<Memory>) -> bool {
    m.as_ref().is_none_or(Memory::is_empty)
}

/// `packs/<packId>.json`.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Pack {
    pub schema_version: u32,
    pub pack_id: String,
    pub name: String,
    pub origin: Origin,
    pub created_at: String,
    /// The language its maps' names and descriptions are written in
    /// (`crate::languages`); `None` when nobody has said.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub language: Option<String>,
    /// Folders, including empty ones, `/`-separated.
    #[serde(default)]
    pub folders: Vec<String>,
    #[serde(default)]
    pub maps: Vec<MapDef>,
    /// Stable source identity for resync. Detectors use `<provider>:<pack key>`
    /// and imported files use `@file:<digest>`. Never match a user pack by title.
    /// Copies into a personal pack have no owner.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub owner: Option<String>,
    /// Dismissed finds and hidden source maps. Like `owner`, this is project
    /// state, cleared on duplicate, export and fresh import.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub dismissed: Vec<Dismissed>,
    /// Named byte patches that can be applied to the file and taken off
    /// again (`crate::patches`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub patches: Vec<crate::patches::PatchDef>,
    /// What a definition file says about itself (`ltdef` section 3) and the
    /// pack has no field for. Empty unless the pack came from such a file.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub description: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub author: String,
    /// How the author allows the definition to be used.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub licence: String,
    /// The author's own version of the definition, e.g. `"3"`.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub revision: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub modified_at: Option<String>,
    /// Where the maps were imported from and what that could not carry over.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<PackSource>,
    /// Address mapping and RAM ranges that came with a definition file.
    #[serde(default, skip_serializing_if = "no_memory")]
    pub memory: Option<Memory>,
    /// Number-to-text tables the maps of the pack share (`ltdef` section 7).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub value_tables: Vec<ValueTable>,
    /// Named addresses: RAM variables and single values in the file (`ltdef` section 9).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub symbols: Vec<crate::symbols::Symbol>,
    /// Tables of fault codes and the settings beside them (`ltdef` section 8).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub fault_tables: Vec<crate::faults::FaultTable>,
}

impl Pack {
    /// Source definitions are snapshots. Hiding a row moves it intact to
    /// `dismissed`. Only a refresh from the source changes its contents.
    pub fn is_source(&self) -> bool {
        self.origin != Origin::User || self.owner.is_some()
    }

    /// A detector's original pack name is part of its persistent owner key.
    /// Keep that key stable for rescans, including older, auto-named packs.
    /// Names chosen by the user are never rewritten.
    pub fn display_name(&self) -> std::borrow::Cow<'_, str> {
        if self.origin == Origin::Scan
            && let Some((_, original)) = self.owner.as_deref().and_then(|key| key.split_once(':'))
            && self.name == original
        {
            return Self::scan_name(&self.name);
        }
        self.name.as_str().into()
    }

    /// The detector's declared pack name is also part of its persistent
    /// owner key. Only change the human-facing title.
    pub fn scan_name(name: &str) -> std::borrow::Cow<'_, str> {
        if let Some(stem) = name.strip_suffix(" maps")
            && !stem.ends_with("potential")
        {
            return format!("{stem} potential maps").into();
        }
        name.into()
    }

    /// Check the declared schema where a pack comes in, before its maps are
    /// used. One lower than its maps need did not mean what it says.
    pub fn check_schema(&self) -> Result<(), String> {
        let found = self.schema_version;
        if !(1..=PACK_SCHEMA_VERSION).contains(&found) {
            return Err(format!("unsupported pack schemaVersion {found}"));
        }
        for map in self.maps.iter().chain(self.dismissed.iter().map(|d| &d.map)) {
            let (needs, what) = if map.has_cumulative_axes() {
                (4, "cumulativeAxes requires")
            } else if map.has_axis_layout() || map.has_source_metadata() {
                (3, "axisLayout and sourceMetadata require")
            } else if map.rows_reversed {
                (2, "rowsReversed requires")
            } else {
                continue;
            };
            if found < needs {
                return Err(format!("{what} pack schemaVersion {needs}"));
            }
        }
        Ok(())
    }

    pub fn new(name: &str, origin: Origin) -> Pack {
        Pack {
            schema_version: PACK_SCHEMA_VERSION,
            pack_id: new_id(),
            name: name.to_string(),
            origin,
            created_at: crate::project::fsio::now_utc(),
            language: None,
            folders: Vec::new(),
            maps: Vec::new(),
            owner: None,
            dismissed: Vec::new(),
            patches: Vec::new(),
            description: String::new(),
            author: String::new(),
            licence: String::new(),
            revision: String::new(),
            modified_at: None,
            source: None,
            memory: None,
            value_tables: Vec::new(),
            symbols: Vec::new(),
            fault_tables: Vec::new(),
        }
    }

    pub fn map(&self, id: &str) -> Option<&MapDef> {
        self.maps.iter().find(|m| m.map_id == id)
    }

    /// The value table with this ID.
    pub fn table(&self, id: &str) -> Option<&ValueTable> {
        self.value_tables.iter().find(|t| t.id == id)
    }

    /// Give every map the value table it names (a map of a pack the project
    /// holds is always resolved), ready to show text.
    pub fn resolve_tables(&mut self) {
        let tables: Vec<(String, std::sync::Arc<ValueTable>)> =
            self.value_tables.iter().map(|t| (t.id.clone(), std::sync::Arc::new(t.clone()))).collect();
        for m in &mut self.maps {
            m.table = Resolved(m.value_table.as_deref().and_then(|id| tables.iter().find(|(i, _)| i == id)).map(|(_, t)| t.clone()));
        }
    }

    /// A copy of the map given the value table it names (if the pack has it),
    /// ready to show text. Use this wherever a map of a pack is drawn.
    pub fn with_table(&self, map: &MapDef) -> MapDef {
        let mut m = map.clone();
        m.table = Resolved(m.value_table.as_deref().and_then(|id| self.table(id)).map(|t| std::sync::Arc::new(t.clone())));
        m
    }

    /// The IDs of the value tables the maps (all of them, or only `ids`) name.
    pub fn tables_used(&self, ids: Option<&[String]>) -> Vec<String> {
        let mut used: Vec<String> = Vec::new();
        for m in self.maps.iter().filter(|m| ids.is_none_or(|ids| ids.contains(&m.map_id))) {
            if let Some(t) = &m.value_table
                && !used.contains(t)
            {
                used.push(t.clone());
            }
        }
        used
    }

    /// Bring the value tables `maps` (maps of `from`) name into this pack, so
    /// the maps can be added to it: a table this pack already has with the same
    /// ID and the same content is shared; one with the same ID and other
    /// content is added under a new ID; one it has not is added. The maps'
    /// `value_table` is changed to match. Maps that name no table, or one
    /// `from` does not have, are left as they are (a map that names a table
    /// that is nowhere has none).
    pub fn adopt_tables(&mut self, from: &Pack, maps: &mut [MapDef]) {
        for m in maps.iter_mut() {
            let Some(id) = m.value_table.clone() else { continue };
            let Some(table) = from.table(&id) else {
                m.value_table = None;
                continue;
            };
            match self.table(&id) {
                Some(have) if have == table => {}
                Some(_) => {
                    // Another table has the ID: use an equal one if there is one, else add under a new ID.
                    let new_id = match self.value_tables.iter().find(|t| ValueTable { id: id.clone(), ..(*t).clone() } == *table) {
                        Some(same) => same.id.clone(),
                        None => {
                            let fresh = new_id();
                            self.value_tables.push(ValueTable { id: fresh.clone(), ..table.clone() });
                            fresh
                        }
                    };
                    m.value_table = Some(new_id);
                }
                None => self.value_tables.push(table.clone()),
            }
        }
    }

    /// How many of its maps are potential (waiting to be checked).
    pub fn potential_count(&self) -> usize {
        self.maps.iter().filter(|m| m.potential).count()
    }

    /// The keys of the finds the user dismissed.
    pub fn dismissed_keys(&self) -> std::collections::HashSet<FindKey> {
        self.dismissed.iter().map(|d| d.map.find_key()).collect()
    }

    /// Reconcile one complete source refresh after the caller has verified
    /// the pack's owner. A missing row stays hidden in case it returns later.
    /// A returning row keeps its dismissal date but restores the latest data.
    /// Scans generate fresh IDs, so preserve references to visible rows too.
    pub fn preserve_hidden(&mut self, previous: &Pack) {
        if self.pack_id != previous.pack_id || !previous.is_source() || !self.is_source() {
            return;
        }
        if previous.dismissed.is_empty() && self.origin != Origin::Scan {
            return;
        }
        // Match each old row at most once across the whole snapshot. Reserve
        // exact matches first so a renamed row cannot steal a visible peer.
        fn pair<'a, K: Eq + std::hash::Hash>(
            old: &[&'a MapDef],
            new: &'a [MapDef],
            pairs: &mut [Option<usize>],
            key: impl Fn(&'a MapDef) -> K,
        ) {
            let mut used = vec![false; old.len()];
            for &i in pairs.iter().flatten() {
                used[i] = true;
            }
            let mut rows = std::collections::HashMap::<_, Vec<_>>::new();
            for (i, m) in old.iter().enumerate().rev() {
                if !used[i] {
                    rows.entry(key(m)).or_default().push(i);
                }
            }
            for (m, slot) in new.iter().zip(pairs) {
                if slot.is_none() {
                    *slot = rows.get_mut(&key(m)).and_then(Vec::pop);
                }
            }
        }

        let old: Vec<_> = previous.maps.iter().chain(previous.dismissed.iter().map(|d| &d.map)).collect();
        let mut pairs = vec![None; self.maps.len()];
        let layout = |m: &MapDef| (m.find_key(), m.bits.map(|b| (b.offset, b.width)));
        if !previous.dismissed.is_empty() {
            // Native imports can carry stable IDs. Converted files and
            // detectors may instead give every row a new ID on each run.
            pair(&old, &self.maps, &mut pairs, |m| (&m.element_id, &m.map_id));
            pair(&old, &self.maps, &mut pairs, |m| (layout(m), &m.symbol, &m.name, m.factor.to_bits(), m.offset.to_bits()));
            pair(&old, &self.maps, &mut pairs, |m| (layout(m), &m.symbol, &m.name));
        }
        pair(&old, &self.maps, &mut pairs, layout);
        self.dismissed.clone_from(&previous.dismissed);
        let hidden_ids: std::collections::HashSet<_> = previous.dismissed.iter().map(|d| &d.map.map_id).collect();
        let mut pairs = pairs.into_iter();
        self.maps.retain_mut(|map| {
            if let Some(i) = pairs.next().flatten() {
                if i >= previous.maps.len() {
                    map.map_id.clone_from(&old[i].map_id);
                    std::mem::swap(&mut self.dismissed[i - previous.maps.len()].map, map);
                    return false;
                }
                if self.origin == Origin::Scan {
                    map.map_id.clone_from(&old[i].map_id);
                }
            }
            if hidden_ids.contains(&map.map_id) {
                map.map_id = new_id();
            }
            true
        });
    }

    /// The pack with these maps confirmed (no longer potential). `None` if
    /// none of them was potential.
    pub fn confirmed(&self, map_ids: &[String]) -> Option<Pack> {
        let mut after = self.clone();
        let mut any = false;
        for m in after.maps.iter_mut().filter(|m| m.potential && map_ids.contains(&m.map_id)) {
            m.potential = false;
            any = true;
        }
        any.then_some(after)
    }

    /// Hide specific source rows, or dismiss potential finds in a personal
    /// pack. Confirmed personal maps use ordinary deletion instead.
    pub fn with_dismissed(&self, map_ids: &[String]) -> Option<Pack> {
        let at = crate::project::fsio::now_utc();
        let source = self.is_source();
        let ids: std::collections::HashSet<_> = map_ids.iter().collect();
        let mut after = self.clone();
        let have = (!source).then(|| after.dismissed_keys());
        let gone = after.maps.extract_if(.., |m| (source || m.potential) && ids.contains(&m.map_id));
        after.dismissed.extend(
            gone.filter(|m| have.as_ref().is_none_or(|keys| !keys.contains(&m.find_key())))
                .map(|map| Dismissed { map, dismissed_at: at.clone() }),
        );
        (after.maps.len() != self.maps.len()).then_some(after)
    }

    /// Restore the original row, including its review status. Two source
    /// definitions may share a layout and still describe different things.
    pub fn with_restored(&self, map_ids: &[String]) -> Option<Pack> {
        let source = self.is_source();
        let ids: std::collections::HashSet<_> = map_ids.iter().collect();
        let mut after = self.clone();
        let present = (!source).then(|| after.maps.iter().map(MapDef::find_key).collect::<std::collections::HashSet<_>>());
        let back = after.dismissed.extract_if(.., |d| ids.contains(&d.map.map_id));
        after.maps.extend(back.map(|d| d.map).filter(|m| present.as_ref().is_none_or(|keys| !keys.contains(&m.find_key()))));
        (after.dismissed.len() != self.dismissed.len()).then_some(after)
    }

    pub fn validate(&self) -> Result<(), String> {
        use crate::limits::*;
        if !crate::project::is_safe_id(&self.pack_id) {
            return Err(format!("\"{}\" is not a valid pack ID", self.pack_id));
        }
        for (what, count, max) in [
            ("maps", self.maps.len(), MAX_MAPS),
            ("folders", self.folders.len(), MAX_FOLDERS),
            ("patches", self.patches.len(), MAX_PATCHES),
            ("dismissed maps", self.dismissed.len(), MAX_DISMISSED),
        ] {
            if count > max {
                return Err(format!("{count} {what} is more than the {max} a pack may have"));
            }
        }
        for (what, s, max) in [
            ("name", &self.name, MAX_NAME_BYTES),
            ("author", &self.author, MAX_NAME_BYTES),
            ("revision", &self.revision, MAX_NAME_BYTES),
            ("description", &self.description, MAX_TEXT_BYTES),
            ("licence", &self.licence, MAX_TEXT_BYTES),
        ] {
            if s.len() > max {
                return Err(format!("the pack's {what} is {} bytes, more than the {max} allowed", s.len()));
            }
        }
        if let Some(p) = self
            .patches
            .iter()
            .find(|p| p.entries.len() > MAX_PATCH_ENTRIES || p.name.len() > MAX_NAME_BYTES || p.description.len() > MAX_TEXT_BYTES)
        {
            return Err(format!(
                "patch \"{}\" has more than {MAX_PATCH_ENTRIES} runs or a name or description that is too long",
                p.name.chars().take(40).collect::<String>()
            ));
        }
        if let Some(f) = self.folders.iter().find(|f| f.len() > MAX_PATH_TEXT_BYTES) {
            return Err(format!("a folder path is {} bytes, more than the {MAX_PATH_TEXT_BYTES} allowed", f.len()));
        }
        let mut ids: Vec<&str> = self.maps.iter().map(|m| m.map_id.as_str()).collect();
        ids.sort_unstable();
        if ids.windows(2).any(|w| w[0] == w[1]) {
            return Err("two maps share an ID".into());
        }
        let mut ids: Vec<&str> = self.patches.iter().map(|p| p.patch_id.as_str()).collect();
        ids.sort_unstable();
        if ids.windows(2).any(|w| w[0] == w[1]) {
            return Err("two patches share an ID".into());
        }
        if let Some(p) = self.patches.iter().find(|p| !crate::project::is_safe_id(&p.patch_id)) {
            return Err(format!("\"{}\" is not a valid patch ID", p.patch_id));
        }
        if let Some(m) = &self.memory {
            m.validate()?;
        }
        let mut ids: Vec<&str> = self.value_tables.iter().map(|t| t.id.as_str()).collect();
        ids.sort_unstable();
        if ids.windows(2).any(|w| w[0] == w[1]) {
            return Err("two value tables share an ID".into());
        }
        if self.value_tables.len() > MAX_VALUE_TABLES {
            return Err(format!("{} value tables is more than the {MAX_VALUE_TABLES} a pack may have", self.value_tables.len()));
        }
        for t in &self.value_tables {
            t.validate()?;
        }
        if let Some(m) = self.maps.iter().find(|m| m.value_table.as_deref().is_some_and(|id| self.table(id).is_none())) {
            return Err(format!(
                "map \"{}\" names the value table \"{}\", which the pack does not have",
                m.name,
                m.value_table.as_deref().unwrap_or("")
            ));
        }
        self.validate_symbols()?;
        self.validate_fault_tables()?;
        self.check_languages()
    }

    /// Symbols: safe unique IDs, each well formed, value tables that exist,
    /// and every map input naming a symbol the pack has.
    fn validate_symbols(&self) -> Result<(), String> {
        if self.symbols.len() > crate::symbols::MAX_SYMBOLS {
            return Err(format!("{} symbols is more than the {} a pack may have", self.symbols.len(), crate::symbols::MAX_SYMBOLS));
        }
        let mut ids: Vec<&str> = self.symbols.iter().map(|s| s.id.as_str()).collect();
        ids.sort_unstable();
        if ids.windows(2).any(|w| w[0] == w[1]) {
            return Err("two symbols share an ID".into());
        }
        for s in &self.symbols {
            s.validate()?;
            if let Some(t) = s.value_table.as_deref().filter(|t| self.table(t).is_none()) {
                return Err(format!("symbol \"{}\" names the value table \"{t}\", which the pack does not have", s.name));
            }
        }
        for m in &self.maps {
            if let Some((role, id)) = m.inputs.named().find(|(_, id)| self.symbol(id).is_none()) {
                return Err(format!(
                    "map \"{}\" names the symbol \"{id}\" as its {}, which the pack does not have",
                    m.name,
                    role.to_lowercase()
                ));
            }
        }
        Ok(())
    }

    /// Fault tables: safe unique IDs, each well formed, value tables that exist.
    fn validate_fault_tables(&self) -> Result<(), String> {
        if self.fault_tables.len() > crate::faults::MAX_FAULT_TABLES {
            return Err(format!(
                "{} fault tables is more than the {} a pack may have",
                self.fault_tables.len(),
                crate::faults::MAX_FAULT_TABLES
            ));
        }
        let mut ids: Vec<&str> = self.fault_tables.iter().map(|t| t.id.as_str()).collect();
        ids.sort_unstable();
        if ids.windows(2).any(|w| w[0] == w[1]) {
            return Err("two fault tables share an ID".into());
        }
        for t in &self.fault_tables {
            t.validate()?;
            if let Some((c, id)) =
                t.columns.iter().find_map(|c| c.value_table.as_deref().filter(|id| self.table(id).is_none()).map(|id| (c, id)))
            {
                return Err(format!(
                    "fault table \"{}\", column \"{}\", names the value table \"{id}\", which the pack does not have",
                    t.name, c.name
                ));
            }
        }
        Ok(())
    }

    /// What `validate` cannot know: that the `file` symbols and the fault
    /// tables of a pack of a project name a file the project has and lie inside
    /// it. `len_of` gives an element's length.
    pub fn validate_placement(&self, len_of: impl Fn(&str) -> Option<usize>) -> Result<(), String> {
        for s in self.symbols.iter().filter(|s| s.kind == crate::symbols::SymbolKind::File) {
            let len = len_of(&s.element_id)
                .ok_or_else(|| format!("symbol \"{}\" names the file \"{}\", which the project does not have", s.name, s.element_id))?;
            s.validate_in(len).map_err(|e| format!("symbol \"{}\": {e}", s.name))?;
        }
        for t in &self.fault_tables {
            let len = len_of(&t.element_id).ok_or_else(|| {
                format!("fault table \"{}\" names the file \"{}\", which the project does not have", t.name, t.element_id)
            })?;
            t.validate_in(len).map_err(|e| format!("fault table \"{}\": {e}", t.name))?;
        }
        Ok(())
    }

    /// Every map of the pack with the nearest line of its formula filled in
    /// ([`MapDef::sync_linear_fit`]).
    pub fn sync_linear_fits(&mut self) {
        for m in &mut self.maps {
            m.sync_linear_fit();
        }
        for s in &mut self.symbols {
            s.sync_linear_fit();
        }
    }
}
