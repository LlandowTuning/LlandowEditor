//! Plan definition changes without touching the project's packs.

use std::collections::HashSet;

use super::{Geometry, Target};
use crate::maps::{AxisSource, MapDef, Pack};
use crate::symbols::SymbolKind;

#[derive(Default)]
pub(super) struct Definitions {
    /// Changed packs, by their place in the list.
    pub(super) packs: Vec<(usize, Pack)>,
    pub(super) maps: Changes,
    pub(super) patches: Changes,
    pub(super) symbols: Changes,
    pub(super) fault_tables: Changes,
}

#[derive(Default)]
pub(super) struct Changes {
    pub(super) moved: usize,
    pub(super) removed: Vec<String>,
}

impl Definitions {
    fn count(&self) -> usize {
        [&self.maps, &self.patches, &self.symbols, &self.fault_tables].into_iter().map(|c| c.moved + c.removed.len()).sum()
    }
}

impl Target<'_> {
    pub(super) fn definitions(&self, packs: &[Pack]) -> Definitions {
        let mut changes = Definitions::default();
        for (i, pack) in packs.iter().enumerate() {
            let before = changes.count();
            let mut out = pack.clone();
            self.move_maps(&mut out, &mut changes.maps);
            self.move_patches(&mut out, &mut changes.patches);
            self.move_symbols(&mut out, &mut changes.symbols);
            self.move_fault_tables(&mut out, &mut changes.fault_tables);
            out.dismissed.retain_mut(|d| d.map.element_id != self.id || move_map(&mut d.map, &self.geo));
            if self.owns_regions(pack) {
                self.move_regions(&mut out);
            }
            // Hidden maps and regions move without being listed in the report.
            if changes.count() != before || out.dismissed != pack.dismissed || out.memory != pack.memory {
                out.schema_version = crate::maps::PACK_SCHEMA_VERSION;
                changes.packs.push((i, out));
            }
        }
        changes
    }

    fn move_maps(&self, pack: &mut Pack, changes: &mut Changes) {
        pack.maps.retain_mut(|map| {
            if map.element_id != self.id {
                return true;
            }
            if !move_map(map, &self.geo) {
                changes.removed.push(map.name.clone());
                return false;
            }
            if self.geo.moves() {
                changes.moved += 1;
            }
            true
        });
    }

    /// A patch moves whole or goes whole if any run loses bytes.
    fn move_patches(&self, pack: &mut Pack, changes: &mut Changes) {
        pack.patches.retain_mut(|patch| {
            if patch.element_id != self.id {
                return true;
            }
            let moved = patch.entries.iter().map(|e| {
                let end = e.address.checked_add(e.patched.len() as u64)?;
                self.geo.moved(e.address, end)
            });
            let Some(moved) = moved.collect::<Option<Vec<_>>>() else {
                changes.removed.push(patch.name.clone());
                return false;
            };
            for (entry, range) in patch.entries.iter_mut().zip(moved) {
                entry.address = range.start;
            }
            if self.geo.moves() {
                changes.moved += 1;
            }
            true
        });
    }

    /// Memory regions name no element. As in the Memory window, a pack's are of
    /// the one element its contents are on, or of the project's only element
    /// when they name none.
    fn owns_regions(&self, pack: &Pack) -> bool {
        let maps = pack.maps.iter().chain(pack.dismissed.iter().map(|d| &d.map));
        let mut ids = maps
            .map(|m| &m.element_id)
            .chain(pack.symbols.iter().map(|s| &s.element_id))
            .chain(pack.fault_tables.iter().map(|t| &t.element_id))
            .chain(pack.patches.iter().map(|p| &p.element_id))
            .filter(|id| !id.is_empty());
        match ids.next() {
            Some(first) => first == self.id && ids.all(|id| id == self.id),
            None => self.alone,
        }
    }

    /// File offsets follow the data, and each byte that stays keeps its
    /// processor address. A region with nothing left is taken out.
    fn move_regions(&self, pack: &mut Pack) {
        let Some(memory) = &mut pack.memory else { return };
        let kept = self.geo.kept();
        memory.regions.retain_mut(|region| {
            let Some(end) = region.file_offset.checked_add(region.length) else { return true };
            let start = region.file_offset.max(kept.start);
            // A region that reaches past the file loses that part only when the end is cut.
            let end = if kept.end < self.geo.old_len { end.min(kept.end) } else { end };
            if start >= end {
                return false;
            }
            let length = end - start;
            let Some(offset) = start.checked_add_signed(self.geo.front()).filter(|o| o.checked_add(length).is_some()) else {
                return false;
            };
            region.cpu_address = region.cpu_address.saturating_add(start - region.file_offset);
            region.file_offset = offset;
            region.length = length;
            true
        });
    }

    /// Remove references to cut file symbols, even on maps in other elements.
    /// RAM symbols keep their CPU addresses.
    fn move_symbols(&self, pack: &mut Pack, changes: &mut Changes) {
        let mut dropped = HashSet::new();
        pack.symbols.retain_mut(|symbol| {
            if symbol.kind != SymbolKind::File || symbol.element_id != self.id {
                return true;
            }
            let Some(range) = symbol.extent().and_then(|r| self.geo.moved(r.start as u64, r.end as u64)) else {
                changes.removed.push(symbol.name.clone());
                dropped.insert(symbol.id.clone());
                return false;
            };
            symbol.address = Some(range.start);
            if self.geo.moves() {
                changes.moved += 1;
            }
            true
        });
        if !dropped.is_empty() {
            for map in &mut pack.maps {
                if map.inputs.named().any(|(_, id)| dropped.contains(id)) {
                    map.inputs = map.inputs.mapped(|id| (!dropped.contains(id)).then(|| id.to_string()));
                }
            }
        }
    }

    /// A table moves whole or goes whole if any column loses bytes.
    fn move_fault_tables(&self, pack: &mut Pack, changes: &mut Changes) {
        pack.fault_tables.retain_mut(|table| {
            if table.element_id != self.id {
                return true;
            }
            let Some(moved) = table.moved(|a, b| self.geo.moved(a, b)) else {
                changes.removed.push(table.name.clone());
                return false;
            };
            *table = moved;
            if self.geo.moves() {
                changes.moved += 1;
            }
            true
        });
    }
}

/// Keep a map only if the values and both memory axes survive intact.
fn move_map(map: &mut MapDef, geo: &Geometry) -> bool {
    if map.occupied().iter().any(|r| geo.moved(r.start as u64, r.end as u64).is_none()) {
        return false;
    }
    map.address = geo.shift(map.address);
    for axis in [&mut map.x_axis, &mut map.y_axis] {
        if let AxisSource::Memory { address, .. } = &mut axis.source {
            *address = geo.shift(*address);
        }
    }
    map.validate(geo.new_len as usize).is_ok()
}
