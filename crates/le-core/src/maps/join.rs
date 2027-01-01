//! Several maps read and edited as one table.
//!
//! Some tables are stored in blocks that no one definition covers: their rows
//! (or columns) lie in separate places, at unequal distances or in another
//! order. Each block is then an ordinary map, and a **join** is an ordered list
//! of such parts shown as one table. A join is a view: nothing about it is
//! written into a pack, and the parts stay separate maps everywhere else.
//!
//! [`Joined::build`] checks that the parts fit together and makes a plain
//! [`MapDef`] of the joined size at address 0, with a table that gives, for
//! every byte of that definition's cells, the byte of the file it stands for.
//! [`Joined::image`] gathers those bytes into a small image of their own. Every
//! function of a map then works unchanged on that definition and that image
//! (values, edits, interpolation, smoothing, copy and paste), and
//! [`Joined::proposal`] turns the change they propose into the same change on
//! the bytes of the file.
//!
//! The byte table is the only thing here that knows where a joined cell is
//! stored. It is filled from each part's own [`MapDef::cell_offset`], so a
//! part's strides, transposing, mirrors and row order stay that part's business
//! and no layout rule is written a second time.

use std::ops::Range;

use serde::{Deserialize, Serialize};

use super::{Axis, AxisDir, AxisSource, MAX_CELLS, MapDef, Pack};
use crate::edit::{Patch, Proposal};
use crate::{DataMode, Image};

pub mod file;

/// The most parts a join may have.
pub const MAX_PARTS: usize = 256;

/// What a change is refused with when the bytes, or the table, it was worked
/// out on are no longer the ones it would be written to.
pub const EXPIRED: &str = "The edit target changed. Preview the change again.";

/// A part of a join as it is saved: the ID of its pack, then of the map.
pub type Member = (String, String);

/// How the parts of a join are put together.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[serde(rename_all = "camelCase")]
pub enum Kind {
    /// The parts below each other: each adds its rows.
    Rows,
    /// The parts side by side: each adds its columns.
    Columns,
    /// Two 8-bit parts: the high bytes, then the low bytes, of one 16-bit number.
    Bytes,
}

/// How the number of a [`Kind::Bytes`] join is read and shown. Neither 8-bit
/// part can say this, so the join carries it.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ValueSpec {
    pub signed: bool,
    pub factor: f64,
    pub offset: f64,
    pub unit: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub precision: Option<u8>,
}

impl Default for ValueSpec {
    fn default() -> Self {
        ValueSpec { signed: false, factor: 1.0, offset: 0.0, unit: String::new(), precision: None }
    }
}

/// One join as the user made it: its name, how the parts are put together and
/// which maps they are, in join order.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Record {
    pub name: String,
    pub kind: Kind,
    pub members: Vec<Member>,
    /// For [`Kind::Bytes`] only.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub value: Option<ValueSpec>,
}

/// The cell of a part that a joined cell is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Owner {
    /// The part's place in the join's order.
    pub part: usize,
    /// The cell as the part itself shows it.
    pub row: usize,
    pub col: usize,
}

/// The maps `members` name, in that order, each with the value table it uses.
/// A pack that is switched off counts as missing, as it does everywhere else.
pub fn resolve(packs: &[(&Pack, bool)], members: &[Member]) -> Result<Vec<MapDef>, String> {
    members
        .iter()
        .map(|(pack_id, map_id)| {
            let (pack, _) = packs.iter().find(|(pack, on)| *on && pack.pack_id == *pack_id).ok_or("Missing or disabled pack.")?;
            let map = pack.map(map_id).ok_or("Missing map.")?;
            Ok(pack.with_table(map))
        })
        .collect()
}

/// Parts checked and put together. It belongs to the definitions and the image
/// it was built from: build it again when either changes.
#[derive(Clone, Debug)]
pub struct Joined {
    kind: Kind,
    def: MapDef,
    parts: Vec<MapDef>,
    /// The first joined row (or column) of each part.
    starts: Vec<usize>,
    /// For every byte of `def`'s cells, the byte of the element it stands for.
    /// No byte of the element is in it twice.
    bytes: Vec<usize>,
}

impl Joined {
    /// Join `parts`, in that order, as `kind`. `element` is the memory `image`
    /// holds. `value` is used by [`Kind::Bytes`] alone, where none reads the
    /// number unsigned and as it is stored. Refused, with the reason, when the
    /// parts do not fit together; nothing is read from or written to a pack.
    pub fn build(
        name: &str,
        kind: Kind,
        value: Option<&ValueSpec>,
        parts: &[&MapDef],
        element: &str,
        image: &Image,
    ) -> Result<Joined, String> {
        if parts.len() < 2 {
            return Err("Select at least two maps.".into());
        }
        if parts.len() > MAX_PARTS {
            return Err(format!("A join takes at most {MAX_PARTS} maps."));
        }
        if let Some(part) = parts.iter().find(|p| p.potential) {
            return Err(format!("Confirm {} first.", part.name));
        }
        // Before the parts are checked against the image: it must be theirs.
        if parts.iter().any(|p| p.element_id != parts[0].element_id) {
            return Err("Choose maps in one memory.".into());
        }
        if parts[0].element_id != element {
            return Err("Switch to the join's memory to open it.".into());
        }
        for part in parts {
            part.validate(image.len()).map_err(|e| format!("{}: {e}", part.name))?;
        }
        match (kind, value) {
            (Kind::Rows | Kind::Columns, _) => Self::grid(name, kind, parts, image),
            (Kind::Bytes, Some(value)) => Self::bytes(name, value, parts, image),
            (Kind::Bytes, None) => Self::bytes(name, &ValueSpec::default(), parts, image),
        }
    }

    /// [`Joined::build`] for a saved join, whose parts are looked up in `packs`.
    pub fn from_record(record: &Record, packs: &[(&Pack, bool)], element: &str, image: &Image) -> Result<Joined, String> {
        let parts = resolve(packs, &record.members)?;
        Self::build(&record.name, record.kind, record.value.as_ref(), &parts.iter().collect::<Vec<_>>(), element, image)
    }

    /// Rows or columns: parts that already passed the checks every kind shares.
    fn grid(name: &str, kind: Kind, parts: &[&MapDef], image: &Image) -> Result<Joined, String> {
        let first = parts[0];
        // The direction the parts follow each other in, and the one they share.
        let (along, across) = if kind == Kind::Columns { (AxisDir::X, AxisDir::Y) } else { (AxisDir::Y, AxisDir::X) };
        for part in &parts[1..] {
            same_length(part, first, across)?;
            if !converted_alike(part, first) {
                return Err(format!("{} is stored or converted differently from {}.", part.name, first.name));
            }
        }
        // Before anything is sized by it. Each part alone has passed this limit.
        let cells: usize = parts.iter().map(|p| p.cells()).sum();
        if cells > MAX_CELLS {
            return Err(format!("{cells} cells is more than the {MAX_CELLS} a map may have"));
        }
        let mut starts = Vec::with_capacity(parts.len());
        let mut length = 0;
        for part in parts {
            starts.push(length);
            length += part.axis_len(along);
        }
        let (columns, rows) = match along {
            AxisDir::X => (length, first.rows as usize),
            AxisDir::Y => (first.columns as usize, length),
        };

        let width = first.width();
        let mut bytes = Vec::with_capacity(cells * width);
        // The first byte of every cell with its part, to find bytes used twice.
        let mut owned = Vec::with_capacity(cells);
        for row in 0..rows {
            for col in 0..columns {
                let cell = place(kind, &starts, row, col);
                let at = parts[cell.part].cell_offset(cell.row, cell.col);
                bytes.extend(at..at + width);
                owned.push((at, cell.part));
            }
        }
        each_byte_once(owned, width, parts)?;

        let mut def = MapDef::new(shown_name(name), &first.element_id, 0, columns as u32, rows as u32, first.storage);
        def.signed = first.signed;
        def.bits = first.bits;
        (def.factor, def.offset, def.pre_offset, def.reciprocal) = (first.factor, first.offset, first.pre_offset, first.reciprocal);
        def.formula.clone_from(&first.formula);
        def.bounds = first.bounds;
        def.value_texts.clone_from(&first.value_texts);
        def.value_table.clone_from(&first.value_table);
        def.table = first.table.clone();
        def.unit.clone_from(&first.unit);
        (def.precision, def.step, def.coarse_steps) = (first.precision, first.step, first.coarse_steps);
        // The map functions then refuse an edit themselves; `locked` says which part it is.
        def.read_only = parts.iter().any(|p| p.read_only);
        for dir in [AxisDir::X, AxisDir::Y] {
            *def.axis_mut(dir) = joined_axis(parts, dir, dir == across, image)?;
        }
        def.validate(bytes.len())?;
        Ok(Joined { kind, def, parts: parts.iter().map(|&p| p.clone()).collect(), starts, bytes })
    }

    /// High and low bytes: two parts that already passed the checks every kind
    /// shares. The joined cell is one 16-bit number, high byte first, in the
    /// joined image; its high byte is the first part's cell and its low byte
    /// the second part's same cell. How either part converts its own byte is
    /// not used: the number's conversion is `value`.
    fn bytes(name: &str, value: &ValueSpec, parts: &[&MapDef], image: &Image) -> Result<Joined, String> {
        let &[high, low] = parts else {
            return Err("Choose one map of high bytes and one of low bytes.".into());
        };
        if let Some(part) = parts.iter().find(|p| p.storage != DataMode::U8 || p.bits.is_some()) {
            return Err(format!("{} must be an 8-bit map without a bit field.", part.name));
        }
        same_length(low, high, AxisDir::X)?;
        same_length(low, high, AxisDir::Y)?;
        let (columns, rows) = (high.columns as usize, high.rows as usize);
        let mut bytes = Vec::with_capacity(2 * high.cells());
        for row in 0..rows {
            for col in 0..columns {
                bytes.extend([high.cell_offset(row, col), low.cell_offset(row, col)]);
            }
        }
        each_byte_once(bytes.iter().enumerate().map(|(i, &at)| (at, i % 2)).collect(), 1, parts)?;

        let mut def = MapDef::new(shown_name(name), &high.element_id, 0, high.columns, high.rows, DataMode::U16HiLo);
        (def.signed, def.factor, def.offset) = (value.signed, value.factor, value.offset);
        def.unit.clone_from(&value.unit);
        def.precision = value.precision;
        def.read_only = parts.iter().any(|p| p.read_only);
        for dir in [AxisDir::X, AxisDir::Y] {
            *def.axis_mut(dir) = joined_axis(parts, dir, true, image)?;
        }
        def.validate(bytes.len())?;
        Ok(Joined { kind: Kind::Bytes, def, parts: vec![high.clone(), low.clone()], starts: vec![0], bytes })
    }

    pub fn kind(&self) -> Kind {
        self.kind
    }

    /// The joined table as a map: at address 0 of [`Joined::image`], stored row
    /// after row, with the parts' conversion and their breakpoints as fixed
    /// values. It is never saved, and has a new ID each time it is built.
    pub fn def(&self) -> &MapDef {
        &self.def
    }

    /// The parts, in join order, as they were when the join was built.
    pub fn parts(&self) -> &[MapDef] {
        &self.parts
    }

    /// The joined rows ([`Kind::Rows`]) or columns ([`Kind::Columns`]) at which
    /// the second and each later part begins: where a table draws its lines.
    /// None for high and low bytes, whose parts are not beside each other.
    pub fn boundaries(&self) -> &[usize] {
        self.starts.get(1..).unwrap_or_default()
    }

    /// Why no part may be edited, when one part may not: it is locked in
    /// Properties, or its formula has no way back. Putting cells back to the
    /// original stays allowed, as in a map. A part of high or low bytes is not
    /// read through its own formula, so there only the lock counts.
    pub fn locked(&self) -> Option<String> {
        let uses_formula = self.kind != Kind::Bytes;
        self.parts.iter().filter(|p| uses_formula || p.read_only).find_map(MapDef::locked)
    }

    /// The joined cells as an image of their own, for [`Joined::def`] to read:
    /// the current bytes of `real` with its baseline, its Original and whether
    /// it has a reference. `None` when `real` is too short to be the image the
    /// join was built on.
    pub fn image(&self, real: &Image) -> Option<Image> {
        let gather = |from: &[u8]| self.bytes.iter().map(|&at| from.get(at).copied()).collect::<Option<Vec<u8>>>();
        let baseline = gather(real.baseline())?;
        let mut image = Image::with_baseline(baseline.clone(), gather(real.data())?)?;
        image.set_sources(&gather(real.original())?, baseline, real.reference().is_some());
        // Whatever is cached by revision must see every edit of the real image as a new one.
        image.bump_revision(real.revision().saturating_add(1));
        Some(image)
    }

    /// A change worked out on [`Joined::image`], as the same change on `real`:
    /// every byte goes to the byte of the part that owns it, and bytes that
    /// touch become one run. The label, the counts and the merge key are kept.
    /// Refused when `real` no longer holds the bytes the change started from.
    pub fn proposal(&self, change: &Proposal, real: &Image) -> Result<Proposal, String> {
        let data = real.data();
        let mut moved: Vec<(usize, u8, u8)> = Vec::new();
        for patch in &change.patches {
            if patch.before.len() != patch.after.len() {
                return Err(EXPIRED.into());
            }
            for (i, (&before, &after)) in patch.before.iter().zip(&patch.after).enumerate() {
                let at = patch.offset.checked_add(i).and_then(|at| self.bytes.get(at)).copied().ok_or(EXPIRED)?;
                if data.get(at) != Some(&before) {
                    return Err(EXPIRED.into());
                }
                moved.push((at, before, after));
            }
        }
        moved.sort_unstable_by_key(|byte| byte.0);
        if moved.windows(2).any(|pair| pair[0].0 == pair[1].0) {
            return Err("two parts of the change write the same bytes".into());
        }
        let mut patches: Vec<Patch> = Vec::new();
        for (at, before, after) in moved {
            match patches.last_mut() {
                Some(last) if last.offset + last.after.len() == at => {
                    last.before.push(before);
                    last.after.push(after);
                }
                _ => patches.push(Patch { offset: at, before: vec![before], after: vec![after] }),
            }
        }
        Ok(Proposal { label: change.label.clone(), patches, cells: change.cells, clamped: change.clamped, merge_key: change.merge_key })
    }

    /// Which part the joined cell belongs to, and which of its cells it is. For
    /// high and low bytes it is the high part's cell; the low part's is the
    /// same cell of the second part.
    pub fn owner(&self, row: usize, col: usize) -> Option<Owner> {
        self.has(row, col).then(|| place(self.kind, &self.starts, row, col))
    }

    /// The bytes of the element the joined cell is stored in, sorted and merged
    /// where they touch. Empty for a cell the table does not have.
    pub fn real_ranges(&self, row: usize, col: usize) -> Vec<Range<usize>> {
        if !self.has(row, col) {
            return Vec::new();
        }
        let at = self.def.cell_offset(row, col);
        let mut bytes = self.bytes[at..at + self.def.width()].to_vec();
        bytes.sort_unstable();
        let mut out: Vec<Range<usize>> = Vec::new();
        for byte in bytes {
            match out.last_mut() {
                Some(last) if last.end == byte => last.end += 1,
                _ => out.push(byte..byte + 1),
            }
        }
        out
    }

    fn has(&self, row: usize, col: usize) -> bool {
        row < self.def.rows as usize && col < self.def.columns as usize
    }
}

/// The part, and the cell of it, that the joined cell `row`, `col` is. The
/// byte table is filled by this and [`Joined::owner`] answers with it, so the
/// two cannot disagree.
fn place(kind: Kind, starts: &[usize], row: usize, col: usize) -> Owner {
    let along = match kind {
        Kind::Rows => row,
        Kind::Columns => col,
        Kind::Bytes => return Owner { part: 0, row, col },
    };
    // `starts` begins with 0, so there is always a part at or before `along`.
    let part = starts.partition_point(|&start| start <= along) - 1;
    if kind == Kind::Columns { Owner { part, row, col: col - starts[part] } } else { Owner { part, row: row - starts[part], col } }
}

/// The name the joined table goes by.
fn shown_name(name: &str) -> &str {
    if name.trim().is_empty() { "Joined table" } else { name }
}

/// Refuse a part with another number of columns (`dir` X) or rows than `first`.
fn same_length(part: &MapDef, first: &MapDef, dir: AxisDir) -> Result<(), String> {
    let (own, wanted) = (part.axis_len(dir), first.axis_len(dir));
    if own == wanted {
        return Ok(());
    }
    let lines = match (dir, own) {
        (AxisDir::X, 1) => "1 column".to_string(),
        (AxisDir::X, _) => format!("{own} columns"),
        (AxisDir::Y, 1) => "1 row".to_string(),
        (AxisDir::Y, _) => format!("{own} rows"),
    };
    Err(format!("{} has {lines}, {} has {wanted}.", part.name, first.name))
}

/// Refuse parts that share a byte, which is also the same map twice: the byte
/// table must give every byte of the file to one joined byte. `owned` is the
/// first byte of every piece of `width` bytes, with its part.
fn each_byte_once(mut owned: Vec<(usize, usize)>, width: usize, parts: &[&MapDef]) -> Result<(), String> {
    owned.sort_unstable();
    match owned.windows(2).find(|pair| pair[1].0 < pair[0].0 + width) {
        Some(pair) => {
            let (a, b) = (pair[0].1.min(pair[1].1), pair[0].1.max(pair[1].1));
            Err(format!("{} and {} use the same bytes.", parts[a].name, parts[b].name))
        }
        None => Ok(()),
    }
}

/// Whether two parts hold and show their numbers the same way, so that one
/// definition can read both.
fn converted_alike(a: &MapDef, b: &MapDef) -> bool {
    (a.storage, a.signed, a.bits) == (b.storage, b.signed, b.bits)
        && (a.factor, a.offset, a.pre_offset, a.reciprocal) == (b.factor, b.offset, b.pre_offset, b.reciprocal)
        && a.formula == b.formula
        && a.bounds == b.bounds
        && a.value_texts == b.value_texts
        && a.value_table == b.value_table
        && a.table.0.as_deref() == b.table.0.as_deref()
        && a.unit.trim() == b.unit.trim()
}

/// The joined table's axis in one direction, from the parts' breakpoints as
/// they are in `image` now. A `shared` axis lies across the join: every part
/// must have the same, and the first part's is used. Along the join the parts'
/// breakpoints follow each other. When every part counts 0, 1, 2, … the joined
/// table counts too.
fn joined_axis(parts: &[&MapDef], dir: AxisDir, shared: bool, image: &Image) -> Result<Axis, String> {
    let first = parts[0].axis(dir);
    let mut values = Vec::new();
    for (i, part) in parts.iter().enumerate() {
        let own = part.axis_values(dir, image);
        if own.iter().any(|v| !v.is_finite()) {
            return Err(format!("A breakpoint of {} is not a number.", part.name));
        }
        if !shared || i == 0 {
            values.extend(own);
        } else if part.axis(dir).unit.trim() != first.unit.trim() || own != values {
            return Err(format!("{} breakpoints or units differ.", dir.label()));
        }
    }
    let counted = parts.iter().all(|p| matches!(p.axis(dir).source, AxisSource::Index));
    // As many digits as the part that shows the most, so no breakpoint reads shorter here than in its own map.
    let digits = parts.iter().map(|p| p.axis(dir).digits()).max().and_then(|d| u8::try_from(d).ok());
    Ok(Axis {
        name: first.name.clone(),
        unit: first.unit.clone(),
        source: if counted { AxisSource::Index } else { AxisSource::Fixed { values } },
        precision: if counted { first.precision } else { digits },
        ..Axis::default()
    })
}

#[cfg(test)]
mod tests;
