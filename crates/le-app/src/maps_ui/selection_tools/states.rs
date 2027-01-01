//! Named patterns for an exact set of user-selected maps. Store raw fields,
//! not whole words, so neighbouring packed bits never become part of a state.
use super::*;
pub(super) mod sequence;
use crate::compare::protection::{self, Location};
use le_core::{checksum::Registry, project::fsio};
use serde::{Deserialize, Serialize};

const FILE: &str = "map-states.json";
const LIMIT: u64 = 2 << 20;
const MAX_CELLS: usize = 4096;

#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Member {
    pack: String,
    map: String,
    definition: String,
    values: Vec<Option<u32>>,
}
#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Pattern {
    name: String,
    members: Vec<Member>,
}
#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct Library {
    schema_version: u32,
    patterns: Vec<Pattern>,
}

impl Pattern {
    fn same_set(&self, other: &Self) -> bool {
        self.members.len() == other.members.len()
            && self.members.iter().zip(&other.members).all(|(a, b)| a.pack == b.pack && a.map == b.map)
    }
    fn intersects(&self, other: &Self) -> bool {
        self.same_set(other)
            && self.members.iter().zip(&other.members).all(|(a, b)| {
                a.values.len() == b.values.len() && a.values.iter().zip(&b.values).all(|(a, b)| a.is_none() || b.is_none() || a == b)
            })
    }
    fn compatible(&self, current: &Self) -> bool {
        self.same_set(current)
            && self.members.iter().zip(&current.members).all(|(a, b)| a.definition == b.definition && a.values.len() == b.values.len())
    }
    fn capture(p: &Project, g: &HexGrid, keys: &[MapIndex]) -> Result<Self, String> {
        let packs = p.pack_list().collect::<Vec<_>>();
        let mut members = Vec::new();
        let mut count = 0;
        for &(pi, mi) in keys {
            let &(pack, enabled) = packs.get(pi).ok_or("Select the maps again.")?;
            let m = pack.maps.get(mi).ok_or("A map was removed.")?;
            if pack.is_source() {
                return Err("Copy source maps to an editable pack before creating or applying a state.".into());
            }
            if !enabled || m.potential || m.element_id != p.active_element().element_id || p.active_index() != g.element_index {
                return Err("Select confirmed maps in enabled packs for this memory.".into());
            }
            count += m.cells();
            if count > MAX_CELLS {
                return Err("Select up to 4096 cells for a named state.".into());
            }
            let mut values = Vec::with_capacity(m.cells());
            for i in 0..m.cells() {
                let cols = m.columns as usize;
                let raw = m.raw_at(&g.image, i / cols, i % cols).ok_or("Cell outside working image.")?;
                values.push(Some(m.bits.map_or(raw, |bits| raw & bits.low_mask())));
            }
            // The runtime table cache is skipped by serde. Include the actual
            // table contents, but preserve existing hashes for ordinary maps.
            let bytes = match m.value_table.as_deref() {
                Some(id) => serde_json::to_vec(&(m, pack.table(id).ok_or("Shared value table missing.")?)),
                None => serde_json::to_vec(m),
            }
            .map_err(|e| e.to_string())?;
            let definition = fsio::sha256_hex(&bytes);
            members.push(Member { pack: pack.pack_id.clone(), map: m.map_id.clone(), definition, values });
        }
        if members.is_empty() {
            return Err("Select at least one map.".into());
        }
        members.sort_by(|a, b| (&a.pack, &a.map).cmp(&(&b.pack, &b.map)));
        Ok(Self { name: String::new(), members })
    }
    fn formatted(&self) -> Vec<String> {
        self.members
            .iter()
            .map(|m| m.values.iter().map(|v| v.map_or_else(|| "-".into(), |x| x.to_string())).collect::<Vec<String>>().join(" "))
            .collect()
    }
    fn parse(&self, name: &str, fields: &[String]) -> Result<Self, String> {
        let mut target = self.clone();
        target.name = name.trim().to_owned();
        if fields.len() != target.members.len() {
            return Err("Selection changed.".into());
        }
        for (member, text) in target.members.iter_mut().zip(fields) {
            let mut values = Vec::new();
            for v in text.split_whitespace() {
                let x = match v {
                    "-" => None,
                    v => Some(
                        match v.strip_prefix("0x") {
                            Some(h) => u32::from_str_radix(h, 16),
                            None => v.parse::<u32>(),
                        }
                        .map_err(|_| format!("Invalid raw value {v}."))?,
                    ),
                };
                values.push(x);
            }
            if values.len() != member.values.len() {
                return Err(format!("Enter exactly {} values for this map.", member.values.len()));
            }
            member.values = values;
        }
        Ok(target)
    }
    fn proposal(&self, p: &Project, g: &HexGrid, keys: &[MapIndex], registry: &Registry) -> Result<Proposal, String> {
        let current = Self::capture(p, g, keys)?;
        if !self.compatible(&current) {
            return Err("Map definition changed. Capture the state again.".into());
        }
        let protected = Location::new(p, g.element_index).read(registry)?;
        let mut proposal = Proposal { label: format!("State · {}", self.name), patches: vec![], merge_key: None, clamped: 0, cells: 0 };
        // Overlay only the named bits. Two definitions can own separate
        // fields within the same storage word, even in different byte orders.
        let mut writes = std::collections::BTreeMap::<usize, (u8, u8)>::new();
        for member in &self.members {
            let pack = p.pack(&member.pack).ok_or("Missing pack.")?;
            let map = pack.with_table(pack.map(&member.map).ok_or("Missing map.")?);
            let cols = map.columns as usize;
            for (i, raw) in member.values.iter().enumerate() {
                let Some(raw) = raw else { continue };
                let bits = map.bits.map_or(8 * map.width(), |b| b.width as usize);
                if bits < 32 && *raw >= 1u32 << bits {
                    return Err(format!("{} cannot hold {raw}.", map.name));
                }
                let (r, c) = (i / cols, i % cols);
                let at = map.cell_offset(r, c);
                let bytes = at..at + map.width();
                if protection::hit(&protected, bytes.clone()) {
                    return Err(protection::REFUSAL.into());
                }
                let mut mask = [0xff; 4];
                if let Some(bits) = map.bits {
                    map.storage.encode(bits.mask(), &mut mask[..map.width()]);
                }
                for (address, mask) in bytes.zip(mask) {
                    let (used, _) = writes.entry(address).or_insert((0, g.image.data()[address]));
                    if *used & mask != 0 {
                        return Err("Two selected cells share bits. Select separate fields.".into());
                    }
                    *used |= mask;
                }
                let encoded = map.bits.map_or(*raw, |bits| bits.extract(bits.insert(0, *raw), map.storage, map.signed));
                let cell = map.propose(&g.image, [(r, c)], &Op::SetRaw(encoded))?;
                if cell.clamped != 0 {
                    return Err(format!("{} would clip.", map.name));
                }
                if !cell.patches.is_empty() {
                    proposal.cells += 1;
                }
                for patch in cell.patches {
                    for (n, value) in patch.after.into_iter().enumerate() {
                        let address = patch.offset + n;
                        let (_, after) = writes.get_mut(&address).ok_or("Proposal outside state field.")?;
                        let bits = mask[address - at];
                        *after = (*after & !bits) | (value & bits);
                    }
                }
            }
        }
        for (offset, (_, after)) in writes {
            let before = g.image.data()[offset];
            if after != before {
                proposal.patches.push(le_core::edit::Patch { offset, before: vec![before], after: vec![after] });
            }
        }
        Ok(proposal)
    }
}

impl Library {
    fn read(p: &Project) -> Result<Self, String> {
        let path = p.root().join(FILE);
        let data = match fsio::read_confined(p.root(), &path, LIMIT) {
            Ok(bytes) => bytes,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Self { schema_version: 1, patterns: vec![] }),
            Err(e) => return Err(e.to_string()),
        };
        let lib: Self = serde_json::from_slice(&data).map_err(|e| format!("{FILE} · {e}"))?;
        if lib.schema_version != 1 || lib.patterns.len() > 512 {
            return Err("Unsupported state library.".into());
        }
        for (i, pat) in lib.patterns.iter().enumerate() {
            Self::check(pat, &lib.patterns[..i])?;
        }
        Ok(lib)
    }
    fn check(pat: &Pattern, existing: &[Pattern]) -> Result<(), String> {
        let name = pat.name.trim();
        if name.is_empty() || name.len() > 80 || name.eq_ignore_ascii_case("Custom") || name != pat.name {
            return Err("Choose a name up to 80 bytes. Custom is reserved for unmatched values.".into());
        }
        if existing.len() >= 512 || pat.members.is_empty() || pat.members.iter().all(|m| m.values.iter().all(Option::is_none)) {
            return Err("A state needs at least one value. The limit is 512 states.".into());
        }
        if pat.members.windows(2).any(|m| (&m[0].pack, &m[0].map) >= (&m[1].pack, &m[1].map)) {
            return Err("Invalid or duplicate state members.".into());
        }
        for other in existing.iter().filter(|x| x.same_set(pat)) {
            if other.name.to_lowercase() == name.to_lowercase() || pat.intersects(other) {
                return Err(format!("Ambiguous name or values already used by {}.", other.name));
            }
        }
        Ok(())
    }
    fn replace(&mut self, p: &Project, next: Self) -> Result<(), String> {
        if !p.is_writable() {
            return Err("Read-only project.".into());
        }
        if Self::read(p)? != *self {
            return Err("States changed on disk. Reopen this window.".into());
        }
        let bytes = serde_json::to_vec_pretty(&next).map_err(|e| e.to_string())?;
        if bytes.len() as u64 > LIMIT {
            return Err("State library exceeds 2 MiB.".into());
        }
        fsio::atomic_write(&p.root().join(FILE), &bytes).map_err(|e| e.to_string())?;
        *self = next;
        Ok(())
    }
    fn label(&self, current: &Pattern) -> &str {
        self.patterns.iter().find(|pat| pat.compatible(current) && pat.intersects(current)).map_or("Custom", |x| x.name.as_str())
    }
}

pub(super) struct Editor {
    keys: Vec<MapIndex>,
    library: Library,
    current: Pattern,
    stamp: DocumentStamp,
    name: String,
    fields: Vec<String>,
    preview: Option<(Pattern, Proposal)>,
    note: String,
}
impl Editor {
    pub(super) fn new(keys: Vec<MapIndex>, p: &Project, g: &HexGrid) -> Result<Self, String> {
        let current = Pattern::capture(p, g, &keys)?;
        Ok(Self {
            keys,
            library: Library::read(p)?,
            fields: current.formatted(),
            current,
            stamp: DocumentStamp::capture(g, Some(p)),
            name: String::new(),
            preview: None,
            note: String::new(),
        })
    }
    fn apply(&mut self, p: &Project, g: &mut HexGrid, registry: &Registry) -> Result<(), String> {
        let (target, proposal) = self.preview.take().ok_or("Preview a state.")?;
        if !p.is_writable()
            || !self.stamp.matches(g, Some(p))
            || Library::read(p)? != self.library
            || target.proposal(p, g, &self.keys, registry)? != proposal
        {
            return Err("State or image changed. Reopen and review the state.".into());
        }
        g.changes.seal();
        let before = g.image.revision();
        g.commit(proposal);
        g.changes.seal();
        if before == g.image.revision() {
            return Err(g.note.clone().unwrap_or("No cells changed.".into()));
        }
        self.current = Pattern::capture(p, g, &self.keys)?;
        self.stamp = DocumentStamp::capture(g, Some(p));
        self.note = format!("Applied {} as one edit.", target.name);
        Ok(())
    }
    pub(super) fn show(&mut self, ctx: &egui::Context, open: &mut bool, p: &Project, g: &mut HexGrid, registry: &Registry) {
        egui::Window::new("Named states").default_width(570.).open(open).vscroll(true).show(ctx, |ui| {
            if !self.stamp.matches(g, Some(p)) {
                ui.label("The image changed. Close and reopen Named states to refresh.");
                return;
            }
            if let Err(e) = self.body(ui, p, g, registry) {
                self.note = e;
                self.preview = None;
            }
            if !self.note.is_empty() {
                ui.label(&self.note);
            }
        });
    }
    fn body(&mut self, ui: &mut Ui, p: &Project, g: &mut HexGrid, registry: &Registry) -> Result<(), String> {
        ui.heading(format!("Current · {}", self.library.label(&self.current)));
        ui.weak("States belong to this exact selection. Preview before applying.");
        let mut chosen = None;
        let mut remove = None;
        for (i, pat) in self.library.patterns.iter().enumerate().filter(|(_, x)| x.same_set(&self.current)) {
            ui.push_id(i, |ui| {
                ui.horizontal(|ui| {
                    ui.strong(&pat.name);
                    if !pat.compatible(&self.current) {
                        ui.label("Definition changed");
                    } else if ui.button("Preview").clicked() {
                        chosen = Some(i);
                    }
                    if ui.add_enabled(p.is_writable(), egui::Button::new("Remove")).clicked() {
                        remove = Some(i);
                    }
                })
            });
        }
        if let Some(i) = remove {
            let mut next = self.library.clone();
            next.patterns.remove(i);
            self.library.replace(p, next)?;
            self.preview = None;
            self.note.clear();
        } else if let Some(i) = chosen {
            let pat = self.library.patterns[i].clone();
            let proposal = pat.proposal(p, g, &self.keys, registry)?;
            self.fields = pat.formatted();
            self.name = pat.name.clone();
            self.preview = Some((pat, proposal));
            self.note.clear();
        }
        ui.separator();
        ui.label("Raw fields in displayed row order. Use decimal, 0x hex, or - to leave a cell alone.");
        let mut changed = ui
            .horizontal(|ui| {
                ui.label("State name");
                ui.text_edit_singleline(&mut self.name).changed()
            })
            .inner;
        for (member, field) in self.current.members.iter().zip(&mut self.fields) {
            let m = p.pack(&member.pack).and_then(|p| p.map(&member.map)).ok_or("Definition no longer available.")?;
            ui.label(format!("{} · {:X}h · {} × {}", m.name, m.address, m.rows, m.columns));
            changed |= ui.add(egui::TextEdit::singleline(field).desired_width(f32::INFINITY)).changed();
        }
        if changed {
            self.preview = None;
            self.note.clear();
        }
        let (reset, save) = ui
            .horizontal(|ui| {
                (ui.button("Use current values").clicked(), ui.add_enabled(p.is_writable(), egui::Button::new("Save new state")).clicked())
            })
            .inner;
        if reset {
            self.fields = self.current.formatted();
            self.preview = None;
            self.name.clear();
            self.note.clear();
        }
        if save {
            let target = self.current.parse(&self.name, &self.fields)?;
            Library::check(&target, &self.library.patterns)?;
            let proposal = target.proposal(p, g, &self.keys, registry)?;
            let mut next = self.library.clone();
            next.patterns.push(target.clone());
            self.library.replace(p, next)?;
            self.preview = Some((target, proposal));
            self.note = "State saved. Working bytes unchanged.".into();
        }
        if let Some((pat, proposal)) = &self.preview {
            ui.separator();
            ui.strong(format!("{} · {} changed cells", pat.name, proposal.cells));
            egui::ScrollArea::vertical().max_height(175.).show(ui, |ui| {
                for patch in &proposal.patches {
                    ui.monospace(format!("{:08X}    {:02X?} → {:02X?}", patch.offset, patch.before, patch.after));
                }
            });
            if ui.add_enabled(!proposal.patches.is_empty() && p.is_writable(), egui::Button::new("Apply reviewed state")).clicked() {
                self.apply(p, g, registry)?;
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn saved_state_expires_on_shared_label_range_or_default_change() {
        use le_core::valuetable::{ValueEntry, ValueTable};
        let dir = tempfile::tempdir().unwrap();
        let mut p = Project::create(&dir.path().join("labels.ltproj"), "Labels", vec![1; 16]).unwrap();
        let mut pack = Pack::new("Switch", Origin::User);
        let mut m = MapDef::new("Switch", &p.active_element().element_id, 0, 1, 1, le_core::DataMode::U8);
        m.value_table = Some("s".into());
        pack.maps.push(m);
        pack.value_tables.push(ValueTable {
            id: "s".into(),
            name: "Switch".into(),
            entries: vec![ValueEntry::new(1, None, "On")],
            default: Some("Off".into()),
        });
        p.save_pack(pack.clone()).unwrap();
        let g = crate::app::session::project_grid(&p, 1.);
        let keys = [(0, 0)];
        let saved = Pattern::capture(&p, &g, &keys).unwrap();
        for n in 0..3 {
            let mut revised = pack.clone();
            let t = &mut revised.value_tables[0];
            match n {
                0 => t.entries[0].text = "Disabled".into(),
                1 => t.entries[0].to = Some(2),
                _ => t.default = Some("Unknown".into()),
            }
            p.save_pack(revised).unwrap();
            assert!(!saved.compatible(&Pattern::capture(&p, &g, &keys).unwrap()));
            assert!(saved.proposal(&p, &g, &keys, &Registry::default()).is_err());
        }
    }
    #[test]
    fn states_overlay_distinct_fields_and_refuse_shared_bits() {
        let dir = tempfile::tempdir().unwrap();
        let mut p = Project::create(&dir.path().join("bits.ltproj"), "Packed", vec![0xA0; 16]).unwrap();
        let mut pack = Pack::new("Switches", Origin::User);
        for (id, offset) in [("a", 0), ("b", 2), ("c", 1)] {
            let mut m = MapDef::new(id, &p.active_element().element_id, 0, 1, 1, le_core::DataMode::U8);
            m.map_id = id.into();
            m.bits = Some(maps::BitField { offset, width: 2 });
            pack.maps.push(m);
        }
        p.save_pack(pack).unwrap();
        let mut g = crate::app::session::project_grid(&p, 1.);
        let registry = Registry::default();
        for (idx, ok) in [(2, false), (1, true)] {
            let keys = [(0, 0), (0, idx)];
            let pattern = Pattern::capture(&p, &g, &keys).unwrap().parse("On", &["1".into(), "3".into()]).unwrap();
            let result = pattern.proposal(&p, &g, &keys, &registry);
            assert_eq!(result.is_ok(), ok);
            if ok {
                g.commit(result.unwrap());
            }
        }
        assert_eq!(g.image.data()[0], 0xAD);
        g.undo();
        assert_eq!(g.image.data()[0], 0xA0);
    }

    #[test]
    fn signed_packed_states_match_low_bits_and_respect_negative_bounds() {
        let dir = tempfile::tempdir().unwrap();
        let mut p = Project::create(&dir.path().join("negative.ltproj"), "States", vec![0xA0; 16]).unwrap();
        let mut pack = Pack::new("Switches", Origin::User);
        let mut m = MapDef::new("Signed", &p.active_element().element_id, 0, 1, 1, le_core::DataMode::U8);
        m.signed = true;
        m.bits = Some(maps::BitField { offset: 2, width: 2 });
        m.bounds.max = Some(0.);
        pack.maps.push(m);
        p.save_pack(pack).unwrap();
        let mut g = crate::app::session::project_grid(&p, 1.);
        let mut ed = Editor::new(vec![(0, 0)], &p, &g).unwrap();
        let registry = Registry::default();
        let neg = ed.current.parse("Negative", &["3".into()]).unwrap();
        let proposal = neg.proposal(&p, &g, &ed.keys, &registry).unwrap();
        g.commit(proposal);
        assert_eq!(g.image.data()[0], 0xAC);
        ed.library.patterns.push(neg);
        assert_eq!(ed.library.label(&Pattern::capture(&p, &g, &ed.keys).unwrap()), "Negative");
    }

    #[test]
    fn named_states_preview_mixed_encodings_skip_neighbours_and_undo_together() {
        let dir = tempfile::tempdir().unwrap();
        let mut p = Project::create(&dir.path().join("states.ltproj"), "States", vec![0xA0; 64]).unwrap();
        let id = &p.active_element().element_id;
        let mut pack = Pack::new("Switches", Origin::User);
        let mut a = MapDef::new("First", id, 0, 2, 1, le_core::DataMode::U8);
        a.map_id = "a".into();
        a.bits = Some(maps::BitField { offset: 0, width: 2 });
        let mut b = MapDef::new("Second", id, 6, 1, 1, le_core::DataMode::U8);
        b.map_id = "b".into();
        pack.maps = vec![a, b];
        p.save_pack(pack).unwrap();
        let mut g = crate::app::session::project_grid(&p, 1.);
        let mut ed = Editor::new(vec![(0, 0), (0, 1)], &p, &g).unwrap();
        let registry = Registry::default();
        let on = ed.current.parse("On", &["1 -".into(), "0x80".into()]).unwrap();
        let off = ed.current.parse("Off", &["0 -".into(), "0".into()]).unwrap();
        let alt = ed.current.parse("Alternate", &["2 -".into(), "2".into()]).unwrap();
        let mut lib = ed.library.clone();
        for pat in [on.clone(), off, alt] {
            Library::check(&pat, &lib.patterns).unwrap();
            lib.patterns.push(pat);
        }
        assert!(Library::check(&Pattern { name: "oN".into(), ..ed.current.clone() }, &lib.patterns).is_err());
        assert!(Library::check(&Pattern { name: "Second name".into(), ..on.clone() }, &lib.patterns).is_err());
        assert_eq!(lib.label(&ed.current), "Custom");
        ed.library.replace(&p, lib).unwrap();
        let proposal = on.proposal(&p, &g, &ed.keys, &registry).unwrap();
        assert_eq!(proposal.cells, 2);
        assert_eq!(g.image.data(), &[0xA0; 64]);
        ed.preview = Some((on.clone(), proposal.clone()));
        ed.apply(&p, &mut g, &registry).unwrap();
        assert_eq!(g.image.data()[0], 0xA1);
        assert_eq!(g.image.data()[1], 0xA0);
        assert_eq!(g.image.data()[6], 128);
        assert_eq!(ed.library.label(&ed.current), "On");
        g.undo();
        assert_eq!(g.image.data(), &[0xA0; 64]);
        ed.preview = Some((on, proposal));
        assert!(ed.apply(&p, &mut g, &registry).is_err());
    }
}
