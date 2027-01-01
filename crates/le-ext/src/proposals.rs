//! Turning what a plugin handed back into proposals the user previews.
//!
//! Edits become one [`le_core::edit::Proposal`], applied (or not) by the user
//! as one undo step, exactly like an edit made in the UI (EXT-1, HEX-8).
//! Proposed maps become [`MapDef`]s for a pack the plugin owns, marked
//! potential until the user confirms them. Running a detector again updates
//! that pack rather than adding everything twice, and never brings back a
//! find the user dismissed ([`update`]).

use std::collections::{BTreeSet, HashMap, HashSet};

use le_core::Image;
use le_core::edit::{Patch, Proposal};
use le_core::maps::{Axis, AxisSource, FindKey, MapDef, Origin, Pack};

use crate::host::{MapRef, NewAxis, NewMap, RunOutput};
use crate::manifest::Command;

/// All the edits of one run as one proposal. Edits that overlap each other
/// are refused, since the order they were meant in cannot be known.
pub fn edit_proposal(out: &RunOutput, image: &Image, maps: &[MapRef], label: &str) -> Result<Proposal, String> {
    if out.bytes.len() > crate::host::MAX_EDITS_PER_RUN || out.values.len() > crate::host::MAX_EDITS_PER_RUN {
        return Err(format!("the plugin proposed more than {} byte edits or map-value edits in one run", crate::host::MAX_EDITS_PER_RUN));
    }
    let mut patches: Vec<Patch> = Vec::new();
    let (mut cells, mut clamped) = (0, 0);
    for (offset, bytes) in &out.bytes {
        let p = Proposal::bytes(image, *offset, bytes, label)?;
        cells += p.patches.iter().map(|x| x.after.iter().zip(&x.before).filter(|(a, b)| a != b).count()).sum::<usize>();
        patches.extend(p.patches);
    }
    for (index, values) in &out.values {
        let map = maps.get(*index).ok_or("a value edit names a map that is not open")?;
        let def = &map.def;
        let cols = def.columns as usize;
        let cell_values: Vec<(usize, f64)> = values
            .iter()
            .enumerate()
            .filter(|(_, v)| !v.is_nan())
            .map(|(i, v)| (def.cell_offset(i / cols.max(1), i % cols.max(1)), *v))
            .collect();
        let p = def.propose_values(image, &cell_values, label).map_err(|e| format!("{}: {e}", def.name))?;
        cells += p.cells;
        clamped += p.clamped;
        patches.extend(p.patches);
    }
    patches.sort_by_key(|p| p.offset);
    for w in patches.windows(2) {
        if w[0].offset + w[0].after.len() > w[1].offset {
            return Err(format!("the plugin proposed two different changes to the bytes at {:08X}", w[1].offset));
        }
    }
    Ok(Proposal { label: label.to_string(), patches, cells, clamped, merge_key: None })
}

/// What [`Pack::owner`] holds for a detector's pack: the plugin id and the
/// pack the command names ("" for the default), so two commands that name
/// the same pack share it.
pub fn owner_key(plugin_id: &str, command: &Command) -> String {
    format!("{plugin_id}:{}", command.pack.as_deref().map(str::trim).unwrap_or(""))
}

/// The pack a detector owns in a project, with its owner set: the pack with
/// that owner, however the user has renamed it, otherwise a new one. A pack
/// that only has the same name is never taken.
pub fn owned_pack<'a>(plugin_id: &str, plugin_name: &str, command: &Command, packs: impl IntoIterator<Item = &'a Pack>) -> Pack {
    let key = owner_key(plugin_id, command);
    let found = packs.into_iter().find(|p| p.owner.as_deref() == Some(key.as_str()));
    let mut pack = match found {
        Some(p) => p.clone(),
        None => Pack::new(&command.pack_name(plugin_name), Origin::Scan),
    };
    pack.owner = Some(key);
    if let std::borrow::Cow::Owned(name) = pack.display_name() {
        pack.name = name;
    }
    pack
}

/// Proposed maps as definitions for `element_id`, each checked against the
/// file. Those that do not fit are listed with the reason, not added.
///
/// A run proposes at most [`le_core::limits::MAX_MAPS`] maps: the rest are not
/// looked at, and one line says how many were left out. Names, units, symbols,
/// descriptions and folders must be within the core's length limits
/// (`MapDef::validate` checks them), and so must an axis's name and unit. At
/// most [`MAX_REASONS`] reasons are listed; the rest are counted in one line.
pub fn definitions(out: &RunOutput, element_id: &str, file_len: usize) -> (Vec<MapDef>, Vec<String>) {
    build_definitions(out, element_id, file_len, None)
}

/// Attach the identity of the host-selected detector and the image it scanned.
pub fn detected_definitions(out: &RunOutput, element_id: &str, image: &Image, detector: &str) -> (Vec<MapDef>, Vec<String>) {
    let hash = le_core::project::fsio::sha256_hex(image.data());
    build_definitions(out, element_id, image.len(), Some((detector, &hash)))
}

fn build_definitions(out: &RunOutput, element_id: &str, file_len: usize, source: Option<(&str, &str)>) -> (Vec<MapDef>, Vec<String>) {
    let mut good = Vec::new();
    let mut bad = Vec::new();
    let mut unlisted = 0usize;
    for (index, m) in out.maps.iter().take(le_core::limits::MAX_MAPS).enumerate() {
        let mut def = to_def(m, element_id);
        if let Some((detector, hash)) = source {
            let facts = out.evidence.get(&index).cloned().unwrap_or_default();
            def.evidence = Some(le_core::maps::DetectionEvidence {
                detector: detector.into(),
                source_sha256: hash.into(),
                method: facts.method,
                // A native detector's evidence comes first; a plugin can only say it on the map.
                confidence: facts.confidence.or(m.confidence),
                conflict: facts.conflict,
                bank: facts.bank,
                role: facts.role,
                note: facts.note,
            });
        }
        if let Some(axes) = out.fixed_axes.get(&index) {
            for (axis, constants) in [&mut def.x_axis, &mut def.y_axis].into_iter().zip(axes) {
                if let Some(values) = constants {
                    axis.source = AxisSource::Fixed { values: values.clone() };
                }
            }
        }
        match def.validate(file_len).and_then(|()| check_axes(m, &def)) {
            Ok(()) => good.push(def),
            Err(e) if bad.len() < MAX_REASONS => bad.push(format!("{}: {e}", m.name.chars().take(80).collect::<String>())),
            Err(_) => unlisted += 1,
        }
    }
    if unlisted > 0 {
        bad.push(format!("…and {unlisted} more did not fit the file"));
    }
    let left_out = out.maps.len().saturating_sub(le_core::limits::MAX_MAPS);
    if left_out > 0 {
        bad.push(format!("…and {left_out} more were left out (a run proposes at most {} maps)", le_core::limits::MAX_MAPS));
    }
    (good, bad)
}

/// The most reasons [`definitions`] lists one by one.
pub const MAX_REASONS: usize = 1000;

/// What `validate` does not already check of a proposed axis: a usable
/// scaling, and that its breakpoints are not the map's own values.
fn check_axes(m: &NewMap, def: &MapDef) -> Result<(), String> {
    let values = def.extent();
    for (axis, source, count, dir) in [(&m.x_axis, &def.x_axis.source, def.columns, "X"), (&m.y_axis, &def.y_axis.source, def.rows, "Y")] {
        let Some(a) = axis else { continue };
        if !a.factor.is_finite() || a.factor == 0.0 || !a.offset.is_finite() {
            return Err(format!("the {dir} axis needs a factor other than 0, and numbers for both"));
        }
        if a.name.len() > le_core::limits::MAX_NAME_BYTES || a.unit.len() > le_core::limits::MAX_NAME_BYTES {
            return Err(format!("the {dir} axis's name or unit is longer than {} bytes", le_core::limits::MAX_NAME_BYTES));
        }
        // MapDef::validate has already checked fixed breakpoint counts and finite values.
        if matches!(source, AxisSource::Fixed { .. }) {
            continue;
        }
        let start = a.address;
        let end = (count as u64)
            .checked_mul(a.storage.width() as u64)
            .and_then(|n| start.checked_add(n))
            .ok_or_else(|| format!("the {dir} axis runs past the end of the address space"))?;
        if start < values.end as u64 && (values.start as u64) < end {
            return Err(format!("the {dir} axis ({start:X}–{end:X}) lies in the map's own values"));
        }
    }
    Ok(())
}

fn to_axis(a: &Option<NewAxis>) -> Axis {
    match a {
        None => Axis::default(),
        Some(a) => Axis {
            name: a.name.clone(),
            unit: a.unit.clone(),
            source: AxisSource::Memory {
                address: a.address,
                storage: a.storage,
                signed: a.signed,
                factor: a.factor,
                offset: a.offset,
                formula: None,
            },
            precision: None,
            ..Axis::default()
        },
    }
}

fn to_def(m: &NewMap, element_id: &str) -> MapDef {
    let mut d = MapDef::new(&m.name, element_id, m.address, m.columns, m.rows, m.storage);
    d.signed = m.signed;
    d.rows_reversed = m.rows_reversed;
    d.factor = m.factor;
    d.offset = m.offset;
    d.unit = m.unit.clone();
    d.symbol = m.symbol.clone();
    d.description = m.description.clone();
    d.folder = m.folder.trim_matches('/').to_string();
    d.x_axis = to_axis(&m.x_axis);
    d.y_axis = to_axis(&m.y_axis);
    d.column_major = m.column_major;
    // Found, not checked: the user confirms or dismisses it.
    d.potential = true;
    d
}

/// What to do with maps of the pack that a new run no longer finds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Gone {
    /// Take them out of the pack.
    Remove,
    /// Leave them in.
    Keep,
}

/// An existing definition matches the find, but its stored row order differs.
/// Leave the saved layout untouched until the user chooses this specific map.
#[derive(Clone, Debug, PartialEq)]
pub struct RowConflict {
    pub map_id: String,
    pub name: String,
    pub address: u64,
    pub proposed_reversed: bool,
}

/// A detector's pack after a run, and what changed.
#[derive(Clone, Debug, PartialEq)]
pub struct Update {
    pub after: Pack,
    /// Found now and not in the pack: added at the end.
    pub added: usize,
    /// Found again: left exactly as they are in the pack (same map id, so
    /// open windows, notes and the user's own changes stay).
    pub kept: usize,
    pub row_conflicts: Vec<RowConflict>,
    /// Potential maps in the pack for this file but not found now: their
    /// names. Removed or kept as asked. (Confirmed maps are never removed.)
    pub gone: Vec<String>,
    /// Found now but dismissed by the user earlier: not added.
    pub dismissed: usize,
}

impl Update {
    /// Change only the layout field on explicitly selected definitions. Validate
    /// the saved definition with its own axes before committing the whole pack.
    pub fn apply_row_orders(&mut self, chosen: &BTreeSet<String>, file_len: usize) -> Result<usize, String> {
        let changes: HashMap<_, _> =
            self.row_conflicts.iter().filter(|c| chosen.contains(&c.map_id)).map(|c| (c.map_id.as_str(), c.proposed_reversed)).collect();
        for m in &mut self.after.maps {
            if let Some(&reversed) = changes.get(m.map_id.as_str()) {
                m.rows_reversed = reversed;
                m.validate(file_len).map_err(|e| format!("{}: {e}", m.name))?;
            }
        }
        Ok(changes.len())
    }

    /// Whether applying it would change nothing without resolving conflicts.
    pub fn is_empty(&self, gone: Gone) -> bool {
        self.added == 0 && (gone == Gone::Keep || self.gone.is_empty())
    }

    /// "3 new, 10 unchanged, 2 no longer found", for the preview and the undo label.
    pub fn summary(&self) -> String {
        let mut parts = vec![format!("{} new", self.added)];
        if self.kept > 0 {
            parts.push(format!("{} unchanged", self.kept));
        }
        if !self.row_conflicts.is_empty() {
            parts.push(format!("{} with different stored row order", self.row_conflicts.len()));
        }
        if !self.gone.is_empty() {
            parts.push(format!("{} no longer found", self.gone.len()));
        }
        if self.dismissed > 0 {
            parts.push(format!("{} dismissed earlier, not shown", self.dismissed));
        }
        parts.join(", ")
    }
}

/// The detector's pack updated with what one run on `element_id` found.
/// Maps found again stay as they are; new ones are added in the order found
/// (the same find twice in one run counts once), except finds the user
/// dismissed; potential maps of this file no longer found are removed or kept
/// as `gone` says. Confirmed maps, and maps of other files, are never touched.
pub fn update(pack: &Pack, proposed: &[MapDef], element_id: &str, gone: Gone) -> Update {
    let mut found = HashMap::new();
    for m in proposed {
        found.entry(m.find_key()).or_insert(m.rows_reversed);
    }
    let mut row_conflicts = Vec::new();
    let dismissed_keys = pack.dismissed_keys();
    let mut after = pack.clone();
    let mut gone_names = Vec::new();
    let mut have: HashSet<FindKey> = HashSet::new();
    let mut kept = 0;
    after.maps.retain(|m| {
        if m.element_id != element_id {
            return true;
        }
        let k = m.find_key();
        if let Some(&reversed) = found.get(&k) {
            if have.insert(k) {
                if m.rows_reversed != reversed {
                    row_conflicts.push(RowConflict {
                        map_id: m.map_id.clone(),
                        name: m.name.clone(),
                        address: m.address,
                        proposed_reversed: reversed,
                    });
                } else {
                    kept += 1;
                }
            }
            true
        } else if m.potential {
            gone_names.push(m.name.clone());
            gone == Gone::Keep
        } else {
            have.insert(k);
            true
        }
    });
    let (mut added, mut dismissed) = (0, 0);
    for m in proposed {
        let k = m.find_key();
        if dismissed_keys.contains(&k) {
            if have.insert(k) {
                dismissed += 1;
            }
        } else if have.insert(k) {
            after.maps.push(m.clone());
            added += 1;
        }
    }
    Update { after, added, kept, row_conflicts, gone: gone_names, dismissed }
}

#[cfg(test)]
mod tests;
