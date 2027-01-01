//! "Preview selection": the selected bytes read as a table of a chosen width,
//! byte order, sign and number of columns, and drawn in the map views. It is a
//! look only: nothing here writes, and no map exists until one is defined.
//!
//! This file says which bytes are shown and what shape they make; the window
//! is in `preview/window.rs`.

use std::ops::Range;

use le_core::DataMode;
use le_core::maps::MAX_CELLS;

mod window;
pub(crate) use window::Preview;
#[cfg(test)]
pub(crate) use window::Tab;

/// The widest value, so a selection is kept long enough for any width.
const MAX_BYTES: usize = MAX_CELLS * 4;

/// The bytes of a selection, as ranges of the file.
#[derive(Debug, PartialEq)]
pub(crate) struct Source {
    /// In file order. Cut to what the largest table can use.
    parts: Vec<Range<usize>>,
    /// Bytes selected, before any cut.
    selected: usize,
}

/// The table a width and a column count make of a selection.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Table {
    pub columns: usize,
    pub rows: usize,
    /// Cells after the last whole row, which are not shown.
    pub partial: usize,
    /// Bytes that do not make a whole value.
    pub spare: usize,
    /// The selection holds more than a map can.
    pub cut: bool,
}

impl Source {
    pub(crate) fn new(ranges: &[Range<usize>]) -> Source {
        let selected = ranges.iter().map(|r| r.len()).sum();
        let mut parts = Vec::new();
        let mut kept = 0;
        for r in ranges.iter().filter(|r| !r.is_empty()) {
            if kept + r.len() > MAX_BYTES {
                // Whole parts keep a block's rows the same length; a single
                // part that is too long is cut.
                if parts.is_empty() {
                    parts.push(r.start..r.start + MAX_BYTES);
                }
                break;
            }
            kept += r.len();
            parts.push(r.clone());
        }
        Source { parts, selected }
    }

    /// Whole values of this width, part by part.
    fn cells(&self, width: usize) -> usize {
        self.parts.iter().map(|r| r.len() / width).sum()
    }

    /// `columns` is held between 1 and the number of values.
    pub(crate) fn table(&self, width: usize, columns: usize) -> Table {
        let all = self.cells(width);
        let cells = all.min(MAX_CELLS);
        let columns = columns.clamp(1, cells.max(1));
        let rows = cells / columns;
        let kept: usize = self.parts.iter().map(|r| r.len()).sum();
        Table {
            columns,
            rows,
            partial: cells - rows * columns,
            spare: self.parts.iter().map(|r| r.len() % width).sum(),
            cut: all > MAX_CELLS || kept < self.selected,
        }
    }

    /// Where in the file each shown value's first byte is, in table order.
    fn offsets(&self, width: usize) -> impl Iterator<Item = usize> {
        self.parts.iter().flat_map(move |r| (0..r.len() / width).map(move |i| r.start + i * width)).take(MAX_CELLS)
    }

    /// The file offset of value `cell`.
    pub(crate) fn offset_of(&self, width: usize, cell: usize) -> Option<usize> {
        let mut left = cell;
        for r in &self.parts {
            let here = r.len() / width;
            if left < here {
                return Some(r.start + left * width);
            }
            left -= here;
        }
        None
    }

    /// The shown values' bytes put end to end, so any shape can be read from them.
    pub(crate) fn gather(&self, data: &[u8], width: usize) -> Vec<u8> {
        let mut out = Vec::new();
        for at in self.offsets(width) {
            match data.get(at..at + width) {
                Some(bytes) => out.extend_from_slice(bytes),
                None => break,
            }
        }
        out
    }

    /// The address and row stride of a map that reads exactly the shown table,
    /// or why no map can.
    pub(crate) fn place(&self, width: usize, columns: usize) -> Result<(u64, u32), String> {
        let t = self.table(width, columns);
        let Some(first) = self.parts.first().filter(|_| t.rows > 0) else {
            return Err("The selection does not fill one row.".into());
        };
        let start = first.start as u64;
        if t.rows * t.columns * width <= first.len() {
            return Ok((start, 0));
        }
        // Otherwise only a block of equal rows, evenly spaced, is one map.
        let stride = self.parts.get(1).and_then(|next| next.start.checked_sub(first.start));
        let block = stride.filter(|&stride| {
            stride >= first.len()
                && self.parts.iter().enumerate().all(|(i, r)| r.len() == first.len() && r.start == first.start + i * stride)
        });
        let Some(stride) = block else {
            return Err("The selected areas are not evenly spaced, so they cannot be one map.".into());
        };
        let across = first.len() / width;
        if t.columns != across {
            return Err(format!("Set Columns to {across} to define the selected block as a map."));
        }
        let gap = u32::try_from(stride - across * width).map_err(|_| "The selected rows are too far apart to be one map.".to_string())?;
        Ok((start, gap))
    }
}

/// What the preview says it leaves out.
pub(crate) fn left_out(t: &Table, storage: DataMode) -> Vec<String> {
    let mut notes = Vec::new();
    if t.cut {
        notes.push(format!("Only the first {MAX_CELLS} values of the selection are shown."));
    }
    match t.partial {
        0 => {}
        1 => notes.push("The last value does not fill a row and is left out.".into()),
        n => notes.push(format!("The last {n} values do not fill a row and are left out.")),
    }
    let bits = storage.width() * 8;
    match t.spare {
        0 => {}
        1 => notes.push(format!("1 byte does not make a whole {bits}-bit value and is left out.")),
        n => notes.push(format!("{n} bytes do not make whole {bits}-bit values and are left out.")),
    }
    notes
}

#[cfg(test)]
mod tests;
