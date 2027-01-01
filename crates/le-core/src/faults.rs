//! Fault tables (`docs/LTDEF-FORMAT.md` section 8): the tables that hold fault
//! codes (DTCs) and the per-fault settings beside them.
//!
//! A fault table has `count` faults and a list of columns. Entry `i` of every
//! column belongs to fault `i`. Column entry `j` of fault `i` is at
//! `address + i * stride + j * width` (`stride` defaults to `width * perFault`),
//! which covers all the layouts met in real files: tables laid back to back
//! (each column its own address), several codes per fault path (`perFault`),
//! and one record per fault (columns sharing a `stride`).
//!
//! Everything here is UI-free. Reading is by image and never allocates per
//! table beyond what is asked for. Writing never touches the image: a change is
//! a [`Proposal`] that goes through the same edit history and project journal as
//! a map cell, so it is undoable and refused where any edit is refused.

use std::ops::Range;

use serde::{Deserialize, Serialize};

use crate::edit::{self, Proposal};
use crate::maps::{BitField, Pack};
use crate::{DataMode, Image};

/// The most fault tables a pack may have.
pub const MAX_FAULT_TABLES: usize = crate::limits::MAX_FAULT_TABLES;
/// The most faults a table may have (the largest real tables have a few thousand).
pub const MAX_FAULTS: u32 = 100_000;
/// The most columns a table may have.
pub const MAX_COLUMNS: usize = 64;
/// The most entries per fault in one column.
pub const MAX_PER_FAULT: u32 = 16;

/// What a column holds.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, Default)]
#[serde(rename_all = "camelCase")]
pub enum FaultRole {
    /// The OBD fault code.
    Code,
    /// The manufacturer's own code.
    CustomerCode,
    /// The fault's class.
    Class,
    /// A mask (control, disable, masking conditions).
    Mask,
    /// An enable setting.
    Enable,
    /// Inhibited functions.
    Inhibit,
    #[default]
    Other,
}

impl FaultRole {
    pub const ALL: [FaultRole; 7] = [
        FaultRole::Code,
        FaultRole::CustomerCode,
        FaultRole::Class,
        FaultRole::Mask,
        FaultRole::Enable,
        FaultRole::Inhibit,
        FaultRole::Other,
    ];

    pub fn label(self) -> &'static str {
        match self {
            FaultRole::Code => "Code",
            FaultRole::CustomerCode => "Customer code",
            FaultRole::Class => "Class",
            FaultRole::Mask => "Mask",
            FaultRole::Enable => "Enable",
            FaultRole::Inhibit => "Inhibit",
            FaultRole::Other => "Other",
        }
    }

    /// Whether the column holds fault codes.
    pub fn is_code(self) -> bool {
        matches!(self, FaultRole::Code | FaultRole::CustomerCode)
    }
}

/// How a code is shown.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum CodeFormat {
    /// A standard 16-bit OBD code: `P0123`, `U0100` ([`obd_text`]).
    Obd,
    /// As the number, in hex.
    Raw,
}

fn one() -> u32 {
    1
}

fn is_one(n: &u32) -> bool {
    *n == 1
}

/// One column of a fault table.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct FaultColumn {
    pub name: String,
    #[serde(default)]
    pub role: FaultRole,
    /// The file offset of fault 0's first entry.
    pub address: u64,
    pub storage: DataMode,
    #[serde(default)]
    pub signed: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bits: Option<BitField>,
    /// Bytes from one fault's entry to the next; the width of `storage` times `per_fault` when absent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stride: Option<u64>,
    /// Entries per fault in this column.
    #[serde(default = "one", skip_serializing_if = "is_one")]
    pub per_fault: u32,
    /// For code roles: how the code is shown (raw when absent).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub code_format: Option<CodeFormat>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub value_table: Option<String>,
}

impl FaultColumn {
    pub fn new(name: &str, role: FaultRole, address: u64, storage: DataMode) -> FaultColumn {
        FaultColumn {
            name: name.into(),
            role,
            address,
            storage,
            signed: false,
            bits: None,
            stride: None,
            per_fault: 1,
            code_format: None,
            value_table: None,
        }
    }

    pub fn width(&self) -> usize {
        self.storage.width()
    }

    /// Bytes from one fault to the next.
    pub fn stride_bytes(&self) -> u64 {
        self.stride.unwrap_or(self.width() as u64 * u64::from(self.per_fault.max(1)))
    }

    /// The file offset of entry `entry` of fault `row`.
    pub fn entry_offset(&self, row: u32, entry: u32) -> Option<usize> {
        let at = self
            .address
            .checked_add(u64::from(row).checked_mul(self.stride_bytes())?)?
            .checked_add(u64::from(entry) * self.width() as u64)?;
        usize::try_from(at).ok()
    }

    /// First byte to last byte of the column over `count` faults.
    pub fn span(&self, count: u32) -> Option<Range<usize>> {
        let start = self.entry_offset(0, 0)?;
        let last = self.entry_offset(count.saturating_sub(1), self.per_fault.max(1) - 1)?;
        Some(start..last.checked_add(self.width())?.max(start))
    }

    /// Whether the column shows OBD codes.
    pub fn is_obd(&self) -> bool {
        self.role.is_code() && self.code_format == Some(CodeFormat::Obd)
    }

    /// The text for one entry's stored number, with the pack's value tables.
    pub fn format(&self, pack: &Pack, raw: u32) -> String {
        let n = self.storage.number(raw, self.signed);
        if let Some(t) = self.value_table.as_deref().and_then(|id| pack.table(id)).and_then(|t| t.text_for(n)) {
            return t;
        }
        if self.is_obd() {
            return obd_text(raw as u16);
        }
        let digits = self.bits.map_or(self.width() * 2, |b| (b.width as usize).div_ceil(4));
        if self.role.is_code() || self.role == FaultRole::Mask {
            return format!("0x{raw:0digits$X}");
        }
        if self.signed { format!("{}", n as i64) } else { format!("{raw}") }
    }

    /// The stored number a typed text means: a value-table text, an OBD code
    /// (OBD columns), `0x` or `$` hex, or a decimal number.
    pub fn parse(&self, pack: &Pack, text: &str) -> Result<u32, String> {
        let t = text.trim();
        if t.is_empty() {
            return Err("type a value".into());
        }
        let (lo, hi) = self.bits.map_or_else(|| self.storage.int_range(self.signed), |b| b.int_range(self.signed));
        let number: i64 = if let Some(n) = self.value_table.as_deref().and_then(|id| pack.table(id)).and_then(|tb| tb.number_for(t)) {
            n as i64
        } else if self.is_obd() && parse_obd(t).is_some() {
            i64::from(parse_obd(t).unwrap_or(0))
        } else if let Some(h) = t.strip_prefix("0x").or_else(|| t.strip_prefix("0X")).or_else(|| t.strip_prefix('$')) {
            i64::from_str_radix(h, 16).map_err(|_| format!("\"{t}\" is not a number"))?
        } else {
            t.parse::<i64>().map_err(|_| format!("\"{t}\" is not a number"))?
        };
        if number < lo || number > hi {
            return Err(format!("{number} is outside {lo} to {hi}"));
        }
        Ok(number as u32 & self.bits.map_or(u32::MAX, BitField::low_mask))
    }

    fn validate(&self, table: &str) -> Result<(), String> {
        let what = format!("fault table \"{table}\", column \"{}\"", self.name);
        if self.name.trim().is_empty() {
            return Err(format!("fault table \"{table}\": every column needs a name"));
        }
        if self.storage.is_float() {
            return Err(format!("{what}: a fault table holds whole numbers, not floating point"));
        }
        if self.per_fault == 0 || self.per_fault > MAX_PER_FAULT {
            return Err(format!("{what}: perFault is 1 to {MAX_PER_FAULT}"));
        }
        if self.stride == Some(0) {
            return Err(format!("{what}: the stride is at least 1 byte"));
        }
        if self.code_format.is_some() && !self.role.is_code() {
            return Err(format!("{what}: codeFormat is only for code and customerCode columns"));
        }
        if self.code_format == Some(CodeFormat::Obd)
            && (!matches!(self.storage, DataMode::U16HiLo | DataMode::U16LoHi) || self.bits.is_some())
        {
            return Err(format!("{what}: OBD codes are 16-bit values (u16HiLo or u16LoHi, without bits)"));
        }
        if let Some(b) = self.bits {
            let width = self.width() * 8;
            if b.width == 0 || b.offset as usize + b.width as usize > width {
                return Err(format!("{what}: {} do not fit in a {width}-bit value", b.label()));
            }
        }
        if let Some(id) = &self.value_table
            && !crate::project::is_safe_id(id)
        {
            return Err(format!("{what}: \"{id}\" is not a valid value table ID"));
        }
        Ok(())
    }
}

/// A table of faults.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct FaultTable {
    /// A safe ID, unique in the pack.
    pub id: String,
    pub name: String,
    /// The file it is in. Only in a project's pack file (a definition file has one target).
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub element_id: String,
    /// The number of faults.
    pub count: u32,
    pub columns: Vec<FaultColumn>,
}

/// One column's entry in the grid: `column` of the table, entry `entry` of the fault.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GridColumn {
    pub column: usize,
    pub entry: u32,
    pub title: String,
}

/// One cell as read.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Cell {
    pub raw: u32,
    pub text: String,
    /// Differs from the original version.
    pub changed: bool,
}

/// A cell that matched a search.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Hit {
    pub row: u32,
    pub column: usize,
    pub entry: u32,
}

/// One cell a "switch off" would change.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CellChange {
    pub row: u32,
    pub column: usize,
    pub entry: u32,
    pub column_name: String,
    pub old: String,
    pub new: String,
}

/// What switching faults off would do: the cells, and the edit that does it.
#[derive(Clone, Debug)]
pub struct SwitchOff {
    pub changes: Vec<CellChange>,
    pub proposal: Proposal,
}

impl FaultTable {
    pub fn new(id: &str, name: &str, element_id: &str, count: u32, columns: Vec<FaultColumn>) -> FaultTable {
        FaultTable { id: id.into(), name: name.into(), element_id: element_id.into(), count, columns }
    }

    /// Well formed, apart from where it lies in the file and its value tables
    /// (see [`FaultTable::validate_in`], [`Pack::validate`]).
    pub fn validate(&self) -> Result<(), String> {
        if !crate::project::is_safe_id(&self.id) {
            return Err(format!("\"{}\" is not a valid fault table ID", self.id));
        }
        if self.name.trim().is_empty() {
            return Err(format!("fault table \"{}\" needs a name", self.id));
        }
        if self.count == 0 || self.count > MAX_FAULTS {
            return Err(format!("fault table \"{}\": the number of faults is 1 to {MAX_FAULTS}", self.name));
        }
        if self.columns.is_empty() || self.columns.len() > MAX_COLUMNS {
            return Err(format!("fault table \"{}\": it has 1 to {MAX_COLUMNS} columns", self.name));
        }
        for c in &self.columns {
            c.validate(&self.name)?;
        }
        Ok(())
    }

    /// Every column lies inside a file of `len` bytes for every fault.
    pub fn validate_in(&self, len: usize) -> Result<(), String> {
        for c in &self.columns {
            match c.span(self.count) {
                Some(s) if s.end <= len => {}
                _ => return Err(format!("column \"{}\" runs past the end of the file ({len:X} bytes)", c.name)),
            }
        }
        Ok(())
    }

    /// The grid's columns: each column once per entry per fault.
    pub fn grid_columns(&self) -> Vec<GridColumn> {
        let mut out = Vec::new();
        for (i, c) in self.columns.iter().enumerate() {
            for entry in 0..c.per_fault.max(1) {
                let title = if c.per_fault > 1 { format!("{} {}", c.name, entry + 1) } else { c.name.clone() };
                out.push(GridColumn { column: i, entry, title });
            }
        }
        out
    }

    /// The stored number of one cell in `image`.
    pub fn raw(&self, image: &Image, column: usize, row: u32, entry: u32) -> Option<u32> {
        let c = self.columns.get(column)?;
        if row >= self.count || entry >= c.per_fault.max(1) {
            return None;
        }
        let word = image.read(c.entry_offset(row, entry)?, c.storage)?;
        Some(c.bits.map_or(word, |b| b.extract(word, c.storage, c.signed)))
    }

    fn original_raw(&self, image: &Image, column: usize, row: u32, entry: u32) -> Option<u32> {
        let c = self.columns.get(column)?;
        let word = image.read_baseline(c.entry_offset(row, entry)?, c.storage)?;
        Some(c.bits.map_or(word, |b| b.extract(word, c.storage, c.signed)))
    }

    /// One cell, read and shown.
    pub fn cell(&self, pack: &Pack, image: &Image, column: usize, row: u32, entry: u32) -> Option<Cell> {
        let raw = self.raw(image, column, row, entry)?;
        let changed = self.original_raw(image, column, row, entry).is_some_and(|o| o != raw);
        Some(Cell { raw, text: self.columns[column].format(pack, raw), changed })
    }

    /// Faults `rows` as rows of cells, one per grid column ([`FaultTable::grid_columns`]).
    /// A cell past the end of the image is left out of its row's `None`.
    pub fn read_rows(&self, pack: &Pack, image: &Image, rows: Range<u32>) -> Vec<Vec<Option<Cell>>> {
        let grid = self.grid_columns();
        (rows.start..rows.end.min(self.count))
            .map(|row| grid.iter().map(|g| self.cell(pack, image, g.column, row, g.entry)).collect())
            .collect()
    }

    /// The change that sets one cell to the typed `text`, for the edit history.
    /// Nothing is written. An empty proposal means the cell already holds that.
    pub fn propose_cell(&self, pack: &Pack, image: &Image, column: usize, row: u32, entry: u32, text: &str) -> Result<Proposal, String> {
        let c = self.columns.get(column).ok_or("no such column")?;
        if row >= self.count || entry >= c.per_fault.max(1) {
            return Err("no such cell".into());
        }
        let raw = c.parse(pack, text)?;
        let at = c.entry_offset(row, entry).ok_or("the cell lies past the end of the file")?;
        edit::propose_fields(image, c.storage, c.bits, &[(at, raw)], format!("set {} of fault {} in {}", c.name, row + 1, self.name))
    }

    /// Cells of code columns (`code` and `customerCode`) that match a typed code.
    ///
    /// The text is read as the column reads it (OBD `P0401`, hex `0x0401` or
    /// `$0401`), and a cell matches when it holds that number. Any text also
    /// matches the cells it is part of as shown, ignoring case, so `0401` finds
    /// `P0401` and `P04` finds every P04xx.
    pub fn find_code(&self, pack: &Pack, image: &Image, query: &str) -> Vec<Hit> {
        let q = query.trim();
        if q.is_empty() {
            return Vec::new();
        }
        let needle = q.to_lowercase();
        let hex = q
            .strip_prefix("0x")
            .or_else(|| q.strip_prefix("0X"))
            .or_else(|| q.strip_prefix('$'))
            .and_then(|h| u32::from_str_radix(h, 16).ok());
        let mut hits = Vec::new();
        for (ci, c) in self.columns.iter().enumerate().filter(|(_, c)| c.role.is_code()) {
            let exact = if c.is_obd() { parse_obd(q).map(u32::from).or(hex) } else { hex };
            for row in 0..self.count {
                for entry in 0..c.per_fault.max(1) {
                    let Some(raw) = self.raw(image, ci, row, entry) else { continue };
                    if exact == Some(raw) || c.format(pack, raw).to_lowercase().contains(&needle) {
                        hits.push(Hit { row, column: ci, entry });
                    }
                }
            }
        }
        hits.sort_by_key(|h| (h.row, h.column, h.entry));
        hits
    }

    /// The columns "switch off" changes: those with the role `enable` or `class`.
    pub fn switch_off_columns(&self) -> Vec<usize> {
        self.columns.iter().enumerate().filter(|(_, c)| matches!(c.role, FaultRole::Enable | FaultRole::Class)).map(|(i, _)| i).collect()
    }

    /// What "switch off" would do to faults `rows`: set every entry of the
    /// table's `enable` columns and `class` columns to 0. Codes, masks and all
    /// other columns are left alone. Cells already 0 are not listed. This is a
    /// change to these table cells, nothing more: what a particular ECU does
    /// with them is not known here.
    ///
    /// Refused, with the reason, when the table has no `enable` or `class`
    /// column or a row is not in the table. Nothing is written.
    pub fn switch_off(&self, pack: &Pack, image: &Image, rows: &[u32]) -> Result<SwitchOff, String> {
        let cols = self.switch_off_columns();
        if cols.is_empty() {
            return Err(format!(
                "\"{}\" has no enable or class column to set to 0, so there is nothing this can change. Add one in the table's definition.",
                self.name
            ));
        }
        if rows.iter().any(|&r| r >= self.count) {
            return Err("a fault is not in the table".into());
        }
        let mut rows: Vec<u32> = rows.to_vec();
        rows.sort_unstable();
        rows.dedup();
        // Columns can be bit fields of one word, so each clears its field in the
        // same copy: a change worked out from the image alone would put the
        // other field's old bits back.
        let data = image.data();
        let mut after = data.to_vec();
        let mut written = std::collections::BTreeSet::new();
        let mut changes = Vec::new();
        for &ci in &cols {
            let c = &self.columns[ci];
            for &row in &rows {
                for entry in 0..c.per_fault.max(1) {
                    let Some(old) = self.raw(image, ci, row, entry) else {
                        return Err(format!("column \"{}\" lies past the end of the file", c.name));
                    };
                    if old != 0 {
                        let at = c.entry_offset(row, entry).ok_or("a cell lies past the end of the file")?;
                        let cur = crate::decode(&after, at, c.storage).ok_or("a cell lies past the end of the file")?;
                        let end = at + c.storage.width();
                        c.storage.encode(c.bits.map_or(0, |b| b.insert(cur, 0)), &mut after[at..end]);
                        written.extend(at..end);
                        changes.push(CellChange {
                            row,
                            column: ci,
                            entry,
                            column_name: c.name.clone(),
                            old: c.format(pack, old),
                            new: c.format(pack, 0),
                        });
                    }
                }
            }
        }
        changes.sort_by_key(|c| (c.row, c.column, c.entry));
        let n = rows.len();
        let label = format!("set enable and class to 0 for {n} fault{} in {}", if n == 1 { "" } else { "s" }, self.name);
        let mut patches: Vec<edit::Patch> = Vec::new();
        for at in written.into_iter().filter(|&at| after[at] != data[at]) {
            match patches.last_mut() {
                Some(p) if p.offset + p.after.len() == at => {
                    p.before.push(data[at]);
                    p.after.push(after[at]);
                }
                _ => patches.push(edit::Patch { offset: at, before: vec![data[at]], after: vec![after[at]] }),
            }
        }
        let proposal = Proposal { label, patches, cells: changes.len(), clamped: 0, merge_key: None };
        Ok(SwitchOff { changes, proposal })
    }

    /// The table with every column moved by `shift`, or `None` when any column
    /// (first byte to last) is not wholly kept by `keep` (which gives where a
    /// byte range ends up, or `None` when any of it is cut).
    pub fn moved(&self, keep: impl Fn(u64, u64) -> Option<Range<u64>>) -> Option<FaultTable> {
        let mut out = self.clone();
        for c in &mut out.columns {
            let s = c.span(self.count)?;
            c.address = keep(s.start as u64, s.end as u64)?.start;
        }
        Some(out)
    }
}

/// A fault table from its JSON (the definition file's form, with or without
/// `elementId`), for tools that have only bytes. Not checked: see [`FaultTable::validate`].
pub fn table_from_json(bytes: &[u8]) -> Result<FaultTable, String> {
    serde_json::from_slice(bytes).map_err(|e| format!("not a fault table: {e}"))
}

/// An OBD code as text. The value is 16 bits: bits 15-14 are the letter (0 `P`,
/// 1 `C`, 2 `B`, 3 `U`), bits 13-12 the first digit (0 to 3), and the other
/// three nibbles follow as they are. A nibble above 9 is shown as a hex letter
/// (`0x0A12` is `P0A12`, as the manufacturer-specific hybrid codes are written),
/// so every 16-bit value has a text and [`parse_obd`] gives the value back.
pub fn obd_text(raw: u16) -> String {
    let letter = ['P', 'C', 'B', 'U'][(raw >> 14) as usize];
    format!("{letter}{}{:03X}", (raw >> 12) & 3, raw & 0x0FFF)
}

/// The value of an OBD code text (`P0123`, `u0100`, case ignored): a letter
/// `P`, `C`, `B` or `U`, a digit 0 to 3, then three hex digits. `None` for
/// anything else (including a first digit above 3).
pub fn parse_obd(text: &str) -> Option<u16> {
    let t = text.trim().as_bytes();
    if t.len() != 5 {
        return None;
    }
    let letter = match t[0].to_ascii_uppercase() {
        b'P' => 0u16,
        b'C' => 1,
        b'B' => 2,
        b'U' => 3,
        _ => return None,
    };
    let digit = (t[1] as char).to_digit(10).filter(|d| *d <= 3)? as u16;
    let mut rest = 0u16;
    for &b in &t[2..] {
        rest = rest << 4 | (b as char).to_digit(16)? as u16;
    }
    Some(letter << 14 | digit << 12 | rest)
}

#[cfg(test)]
mod tests;
