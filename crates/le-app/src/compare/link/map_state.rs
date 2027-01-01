//! Which maps of one project the other project has, and does it agree: the
//! pure part of the compare window's map lists.
//!
//! Nothing here draws or writes anything. The lists ask [`states`] for a mark
//! per map, and a transfer of selected maps asks [`pair_up`] which of them
//! have a map to go to. Both use the same idea of "the same place", so what a
//! list shows is what a transfer will do.
//!
//! # The rules
//!
//! * **The same place.** A map at address `a` of one project goes to the map
//!   that *starts* at `a + shift` in the other project, where `shift` is the
//!   link's offset as seen from the map's own side (`Link::shift`). Only maps
//!   of the active element in enabled map sets count: those are what the lists
//!   show and what a transfer reads.
//! * **Missing**: the other project has no map at that place.
//! * **Same**: it has exactly one map there, of the same size and cell type,
//!   and every cell holds the same bytes (the cells are compared one by one in
//!   the maps' own row and column order, so bytes between the cells, such as
//!   padding, are ignored).
//! * **Differs**: it has a map there, and the sizes or cell bytes are not the
//!   same. Several maps at that place count as differing too, because none of
//!   them can be chosen on the tuner's behalf; a transfer skips such a map and
//!   says so ([`Why::Several`]).
//!
//! A transfer of selected maps writes values only into a map [`pair_up`]
//! found. A map with no partner is reported in [`Pairing::unpaired`]; the
//! caller either makes the definition first (when "Transfer map structure" is
//! ticked and the projects are separate) and pairs again, or skips and counts
//! it. [`describe_skipped`] writes the skipped maps into the note.

use std::collections::HashMap;

use le_core::maps::MapDef;

use super::MapPair;

/// What the other project has for one map. See the module rules.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MapState {
    /// The other project has no map at the shifted address.
    Missing,
    /// It has a map there and the cell bytes differ (or cannot be compared).
    Differs,
    /// It has a map there and the cell bytes are equal.
    Same,
}

impl MapState {
    /// A few words for a tooltip. `other` is the other project's letter.
    pub fn sentence(self, other: &str) -> String {
        match self {
            MapState::Missing => format!("Missing in {other}: {other} has no map at this address"),
            MapState::Differs => format!("Differs from {other}: {other} has a map here, with other values"),
            MapState::Same => format!("The same in {other}: {other} has a map here with equal values"),
        }
    }
}

/// One project as the state computation reads it: its enabled maps of the
/// active element, and the bytes of that element.
#[derive(Clone, Copy)]
pub struct Side<'a> {
    pub maps: &'a [MapDef],
    pub bytes: &'a [u8],
}

/// How many maps of a project start at one address.
#[derive(Debug, PartialEq, Eq)]
pub enum Found {
    None,
    /// Exactly one: its index in the project's map list.
    One(usize),
    /// More than one (overlapping definitions): none can be chosen.
    Several,
}

/// A project's maps by start address.
pub struct AddressIndex {
    by_address: HashMap<u64, Vec<usize>>,
}

impl AddressIndex {
    pub fn new(maps: &[MapDef]) -> Self {
        let mut by_address: HashMap<u64, Vec<usize>> = HashMap::new();
        for (i, m) in maps.iter().enumerate() {
            by_address.entry(m.address).or_default().push(i);
        }
        AddressIndex { by_address }
    }

    /// The map that starts at `address` (a negative address is outside the file).
    pub fn find(&self, address: i64) -> Found {
        let Ok(address) = u64::try_from(address) else { return Found::None };
        match self.by_address.get(&address).map(Vec::as_slice) {
            None | Some([]) => Found::None,
            Some([one]) => Found::One(*one),
            Some(_) => Found::Several,
        }
    }
}

/// Do the two maps have the same size and cell type, and equal cell bytes?
///
/// Cells are compared in logical order (row by row of the shown map), so the
/// result does not depend on strides or padding. A cell outside its file makes
/// the maps differ.
pub fn same_values(a: &MapDef, a_bytes: &[u8], b: &MapDef, b_bytes: &[u8]) -> bool {
    if (a.columns, a.rows, a.width(), a.storage, a.signed) != (b.columns, b.rows, b.width(), b.storage, b.signed) {
        return false;
    }
    let w = a.width();
    for row in 0..a.rows as usize {
        for col in 0..a.columns as usize {
            let (x, y) = (a.cell_offset(row, col), b.cell_offset(row, col));
            match (a_bytes.get(x..x + w), b_bytes.get(y..y + w)) {
                (Some(p), Some(q)) if p == q => {}
                _ => return false,
            }
        }
    }
    true
}

/// The mark of every map of `own`, by map ID, against `other`. `shift` is
/// what to add to an address of `own` to get the address in `other`.
pub fn states(own: Side<'_>, other: Side<'_>, shift: i64) -> HashMap<String, MapState> {
    let index = AddressIndex::new(other.maps);
    own.maps
        .iter()
        .map(|m| {
            let state = match index.find(m.address as i64 + shift) {
                Found::None => MapState::Missing,
                Found::Several => MapState::Differs,
                Found::One(i) => {
                    if same_values(m, own.bytes, &other.maps[i], other.bytes) {
                        MapState::Same
                    } else {
                        MapState::Differs
                    }
                }
            };
            (m.map_id.clone(), state)
        })
        .collect()
}

/// Why a selected map has no partner to be written into.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Why {
    /// The other project has no map at the shifted address.
    NoMapThere,
    /// It has several, and none can be chosen.
    Several,
}

impl Why {
    /// The reason as the note gives it. `structure` tells whether the box's
    /// "Transfer map structure" was ticked (it can make the missing map).
    pub fn text(self, structure: bool) -> &'static str {
        match self {
            Why::NoMapThere if structure => "no map there and its definition could not be made",
            Why::NoMapThere => "no map there; tick Transfer map structure",
            Why::Several => "several maps there, none can be chosen",
        }
    }
}

/// A selected map left without a partner.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Unpaired {
    pub name: String,
    pub map_id: String,
    pub why: Why,
}

/// The selected maps matched to the other project's maps.
#[derive(Clone, Debug, Default)]
pub struct Pairing {
    /// Donor and recipient, in the order the donors were given.
    pub pairs: Vec<MapPair>,
    pub unpaired: Vec<Unpaired>,
}

/// Match each selected map (`donors`) to the map of `target` that starts at
/// its address plus `shift`. Pure: it reads definitions only.
pub fn pair_up(donors: &[MapDef], target: &[MapDef], shift: i64) -> Pairing {
    let index = AddressIndex::new(target);
    let mut out = Pairing::default();
    for donor in donors {
        match index.find(donor.address as i64 + shift) {
            Found::One(i) => out.pairs.push(MapPair { donor: donor.clone(), recipient: target[i].clone() }),
            Found::None => out.unpaired.push(Unpaired { name: donor.name.clone(), map_id: donor.map_id.clone(), why: Why::NoMapThere }),
            Found::Several => out.unpaired.push(Unpaired { name: donor.name.clone(), map_id: donor.map_id.clone(), why: Why::Several }),
        }
    }
    out
}

/// The maps left out of a transfer, for the note: how many, and the first
/// few with their reasons ("Skipped 3: Boost target (no map there), ...").
/// Nothing when none were skipped.
pub fn describe_skipped(skipped: &[(String, String)]) -> String {
    const SHOWN: usize = 3;
    if skipped.is_empty() {
        return String::new();
    }
    let named: Vec<String> = skipped.iter().take(SHOWN).map(|(name, why)| format!("{name} ({why})")).collect();
    let more = skipped.len().saturating_sub(SHOWN);
    let tail = if more > 0 { format!(" and {more} more") } else { String::new() };
    format!("Skipped {}: {}{tail}", skipped.len(), named.join(", "))
}
