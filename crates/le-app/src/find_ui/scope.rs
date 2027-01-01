//! The maps the "In maps" filter counts. Collecting them walks every map of the
//! project and, for the "Changed" filter, compares their bytes, so each
//! memory's list is kept until something it was made from changes.

use super::*;

pub(super) type Areas = Arc<[(CellLayout, Shape)]>;

/// What says the bytes a list was judged by are still the same: the image
/// revision and the Original they are compared with.
pub(super) type BytesMark<'a> = (u64, &'a str);

/// A kept list and everything it was made from.
struct Kept {
    element: Option<String>,
    session: ImageSession,
    generation: u64,
    map_where: MapWhere,
    changes: ChangeScope,
    only_open: bool,
    /// Empty unless only open maps count.
    open_maps: HashSet<(String, String)>,
    /// The revision of the ticked maps; `None` unless only they count.
    chosen: Option<u64>,
    /// `None` unless the bytes decide which maps count.
    bytes: Option<(u64, String)>,
    areas: Areas,
}

#[derive(Default)]
pub(super) struct ScopeCache {
    /// At most one list for each memory.
    kept: Vec<Kept>,
    #[cfg(test)]
    pub(super) builds: usize,
}

impl FindDialog {
    pub(super) fn by_open(&self) -> bool {
        self.map_where == MapWhere::Inside && self.only_open
    }

    /// Whether a map counts for "only inside maps", its shape aside: the shapes
    /// are applied by the search itself.
    pub(super) fn map_counts(&self, pack: &Pack, map: &MapDef, enabled: bool, working: &[u8], original: &[u8]) -> bool {
        enabled
            && (!self.by_open() || self.open_maps.contains(&(pack.pack_id.clone(), map.map_id.clone())))
            && (!self.by_chosen() || self.chosen.contains(&pack.pack_id, &map.map_id))
            && (self.map_where != MapWhere::Inside
                || self.changes == ChangeScope::All
                || map.is_changed_bytes(working, original) == (self.changes == ChangeScope::Changed))
    }

    /// The layouts of the maps that count in one memory. `mark` is `None` for
    /// a memory that is not on screen: nothing tells when its bytes change.
    pub(super) fn scoped_maps(
        &mut self,
        session: ImageSession,
        maps: &ShownMaps<'_>,
        working: &[u8],
        original: &[u8],
        mark: Option<BytesMark<'_>>,
    ) -> Areas {
        if self.map_where == MapWhere::Anywhere {
            return Areas::default();
        }
        let by_open = self.by_open();
        let chosen = self.by_chosen().then(|| self.chosen.revision());
        let by_bytes = self.map_where == MapWhere::Inside && self.changes != ChangeScope::All;
        // Without a mark for every input, collect again rather than guess.
        let generation = maps.generation.filter(|_| !by_bytes || mark.is_some());
        let bytes = mark.filter(|_| by_bytes);
        let at = self.scope.kept.iter().position(|k| k.element.as_deref() == maps.element);
        if let Some(k) = at.map(|i| &self.scope.kept[i])
            && generation == Some(k.generation)
            && k.session == session
            && k.map_where == self.map_where
            && k.changes == self.changes
            && k.only_open == self.only_open
            && (!by_open || k.open_maps == self.open_maps)
            && k.chosen == chosen
            && k.bytes.as_ref().map(|(revision, id)| (*revision, id.as_str())) == bytes
        {
            return k.areas.clone();
        }
        #[cfg(test)]
        {
            self.scope.builds += 1;
        }
        let areas: Areas = maps
            .iter()
            .filter(|&(pack, map, enabled)| self.map_counts(pack, map, enabled, working, original))
            .map(|(_, map, _)| (map.cell_layout(), map.shape()))
            .collect();
        if let Some(i) = at {
            self.scope.kept.swap_remove(i);
        }
        if let Some(generation) = generation {
            self.scope.kept.push(Kept {
                element: maps.element.map(str::to_owned),
                session,
                generation,
                map_where: self.map_where,
                changes: self.changes,
                only_open: self.only_open,
                chosen,
                open_maps: if by_open { self.open_maps.clone() } else { HashSet::new() },
                bytes: bytes.map(|(revision, id)| (revision, id.to_owned())),
                areas: areas.clone(),
            });
        }
        areas
    }
}
