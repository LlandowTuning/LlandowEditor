//! Symbols (`docs/LTDEF-FORMAT.md` section 9) and the inputs of a map (6.3).
//!
//! A symbol is a named address that is not a map: a RAM variable or a single
//! value in the file. Two kinds:
//!
//! - `ram`: a processor address (`cpuAddress`) in the target's RAM. The editor
//!   has no live connection to an ECU, so this is information: it is kept,
//!   listed, found by name, and shown in hex, and when the pack carries the
//!   target's RAM ranges (`memory.ram`) the one that holds it is named.
//! - `file`: one scaled value in the binary, at a file offset (`address`). It is
//!   read from the open version through the same conversion a map uses: a symbol
//!   is turned into a 1 x 1 [`MapDef`] ([`Symbol::as_map`]), so factor, offset,
//!   bit fields, formulas and value tables have one implementation.
//!
//! A map names the symbols that feed its axes and its output in [`Inputs`]
//! (display and round trip only).

use serde::{Deserialize, Serialize};

use crate::expr::Formula;
use crate::maps::{BitField, MapDef, Pack};
use crate::{DataMode, Image};

/// The most symbols a pack may have.
pub const MAX_SYMBOLS: usize = crate::limits::MAX_SYMBOLS;

/// Where a symbol lives.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, Default)]
#[serde(rename_all = "camelCase")]
pub enum SymbolKind {
    /// A processor address in RAM; information only.
    #[default]
    Ram,
    /// A single value at a file offset.
    File,
}

impl SymbolKind {
    pub fn label(self) -> &'static str {
        match self {
            SymbolKind::Ram => "RAM",
            SymbolKind::File => "file",
        }
    }
}

fn one() -> f64 {
    1.0
}

/// A named address (spec section 9).
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Symbol {
    /// A safe ID (letters, digits, `-`, `_`), unique in the pack.
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub description: String,
    pub kind: SymbolKind,
    /// The processor address (`ram` symbols; none for `file`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cpu_address: Option<u64>,
    /// The file offset (`file` symbols; none for `ram`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub address: Option<u64>,
    /// The file a `file` symbol is in. Only in a project's pack file: a
    /// definition file has one target, so it has no such key (as for maps).
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub element_id: String,
    pub storage: DataMode,
    #[serde(default)]
    pub signed: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bits: Option<BitField>,
    /// Shown value = stored number x `factor` + `offset`; with a `formula`
    /// these two are only the nearest line, as for a map.
    #[serde(default = "one")]
    pub factor: f64,
    #[serde(default)]
    pub offset: f64,
    #[serde(default)]
    pub unit: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub precision: Option<u8>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub formula: Option<Formula>,
    /// The ID of a value table of the pack, for text naming the numbers.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub value_table: Option<String>,
}

/// What a `file` symbol holds now.
#[derive(Clone, Debug, PartialEq)]
pub struct SymbolValue {
    /// The stored number as the symbol reads it (the bit field's number for a bit field).
    pub raw: u32,
    /// The shown value, through factor, offset or formula.
    pub number: f64,
    /// As the value is written: a name from the value table when it has one, else the number.
    pub text: String,
    /// Differs from the original.
    pub changed: bool,
}

impl Symbol {
    /// A `ram` symbol at a processor address.
    pub fn ram(id: &str, name: &str, cpu_address: u64, storage: DataMode) -> Symbol {
        Symbol {
            id: id.into(),
            name: name.into(),
            description: String::new(),
            kind: SymbolKind::Ram,
            cpu_address: Some(cpu_address),
            address: None,
            element_id: String::new(),
            storage,
            signed: false,
            bits: None,
            factor: 1.0,
            offset: 0.0,
            unit: String::new(),
            precision: None,
            formula: None,
            value_table: None,
        }
    }

    /// A `file` symbol at a file offset of `element_id`.
    pub fn file(id: &str, name: &str, element_id: &str, address: u64, storage: DataMode) -> Symbol {
        Symbol {
            kind: SymbolKind::File,
            cpu_address: None,
            address: Some(address),
            element_id: element_id.into(),
            ..Symbol::ram(id, name, 0, storage)
        }
    }

    /// The address as a person reads it: `0xD0001234` (processor address) or
    /// `0x1A2B` (file offset).
    pub fn address_text(&self) -> String {
        match (self.kind, self.cpu_address, self.address) {
            (SymbolKind::Ram, Some(a), _) => format!("0x{a:08X}"),
            (SymbolKind::File, _, Some(a)) => format!("0x{a:X}"),
            _ => String::new(),
        }
    }

    /// The symbol's conversion as a 1 x 1 map (a `ram` symbol at address 0, which
    /// is never read). Everything that turns a stored number into a shown value, or
    /// back, is the map's; there is no second implementation.
    pub fn as_map(&self) -> MapDef {
        let mut m = MapDef::new(&self.name, &self.element_id, self.address.unwrap_or(0), 1, 1, self.storage);
        m.map_id = self.id.clone();
        m.signed = self.signed;
        m.bits = self.bits;
        m.factor = self.factor;
        m.offset = self.offset;
        m.formula = self.formula.clone();
        m.precision = self.precision;
        m.unit = self.unit.clone();
        m.value_table = self.value_table.clone();
        m
    }

    /// With a formula, `factor` and `offset` the nearest line (what a reader
    /// without formulas gets), as for a map.
    pub fn sync_linear_fit(&mut self) {
        if self.formula.is_some() {
            let mut m = self.as_map();
            m.sync_linear_fit();
            (self.factor, self.offset) = (m.factor, m.offset);
        }
    }

    /// Whether the symbol is well formed (its place in the file and its value
    /// table are checked elsewhere: [`Symbol::validate_in`], [`Pack::validate`]).
    pub fn validate(&self) -> Result<(), String> {
        if !crate::project::is_safe_id(&self.id) {
            return Err(format!("\"{}\" is not a valid symbol ID", self.id));
        }
        let what = format!("symbol \"{}\"", if self.name.trim().is_empty() { &self.id } else { self.name.trim() });
        if self.name.trim().is_empty() {
            return Err(format!("{what} needs a name"));
        }
        match self.kind {
            SymbolKind::Ram => {
                let Some(a) = self.cpu_address else { return Err(format!("{what} is in RAM and needs a cpuAddress")) };
                if self.address.is_some() || !self.element_id.is_empty() {
                    return Err(format!("{what} is in RAM: it has a cpuAddress, not a file address"));
                }
                if a.checked_add(self.storage.width() as u64).is_none() {
                    return Err(format!("{what} runs past the end of the address space"));
                }
            }
            SymbolKind::File => {
                let Some(a) = self.address else { return Err(format!("{what} is in the file and needs an address")) };
                if self.cpu_address.is_some() {
                    return Err(format!("{what} is in the file: it has an address, not a cpuAddress"));
                }
                if a.checked_add(self.storage.width() as u64).is_none() {
                    return Err(format!("{what} runs past the end of the address space"));
                }
            }
        }
        if self.formula.is_none() && (!self.factor.is_finite() || self.factor == 0.0 || !self.offset.is_finite()) {
            return Err(format!("{what}: the factor must be a number other than 0, and the offset a number"));
        }
        if let Some(f) = &self.formula {
            f.check().map_err(|e| format!("{what}: {e}"))?;
        }
        if let Some(b) = self.bits {
            let bits = self.storage.width() * 8;
            if self.storage.is_float() {
                return Err(format!("{what}: bit fields need a whole-number data type"));
            }
            if b.width == 0 {
                return Err(format!("{what}: a bit field needs at least one bit"));
            }
            if b.offset as usize + b.width as usize > bits {
                return Err(format!("{what}: {} do not fit in a {bits}-bit value", b.label()));
            }
        }
        if let Some(id) = &self.value_table
            && !crate::project::is_safe_id(id)
        {
            return Err(format!("{what}: \"{id}\" is not a valid value table ID"));
        }
        Ok(())
    }

    /// Whether a `file` symbol lies inside a file of `len` bytes. A `ram` symbol is not in the file.
    pub fn validate_in(&self, len: usize) -> Result<(), String> {
        let Some(a) = self.address.filter(|_| self.kind == SymbolKind::File) else { return Ok(()) };
        if a.checked_add(self.storage.width() as u64).is_none_or(|end| end > len as u64) {
            return Err(format!("it runs past the end of the file (address {a:X}, {} bytes, file {len:X})", self.storage.width()));
        }
        Ok(())
    }

    /// The bytes a `file` symbol occupies.
    pub fn extent(&self) -> Option<std::ops::Range<usize>> {
        let a = usize::try_from(self.address.filter(|_| self.kind == SymbolKind::File)?).ok()?;
        Some(a..a.checked_add(self.storage.width())?)
    }
}

/// A symbol from its JSON (the definition file's form), for tools that have
/// only bytes. Not checked: see [`Symbol::validate`].
pub fn symbol_from_json(bytes: &[u8]) -> Result<Symbol, String> {
    serde_json::from_slice(bytes).map_err(|e| format!("not a symbol: {e}"))
}

/// The symbols that feed a map (spec 6.3), by symbol ID.
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Inputs {
    /// What drives the columns.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub x: Option<String>,
    /// What drives the rows.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub y: Option<String>,
    /// What the map produces.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub output: Option<String>,
}

impl Inputs {
    pub fn is_empty(&self) -> bool {
        self.x.is_none() && self.y.is_none() && self.output.is_none()
    }

    /// The three, with what each is for: `("X input", id)`.
    pub fn named(&self) -> impl Iterator<Item = (&'static str, &str)> {
        [("X input", &self.x), ("Y input", &self.y), ("Output", &self.output)]
            .into_iter()
            .filter_map(|(role, id)| id.as_deref().map(|id| (role, id)))
    }

    /// Whether any of the three names `id`.
    pub fn names(&self, id: &str) -> bool {
        self.named().any(|(_, i)| i == id)
    }

    /// Each input renamed by `rename` (`None` removes it).
    pub fn mapped(&self, mut rename: impl FnMut(&str) -> Option<String>) -> Inputs {
        let mut f = |v: &Option<String>| v.as_deref().and_then(&mut rename);
        Inputs { x: f(&self.x), y: f(&self.y), output: f(&self.output) }
    }
}

impl Pack {
    /// The symbol with this ID.
    pub fn symbol(&self, id: &str) -> Option<&Symbol> {
        self.symbols.iter().find(|s| s.id == id)
    }

    /// The RAM range (of the pack's `memory.ram`) that holds a `ram` symbol
    /// completely, if the pack has the target's RAM ranges and one does.
    pub fn ram_region_of(&self, s: &Symbol) -> Option<&crate::maps::RamRange> {
        let a = s.cpu_address.filter(|_| s.kind == SymbolKind::Ram)?;
        let end = a.checked_add(s.storage.width() as u64)?;
        self.memory.as_ref()?.ram.iter().find(|r| a >= r.cpu_address && r.cpu_address.checked_add(r.length).is_some_and(|re| end <= re))
    }

    /// A note about where a `ram` symbol is, when the pack has RAM ranges:
    /// the range that holds it, or that it is outside every one (a note, not
    /// an error). `None` for a file symbol or when the pack has no RAM ranges.
    pub fn ram_note(&self, s: &Symbol) -> Option<String> {
        if s.kind != SymbolKind::Ram || self.memory.as_ref().is_none_or(|m| m.ram.is_empty()) {
            return None;
        }
        Some(match self.ram_region_of(s) {
            Some(r) if r.name.is_empty() => "in a RAM range".to_string(),
            Some(r) => format!("in {}", r.name),
            None => "outside every RAM range of this definition".to_string(),
        })
    }

    /// The current value of a `file` symbol in `image`, through its conversion.
    /// `None` for a `ram` symbol or one that does not lie in the image.
    pub fn symbol_value(&self, s: &Symbol, image: &Image) -> Option<SymbolValue> {
        if s.kind != SymbolKind::File {
            return None;
        }
        let map = self.with_table(&s.as_map());
        let raw = map.raw_at(image, 0, 0)?;
        let original = map.original_raw_at(image, 0, 0).unwrap_or(raw);
        Some(SymbolValue { raw, number: map.value_of(raw), text: map.format_value(raw), changed: raw != original })
    }

    /// The change that sets a `file` symbol to `text` (a number, or a name its
    /// value table gives), through the single-cell map code: the same rounding,
    /// clamping and refusals as a map cell. Nothing is written; the caller
    /// commits the proposal like any other edit.
    pub fn propose_symbol_value(&self, id: &str, image: &Image, text: &str) -> Result<crate::edit::Proposal, String> {
        let s = self.symbol(id).ok_or_else(|| format!("no symbol \"{id}\""))?;
        if s.kind != SymbolKind::File {
            return Err(format!("{} is in RAM: the editor has no live connection to change it", s.name));
        }
        let map = self.with_table(&s.as_map());
        let at = usize::try_from(map.address).map_err(|_| format!("{} lies past the end of the file", s.name))?;
        let typed = text.trim();
        let value = match map.raw_for_text(typed) {
            Some(raw) => map.value_of(raw),
            None => typed.replace(',', ".").parse::<f64>().map_err(|_| format!("\"{typed}\" is not a number"))?,
        };
        map.propose_values(image, &[(at, value)], format!("set {}", s.name))
    }

    /// Symbols matching `query` (case ignored) in name, ID, description or
    /// address (hex, with or without `0x`). An empty query matches all.
    pub fn find_symbols(&self, query: &str) -> Vec<&Symbol> {
        let q = query.trim().to_lowercase();
        let hex = q.trim_start_matches("0x");
        self.symbols
            .iter()
            .filter(|s| {
                q.is_empty()
                    || s.name.to_lowercase().contains(&q)
                    || s.id.to_lowercase().contains(&q)
                    || s.description.to_lowercase().contains(&q)
                    || (!hex.is_empty() && s.address_text().to_lowercase().contains(hex))
            })
            .collect()
    }

    /// What feeds a map, as lines for display: `("X input", "Engine speed (nmot_w), RAM 0xD0001234")`.
    /// A symbol the pack does not have is named by its ID.
    pub fn input_lines(&self, m: &MapDef) -> Vec<(&'static str, String)> {
        m.inputs
            .named()
            .map(|(role, id)| {
                let text = match self.symbol(id) {
                    Some(s) => {
                        let at = match s.kind {
                            SymbolKind::Ram => format!("RAM {}", s.address_text()),
                            SymbolKind::File => format!("file {}", s.address_text()),
                        };
                        format!("{} ({}), {at}", s.name.trim(), s.id)
                    }
                    None => id.to_string(),
                };
                (role, text)
            })
            .collect()
    }

    /// The IDs of the symbols the maps (all of them, or only `ids`) name in their inputs, in order, once each.
    pub fn symbols_used(&self, ids: Option<&[String]>) -> Vec<String> {
        let mut used: Vec<String> = Vec::new();
        for m in self.maps.iter().filter(|m| ids.is_none_or(|ids| ids.contains(&m.map_id))) {
            for (_, id) in m.inputs.named() {
                if !used.iter().any(|u| u == id) {
                    used.push(id.to_string());
                }
            }
        }
        used
    }

    /// Whether any map's inputs name this symbol.
    pub fn symbol_in_use(&self, id: &str) -> bool {
        self.maps.iter().any(|m| m.inputs.names(id))
    }

    /// Bring the symbols `maps` (maps of `from`) name in their `inputs` into this
    /// pack, as [`Pack::adopt_tables`] does for value tables: a symbol this pack
    /// already has with the same ID and the same content is shared; one with the
    /// same ID and other content is added under a new ID; one it has not is
    /// added. The maps' `inputs` are changed to match; an input `from` does not
    /// have is removed. The value tables the added symbols name come along.
    pub fn adopt_symbols(&mut self, from: &Pack, maps: &mut [MapDef]) {
        for m in maps.iter_mut() {
            if m.inputs.is_empty() {
                continue;
            }
            m.inputs = m.inputs.mapped(|id| self.adopt_symbol(from, id));
        }
    }

    /// One symbol of `from` into this pack; its ID here, or `None` if `from` has none by that ID.
    pub(crate) fn adopt_symbol(&mut self, from: &Pack, id: &str) -> Option<String> {
        let sym = from.symbol(id)?;
        let mut incoming = sym.clone();
        // Its own value table comes with it.
        if incoming.value_table.is_some() {
            let mut carrier = [incoming.as_map()];
            self.adopt_tables(from, &mut carrier);
            incoming.value_table = carrier[0].value_table.clone();
        }
        match self.symbol(id) {
            Some(have) if *have == incoming => Some(id.to_string()),
            Some(_) => {
                let same = self.symbols.iter().find(|s| Symbol { id: id.to_string(), ..(*s).clone() } == incoming);
                match same {
                    Some(s) => Some(s.id.clone()),
                    None => {
                        let fresh = crate::maps::new_id();
                        self.symbols.push(Symbol { id: fresh.clone(), ..incoming });
                        Some(fresh)
                    }
                }
            }
            None => {
                self.symbols.push(incoming);
                Some(id.to_string())
            }
        }
    }

    /// Everything `maps` (maps of `from`) refer to in the pack: value tables and
    /// symbols (with the value tables of those). Use this wherever a map goes
    /// into another pack.
    pub fn adopt_references(&mut self, from: &Pack, maps: &mut [MapDef]) {
        self.adopt_tables(from, maps);
        self.adopt_symbols(from, maps);
    }

    /// Fault tables of `from` whose ID this pack does not have are added (with
    /// the value tables their columns name; a column whose table `from` does not
    /// have loses the name). One this pack has by ID is left as it is, whatever
    /// it holds. Returns `(added, kept as they were)`.
    pub fn add_new_fault_tables(&mut self, from: &Pack) -> (usize, usize) {
        let (mut added, mut kept) = (0, 0);
        for t in &from.fault_tables {
            if self.fault_tables.iter().any(|o| o.id == t.id) {
                kept += 1;
                continue;
            }
            let mut table = t.clone();
            for c in &mut table.columns {
                if c.value_table.is_some() {
                    let mut carrier = [MapDef { value_table: c.value_table.clone(), ..MapDef::new("", "", 0, 1, 1, c.storage) }];
                    self.adopt_tables(from, &mut carrier);
                    c.value_table = carrier[0].value_table.clone();
                }
            }
            self.fault_tables.push(table);
            added += 1;
        }
        (added, kept)
    }

    /// Symbols of `from` that no map of `from` names and this pack does not have
    /// (by ID) are added: what an update brings besides the maps. Returns how many
    /// were added.
    pub fn add_new_symbols(&mut self, from: &Pack) -> usize {
        let used = from.symbols_used(None);
        let mut added = 0;
        for s in &from.symbols {
            if used.contains(&s.id) || self.symbol(&s.id).is_some() {
                continue;
            }
            if self.adopt_symbol(from, &s.id).is_some() {
                added += 1;
            }
        }
        added
    }
}

#[cfg(test)]
mod tests;
