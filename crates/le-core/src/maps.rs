//! Map definitions and packs (SPEC3 §3.3 DEF-1…8, §6).
//!
//! A **map** is a value, curve or table over image bytes, with optional axes.
//! Its definition belongs to the project; its values come from whatever image
//! is being viewed. Every map has a stable ID and belongs to exactly one
//! **pack**: a named, switchable layer of maps saved as `packs/<packId>.json`.
//!
//! Cells are stored row after row or column after column, each followed by
//! `cell_stride` spare bytes and each row (column, when stored by columns) by
//! `row_stride` more (WinOLS `SkipBytes` / `LineSkipBytes`, DEF-6). A map's
//! values may be bit fields packed into their storage word (DEF-8). Axes count,
//! hold fixed values, are read from memory (and may be shared), or sit inside
//! the map, one breakpoint just before each row's values (DEF-7, the "Denso"
//! layout).
//!
//! The shown value is `(stored + pre_offset) × factor + offset`, or with
//! `reciprocal` `factor / (stored + pre_offset) + offset` (DEF-6),
//! or, with a [`Formula`], whatever that formula of the stored number gives
//! (`crate::expr`). A map may name some stored numbers as text (number-to-text,
//! its own list or a pack's shared [`ValueTable`]), refuse values past its
//! bounds, and be shown transposed or mirrored: those change which bytes a
//! shown cell is, not the bytes themselves.
//!
//! **Converting.** Everything that turns a stored number into a shown value, or
//! back, goes through [`MapDef::value_of`] and [`MapDef::try_raw_for`] (and
//! the functions built on them), which know every kind of conversion. The
//! [`MapDef::view`] it still offers is a plain factor and offset (the nearest
//! line, for a formula or reciprocal map): fine for sizing a column, wrong for
//! a value.

use std::ops::Range;

use serde::{Deserialize, Serialize};

use self::axis::domain_of;
pub use self::axis::{Axis, AxisDir, AxisEncoding, AxisPlan, AxisSource, axis_users};
pub use self::checkpoint::MapCheckpoint;
pub(crate) use self::conversion::tidy;
pub use self::conversion::{Scaling, eval_formula, reciprocal_from_points, scaling_from_formula};
pub use self::detect::{COMMON_SIZES, GridSize};
pub use self::display::DisplayUnit;
mod scales;
pub use self::editing::{
    Along, CellPos, Corners, Edges, interpolate, interpolate_both, parse_table, paste_cells, smooth, to_text, two_point,
};
pub use self::pack::{Memory, MemoryRegion, Pack, PackSource, RamRange, SourceLoss, SourceSkip};
pub use self::replace_breakpoint::{ReplacedBreakpoint, default_breakpoint, replace_breakpoint};
pub use self::resample::{BreakpointError, Resampled, rank_breakpoints, resample, resample_grid};
pub use self::smoothing::{SmoothOptions, smooth_with};
pub use self::validate::overlap;
pub use crate::expr::{Domain, Editing, Formula};
use crate::valuetable::Resolved;
pub use crate::valuetable::{ValueEntry, ValueTable};
use crate::view::{Base, DataView, Show};
use crate::{DataMode, Image};
pub use scales::NamedScale;

/// Axes: where their breakpoints come from, and reading them.
mod axis;
/// Axis descriptions learned from described maps.
pub mod axis_profiles;
/// Multi-map edits and code-bank comparisons.
pub mod batch;
/// A temporary restore point for a map's stored values and breakpoints.
mod checkpoint;
/// Turning stored numbers into shown values and back, and formatting them.
mod conversion;
/// Guessing a table's shape and finding maps in bytes.
mod detect;
/// Temporary engineering units for a map window.
mod display;
/// Edits to a map's values: proposals, interpolation, smoothing and pasting.
mod editing;
/// Copying properties of one map onto others, and what that would do.
pub mod fitting;
/// Several maps read and edited as one table.
pub mod join;
/// The per-user file of naming rules.
pub mod label_store;
/// A definition moved or copied to other bytes.
mod moving;
/// The pack: its source, memory layout, tables and checks.
mod pack;
/// Clipboard tables with axis headers or masked values.
pub mod paste;
pub mod properties;
/// Reviewed, typed numeric edits for known definitions on another version.
pub mod recipe;
/// Giving a breakpoint's slot in the file to a new one.
mod replace_breakpoint;
/// Resampling a map onto new breakpoints.
mod resample;
/// Rules that name existing definitions by size, values and axis ends.
pub mod rules;
/// Copies of a map at regular distances.
pub mod run;
pub mod selection_fill;
/// Smoothing with a strength, a direction and fixed edges.
mod smoothing;
/// Checking a definition against its image: sizes, overlaps, placement.
mod validate;

/// The schema a project's pack file is written in, whatever its maps use.
pub const PACK_SCHEMA_VERSION: u32 = 4;
/// The oldest schema of a pack file that is read. LlandowEditor 0.0.11 writes
/// the lowest of 1 to 4 that has what the maps use; each is schema 4 without
/// something ([`Pack::check_schema`]). Raise this to refuse those packs.
pub const OLDEST_PACK_READ: u32 = 1;
/// The largest map accepted, in cells (a 256 × 256 table, or a curve that long).
/// Either side may be anything up to this; it is the total that is limited.
pub const MAX_CELLS: usize = crate::limits::MAX_CELLS;

/// Where a pack came from (DEF-3).
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum Origin {
    User,
    Imported,
    Library,
    Scan,
    Family,
}

impl Origin {
    pub fn label(self) -> &'static str {
        match self {
            Origin::User => "user",
            Origin::Imported => "imported",
            Origin::Library => "library",
            Origin::Scan => "scan",
            Origin::Family => "family detection",
        }
    }
}

/// A value packed into some bits of its storage word (DEF-8): `width` bits
/// from bit `offset` (0 is the lowest). Writing one changes only those bits.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct BitField {
    pub offset: u8,
    pub width: u8,
}

impl BitField {
    /// The field's bits where they sit in the word.
    pub fn mask(self) -> u32 {
        self.low_mask() << self.offset
    }

    /// `width` ones, shifted down.
    pub fn low_mask(self) -> u32 {
        if self.width >= 32 { u32::MAX } else { (1u32 << self.width) - 1 }
    }

    /// The field out of a word, shifted down. Signed, it is sign-extended to
    /// fill `mode`'s width, so a [`DataView`] of `mode` reads it as its number.
    pub fn extract(self, word: u32, mode: DataMode, signed: bool) -> u32 {
        let f = (word >> self.offset) & self.low_mask();
        if signed && self.width > 0 && self.width < 32 && f & (1 << (self.width - 1)) != 0 {
            (f | !self.low_mask()) & word_mask(mode)
        } else {
            f
        }
    }

    /// `word` with the field set to `field` (its low bits) and every other bit kept.
    pub fn insert(self, word: u32, field: u32) -> u32 {
        (word & !self.mask()) | ((field & self.low_mask()) << self.offset)
    }

    /// Smallest and largest number the field holds.
    pub fn int_range(self, signed: bool) -> (i64, i64) {
        let bits = self.width as u32;
        if signed { (-(1i64 << (bits - 1)), (1i64 << (bits - 1)) - 1) } else { (0, (1i64 << bits) - 1) }
    }

    /// "bits 4–7" or "bit 3".
    pub fn label(self) -> String {
        match self.width {
            // Refused by `MapDef::validate`, but still named without underflowing.
            0 => format!("no bits at bit {}", self.offset),
            1 => format!("bit {}", self.offset),
            w => format!("bits {}–{}", self.offset, self.offset as u32 + w as u32 - 1),
        }
    }
}

/// All the bits a cell of `mode` holds.
fn word_mask(mode: DataMode) -> u32 {
    if mode.width() >= 4 { u32::MAX } else { (1u32 << (mode.width() * 8)) - 1 }
}

fn is_zero(n: &u32) -> bool {
    *n == 0
}

fn is_zero_f64(n: &f64) -> bool {
    *n == 0.0
}

fn is_false(b: &bool) -> bool {
    !*b
}

/// The lowest and highest shown value the editor will write into a map
/// (DEF-6). A change that would take any cell past them is refused; cells
/// already outside are left as they are, and restoring the original is
/// always allowed.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Default)]
#[serde(rename_all = "camelCase")]
pub struct Bounds {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub min: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max: Option<f64>,
}

impl Bounds {
    pub fn is_none(&self) -> bool {
        self.min.is_none() && self.max.is_none()
    }

    pub fn contains(&self, v: f64) -> bool {
        self.min.is_none_or(|m| v >= m) && self.max.is_none_or(|m| v <= m)
    }

    /// `v` moved inside the bounds.
    pub fn clamp(&self, v: f64) -> f64 {
        let v = self.min.map_or(v, |m| v.max(m));
        self.max.map_or(v, |m| v.min(m))
    }

    /// "0 to 100", "at least 0", "at most 100".
    pub fn label(&self) -> String {
        match (self.min, self.max) {
            (Some(a), Some(b)) => format!("{a} to {b}"),
            (Some(a), None) => format!("at least {a}"),
            (None, Some(b)) => format!("at most {b}"),
            (None, None) => "none".into(),
        }
    }
}

/// A stored number shown as text (number-to-text, DEF-6), e.g. 0 as "Off".
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ValueText {
    pub stored: i64,
    pub text: String,
}

/// Read number-to-text lines: `0 = Off`, one per line (`:` or a tab also
/// separate them). Blank lines are skipped.
pub fn parse_value_texts(text: &str) -> Result<Vec<ValueText>, String> {
    let mut out: Vec<ValueText> = Vec::new();
    for line in text.lines().map(str::trim).filter(|l| !l.is_empty()) {
        let Some((n, t)) = line.split_once(['=', ':', '\t']) else {
            return Err(format!("\"{line}\": write each as number = text"));
        };
        let n = n.trim();
        let stored = match n.strip_prefix("0x").or_else(|| n.strip_prefix("0X")) {
            Some(h) => i64::from_str_radix(h, 16).ok(),
            None => n.parse::<i64>().ok(),
        }
        .ok_or_else(|| format!("\"{n}\" is not a whole number"))?;
        let t = t.trim();
        if t.is_empty() {
            return Err(format!("{stored} has no text"));
        }
        if out.iter().any(|v| v.stored == stored) {
            return Err(format!("{stored} is named twice"));
        }
        out.push(ValueText { stored, text: t.to_string() });
    }
    Ok(out)
}

/// Number-to-text lines as [`parse_value_texts`] reads them.
pub fn value_texts_text(texts: &[ValueText]) -> String {
    texts.iter().map(|v| format!("{} = {}", v.stored, v.text)).collect::<Vec<_>>().join("\n")
}

/// Evidence about the image that a detector interpreted, independent of whether
/// the user has since checked the map. Absent fields carry no implied confidence.
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct DetectionEvidence {
    pub detector: String,
    pub method: String,
    pub confidence: Option<u8>,
    pub conflict: bool,
    pub bank: Option<String>,
    pub source_sha256: String,
    pub role: Option<String>,
    pub note: Option<String>,
}

/// Original channel identity and conversion descriptions. These are inert
/// source records, never a binding, a formula or authority to execute code.
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct SourceMetadata {
    pub source: String,
    pub channel_id: String,
    pub symbol: String,
    pub scales: Vec<SourceScale>,
    /// Optional captions for an index axis, one per point before display mirrors.
    /// Empty entries are intentional. They never change the numeric coordinates.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub labels: Vec<String>,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct SourceScale {
    pub name: String,
    pub category: String,
    pub unit: String,
    pub expression: String,
    pub inverse: String,
    pub format: String,
}

/// One map definition (DEF-6).
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct MapDef {
    /// Stable and internal: never shown for editing, never reused (DEF-2).
    pub map_id: String,
    pub name: String,
    /// The short identifier a tuner knows the map by, such as `KFMIRL` (WinOLS's "Id").
    #[serde(default)]
    pub symbol: String,
    #[serde(default)]
    pub description: String,
    /// The name and description in other languages, by language code
    /// (`crate::languages`). Never holds the language `name` is written in.
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub translations: std::collections::BTreeMap<String, crate::languages::MapText>,
    /// The language `name` and `description` are written in, when it is not
    /// the pack's: a map with no text in the pack's language keeps its own.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text_language: Option<String>,
    /// Folder path inside the pack, `/`-separated; empty for the top.
    #[serde(default)]
    pub folder: String,
    pub element_id: String,
    pub address: u64,
    pub columns: u32,
    pub rows: u32,
    pub storage: DataMode,
    #[serde(default)]
    pub signed: bool,
    /// Cells are stored column after column (otherwise row after row).
    #[serde(default)]
    pub column_major: bool,
    /// The first stored row belongs to the last logical row. Independent of
    /// display mirrors and the order of either axis in memory.
    #[serde(default, skip_serializing_if = "is_false")]
    pub rows_reversed: bool,
    /// Spare bytes after every cell (WinOLS `SkipBytes`).
    #[serde(default, skip_serializing_if = "is_zero")]
    pub cell_stride: u32,
    /// Spare bytes after every row, or every column when stored by columns
    /// (WinOLS `LineSkipBytes`), after the last cell's own `cell_stride`.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub row_stride: u32,
    /// The values are bit fields of the storage word (DEF-8).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bits: Option<BitField>,
    /// Shown value = (stored number + `pre_offset`) × factor + offset, or with
    /// `reciprocal`, factor / (stored number + `pre_offset`) + offset. With a
    /// `formula` these four are only the nearest line over the storage range
    /// ([`MapDef::sync_linear_fit`]), kept for readers that have no formulas.
    pub factor: f64,
    #[serde(default)]
    pub offset: f64,
    /// Added to the stored number before the factor (a leading offset).
    #[serde(default, skip_serializing_if = "is_zero_f64")]
    pub pre_offset: f64,
    /// The factor is divided by the stored number instead of multiplying it.
    #[serde(default, skip_serializing_if = "is_false")]
    pub reciprocal: bool,
    /// A conversion that is not a line or a reciprocal: when present it gives
    /// the shown value, and `factor`, `offset`, `pre_offset` and `reciprocal`
    /// do not.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub formula: Option<Formula>,
    /// Alternative value conversions for this storage layout. The native
    /// conversion remains authoritative when no display scale is selected.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub scales: Vec<NamedScale>,
    #[serde(default)]
    pub precision: Option<u8>,
    #[serde(default)]
    pub unit: String,
    /// Shown values the editor will not write past.
    #[serde(default, skip_serializing_if = "Bounds::is_none")]
    pub bounds: Bounds,
    /// Stored numbers shown as text.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub value_texts: Vec<ValueText>,
    /// The ID of a [`ValueTable`] of the pack, for text a map shares with
    /// others. A map has its own `value_texts` or a table, not both.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub value_table: Option<String>,
    /// The symbols of the pack that feed the map's axes and its output
    /// (`ltdef` 6.3). Shown and kept; nothing is computed from them.
    #[serde(default, skip_serializing_if = "crate::symbols::Inputs::is_empty")]
    pub inputs: crate::symbols::Inputs,
    /// The table `value_table` names, when the map was given it
    /// ([`Pack::with_table`]). Never saved.
    #[serde(skip)]
    pub table: Resolved,
    /// Initial cell display when opening the map. This leaves the stored
    /// values, conversion and edit operations unchanged.
    #[serde(default, skip_serializing_if = "Show::is_current")]
    pub initial_show: Show,
    /// Shown with rows and columns swapped: shown row `r`, column `c` is the
    /// stored grid's row `c`, column `r` (and `columns` × `rows` is the shown size).
    #[serde(default, skip_serializing_if = "is_false")]
    pub transpose: bool,
    /// Shown with the columns in reverse order (the X axis too, when it is read
    /// from memory).
    #[serde(default, skip_serializing_if = "is_false")]
    pub mirror_x: bool,
    /// Shown with the rows in reverse order (the Y axis too).
    #[serde(default, skip_serializing_if = "is_false")]
    pub mirror_y: bool,
    /// Breakpoints across the columns.
    #[serde(default)]
    pub x_axis: Axis,
    /// Breakpoints down the rows.
    #[serde(default)]
    pub y_axis: Axis,
    #[serde(default)]
    pub comment: String,
    /// Found by a detector and not yet checked by the user: drawn as needing
    /// attention in the map list and in its own colour in the hex view, until
    /// the user confirms it.
    #[serde(default, skip_serializing_if = "is_false")]
    pub potential: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub evidence: Option<DetectionEvidence>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_metadata: Option<Box<SourceMetadata>>,
    /// Locked against edits in the map window (TunerPro's read-only flag):
    /// steps, typed values, pastes and the rest are refused. Putting cells back
    /// to the original stays allowed. The hex view is not affected.
    #[serde(default, skip_serializing_if = "is_false")]
    pub read_only: bool,
    /// What one `+`/`-` adds to the shown value; `None` is one stored count.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub step: Option<f64>,
    /// How many steps Ctrl+`+`/`-` takes at once; `None` is [`COARSE_STEPS`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub coarse_steps: Option<u32>,
}

/// Steps in one coarse step when a map does not say.
pub const COARSE_STEPS: u32 = 10;

/// What makes two maps "the same find": the file, where, its shape and how
/// it is stored. A detector's re-run and the dismissed list compare maps by
/// it; names, folders and scaling may differ (the user may have changed them).
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct FindKey {
    pub element_id: String,
    pub address: u64,
    pub columns: u32,
    pub rows: u32,
    pub storage: DataMode,
}

/// A dismissed find or a hidden source definition. The project keeps the
/// supplied map so the user can restore it, including after another scan.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Dismissed {
    pub map: MapDef,
    pub dismissed_at: String,
}

/// What a map is, from its shape.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Shape {
    Value,
    Curve,
    Table,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CellLayout {
    start: usize,
    lines: usize,
    along: usize,
    line_step: usize,
    step: usize,
    width: usize,
}

impl CellLayout {
    /// Iterate in physical order, merging adjacent cells within each row.
    pub fn ranges(&self) -> Vec<Range<usize>> {
        if self.lines == 0 || self.along == 0 {
            return Vec::new();
        }
        if self.step == self.width && self.line_step == self.along * self.width {
            return std::iter::once(self.start..self.start + self.lines * self.line_step).collect();
        }
        let mut ranges = Vec::new();
        for line in 0..self.lines {
            let start = self.start + line * self.line_step;
            if self.step == self.width {
                ranges.push(start..start + self.along * self.width);
            } else {
                for i in 0..self.along {
                    let at = start + i * self.step;
                    ranges.push(at..at + self.width);
                }
            }
        }
        ranges
    }

    pub fn contains(&self, offset: usize) -> bool {
        let Some(relative) = offset.checked_sub(self.start) else { return false };
        if self.line_step == 0 || relative / self.line_step >= self.lines {
            return false;
        }
        let within = relative % self.line_step;
        within / self.step < self.along && within % self.step < self.width
    }
}

impl MapDef {
    /// A new map at `address` with a fresh ID and no conversion.
    pub fn new(name: &str, element_id: &str, address: u64, columns: u32, rows: u32, storage: DataMode) -> MapDef {
        MapDef {
            map_id: new_id(),
            name: name.to_string(),
            symbol: String::new(),
            description: String::new(),
            translations: Default::default(),
            text_language: None,
            folder: String::new(),
            element_id: element_id.to_string(),
            address,
            columns,
            rows,
            storage,
            signed: false,
            column_major: false,
            rows_reversed: false,
            cell_stride: 0,
            row_stride: 0,
            bits: None,
            factor: 1.0,
            offset: 0.0,
            pre_offset: 0.0,
            reciprocal: false,
            formula: None,
            scales: Vec::new(),
            precision: None,
            unit: String::new(),
            bounds: Bounds::default(),
            value_texts: Vec::new(),
            value_table: None,
            inputs: Default::default(),
            table: Resolved::default(),
            initial_show: Show::Current,
            transpose: false,
            mirror_x: false,
            mirror_y: false,
            x_axis: Axis::default(),
            y_axis: Axis::default(),
            comment: String::new(),
            potential: false,
            evidence: None,
            source_metadata: None,
            read_only: false,
            step: None,
            coarse_steps: None,
        }
    }

    pub fn has_axis_layout(&self) -> bool {
        self.x_axis.has_layout() || self.y_axis.has_layout()
    }

    pub fn has_cumulative_axes(&self) -> bool {
        self.x_axis.cumulative() || self.y_axis.cumulative()
    }

    pub fn has_source_metadata(&self) -> bool {
        self.source_metadata.is_some() || self.x_axis.source_metadata.is_some() || self.y_axis.source_metadata.is_some()
    }

    /// The key this map is matched by as a find.
    pub fn find_key(&self) -> FindKey {
        FindKey {
            element_id: self.element_id.clone(),
            address: self.address,
            columns: self.columns,
            rows: self.rows,
            storage: self.storage,
        }
    }

    pub fn shape(&self) -> Shape {
        match (self.columns, self.rows) {
            (1, 1) => Shape::Value,
            (1, _) | (_, 1) => Shape::Curve,
            _ => Shape::Table,
        }
    }

    /// "16×12", or "8" for a curve, or "1" for a value.
    pub fn size_text(&self) -> String {
        match self.shape() {
            Shape::Table => format!("{}×{}", self.columns, self.rows),
            _ => format!("{}", self.columns.max(self.rows)),
        }
    }

    pub fn cells(&self) -> usize {
        self.columns as usize * self.rows as usize
    }

    pub fn width(&self) -> usize {
        self.storage.width()
    }

    /// Bytes from one cell to the next along a stored row (or column).
    pub fn cell_step(&self) -> usize {
        self.width() + self.cell_stride as usize
    }

    /// Bytes from the start of one stored row (or column) to the next.
    pub fn line_step(&self) -> usize {
        let (rows, cols) = self.stored_size();
        let along = if self.column_major { rows } else { cols };
        along * self.cell_step() + self.row_stride as usize
    }

    /// Rows and columns of the grid as stored: the shown size, swapped when transposed.
    pub fn stored_size(&self) -> (usize, usize) {
        let (r, c) = (self.rows as usize, self.columns as usize);
        if self.transpose { (c, r) } else { (r, c) }
    }

    /// Undo the display mirrors and transpose before applying the stored row
    /// order. This keeps the base address at the first physical cell.
    pub fn stored_cell(&self, row: usize, col: usize) -> (usize, usize) {
        let reverse = |len: usize, index: usize| len.saturating_sub(1).saturating_sub(index);
        let r = if self.mirror_y { reverse(self.rows as usize, row) } else { row };
        let c = if self.mirror_x { reverse(self.columns as usize, col) } else { col };
        let (r, c) = if self.transpose { (c, r) } else { (r, c) };
        let stored_row = if self.rows_reversed { reverse(self.stored_size().0, r) } else { r };
        (stored_row, c)
    }

    /// Byte offset of the stored grid's cell `row`, `col`.
    fn stored_offset(&self, row: usize, col: usize) -> usize {
        let (line, along) = if self.column_major { (col, row) } else { (row, col) };
        self.address as usize + line * self.line_step() + along * self.cell_step()
    }

    /// Whether the map is shown other than as stored.
    pub fn reorganised(&self) -> bool {
        self.transpose || self.mirror_x || self.mirror_y || self.rows_reversed
    }

    /// Whether the cells follow each other with no bytes between them.
    pub fn is_contiguous(&self) -> bool {
        self.cell_stride == 0 && self.row_stride == 0
    }

    /// From the first value's first byte to the last value's last byte (not the
    /// axes). With strides there are bytes in it that are not the map's:
    /// [`MapDef::cell_ranges`] has exactly the map's own.
    pub fn extent(&self) -> Range<usize> {
        let a = self.address as usize;
        if self.cells() == 0 {
            return a..a;
        }
        let (rows, cols) = self.stored_size();
        a..self.stored_offset(rows - 1, cols - 1) + self.width()
    }

    /// Byte offset of the shown cell in `row`, `col`.
    pub fn cell_offset(&self, row: usize, col: usize) -> usize {
        let (r, c) = self.stored_cell(row, col);
        self.stored_offset(r, c)
    }

    /// A compact physical layout for repeated cursor hit-testing. A row's
    /// padding and the bytes skipped between values never belong to a cell.
    pub fn cell_layout(&self) -> CellLayout {
        let (rows, columns) = self.stored_size();
        let (lines, along) = if self.column_major { (columns, rows) } else { (rows, columns) };
        CellLayout { start: self.address as usize, lines, along, line_step: self.line_step(), step: self.cell_step(), width: self.width() }
    }

    pub fn contains_cell_byte(&self, offset: usize) -> bool {
        self.cell_layout().contains(offset)
    }

    /// The bytes of every value, sorted and merged where they touch.
    pub fn cell_ranges(&self) -> Vec<Range<usize>> {
        self.cell_layout().ranges()
    }

    /// The view the map's values are read, shown and typed with. It carries
    /// factor and offset (the leading offset folded into the offset); a
    /// reciprocal conversion, a formula and number-to-text are only in the
    /// map's own functions ([`MapDef::value_of`], [`MapDef::format_cell`], …).
    /// For a map that is not [`MapDef::is_linear`] this is the nearest line:
    /// good for sizing and for the hex view, never for a value.
    pub fn view(&self, show: Show) -> DataView {
        DataView {
            mode: self.storage,
            signed: self.signed,
            base: Base::Decimal,
            show,
            factor: self.factor,
            offset: if self.reciprocal { self.offset } else { self.offset + self.pre_offset * self.factor },
            precision: self.precision,
            unit: self.unit.clone(),
            ..DataView::default()
        }
    }

    /// Byte ranges of the given cells, sorted and merged where they touch.
    pub fn ranges(&self, cells: impl IntoIterator<Item = (usize, usize)>) -> Vec<Range<usize>> {
        let w = self.width();
        let mut starts: Vec<usize> = cells.into_iter().map(|(r, c)| self.cell_offset(r, c)).collect();
        starts.sort_unstable();
        starts.dedup();
        let mut out: Vec<Range<usize>> = Vec::new();
        for s in starts {
            match out.last_mut() {
                Some(last) if last.end == s => last.end = s + w,
                _ => out.push(s..s + w),
            }
        }
        out
    }

    /// The map's own bytes and its axes' bytes in the image.
    pub fn occupied(&self) -> Vec<Range<usize>> {
        let mut v = self.cell_ranges();
        v.extend(self.axis_ranges(AxisDir::X));
        v.extend(self.axis_ranges(AxisDir::Y));
        v
    }

    /// Whether stored cells or breakpoints differ from the image baseline.
    /// Compare raw values so formulas and display rounding cannot hide edits.
    pub fn is_changed(&self, image: &Image) -> bool {
        image.changed_bytes() != 0 && self.is_changed_from(image, image.baseline())
    }

    /// Compare with an explicit saved version without rebasing the live
    /// image or copying it. Shared breakpoints belong to each map using them.
    pub fn is_changed_from(&self, image: &Image, baseline: &[u8]) -> bool {
        self.is_changed_bytes(image.data(), baseline)
    }

    /// Test an inactive memory without copying it into an editor image.
    pub fn is_changed_bytes(&self, current: &[u8], baseline: &[u8]) -> bool {
        let changed = |r: Range<usize>| current.get(r.clone()) != baseline.get(r);
        if [AxisDir::X, AxisDir::Y].into_iter().any(|dir| {
            let axis = self.axis(dir);
            if let Some(range) = axis.extent(self.axis_len(dir)) {
                return changed(range);
            }
            axis.is_stored() && self.axis_ranges(dir).into_iter().any(changed)
        }) {
            return true;
        }
        if self.bits.is_none() && self.is_contiguous() {
            return changed(self.extent());
        }
        // Leave stride gaps and neighbouring bit fields out of the comparison.
        (0..self.rows as usize).any(|r| {
            (0..self.columns as usize).any(|c| {
                let stored = crate::decode(baseline, self.cell_offset(r, c), self.storage).map(|word| self.field(word));
                crate::decode(current, self.cell_offset(r, c), self.storage).map(|word| self.field(word)) != stored
            })
        })
    }
}

/// The most value tables a pack may have.
pub const MAX_VALUE_TABLES: usize = crate::limits::MAX_VALUE_TABLES;

// --- edits on a map -------------------------------------------------

/// A fresh 32-hex-digit ID.
pub fn new_id() -> String {
    uuid::Uuid::new_v4().simple().to_string()
}

/// A map's layout suggested from a selection: `cells` cells in `rows` rows
/// (rectangle) or in one run.
pub fn layout_from(cells: usize, rows: usize) -> GridSize {
    if rows > 1 && cells.is_multiple_of(rows) { GridSize::new((cells / rows) as u32, rows as u32) } else { GridSize::new(cells as u32, 1) }
}

impl MapDef {
    /// Where the same layout repeated would start: just after this map's last
    /// stored row (or column), its spare bytes included.
    pub fn next_address(&self) -> u64 {
        let (rows, cols) = self.stored_size();
        let lines = if self.column_major { cols } else { rows };
        self.address + (lines * self.line_step()) as u64
    }

    /// This map's layout again, right after it (MAP-2, repeating layouts): a new
    /// ID, the next address and the next name ("Trim 1" → "Trim 2", "Map at
    /// 200" → "Map at 230", otherwise " 2" added). Everything else is copied; axes read from memory stay
    /// where they are, as maps that repeat usually share them.
    pub fn next_copy(&self) -> MapDef {
        let mut m = self.clone();
        m.map_id = new_id();
        m.address = self.next_address();
        m.evidence = None;
        // A map still named after its address ("Map at 4A20") takes the new one.
        m.name = match self.name.strip_suffix(&format!("{:X}", self.address)) {
            Some(head) if head.ends_with(' ') => format!("{head}{:X}", m.address),
            _ => next_name(&self.name),
        };
        m.symbol = if self.symbol.ends_with(|c: char| c.is_ascii_digit()) { next_name(&self.symbol) } else { String::new() };
        m
    }
}

/// "Trim 1" → "Trim 2", "KF09" → "KF10", "Boost" → "Boost 2".
pub fn next_name(name: &str) -> String {
    let digits = name.chars().rev().take_while(|c| c.is_ascii_digit()).count();
    if digits == 0 {
        return format!("{name} 2");
    }
    let (head, num) = name.split_at(name.len() - digits);
    match num.parse::<u64>() {
        Ok(n) => format!("{head}{:0width$}", n + 1, width = digits),
        Err(_) => format!("{name} 2"),
    }
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod shared_axes;

#[cfg(test)]
mod layouts;

#[cfg(test)]
mod stored_rows;

/// DEF-6 fields beyond factor and offset, copy-to-next (MAP-2) and resampling (MAP-9).
#[cfg(test)]
mod definition_fields;

#[cfg(test)]
mod potential_tests;

#[cfg(test)]
mod numeric_tests;

/// Corners of a block from two (row, column) pairs, for short test fixtures.
#[cfg(test)]
fn corners(from: (usize, usize), to: (usize, usize)) -> Corners {
    Corners::new(CellPos::new(from.0, from.1), CellPos::new(to.0, to.1))
}
