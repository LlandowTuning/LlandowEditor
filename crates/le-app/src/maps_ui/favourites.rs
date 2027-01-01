//! Personal map views live in user settings, including for read-only projects.
//! Resolve them once per change to the packs, ECU identity or user preferences.

use std::collections::{BTreeMap, HashMap};

use le_core::index::keys;
use le_core::maps::{MapDef, Pack};
use le_core::project::Project;
use serde::{Deserialize, Serialize};

use crate::maps_ui::list::{MapIndex, Marks};
use eframe::egui::{self, Ui};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) enum View {
    Favourites,
    Simple,
    #[default]
    #[serde(other)]
    All,
}

impl View {
    pub(super) fn show(&mut self, ui: &mut Ui, scope: &str) {
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = 2.0;
            for (view, label, help) in [
                (Self::All, "All", "Include favourites and advanced maps."),
                (Self::Favourites, "Favourites", "Only pinned maps. Right-click a map in the editor to pin it."),
                (Self::Simple, "Simple", "Hide advanced maps. Right-click a map in the editor to mark it as advanced."),
            ] {
                ui.selectable_value(self, view, egui::RichText::new(label).size(12.0)).on_hover_text(format!("{help}\n{scope}"));
            }
        });
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct MapPreferences {
    families: BTreeMap<String, Family>,
    #[serde(skip)]
    revision: u64,
}

impl MapPreferences {
    pub(crate) fn revision(&self) -> u64 {
        self.revision
    }

    fn change(&mut self, key: &str) -> &mut Family {
        self.revision = self.revision.wrapping_add(1);
        self.families.entry(key.to_owned()).or_default()
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
struct Family {
    restrict_advanced: bool,
    view: View,
    tags: Vec<Tag>,
}

/// Pack and map IDs are stable when a definition is renamed. Other projects
/// can assign completely new IDs and move the same map to another address.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Tag {
    project_id: String,
    pack_id: String,
    map_id: String,
    /// Exact (pack, map) pairs on either side of a move, scoped to its project.
    /// Undo and redo restore the packs without rewriting personal settings.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    moves: BTreeMap<String, Vec<(String, String)>>,
    key: MapKey,
    pack: String,
    folder: String,
    address: u64,
    favourite: bool,
    advanced: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
enum MapKey {
    Symbol(String),
    Name(String, String, u32, u32),
}

fn normal(text: &str) -> String {
    text.trim().to_lowercase()
}

impl MapKey {
    fn of(map: &MapDef) -> Self {
        if map.symbol.trim().is_empty() {
            Self::Name(normal(&map.name), normal(&map.unit), map.rows, map.columns)
        } else {
            Self::Symbol(normal(&map.symbol))
        }
    }
}

/// A family from the matched ECU has precedence over its particular model.
/// Never share "unknown" favourites between unrelated projects.
struct Scope {
    key: String,
    label: String,
    project: String,
    element: usize,
    identity: Option<String>,
    maker: Option<String>,
    model: Option<String>,
}

impl Scope {
    fn new(project: &Project) -> Self {
        let manifest = project.manifest();
        let identity = project.identity();
        let ecu = le_core::ltdef::target_of(manifest, &manifest.elements[0].element_id, identity.as_ref()).unwrap().ecu;
        let family = if ecu.family.is_empty() { &ecu.model } else { &ecu.family };
        let (key, label) = if family.is_empty() {
            (format!("project:{}", manifest.project_id), "This project only · ECU family unknown".to_owned())
        } else {
            let maker = normal(&ecu.maker);
            let name = format!("{} {family}", ecu.maker);
            (format!("ecu:{}:{maker}:{}", maker.len(), normal(family)), format!("Saved for {}", name.trim()))
        };
        Self {
            key,
            label,
            project: manifest.project_id.clone(),
            element: project.active_index(),
            identity: project.identity_fingerprint().map(str::to_owned),
            maker: manifest.properties.get(keys::ECU_MAKER).cloned(),
            model: manifest.properties.get(keys::ECU_MODEL).cloned(),
        }
    }

    fn current(&self, project: &Project) -> bool {
        let manifest = project.manifest();
        self.project == manifest.project_id
            && self.element == project.active_index()
            && self.identity.as_deref() == project.identity_fingerprint()
            && self.maker.as_ref() == manifest.properties.get(keys::ECU_MAKER)
            && self.model.as_ref() == manifest.properties.get(keys::ECU_MODEL)
    }
}

#[derive(Default)]
pub(crate) struct PersonalMaps {
    scope: Option<Scope>,
    generation: u64,
    revision: u64,
    tags: HashMap<MapIndex, (usize, Marks)>,
}

impl PersonalMaps {
    /// Compare only lists enabled packs. Resolve ambiguous tags against all
    /// packs first so disabling one cannot silently move a pin to another.
    pub(crate) fn prepare(&mut self, project: &Project, prefs: &MapPreferences, enabled_only: bool) -> bool {
        if !self.scope.as_ref().is_some_and(|scope| scope.current(project)) {
            self.scope = Some(Scope::new(project));
        } else if self.generation == project.pack_generation() && self.revision == prefs.revision {
            return false;
        }
        self.generation = project.pack_generation();
        self.revision = prefs.revision;
        self.tags.clear();
        let scope = self.scope.as_ref().unwrap();
        if let Some(family) = prefs.families.get(&scope.key).filter(|f| !f.tags.is_empty()) {
            self.tags = resolve(project, &family.tags, enabled_only);
        }
        true
    }

    fn restricted(&self, prefs: &MapPreferences) -> bool {
        self.scope.as_ref().and_then(|s| prefs.families.get(&s.key)).is_some_and(|f| f.restrict_advanced)
    }

    pub(super) fn restriction_control(&self, ui: &mut Ui, prefs: &mut MapPreferences) {
        let mut restricted = self.restricted(prefs);
        if ui.checkbox(&mut restricted,"Protect advanced maps")
            .on_hover_text(format!("{}\nBlock grid writes to advanced maps and their stored axes in this editor, including raw edits, paste, batch, undo and redo. Visibility is independent. This preference is not access control.",self.label()))
            .changed() && let Some(scope)=&self.scope {
            prefs.change(&scope.key).restrict_advanced=restricted;
        }
    }

    pub(super) fn view(&self, prefs: &MapPreferences) -> View {
        self.scope.as_ref().and_then(|s| prefs.families.get(&s.key)).map(|f| f.view).unwrap_or_default()
    }

    pub(super) fn set_view(&self, prefs: &mut MapPreferences, view: View) {
        if let Some(scope) = &self.scope
            && view != self.view(prefs)
        {
            prefs.change(&scope.key).view = view;
        }
    }

    pub(super) fn label(&self) -> &str {
        self.scope.as_ref().map_or("", |s| s.label.as_str())
    }

    pub(crate) fn marks(&self, index: MapIndex) -> Marks {
        self.tags.get(&index).map(|&(_, m)| m).unwrap_or_default()
    }

    pub(super) fn keeps(&self, view: View, index: MapIndex) -> bool {
        match view {
            View::All => true,
            View::Favourites => self.marks(index).favourite,
            View::Simple => !self.marks(index).advanced,
        }
    }

    pub(super) fn menu(&self, ui: &mut Ui, prefs: &mut MapPreferences, index: MapIndex, pack: &Pack) {
        let marks = self.marks(index);
        let pin = if marks.favourite { "Unpin favourite" } else { "Pin to favourites" };
        let advanced = if marks.advanced { "Show in simple view" } else { "Mark as advanced" };
        if ui.button(pin).on_hover_text(self.label()).clicked() {
            self.update(prefs, index, pack, !marks.favourite, marks.advanced);
        }
        if ui.button(advanced).on_hover_text(format!("Advanced maps are hidden in Simple view.\n{}", self.label())).clicked() {
            self.update(prefs, index, pack, marks.favourite, !marks.advanced);
        }
    }

    fn update(&self, prefs: &mut MapPreferences, index: MapIndex, pack: &Pack, favourite: bool, advanced: bool) {
        let Some(scope) = &self.scope else { return };
        let tags = &mut prefs.change(&scope.key).tags;
        if let Some(&(i, _)) = self.tags.get(&index) {
            if favourite || advanced {
                tags[i].favourite = favourite;
                tags[i].advanced = advanced;
            } else {
                tags.remove(i);
            }
        } else {
            let map = &pack.maps[index.1];
            tags.push(Tag {
                project_id: scope.project.clone(),
                pack_id: pack.pack_id.clone(),
                map_id: map.map_id.clone(),
                moves: BTreeMap::new(),
                key: MapKey::of(map),
                pack: normal(&pack.name),
                folder: normal(&map.folder),
                address: map.address,
                favourite,
                advanced,
            });
        }
    }

    /// Use the resolved source row, even when the tag came from a family match.
    /// A conflicting ID in the destination pack makes the new map ID different.
    pub(super) fn remember_move(&self, prefs: &mut MapPreferences, source: MapIndex, from: (String, String), to: (String, String)) {
        let (Some(scope), Some(&(i, _))) = (&self.scope, self.tags.get(&source)) else { return };
        let locations = prefs.change(&scope.key).tags[i].moves.entry(scope.project.clone()).or_default();
        for pair in [from, to] {
            if !locations.contains(&pair) {
                locations.push(pair);
            }
        }
    }
}

fn resolve(project: &Project, tags: &[Tag], enabled_only: bool) -> HashMap<MapIndex, (usize, Marks)> {
    fn unique(mut rows: impl Iterator<Item = MapIndex>) -> Option<MapIndex> {
        let first = rows.next()?;
        rows.next().is_none().then_some(first)
    }

    let packs: Vec<_> = project.pack_list().collect();
    let mut exact = HashMap::new();
    let project_id = &project.manifest().project_id;
    // Older preferences did not record moves. Match the local ID and address
    // independently of a changed name, symbol, unit or shape.
    let mut local: HashMap<_, Vec<_>> =
        tags.iter().filter(|t| &t.project_id == project_id).map(|t| ((&t.map_id, t.address), Vec::new())).collect();
    let mut candidates: HashMap<_, Vec<_>> = tags.iter().map(|t| (&t.key, Vec::new())).collect();
    let mut visible_pack = Vec::new();
    let mut visible = 0;
    let element = &project.active_element().element_id;
    for (pi, (pack, enabled)) in packs.iter().enumerate() {
        visible_pack.push(visible);
        visible += usize::from(!enabled_only || *enabled);
        for (mi, map) in pack.maps.iter().enumerate().filter(|(_, m)| &m.element_id == element) {
            exact.insert((&pack.pack_id, &map.map_id), (pi, mi));
            if let Some(matches) = local.get_mut(&(&map.map_id, map.address)) {
                matches.push((pi, mi));
            }
            if let Some(matches) = candidates.get_mut(&MapKey::of(map)) {
                matches.push((pi, mi));
            }
        }
    }
    let mut result = HashMap::new();
    for (i, tag) in tags.iter().enumerate() {
        let possible = &candidates[&tag.key];
        let found =
            if let Some(locations) = tag.moves.get(project_id) {
                unique(locations.iter().filter_map(|(p, m)| exact.get(&(p, m)).copied()))
            } else if &tag.project_id == project_id {
                exact.get(&(&tag.pack_id, &tag.map_id)).copied().or_else(|| unique(local[&(&tag.map_id, tag.address)].iter().copied()))
            } else {
                // A repeated symbol may refer to different code banks. Prefer an
                // unambiguous location, then a unique matching pack and folder.
                match possible.as_slice() {
                    [only] => Some(*only),
                    _ => unique(possible.iter().copied().filter(|&(pi, mi)| packs[pi].0.maps[mi].address == tag.address)).or_else(|| {
                        unique(possible.iter().copied().filter(|&(pi, mi)| {
                            normal(&packs[pi].0.name) == tag.pack && normal(&packs[pi].0.maps[mi].folder) == tag.folder
                        }))
                    }),
                }
            };
        if let Some((pi, mi)) = found
            && (!enabled_only || packs[pi].1)
        {
            result.insert((visible_pack[pi], mi), (i, Marks { favourite: tag.favourite, advanced: tag.advanced, ..Default::default() }));
        }
    }
    result
}

/// This is a personal editing aid, independent of the list's visibility filter.
/// Keep it on the document grid so dialogs and linked editors use the same
/// active-memory guard even when the map panel is closed.
#[derive(Default)]
pub(crate) struct AdvancedGuard {
    personal: PersonalMaps,
    ranges: Vec<std::ops::Range<usize>>,
    /// Why no byte of the working copy may change: it sits on a version that
    /// is built from its parts. Said here, before an edit is shown as made.
    locked: Option<&'static str>,
}
impl AdvancedGuard {
    pub(crate) fn refresh(&mut self, project: Option<&Project>, prefs: &MapPreferences) {
        self.locked = project.and_then(Project::edit_lock);
        let Some(p) = project else {
            if self.personal.scope.is_some() {
                *self = Self::default();
            }
            return;
        };
        let element = &p.active_element().element_id;
        if !self.personal.prepare(p, prefs, false) {
            return;
        }
        self.ranges.clear();
        if !self.personal.restricted(prefs) {
            return;
        }
        let mut ranges = vec![];
        for (pi, (pack, _)) in p.pack_list().enumerate() {
            for (mi, m) in pack.maps.iter().enumerate() {
                if m.element_id != *element || !self.personal.marks((pi, mi)).advanced {
                    continue;
                }
                if m.validate(p.working(p.active_index()).map_or(0, <[u8]>::len)).is_err() {
                    // Don't try to enumerate an invalid strided layout.
                    self.ranges = std::iter::once(0..usize::MAX).collect();
                    return;
                }
                ranges.extend(m.cell_layout().ranges());
                for dir in [le_core::maps::AxisDir::X, le_core::maps::AxisDir::Y] {
                    ranges.extend(m.axis_ranges(dir));
                }
            }
        }
        self.ranges = le_core::selection::merge(ranges);
    }
    pub(crate) fn check(&self, patches: &[le_core::edit::Patch]) -> Result<(), String> {
        if let Some(why) = self.locked
            && patches.iter().any(|patch| patch.before != patch.after)
        {
            return Err(why.to_owned());
        }
        if self.ranges.is_empty() {
            return Ok(());
        }
        for patch in patches {
            let end = patch.offset.saturating_add(patch.after.len());
            let i = self.ranges.partition_point(|r| r.end <= patch.offset);
            for r in self.ranges[i..].iter().take_while(|r| r.start < end) {
                let lo = r.start.max(patch.offset) - patch.offset;
                let hi = r.end.min(end) - patch.offset;
                if patch.before.get(lo..hi) != patch.after.get(lo..hi) {
                    return Err(format!(
                        "Edit blocked at {:X}h. Advanced maps and their axes are protected in the map list.",
                        patch.offset + lo
                    ));
                }
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod guard_tests {
    use super::*;
    use le_core::{
        DataMode,
        edit::Proposal,
        maps::{AxisSource, Origin},
    };

    #[test]
    fn legacy_protection_follows_a_moved_and_renamed_map_by_local_id_and_address() {
        let dir = tempfile::tempdir().unwrap();
        let mut p = Project::create(&dir.path().join("moved.ltproj"), "Moved", vec![1; 32]).unwrap();
        let mut pack = Pack::new("Original", Origin::User);
        let map = MapDef::new("Advanced", &p.active_element().element_id, 2, 2, 1, DataMode::U8);
        pack.maps.push(map.clone());
        p.save_pack(pack.clone()).unwrap();
        let mut prefs = MapPreferences::default();
        let mut personal = PersonalMaps::default();
        personal.prepare(&p, &prefs, false);
        personal.update(&mut prefs, (0, 0), &pack, true, true);
        prefs.change(&personal.scope.as_ref().unwrap().key).restrict_advanced = true;
        let json = serde_json::to_string(&prefs).unwrap();
        assert!(!json.contains("\"moves\""));
        let prefs = serde_json::from_str(&json).unwrap();
        let to = Pack::new("Reviewed", Origin::User);
        for changed in crate::maps_ui::list::move_map(&pack, &map.map_id, &to, "") {
            p.save_pack(changed).unwrap();
        }
        let mut renamed = p.pack(&to.pack_id).unwrap().clone();
        renamed.maps[0].name = "Renamed".into();
        p.save_pack(renamed).unwrap();
        let mut g = crate::app::session::project_grid(&p, 1.);
        g.advanced.refresh(Some(&p), &prefs);
        assert!(g.advanced.personal.marks((1, 0)).favourite);
        g.move_cursor(2, false);
        g.run_op(le_core::edit::Op::SetRaw(4), le_core::edit::Source::Current);
        assert_eq!(g.image.data()[2], 1);
    }

    #[test]
    fn blocked_hex_typing_stops_the_batch_at_the_last_protected_byte() {
        let dir = tempfile::tempdir().unwrap();
        let mut p = Project::create(&dir.path().join("typed.ltproj"), "Typed", vec![1; 32]).unwrap();
        let mut pack = Pack::new("User", Origin::User);
        pack.maps.push(MapDef::new("Advanced", &p.active_element().element_id, 2, 2, 1, DataMode::U8));
        p.save_pack(pack.clone()).unwrap();
        let mut prefs = MapPreferences::default();
        let mut personal = PersonalMaps::default();
        personal.prepare(&p, &prefs, false);
        personal.update(&mut prefs, (0, 0), &pack, false, true);
        prefs.change(&personal.scope.as_ref().unwrap().key).restrict_advanced = true;
        let mut grid = crate::app::session::project_grid(&p, 1.);
        grid.advanced.refresh(Some(&p), &prefs);
        grid.set_mode(DataMode::U8);
        grid.editing = true;
        let mut h = egui_kittest::Harness::builder().build_ui_state(|ui, g: &mut crate::grid::HexGrid| g.handle_keys(ui), grid);
        // Even a matching 01 after a refused digit must not advance into the next byte.
        for batch in ["ABCD", "A01CD", "021CD"] {
            h.state_mut().move_cursor(3, false);
            h.event(egui::Event::Text(batch.into()));
            h.run();
            assert_eq!(h.state().cursor, 3, "{batch}");
            assert_eq!(h.state().image.data(), [1; 32], "{batch}");
            assert!(h.state().note.as_deref().is_some_and(|n| n.contains("Edit blocked")));
            assert!(!h.state().changes.can_undo());
        }
        h.state_mut().move_cursor(4, false);
        h.event(egui::Event::Text("01CD".into()));
        h.run();
        assert_eq!(h.state().cursor, 6);
        assert_eq!(&h.state().image.data()[4..6], &[1, 0xCD]);
        assert_eq!(h.state().changes.len(), 1);
    }

    #[test]
    fn advanced_is_visible_but_protected_in_scalar_paste_and_mixed_batch_edits() {
        let dir = tempfile::tempdir().unwrap();
        let mut p = Project::create(&dir.path().join("protected.ltproj"), "Protected", vec![1; 32]).unwrap();
        let mut pack = Pack::new("User", Origin::User);
        let mut m = MapDef::new("Advanced", &p.active_element().element_id, 2, 2, 1, DataMode::U8);
        m.x_axis.source = AxisSource::Memory { address: 12, storage: DataMode::U8, signed: false, factor: 1., offset: 0., formula: None };
        pack.maps.push(m.clone());
        p.save_pack(pack.clone()).unwrap();
        let mut g = crate::app::session::project_grid(&p, 1.);
        let mut prefs = MapPreferences::default();
        let mut personal = PersonalMaps::default();
        personal.prepare(&p, &prefs, false);
        personal.update(&mut prefs, (0, 0), &pack, false, true);
        prefs.change(&personal.scope.as_ref().unwrap().key).restrict_advanced = true;
        personal.prepare(&p, &prefs, false);
        assert!(personal.keeps(View::All, (0, 0)));
        assert!(!personal.keeps(View::Simple, (0, 0)));
        g.advanced.refresh(Some(&p), &prefs);
        g.move_cursor(2, false);
        g.run_op(le_core::edit::Op::SetRaw(97), le_core::edit::Source::Current);
        g.move_cursor(20, false);
        g.repeat();
        assert_eq!(g.image.data()[20], 1, "the rejected command must not be repeatable elsewhere");
        let scalar = m.propose(&g.image, [(0, 0)], &le_core::edit::Op::Set(4.)).unwrap();
        g.commit(scalar);
        for (at, values) in [(2, vec![2, 2]), (0, vec![2; 4]), (13, vec![8])] {
            g.commit(Proposal::bytes(&g.image, at, &values, "paste").unwrap());
        }
        assert_eq!(g.image.data(), [1; 32]);
        assert!(!g.changes.can_undo());
        g.commit(Proposal::bytes(&g.image, 0, &[2, 1, 1], "unrelated").unwrap());
        assert_eq!(g.image.data()[0], 2);
        prefs.change(&personal.scope.as_ref().unwrap().key).restrict_advanced = false;
        g.advanced.refresh(Some(&p), &prefs);
        g.commit(Proposal::bytes(&g.image, 2, &[9], "permitted").unwrap());
        assert_eq!(g.image.data()[2], 9);
        prefs.change(&personal.scope.as_ref().unwrap().key).restrict_advanced = true;
        g.advanced.refresh(Some(&p), &prefs);
        g.undo();
        assert_eq!(g.image.data()[2], 9);
    }
}
