//! Carrying out the Transfer values box (`compare/link/transfer.rs`) between
//! two linked windows.
//!
//! The link only knows grids and map definitions as bytes; making a map's
//! definition in the receiving *project* needs the windows (a project may be
//! parked while its window is idle, see `acquire` and `park`). So the box's OK,
//! and a click on the map copy arrow with Shift, end here:
//!
//! 1. with **Transfer map structure** ticked, between two separate projects,
//!    and where the receiving project has no map at the shifted place, the
//!    definition is made there (`copy_map_info`, create-only). An existing
//!    definition is never changed by this step;
//! 2. with values wanted, `Link::transfer_apply` writes them into the
//!    receiving window's grid.
//!
//! The Compare window supplies map IDs for both its arrows and its map lists
//! (`TransferBox::picks`): [`Windows::apply_transfer_maps`] does the
//! same two steps for every map in the selection:
//!
//! 1. each selected map is matched to the map that starts at its shifted
//!    address in the receiving project (`compare::link::map_state::pair_up`);
//! 2. the ones with no partner get their definition made there when
//!    **Transfer map structure** is ticked (all of them in one pack change, so
//!    one map undo step), never touching a definition that exists (a map set
//!    that is switched off counts as existing: its map is not copied over);
//! 3. the values of every map that has (or now has) a partner are written by
//!    `Link::transfer_maps` as **one** undo step of the receiving
//!    hex view. Maps with no partner, several partners or an incompatible
//!    partner are skipped; the note counts them and names the first few with
//!    their reasons. With "Transfer nothing" only step 2 happens.
//!
//! Undo: the definition is one step of the receiving project's map history,
//! the values one step of its hex view's history, so a transfer that does both
//! is **two** undo steps in the receiving window (each is one step by itself).
//! Between two versions of one project nothing is made: they share their maps.
//! The note says what happened ("Map created in B and 64 values copied").

use super::*;
use crate::compare::link::map_state::{self, Why, describe_skipped};
use crate::compare::maps::enabled_maps_for;
use le_core::maps::MapDef;

/// The copy of `source`'s definition for the project that has none at the
/// shifted place: a new ID, the address moved by `shift`, axis addresses in
/// the file moved with it, the folder kept or cleared. `None` when it would
/// not fit in a file of `len` bytes. Pure, so it is tested without windows.
pub(super) fn place_copy(
    source: &le_core::maps::MapDef,
    shift: i64,
    len: i64,
    element_id: &str,
    keep_folder: bool,
) -> Option<le_core::maps::MapDef> {
    use le_core::maps::AxisSource;
    let at = source.address as i64 + shift;
    let mut map = source.clone();
    if !keep_folder {
        map.folder.clear();
    }
    map.map_id = le_core::maps::new_id();
    map.address = at.max(0) as u64;
    map.potential = false;
    map.element_id = element_id.to_owned();
    let mut inside = at >= 0 && map.extent().end as i64 <= len;
    for axis in [&mut map.x_axis, &mut map.y_axis] {
        if let AxisSource::Memory { address, .. } = &mut axis.source {
            let moved = *address as i64 + shift;
            inside &= moved >= 0 && moved < len;
            *address = moved.max(0) as u64;
        }
    }
    inside.then_some(map)
}

/// What making definitions in the receiving project came to.
#[derive(Default)]
struct Created {
    /// The receiving window's name, for the note.
    title: String,
    /// Names of the maps whose definitions were made.
    made: Vec<String>,
    /// Maps whose definitions could not be made, with the reason.
    failed: Vec<(String, String)>,
}

/// The note of a transfer of selected maps: what was created, what the value
/// transfer said, and (when no values were written) the maps left out.
/// `left_out` is `(name, reason)`; the value transfer has already counted
/// and named them when it ran. Pure.
fn transfer_summary(
    created: &Created,
    values_wanted: bool,
    values: Option<&Result<String, String>>,
    left_out: &[(String, String)],
) -> String {
    let mut parts: Vec<String> = Vec::new();
    if !created.made.is_empty() {
        let n = created.made.len();
        parts.push(format!("{n} map{} created in {}", if n == 1 { "" } else { "s" }, created.title));
    }
    match values {
        Some(Ok(note)) => parts.push(note.clone()),
        Some(Err(e)) => parts.push(format!("Map copy stopped. {e}")),
        None => {
            if values_wanted {
                parts.push("No values were written".to_string());
            }
            let skipped = describe_skipped(left_out);
            if !skipped.is_empty() {
                parts.push(skipped);
            }
        }
    }
    if parts.is_empty() {
        return "Nothing to transfer: the structure is already there".to_string();
    }
    let mut note = parts.iter().map(|p| p.trim_end_matches('.')).collect::<Vec<_>>().join(". ");
    note.push('.');
    note
}

impl Windows {
    /// Does `to`'s project have a map where the one under `from`'s cursor goes?
    /// `None` when there is no map under the cursor, or it cannot be read.
    fn map_there(&self, from: u64, to: u64, from_side: usize, shift: i64) -> Option<bool> {
        let grid = self.grid_of(from)?;
        let (cursor, width) = (grid.cursor, grid.view.mode.width());
        let label = grid.map_labels.iter().filter(|l| l.contains(cursor)).min_by_key(|l| l.range.len())?;
        let shift = self.tools.as_ref().and_then(|t| t.map_under(from_side, cursor, width)).map_or(shift, |(_, s, _)| s);
        let owner = self.shadow.as_ref().map(|s| s.owner);
        let source = project_of(&self.projects, &self.first, &self.others, owner, from)?.pack(&label.pack_id)?.map(&label.map_id)?;
        let at = source.address as i64 + shift;
        let project = project_of(&self.projects, &self.first, &self.others, owner, to)?;
        let element = &project.active_element().element_id;
        Some(project.pack_list().any(|(p, _)| p.maps.iter().any(|m| &m.element_id == element && m.address as i64 == at)))
    }

    /// The Transfer values box's OK, or a click with Shift: make the map's
    /// definition in the receiving project where it has none (between two
    /// separate projects, when asked), then write the values. The definition and
    /// the values are two undo steps in the receiving window: the definition is
    /// kept with the project's maps, the values with the hex view's edits.
    pub(super) fn apply_transfer(&mut self, into: usize, settings: crate::compare::link::TransferSettings) {
        let Some(link) = self.link.as_mut() else { return };
        let Some(open) = link.dialog.take() else { return };
        link.dialog_at = None;
        link.copied = None;
        let (from, to) = (link.windows[1 - into], link.windows[into]);
        let shift = link.shift(1 - into);
        // Recheck the editor's own access before creating any definitions.
        // A saved side can share a writable project with the other editor.
        let Some(panes) = Self::panes(&mut self.first, self.first_hovered, &mut self.others, self.shadow.as_mut(), link.windows) else {
            return;
        };
        if !panes[into].writable {
            link.note = Some(format!("{} is read-only, so nothing can be copied into it.", panes[into].title));
            return;
        }
        let owner = self.shadow.as_ref().map(|s| s.owner);
        let [Some(a), Some(b)] = link.windows.map(|id| project_of(&self.projects, &self.first, &self.others, owner, id)) else { return };
        let [Some(ga), Some(gb)] = link.windows.map(|id| linked_grid(&self.first, &self.others, self.shadow.as_ref(), id)) else { return };
        if open.into != into || !open.still_current(link, [a, b], [ga, gb], self.tools.as_ref()) {
            link.note = Some("Transfer stopped. The files, maps or alignment changed. Review the transfer again.".into());
            return;
        }
        if !open.picks.is_empty() {
            self.apply_transfer_maps(into, settings, &open.picks);
            return;
        }
        link.settings = settings.clone();
        link.bind_copy([a, b], self.tools.is_none());
        let separate = link.separate;
        let mut made = None;
        if settings.structure && separate && to != SHADOW {
            if !self.acquire(to) {
                return;
            }
            if self.map_there(from, to, 1 - into, shift) == Some(false) {
                let note = self.copy_map_info(from, to, 1 - into, shift, Some(settings.folder));
                if self.map_there(from, to, 1 - into, shift) == Some(true) {
                    made = self.app(to).map(|app| name_of(app));
                } else {
                    self.park(to);
                    if let Some(link) = self.link.as_mut() {
                        link.note = Some(note);
                    }
                    return;
                }
            }
            if let Some(app) = self.app(to) {
                app.collect_map_history();
                // The new definitions are part of what a coverage review is
                // tied to: one made from before them would be called stale.
                app.tools.checksums.refresh(&mut app.grid, app.project.as_ref(), app.plugins.providers());
            }
            self.park(to);
        }
        let mut note = None;
        if settings.values {
            let Some(link) = self.link.as_mut() else { return };
            let owner = self.shadow.as_ref().map(|s| s.owner);
            let [Some(a), Some(b)] = link.windows.map(|id| project_of(&self.projects, &self.first, &self.others, owner, id)) else {
                return;
            };
            link.registry = self.first.plugins.services().checksum_registry();
            link.bind_copy([a, b], self.tools.is_none());
            if let Some(tools) = &mut self.tools {
                tools.refresh_projects(link, [a, b]);
            }
            if let Some(panes) = Self::panes(&mut self.first, self.first_hovered, &mut self.others, self.shadow.as_mut(), link.windows) {
                link.transfer_apply(1 - into, &settings, panes, self.tools.as_ref());
            }
            note = link.note.clone();
        }
        let Some(link) = self.link.as_mut() else { return };
        link.note = match (made, note, link.copied) {
            (Some(title), _, Some(n)) if n > 0 => Some(format!("Map created in {title} and {n} values copied")),
            // First: the names in the note can hold any word.
            (Some(title), Some(n), _) if link.waits_for_review() => Some(format!("Map created in {title}. {n}")),
            (Some(title), Some(n), _) if n.contains("stopped") => {
                Some(format!("Map created in {title}, but its values were not copied. {n}"))
            }
            (Some(title), _, _) if settings.values => Some(format!("Map created in {title}; its values were already the same")),
            (Some(title), _, _) => Some(format!("Map created in {title}")),
            (None, note, _) => note.or_else(|| Some("Nothing to transfer: the structure is already there".into())),
        };
    }

    /// The Transfer selected maps box's OK (or a click with Shift): see the
    /// module notes. `picks` are the IDs of the selected maps in the project
    /// of the side copied from, in list order.
    fn apply_transfer_maps(&mut self, into: usize, settings: crate::compare::link::TransferSettings, picks: &[String]) {
        let Some(link) = self.link.as_mut() else { return };
        link.dialog_at = None;
        link.settings = settings.clone();
        link.copied = None;
        let (from, to) = (link.windows[1 - into], link.windows[into]);
        let shift = link.shift(1 - into);
        let separate = link.separate;
        let owner = self.shadow.as_ref().map(|s| s.owner);
        let (Some(source_project), Some(target_project)) = (
            project_of(&self.projects, &self.first, &self.others, owner, from),
            project_of(&self.projects, &self.first, &self.others, owner, to),
        ) else {
            return;
        };
        if !target_project.is_writable() || to == SHADOW {
            let title = self.app(to).map(|a| name_of(a)).unwrap_or_default();
            if let Some(link) = self.link.as_mut() {
                link.note = Some(format!("{title} is read-only, so nothing can be copied into it."));
            }
            return;
        }
        // The selected maps, as the list showed them (enabled maps of the shown element).
        let elements = [from, to].map(|id| linked_grid(&self.first, &self.others, self.shadow.as_ref(), id).map_or(0, |g| g.element_index));
        let source_maps = enabled_maps_for(source_project, elements[0]);
        let mut donors = Vec::with_capacity(picks.len());
        for id in picks {
            let mut candidates = source_maps.iter().filter(|map| &map.map_id == id);
            if let Some(map) = candidates.next() {
                if candidates.next().is_some() {
                    link.note = Some("Transfer stopped. Multiple source definitions have the same map ID.".into());
                    return;
                }
                donors.push(map.clone());
            }
        }
        let mut left_out: Vec<(String, String)> = Vec::new();
        if donors.len() < picks.len() {
            let gone = picks.len() - donors.len();
            left_out.push((format!("{gone} map{}", if gone == 1 { "" } else { "s" }), "no longer in the list".to_string()));
        }
        let mut pairing = map_state::pair_up(&donors, &enabled_maps_for(target_project, elements[1]), shift);

        // Step 2: make the definitions the target lacks, when asked.
        let mut created = Created::default();
        let lacking: Vec<String> = pairing.unpaired.iter().filter(|u| u.why == Why::NoMapThere).map(|u| u.map_id.clone()).collect();
        let structure = settings.structure && separate;
        if structure && !lacking.is_empty() && self.acquire(to) {
            created = self.create_definitions(from, to, &lacking, shift, settings.folder);
            // Into the undo history now, so that the values written next are the step on top.
            if let Some(app) = self.app(to) {
                app.collect_map_history();
                // The new definitions are part of what a coverage review is
                // tied to: one made from before them would be called stale.
                app.tools.checksums.refresh(&mut app.grid, app.project.as_ref(), app.plugins.providers());
            }
            self.park(to);
            let owner = self.shadow.as_ref().map(|s| s.owner);
            if let Some(target_project) = project_of(&self.projects, &self.first, &self.others, owner, to) {
                pairing = map_state::pair_up(&donors, &enabled_maps_for(target_project, elements[1]), shift);
            }
        }
        // Whatever is still unpaired is skipped, with the reason that fits it.
        for u in &pairing.unpaired {
            let why = created
                .failed
                .iter()
                .find(|(name, _)| *name == u.name)
                .map_or_else(|| u.why.text(structure).to_string(), |(_, why)| why.clone());
            left_out.push((u.name.clone(), why));
        }

        // Step 3: the values, as one undo step in the receiving window.
        let mut values = None;
        if settings.values && !pairing.pairs.is_empty() {
            let Some(link) = self.link.as_mut() else { return };
            let owner = self.shadow.as_ref().map(|s| s.owner);
            let [Some(a), Some(b)] = link.windows.map(|id| project_of(&self.projects, &self.first, &self.others, owner, id)) else {
                return;
            };
            link.registry = self.first.plugins.services().checksum_registry();
            link.bind_copy([a, b], self.tools.is_none());
            if let Some(tools) = &mut self.tools {
                tools.refresh_projects(link, [a, b]);
            }
            if let Some(mut panes) = Self::panes(&mut self.first, self.first_hovered, &mut self.others, self.shadow.as_mut(), link.windows)
            {
                values = Some(link.transfer_maps(1 - into, &pairing.pairs, &left_out, &settings, &mut panes, self.tools.as_ref()));
            }
        }
        let Some(link) = self.link.as_mut() else { return };
        link.note = Some(transfer_summary(&created, settings.values, values.as_ref(), &left_out));
    }

    /// Make, in `to`'s project, the definitions of the maps `ids` of `from`'s
    /// project (create-only). One pack change, so one undo step of the
    /// receiving project's map history. A map is not made where the project
    /// already has one at that address in any map set, switched on or off.
    fn create_definitions(&mut self, from: u64, to: u64, ids: &[String], shift: i64, keep_folder: bool) -> Created {
        use le_core::maps::{Origin, Pack};
        let mut out = Created::default();
        let owner = self.shadow.as_ref().map(|s| s.owner);
        // The definitions, each with the value tables and symbols of its own pack.
        let mut sources: Vec<(MapDef, Pack)> = Vec::new();
        if let Some(project) = project_of(&self.projects, &self.first, &self.others, owner, from)
            && let Some(grid) = self.grid_of(from)
            && let Some(element) = project.manifest().elements.get(grid.element_index)
        {
            for id in ids {
                let found = project.pack_list().filter(|(_, enabled)| *enabled).find_map(|(p, _)| {
                    p.maps.iter().find(|m| m.map_id == *id && m.element_id == element.element_id).map(|m| {
                        let mut tables = Pack::new("", Origin::User);
                        tables.value_tables = p.value_tables.clone();
                        tables.symbols = p.symbols.clone();
                        (m.clone(), tables)
                    })
                });
                sources.extend(found);
            }
        }
        let Some(app) = self.app(to) else { return out };
        out.title = name_of(app);
        let len = app.grid.image.len() as i64;
        let Some(project) = app.project.as_mut().filter(|p| p.is_writable()) else {
            let why = format!("{} is read-only", out.title);
            out.failed = sources.into_iter().map(|(m, _)| (m.name, why.clone())).collect();
            return out;
        };
        let element = project.active_element().element_id.clone();
        let mut taken: std::collections::HashSet<i64> =
            project.pack_list().flat_map(|(p, _)| p.maps.iter()).filter(|m| m.element_id == element).map(|m| m.address as i64).collect();
        // A pack that is switched off shows nothing and takes no values.
        let before = project.pack_list().find(|(p, on)| *on && p.origin == Origin::User).map(|(p, _)| p.clone());
        let mut after = before.clone().unwrap_or_else(|| Pack::new("Copied maps", Origin::User));
        for (source, tables) in sources {
            let at = source.address as i64 + shift;
            if !taken.insert(at) {
                out.failed.push((source.name, "a map set of that project already has a map at that address".to_string()));
                continue;
            }
            let Some(map) = place_copy(&source, shift, len, &element, keep_folder) else {
                out.failed.push((source.name, format!("does not fit in {} at this offset", out.title)));
                continue;
            };
            if !map.folder.is_empty() && !after.folders.contains(&map.folder) {
                after.folders.push(map.folder.clone());
            }
            out.made.push(map.name.clone());
            // The value table the map names comes with it.
            let mut copy = [map];
            after.adopt_references(&tables, &mut copy);
            let [map] = copy;
            after.maps.push(map);
        }
        if out.made.is_empty() {
            return out;
        }
        app.maps.problem = None;
        if !app.maps.put_back(project, vec![(after.pack_id.clone(), Some(after.clone()))], None) {
            let why = app.maps.problem.clone().unwrap_or_else(|| "the copied maps could not be saved".into());
            out.failed.extend(std::mem::take(&mut out.made).into_iter().map(|name| (name, why.clone())));
            return out;
        }
        let label = match out.made.as_slice() {
            [one] => format!("copy map {one}"),
            many => format!("copy {} maps", many.len()),
        };
        app.maps.undo_steps.push((
            label,
            vec![le_core::edit::PackChange { pack_id: after.pack_id.clone(), before, after: Some(after) }],
            None,
        ));
        out
    }
}
