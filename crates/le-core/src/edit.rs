//! Change operations and the undo history (SPEC3 HEX-7, HEX-8, EXT-1, TEC-5).
//!
//! Every edit, from the keyboard, a dialog or (later) a plugin or MCP tool,
//! goes the same way:
//!
//! 1. [`propose`] works out the new bytes for the selected cells without
//!    touching the image. The [`Proposal`] lists each changed run of bytes with
//!    its old and new contents, so it can be previewed.
//! 2. [`History::apply`] writes it to the image and records it as one undoable
//!    step. It returns the bytes written, for the project journal.
//! 3. [`History::undo`] and [`History::redo`] write the old or new bytes back,
//!    in strict reverse order, and return those writes too.
//!
//! Values are worked in what the view shows (factor and offset applied), so
//! "add 5" adds 5 of the shown unit. Results outside the cell's range are
//! clamped, and the proposal counts them.
//!
//! # The extension interface (EXT-1), version 1
//!
//! [`Proposal`] and [`Patch`] are the frozen write interface for plugins
//! (`le-ext`) and later MCP, at [`EXTENSION_INTERFACE_VERSION`]. Within a
//! version these hold:
//!
//! - A proposal changes nothing until [`History::apply`] applies it, and then
//!   it is exactly one undo step (unless `merge_key` joins it to the last).
//! - Each [`Patch`] is one run of bytes in the open element: `offset`, the
//!   bytes there when the proposal was made (`before`) and what replaces them
//!   (`after`), the same length. Patches do not overlap.
//! - `cells` counts the cells that change and `clamped` those held at the
//!   limit of their cell; both are for the preview only.
//! - Plugins never build a `Proposal` themselves. The host builds it from what
//!   they hand back, so nothing outside this crate writes another way.
//!
//! A change to these rules or to the fields of `Proposal` or `Patch` is a new
//! interface version; plugins built for another version are refused.

use std::ops::Range;

/// The version of the extension interface (EXT-1, EXT-3): the [`Proposal`]
/// write path here and the plugin host functions in `le-ext`.
pub const EXTENSION_INTERFACE_VERSION: u32 = 1;

use crate::maps::BitField;
use crate::view::DataView;
use crate::{DataMode, Image, decode};

/// What to do to each selected cell.
#[derive(Clone, Debug, PartialEq)]
pub enum Op {
    /// Set to this shown value.
    Set(f64),
    /// Set to this raw cell value (as typed in hex or binary).
    SetRaw(u32),
    /// Add this many of the shown unit.
    Add(f64),
    /// Change by this many percent.
    Percent(f64),
    /// Add this many to the stored number (the `+`/`-` keys).
    Step(i64),
    /// Replace each run of selected cells by a straight line between the
    /// unselected cells either side of it.
    Interpolate,
    /// Round the shown value to this many digits after the point.
    Round(u8),
    /// Clamp the shown value.
    Limit { min: Option<f64>, max: Option<f64> },
    /// Put back the original bytes.
    Original,
    /// Restore the explicitly selected comparison reference.
    Reference,
    /// Move the values of each run of selected cells `by` cells towards the
    /// end of the file (left when negative), as when a map has moved a few
    /// cells between software versions. Values pushed past the end of the run
    /// are dropped; the cells they leave keep the value at that end of the
    /// run, or, with `wrap`, take the dropped values round. Raw cells move
    /// as they are, so no value is rounded or clamped.
    Shift { by: i64, wrap: bool },
}

/// Which value `Add` and `Percent` start from.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Source {
    #[default]
    Current,
    Original,
}

impl Op {
    pub fn label(&self) -> String {
        match self {
            Op::Set(v) => format!("set to {v}"),
            Op::SetRaw(r) => format!("set to {r:X}h"),
            Op::Add(v) if *v < 0.0 => format!("subtract {}", -v),
            Op::Add(v) => format!("add {v}"),
            Op::Percent(p) => format!("change by {p}%"),
            Op::Step(n) if *n < 0 => format!("step {n}"),
            Op::Step(n) => format!("step +{n}"),
            Op::Interpolate => "interpolate".into(),
            Op::Round(d) => format!("round to {d} decimals"),
            Op::Limit { min, max } => match (min, max) {
                (Some(a), Some(b)) => format!("limit to {a}…{b}"),
                (Some(a), None) => format!("limit to at least {a}"),
                (None, Some(b)) => format!("limit to at most {b}"),
                (None, None) => "limit".into(),
            },
            Op::Original => "restore original".into(),
            Op::Reference => "restore reference".into(),
            Op::Shift { by, wrap } => {
                let n = by.unsigned_abs();
                format!(
                    "shift {} {n} cell{}{}",
                    if *by < 0 { "left" } else { "right" },
                    if n == 1 { "" } else { "s" },
                    if *wrap { ", wrapping" } else { "" }
                )
            }
        }
    }
}

/// One run of changed bytes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Patch {
    pub offset: usize,
    pub before: Vec<u8>,
    pub after: Vec<u8>,
}

/// Check a proposal against the bytes it is about to replace. The usual
/// sorted runs need no extra storage. Undo can supply them in reverse.
pub(crate) fn validate_patches(data: &[u8], patches: &[Patch]) -> Result<(), String> {
    let mut previous_end = 0;
    let mut sorted = true;
    for p in patches {
        if p.before.len() != p.after.len() {
            return Err(format!("the edit at {:#x} would change the file length", p.offset));
        }
        let Some(end) = p.offset.checked_add(p.before.len()).filter(|&e| e <= data.len()) else {
            return Err(format!("the edit at {:#x} is outside the file", p.offset));
        };
        if data[p.offset..end] != p.before {
            return Err(format!("the bytes at {:#x} have changed since this edit was prepared", p.offset));
        }
        sorted &= p.offset >= previous_end;
        previous_end = end;
    }
    if !sorted {
        let mut ranges: Vec<_> = patches.iter().map(|p| (p.offset, p.offset + p.before.len())).collect();
        ranges.sort_unstable();
        if ranges.windows(2).any(|w| w[0].1 > w[1].0) {
            return Err("two parts of the change write the same bytes".into());
        }
    }
    Ok(())
}

/// The result of an operation, not yet applied.
#[derive(Clone, Debug, PartialEq)]
pub struct Proposal {
    pub label: String,
    pub patches: Vec<Patch>,
    /// Cells whose value changes.
    pub cells: usize,
    /// Cells whose result was outside their range and was clamped.
    pub clamped: usize,
    /// Consecutive proposals with the same key over the same bytes become one
    /// undo step (holding `+`, the two nibbles of one byte).
    pub merge_key: Option<&'static str>,
}

impl Proposal {
    pub fn is_empty(&self) -> bool {
        self.patches.is_empty()
    }

    /// A proposal for exact bytes, as typed nibble by nibble or sent by a plugin.
    pub fn bytes(image: &Image, offset: usize, after: &[u8], label: impl Into<String>) -> Result<Proposal, String> {
        let end = offset.checked_add(after.len()).ok_or("past the end of the file")?;
        let before = image.data().get(offset..end).ok_or("past the end of the file")?.to_vec();
        let changed = before != after;
        Ok(Proposal {
            label: label.into(),
            cells: changed as usize,
            clamped: 0,
            patches: if changed { vec![Patch { offset, before, after: after.to_vec() }] } else { Vec::new() },
            merge_key: None,
        })
    }

    /// One-line description for a preview.
    pub fn summary(&self) -> String {
        if self.is_empty() {
            return "no cell changes".into();
        }
        let mut s = format!(
            "{}: {} cell{} change{}",
            self.label,
            self.cells,
            if self.cells == 1 { "" } else { "s" },
            if self.cells == 1 { "s" } else { "" }
        );
        if self.clamped > 0 {
            s.push_str(&format!(", {} held at the limit of the cell", self.clamped));
        }
        s
    }
}

/// The raw cell for a shown value: factor and offset taken off, rounded,
/// and clamped to what the cell holds. The flag is true when it was clamped.
pub fn raw_for(view: &DataView, value: f64) -> (u32, bool) {
    let n = if view.scaled() && view.factor != 0.0 { (value - view.offset) / view.factor } else { value };
    raw_for_number(view.mode, view.signed, n)
}

/// The raw cell for a stored number, rounded and clamped.
pub fn raw_for_number(mode: DataMode, signed: bool, n: f64) -> (u32, bool) {
    if mode.is_float() {
        // A float cell never takes NaN or an infinity from here (the error cell is
        // never written): not a number is 0, and too large is held at the largest
        // finite value of its sign, both reported as clamped.
        if n.is_nan() {
            return (0, true);
        }
        let f = n as f32;
        if !f.is_finite() {
            return (f32::MAX.copysign(f).to_bits(), true);
        }
        return (f.to_bits(), false);
    }
    let (lo, hi) = mode.int_range(signed);
    if n.is_nan() {
        return (0, true);
    }
    // Round to nearest, ties to even (SPEC3 MAP-6).
    let r = n.round_ties_even();
    let clamped = r < lo as f64 || r > hi as f64;
    let i = r.clamp(lo as f64, hi as f64) as i64;
    let mask = if mode.width() == 4 { u32::MAX } else { (1u32 << (mode.width() * 8)) - 1 };
    ((i as u32) & mask, clamped)
}

/// The raw number for a shown value, for a cell that is a bit field: the
/// field's own bits, shifted down, rounded and clamped to what the field holds.
/// Without a field, as [`raw_for`].
pub fn raw_for_bits(view: &DataView, bits: Option<BitField>, value: f64) -> (u32, bool) {
    let n = if view.scaled() && view.factor != 0.0 { (value - view.offset) / view.factor } else { value };
    raw_for_number_bits(view.mode, bits, view.signed, n)
}

/// The raw number for a stored number, in a bit field if there is one.
fn raw_for_number_bits(mode: DataMode, bits: Option<BitField>, signed: bool, n: f64) -> (u32, bool) {
    let Some(b) = bits else { return raw_for_number(mode, signed, n) };
    if n.is_nan() {
        return (0, true);
    }
    let (lo, hi) = b.int_range(signed);
    let r = n.round_ties_even();
    let clamped = r < lo as f64 || r > hi as f64;
    let i = r.clamp(lo as f64, hi as f64) as i64;
    ((i as u32) & b.low_mask(), clamped)
}

/// Work out `op` on the cells in `ranges` (cell-aligned, sorted and merged,
/// as `Selection::ranges` gives them). Nothing is changed.
pub fn propose(image: &Image, ranges: &[Range<usize>], view: &DataView, op: &Op, source: Source) -> Result<Proposal, String> {
    propose_bits(image, ranges, view, None, op, source)
}

/// [`propose`] for cells that may be bit fields of their words (DEF-8): the
/// view reads the field, and a change writes only the field's bits, keeping
/// the rest of each word as it is now.
pub fn propose_bits(
    image: &Image,
    ranges: &[Range<usize>],
    view: &DataView,
    bits: Option<BitField>,
    op: &Op,
    source: Source,
) -> Result<Proposal, String> {
    let mode = view.mode;
    let w = mode.width();
    if matches!(op, Op::Set(_) | Op::Add(_) | Op::Percent(_) | Op::Round(_) | Op::Limit { .. })
        && view.show != crate::view::Show::Current
        && view.show != crate::view::Show::Original
    {
        return Err("turn off difference or percent to change values".into());
    }
    if let Op::Limit { min: Some(a), max: Some(b) } = op
        && a > b
    {
        return Err(format!("the lowest value {a} is above the highest {b}"));
    }
    let data = image.data();
    let base = match op {
        Op::Reference => image.reference().ok_or("Choose a comparison reference first.")?,
        _ => image.original(),
    };
    let mut p =
        Proposal { label: op.label(), patches: Vec::new(), cells: 0, clamped: 0, merge_key: matches!(op, Op::Step(_)).then_some("step") };
    let mut buf = [0u8; 4];
    let value = |raw: u32| view.value(raw);
    // The field of a word, and a word with its field replaced.
    let field = |word: u32| bits.map_or(word, |b| b.extract(word, mode, view.signed));
    let put = |word: u32, f: u32| bits.map_or(f, |b| b.insert(word, f));
    let raw_for = |v: f64| raw_for_bits(view, bits, v);

    for r in ranges {
        if r.end > data.len() {
            return Err("the selection runs past the end of the file".into());
        }
        let cells = (r.end - r.start) / w;
        // Interpolation needs the cells just outside the run.
        let ends = if *op == Op::Interpolate {
            let left = r.start.checked_sub(w).and_then(|o| decode(data, o, mode)).map(|x| value(field(x)));
            let right = decode(data, r.end, mode).map(|x| value(field(x)));
            match (left, right) {
                (None, None) => return Err("interpolating needs an unselected cell before or after the selection".into()),
                (l, r) => Some((l.or(r).unwrap(), r.or(l).unwrap())),
            }
        } else {
            None
        };
        // Shifting needs every cell of the run before any is replaced.
        let run: Vec<u32> = if let Op::Shift { .. } = op {
            if cells == 0 {
                continue;
            }
            (0..cells).map(|i| decode(data, r.start + i * w, mode).map_or(0, field)).collect()
        } else {
            Vec::new()
        };
        for i in 0..cells {
            let at = r.start + i * w;
            let Some(word) = decode(data, at, mode) else { continue };
            let cur = field(word);
            let orig = decode(base, at, mode).map_or(cur, field);
            let from = if source == Source::Original { orig } else { cur };
            let (new, clamped) = match op {
                Op::Set(v) => raw_for(*v),
                Op::SetRaw(raw) => (*raw, false),
                Op::Add(v) => raw_for(value(from) + v),
                Op::Percent(pc) => raw_for(value(from) * (1.0 + pc / 100.0)),
                Op::Step(n) => raw_for_number_bits(mode, bits, view.signed, mode.number(cur, view.signed) + *n as f64),
                Op::Interpolate => {
                    let (a, b) = ends.unwrap();
                    let t = (i + 1) as f64 / (cells + 1) as f64;
                    raw_for(a + (b - a) * t)
                }
                Op::Round(d) => {
                    let k = 10f64.powi(*d as i32);
                    raw_for((value(cur) * k).round() / k)
                }
                Op::Limit { min, max } => {
                    let v = value(cur);
                    let v = min.map_or(v, |m| v.max(m));
                    let v = max.map_or(v, |m| v.min(m));
                    // A cell that holds no number has nothing to limit.
                    if value(cur).is_nan() || v == value(cur) { (cur, false) } else { raw_for(v) }
                }
                Op::Original | Op::Reference => (orig, false),
                Op::Shift { by, wrap } => {
                    let n = cells as i64;
                    let from = i as i64 - by;
                    let from = if *wrap { from.rem_euclid(n) } else { from.clamp(0, n - 1) };
                    (run[from as usize], false)
                }
            };
            let new = put(word, new);
            if new == word {
                p.clamped += clamped as usize;
                continue;
            }
            p.cells += 1;
            p.clamped += clamped as usize;
            mode.encode(new, &mut buf[..w]);
            match p.patches.last_mut() {
                Some(last) if last.offset + last.after.len() == at => {
                    last.before.extend_from_slice(&data[at..at + w]);
                    last.after.extend_from_slice(&buf[..w]);
                }
                _ => p.patches.push(Patch { offset: at, before: data[at..at + w].to_vec(), after: buf[..w].to_vec() }),
            }
        }
    }
    Ok(p)
}

/// Set each cell at `offset` to a shown value, as worked out elsewhere
/// (interpolation, smoothing, a paste, a drag in a view). Rounded and clamped
/// as [`Op::Set`] is; cells that would not change are left out (MAP-7).
pub fn propose_values(image: &Image, view: &DataView, cells: &[(usize, f64)], label: impl Into<String>) -> Result<Proposal, String> {
    propose_values_bits(image, view, None, cells, label)
}

/// [`propose_values`] for cells that may be bit fields of their words: only
/// the field's bits change.
pub fn propose_values_bits(
    image: &Image,
    view: &DataView,
    bits: Option<BitField>,
    cells: &[(usize, f64)],
    label: impl Into<String>,
) -> Result<Proposal, String> {
    let mode = view.mode;
    let w = mode.width();
    let data = image.data();
    let mut sorted: Vec<(usize, f64)> = cells.to_vec();
    sorted.sort_by_key(|c| c.0);
    sorted.dedup_by_key(|c| c.0);
    let mut p = Proposal { label: label.into(), patches: Vec::new(), cells: 0, clamped: 0, merge_key: None };
    let mut buf = [0u8; 4];
    for (at, v) in sorted {
        let Some(cur) = decode(data, at, mode) else { return Err("a cell lies past the end of the file".into()) };
        if !v.is_finite() {
            return Err("a value is not a number".into());
        }
        let (new, clamped) = raw_for_bits(view, bits, v);
        let new = bits.map_or(new, |b| b.insert(cur, new));
        p.clamped += clamped as usize;
        if new == cur {
            continue;
        }
        p.cells += 1;
        mode.encode(new, &mut buf[..w]);
        match p.patches.last_mut() {
            Some(last) if last.offset + last.after.len() == at => {
                last.before.extend_from_slice(&data[at..at + w]);
                last.after.extend_from_slice(&buf[..w]);
            }
            _ => p.patches.push(Patch { offset: at, before: data[at..at + w].to_vec(), after: buf[..w].to_vec() }),
        }
    }
    Ok(p)
}

/// Write raw numbers worked out elsewhere (a map's own conversion, which may
/// not be a plain factor and offset): each cell at `offset` gets `raw`, as a
/// bit field would read it when there is one, keeping the word's other bits.
/// Cells that would not change are left out (MAP-7). `clamped` is left at 0
/// for the caller to fill in.
pub fn propose_fields(
    image: &Image,
    mode: DataMode,
    bits: Option<BitField>,
    cells: &[(usize, u32)],
    label: impl Into<String>,
) -> Result<Proposal, String> {
    let w = mode.width();
    let data = image.data();
    let mut sorted: Vec<(usize, u32)> = cells.to_vec();
    sorted.sort_by_key(|c| c.0);
    sorted.dedup_by_key(|c| c.0);
    let mut p = Proposal { label: label.into(), patches: Vec::new(), cells: 0, clamped: 0, merge_key: None };
    let mut buf = [0u8; 4];
    for (at, raw) in sorted {
        let Some(cur) = decode(data, at, mode) else { return Err("a cell lies past the end of the file".into()) };
        let new = bits.map_or(raw & full_mask(mode), |b| b.insert(cur, raw));
        if new == cur {
            continue;
        }
        p.cells += 1;
        mode.encode(new, &mut buf[..w]);
        match p.patches.last_mut() {
            Some(last) if last.offset + last.after.len() == at => {
                last.before.extend_from_slice(&data[at..at + w]);
                last.after.extend_from_slice(&buf[..w]);
            }
            _ => p.patches.push(Patch { offset: at, before: data[at..at + w].to_vec(), after: buf[..w].to_vec() }),
        }
    }
    Ok(p)
}

fn full_mask(mode: DataMode) -> u32 {
    if mode.width() >= 4 { u32::MAX } else { (1u32 << (mode.width() * 8)) - 1 }
}

/// Put proposals together as one step (resampling writes values and
/// breakpoints at once). Their bytes must not overlap.
pub fn join(label: impl Into<String>, parts: Vec<Proposal>) -> Result<Proposal, String> {
    let mut p = Proposal { label: label.into(), patches: Vec::new(), cells: 0, clamped: 0, merge_key: None };
    for part in parts {
        p.cells += part.cells;
        p.clamped += part.clamped;
        p.patches.extend(part.patches);
    }
    p.patches.sort_by_key(|x| x.offset);
    if p.patches.windows(2).any(|w| w[0].offset + w[0].after.len() > w[1].offset) {
        return Err("two parts of the change write the same bytes".into());
    }
    Ok(p)
}

/// One pack's definition before and after a change (MAP-10). `None` is "no such
/// pack": a pack made by the change has no `before`, a removed one no `after`.
#[derive(Clone, Debug, PartialEq)]
pub struct PackChange {
    pub pack_id: String,
    pub before: Option<crate::maps::Pack>,
    pub after: Option<crate::maps::Pack>,
}

/// One undoable step: bytes, map definitions, or both.
#[derive(Clone, Debug)]
pub struct Step {
    pub label: String,
    pub patches: Vec<Patch>,
    pub packs: Vec<PackChange>,
    /// The pack order before and after, when the step changed it.
    pub order: Option<(Vec<String>, Vec<String>)>,
    merge_key: Option<&'static str>,
    id: u64,
    made: std::time::Instant,
}

impl Step {
    fn new(label: String, patches: Vec<Patch>, packs: Vec<PackChange>, order: Option<(Vec<String>, Vec<String>)>) -> Step {
        Step { label, patches, packs, order, merge_key: None, id: fresh_step_id(), made: std::time::Instant::now() }
    }

    /// A number no other step of this run of the program has, in any history. A
    /// step that takes in a further edit (see [`Proposal::merge_key`]) gets a new
    /// one, so a list that keeps what it worked out about a step can tell.
    pub fn id(&self) -> u64 {
        self.id
    }

    /// When the step was made, or last took in a further edit.
    pub fn made(&self) -> std::time::Instant {
        self.made
    }

    /// How many bytes the step changes. A cell of several bytes counts only
    /// those that differ. This reads every byte of the step, so keep the answer.
    pub fn changed_bytes(&self) -> usize {
        self.patches.iter().map(|p| p.before.iter().zip(&p.after).filter(|(a, b)| a != b).count()).sum()
    }

    /// The lowest offset the step writes at, when it writes bytes at all.
    pub fn first_offset(&self) -> Option<usize> {
        self.patches.iter().map(|p| p.offset).min()
    }

    /// The step has changed: what was worked out about it no longer holds.
    fn renew(&mut self) {
        self.id = fresh_step_id();
        self.made = std::time::Instant::now();
    }
}

fn fresh_step_id() -> u64 {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
    NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
}

/// What moves a history to a chosen place in it (see [`History::steps_to`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Jump {
    /// It is there already.
    Stay,
    /// Undo this many steps.
    Undo(usize),
    /// Redo this many steps.
    Redo(usize),
}

/// Bytes written to the image, to pass on to the project journal.
pub type Writes = Vec<(usize, Vec<u8>)>;

/// One optimistic change, held only until the owner submits it. The inverse
/// keeps just the displaced redo branch or merge key, never a history copy.
#[derive(Debug)]
pub struct PendingEdit {
    pub patches: Vec<Patch>,
    pub packs: Vec<(String, Option<crate::maps::Pack>)>,
    pub order: Option<Vec<String>>,
    /// The operation to remember for Repeat only if this edit is accepted.
    pub repeat: Option<(Op, Source)>,
    inverse: Inverse,
}

#[derive(Debug)]
enum Inverse {
    Apply { merged: bool, redo: Vec<Step> },
    Undo,
    Redo(Option<&'static str>),
}

impl PendingEdit {
    /// Accept immediately for callers with no project submission to wait for.
    fn accept(self, history: &mut History) -> Writes {
        history.pack_writes.extend(self.packs);
        if self.order.is_some() {
            history.order_write = self.order;
        }
        self.patches.into_iter().map(|p| (p.offset, p.after)).collect()
    }

    /// Discard refused edits in reverse order, before recording any other steps.
    pub fn reject(self, history: &mut History, image: &mut Image) {
        for p in &self.patches {
            image.write(p.offset, &p.before);
        }
        match self.inverse {
            Inverse::Apply { merged, redo } => {
                if merged {
                    let last = history.done.last_mut().expect("merged step");
                    for (old, new) in last.patches.iter_mut().zip(self.patches) {
                        old.after = new.before;
                    }
                    last.renew();
                } else {
                    history.done.pop();
                }
                history.undone = redo;
            }
            Inverse::Undo => history.done.push(history.undone.pop().expect("undone step")),
            Inverse::Redo(key) => {
                let mut step = history.done.pop().expect("redone step");
                step.merge_key = key;
                history.undone.push(step);
            }
        }
    }
}

/// The chronological, unlimited undo history of one project (HEX-8).
#[derive(Default, Debug)]
pub struct History {
    done: Vec<Step>,
    undone: Vec<Step>,
    /// Pack definitions undo or redo has put back, for the project to save.
    pack_writes: Vec<(String, Option<crate::maps::Pack>)>,
    /// The pack order undo or redo has put back, to apply after the packs.
    order_write: Option<Vec<String>>,
}

impl History {
    /// Write a valid proposal to the image and record it. Use stage_apply to
    /// report a stale proposal or roll back when a project refuses the write.
    pub fn apply(&mut self, image: &mut Image, p: Proposal) -> Writes {
        self.stage_apply(image, p).ok().flatten().map_or_else(Vec::new, |edit| edit.accept(self))
    }

    pub fn stage_apply(&mut self, image: &mut Image, p: Proposal) -> Result<Option<PendingEdit>, String> {
        if p.is_empty() {
            return Ok(None);
        }
        validate_patches(image.data(), &p.patches)?;
        for patch in &p.patches {
            image.write(patch.offset, &patch.after);
        }
        let redo = std::mem::take(&mut self.undone);
        let merge = self.done.last_mut().filter(|last| {
            p.merge_key.is_some()
                && last.merge_key == p.merge_key
                && last.packs.is_empty()
                && last.patches.len() == p.patches.len()
                && last.patches.iter().zip(&p.patches).all(|(a, b)| a.offset == b.offset && a.after == b.before)
        });
        let merged = merge.is_some();
        if let Some(last) = merge {
            for (old, new) in last.patches.iter_mut().zip(&p.patches) {
                old.after.clone_from(&new.after);
            }
            last.renew();
        } else {
            self.done.push(Step { merge_key: p.merge_key, ..Step::new(p.label, p.patches.clone(), Vec::new(), None) });
        }
        Ok(Some(PendingEdit { patches: p.patches, packs: Vec::new(), order: None, repeat: None, inverse: Inverse::Apply { merged, redo } }))
    }

    /// Record map definition changes already saved, as one step (MAP-10).
    pub fn record_packs(&mut self, label: impl Into<String>, changes: Vec<PackChange>) {
        self.record_definitions(label, changes, None);
    }

    /// As `record_packs`, with the pack order before and after (MAP-10).
    pub fn record_definitions(&mut self, label: impl Into<String>, changes: Vec<PackChange>, order: Option<(Vec<String>, Vec<String>)>) {
        let changes: Vec<PackChange> = changes.into_iter().filter(|c| c.before != c.after).collect();
        let order = order.filter(|(a, b)| a != b);
        if changes.is_empty() && order.is_none() {
            return;
        }
        self.undone.clear();
        self.done.push(Step::new(label.into(), Vec::new(), changes, order));
    }

    /// The pack order undo or redo put back since the last call, if any.
    pub fn take_order_write(&mut self) -> Option<Vec<String>> {
        self.order_write.take()
    }

    /// Definitions undo and redo have put back since the last call: each pack's ID
    /// and what it should now be (`None`: remove it). In the order to save them.
    pub fn take_pack_writes(&mut self) -> Vec<(String, Option<crate::maps::Pack>)> {
        std::mem::take(&mut self.pack_writes)
    }

    /// Undo the last step. Returns its label and the bytes written.
    pub fn undo(&mut self, image: &mut Image) -> Option<(String, Writes)> {
        let (label, edit) = self.stage_undo(image).ok()??;
        Some((label, edit.accept(self)))
    }

    pub fn redo(&mut self, image: &mut Image) -> Option<(String, Writes)> {
        let (label, edit) = self.stage_redo(image).ok()??;
        Some((label, edit.accept(self)))
    }

    pub fn stage_undo(&mut self, image: &mut Image) -> Result<Option<(String, PendingEdit)>, String> {
        let Some(step) = self.done.last() else { return Ok(None) };
        let patches: Vec<_> =
            step.patches.iter().rev().map(|p| Patch { offset: p.offset, before: p.after.clone(), after: p.before.clone() }).collect();
        validate_patches(image.data(), &patches)?;
        for p in &patches {
            image.write(p.offset, &p.after);
        }
        let packs = step.packs.iter().rev().map(|c| (c.pack_id.clone(), c.before.clone())).collect();
        let order = step.order.as_ref().map(|(before, _)| before.clone());
        let label = step.label.clone();
        self.undone.push(self.done.pop().unwrap());
        Ok(Some((label, PendingEdit { patches, packs, order, repeat: None, inverse: Inverse::Undo })))
    }

    pub fn stage_redo(&mut self, image: &mut Image) -> Result<Option<(String, PendingEdit)>, String> {
        let Some(step) = self.undone.last() else { return Ok(None) };
        validate_patches(image.data(), &step.patches)?;
        let mut step = self.undone.pop().unwrap();
        for p in &step.patches {
            image.write(p.offset, &p.after);
        }
        let pending = PendingEdit {
            patches: step.patches.clone(),
            packs: step.packs.iter().map(|c| (c.pack_id.clone(), c.after.clone())).collect(),
            order: step.order.as_ref().map(|(_, after)| after.clone()),
            repeat: None,
            inverse: Inverse::Redo(step.merge_key.take()),
        };
        let label = step.label.clone();
        self.done.push(step);
        Ok(Some((label, pending)))
    }

    /// Stop the next edit joining the last one.
    pub fn seal(&mut self) {
        if let Some(last) = self.done.last_mut() {
            last.merge_key = None;
        }
    }

    pub fn can_undo(&self) -> bool {
        !self.done.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.undone.is_empty()
    }

    pub fn undo_label(&self) -> Option<&str> {
        self.done.last().map(|s| s.label.as_str())
    }

    pub fn redo_label(&self) -> Option<&str> {
        self.undone.last().map(|s| s.label.as_str())
    }

    pub fn len(&self) -> usize {
        self.done.len()
    }

    pub fn is_empty(&self) -> bool {
        self.done.is_empty()
    }

    /// How many undone steps can be redone.
    pub fn redo_len(&self) -> usize {
        self.undone.len()
    }

    /// Step `index` of the whole history, in the order the steps were made: the
    /// first [`History::len`] are done, and the [`History::redo_len`] after them
    /// are undone, the one Redo takes next first. Nothing is changed.
    pub fn step(&self, index: usize) -> Option<&Step> {
        match index.checked_sub(self.done.len()) {
            None => self.done.get(index),
            Some(undone) => self.undone.len().checked_sub(undone + 1).and_then(|i| self.undone.get(i)),
        }
    }

    /// What it takes for exactly the first `done` steps of [`History::step`] to
    /// be done. A number past the last step means all of them.
    pub fn steps_to(&self, done: usize) -> Jump {
        let done = done.min(self.done.len() + self.undone.len());
        match done.cmp(&self.done.len()) {
            std::cmp::Ordering::Less => Jump::Undo(self.done.len() - done),
            std::cmp::Ordering::Equal => Jump::Stay,
            std::cmp::Ordering::Greater => Jump::Redo(done - self.done.len()),
        }
    }
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod pack_history {
    use super::*;
    use crate::maps::{Origin, Pack};

    #[test]
    fn definition_changes_undo_and_redo_in_the_same_history() {
        let mut image = Image::new(vec![0u8; 16]);
        let mut h = History::default();
        let before = Pack::new("My maps", Origin::User);
        let mut after = before.clone();
        after.name = "Renamed".into();
        h.record_packs(
            "rename pack",
            vec![PackChange { pack_id: before.pack_id.clone(), before: Some(before.clone()), after: Some(after.clone()) }],
        );
        // A byte edit after it, then undo both.
        let p = Proposal::bytes(&image, 0, &[1, 2], "set bytes").unwrap();
        h.apply(&mut image, p);
        assert_eq!(h.undo_label(), Some("set bytes"));
        h.undo(&mut image);
        assert!(h.take_pack_writes().is_empty(), "a byte step puts back no definitions");
        assert_eq!(h.undo(&mut image).map(|(l, _)| l), Some("rename pack".into()));
        assert_eq!(h.take_pack_writes(), vec![(before.pack_id.clone(), Some(before.clone()))]);
        h.redo(&mut image);
        assert_eq!(h.take_pack_writes(), vec![(before.pack_id.clone(), Some(after))]);
        // A pack made by a change is removed by its undo; an unchanged pack is no step.
        let new = Pack::new("New", Origin::User);
        h.record_packs("define map", vec![PackChange { pack_id: new.pack_id.clone(), before: None, after: Some(new.clone()) }]);
        h.record_packs("nothing", vec![PackChange { pack_id: new.pack_id.clone(), before: Some(new.clone()), after: Some(new.clone()) }]);
        assert_eq!(h.undo_label(), Some("define map"));
        h.undo(&mut image);
        assert_eq!(h.take_pack_writes(), vec![(new.pack_id.clone(), None)]);
    }
}
