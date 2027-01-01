//! Cell selections (SPEC3 HEX-6). UI-free, so the hex view and the map views
//! share one model, and bulk edits read the same byte ranges that
//! are drawn.
//!
//! A selection is a mode plus blocks, each given by two corner cells, and an
//! explicit list of cells (from "select changes", a loaded file or a filter).
//! Blocks are read through the mode and the current row layout. Switching the
//! mode afterwards re-reads the same corners.

use std::ops::Range;

use serde::{Deserialize, Serialize};

use crate::DataMode;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Mode {
    /// Every cell from one corner to the other in file order.
    Consecutive,
    Rectangle,
    /// Whole rows between the corners.
    Rows,
    /// Whole columns between the corners, top to bottom of the file.
    Columns,
}

impl Mode {
    pub fn next(self) -> Mode {
        match self {
            Mode::Consecutive => Mode::Rectangle,
            Mode::Rectangle => Mode::Rows,
            Mode::Rows => Mode::Columns,
            Mode::Columns => Mode::Consecutive,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Mode::Consecutive => "Consecutive",
            Mode::Rectangle => "Rectangle",
            Mode::Rows => "Rows",
            Mode::Columns => "Columns",
        }
    }
}

/// How cells sit in rows: what the hex view is showing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Layout {
    /// Blank bytes before offset 0 on the first row.
    pub pad: usize,
    pub bytes_per_row: usize,
    /// Bytes per cell.
    pub width: usize,
    /// Image length.
    pub len: usize,
}

impl Layout {
    pub fn row_col(&self, offset: usize) -> (usize, usize) {
        let p = offset + self.pad;
        (p / self.bytes_per_row, p % self.bytes_per_row / self.width)
    }

    pub fn columns(&self) -> usize {
        self.bytes_per_row / self.width
    }

    pub fn rows(&self) -> usize {
        (self.len + self.pad).div_ceil(self.bytes_per_row)
    }

    /// Byte range of cells `c0..=c1` on row `r`, clipped to whole cells inside the image.
    fn span(&self, r: usize, c0: usize, c1: usize) -> Option<Range<usize>> {
        let start = (r * self.bytes_per_row + c0 * self.width) as i64 - self.pad as i64;
        let end = (r * self.bytes_per_row + (c1 + 1) * self.width) as i64 - self.pad as i64;
        let start = if start < 0 { start + ((-start) as usize).div_ceil(self.width) as i64 * self.width as i64 } else { start };
        let last_cell_end = {
            let phase = (self.width - self.pad % self.width) % self.width;
            if self.len < phase + self.width {
                return None;
            }
            phase + (self.len - phase) / self.width * self.width
        };
        let end = end.min(last_cell_end as i64);
        (start < end).then_some(start as usize..end as usize)
    }
}

/// Two corner cells, as byte offsets of cells.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Block {
    pub a: usize,
    pub b: usize,
}

impl Block {
    pub fn cell(at: usize) -> Block {
        Block { a: at, b: at }
    }

    fn corners(&self, layout: &Layout) -> (usize, usize, usize, usize) {
        let (ra, ca) = layout.row_col(self.a);
        let (rb, cb) = layout.row_col(self.b);
        (ra.min(rb), ra.max(rb), ca.min(cb), ca.max(cb))
    }

    pub fn contains(&self, mode: Mode, layout: &Layout, offset: usize) -> bool {
        match mode {
            Mode::Consecutive => (self.a.min(self.b)..=self.a.max(self.b)).contains(&offset),
            _ => {
                let (r0, r1, c0, c1) = self.corners(layout);
                let (r, c) = layout.row_col(offset);
                match mode {
                    Mode::Rectangle => (r0..=r1).contains(&r) && (c0..=c1).contains(&c),
                    Mode::Rows => (r0..=r1).contains(&r),
                    _ => (c0..=c1).contains(&c),
                }
            }
        }
    }

    fn push_ranges(&self, mode: Mode, layout: &Layout, out: &mut Vec<Range<usize>>) {
        let last_col = layout.columns() - 1;
        let (r0, r1, c0, c1) = self.corners(layout);
        match mode {
            Mode::Consecutive => {
                let lo = self.a.min(self.b);
                let hi = (self.a.max(self.b) + layout.width).min(layout.len);
                if lo < hi {
                    out.push(lo..hi);
                }
            }
            Mode::Rows => out.extend(layout.span(r0, 0, last_col).map(|first| {
                let last = layout.span(r1, 0, last_col).unwrap_or(first.clone());
                first.start..last.end
            })),
            Mode::Rectangle => out.extend((r0..=r1).filter_map(|r| layout.span(r, c0, c1))),
            Mode::Columns => out.extend((0..layout.rows()).filter_map(|r| layout.span(r, c0, c1))),
        }
    }
}

/// Which changed cells to select.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Change {
    Any,
    /// Larger than the original.
    Up,
    Down,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Selection {
    pub mode: Mode,
    pub blocks: Vec<Block>,
    /// Explicit cells as sorted, merged byte ranges.
    pub cells: Vec<Range<usize>>,
}

impl Default for Selection {
    fn default() -> Self {
        Self { mode: Mode::Consecutive, blocks: Vec::new(), cells: Vec::new() }
    }
}

impl Selection {
    pub fn is_empty(&self) -> bool {
        self.blocks.is_empty() && self.cells.is_empty()
    }

    /// Forget the cells; the mode stays.
    pub fn clear(&mut self) {
        self.blocks.clear();
        self.cells.clear();
    }

    pub fn contains(&self, layout: &Layout, offset: usize) -> bool {
        self.blocks.iter().any(|b| b.contains(self.mode, layout, offset)) || {
            let i = self.cells.partition_point(|r| r.end <= offset);
            self.cells.get(i).is_some_and(|r| r.contains(&offset))
        }
    }

    /// Every selected byte as sorted, merged ranges. This is what a bulk edit works on.
    pub fn ranges(&self, layout: &Layout) -> Vec<Range<usize>> {
        let mut out = self.cells.clone();
        for b in &self.blocks {
            b.push_ranges(self.mode, layout, &mut out);
        }
        merge(out)
    }

    /// Selected cells (not bytes).
    pub fn cell_count(&self, layout: &Layout) -> usize {
        self.ranges(layout).iter().map(|r| r.len() / layout.width).sum()
    }

    /// Smallest and largest selected byte, inclusive.
    pub fn bounds(&self, layout: &Layout) -> Option<(usize, usize)> {
        let r = self.ranges(layout);
        Some((r.first()?.start, r.last()?.end - 1))
    }

    /// Replace the blocks with their cells, so a later change of mode or
    /// layout no longer moves them.
    pub fn freeze(&mut self, layout: &Layout) {
        self.cells = self.ranges(layout);
        self.blocks.clear();
    }

    /// Keep only the selected cells for which `keep(offset)` holds.
    pub fn retain(&mut self, layout: &Layout, mut keep: impl FnMut(usize) -> bool) {
        let mut out: Vec<Range<usize>> = Vec::new();
        for r in self.ranges(layout) {
            let mut at = r.start;
            while at + layout.width <= r.end {
                if keep(at) {
                    match out.last_mut() {
                        Some(last) if last.end == at => last.end = at + layout.width,
                        _ => out.push(at..at + layout.width),
                    }
                }
                at += layout.width;
            }
        }
        self.blocks.clear();
        self.cells = out;
    }

    pub fn add_cells(&mut self, ranges: Vec<Range<usize>>) {
        let mut all = std::mem::take(&mut self.cells);
        all.extend(ranges);
        self.cells = merge(all);
    }
}

/// Cells that differ from `original`, in the layout's cell grid, optionally
/// only those whose number went up or down.
pub fn changed_cells(current: &[u8], original: &[u8], layout: &Layout, mode: DataMode, signed: bool, which: Change) -> Vec<Range<usize>> {
    let w = layout.width;
    let phase = (w - layout.pad % w) % w;
    let len = current.len().min(original.len());
    let mut out: Vec<Range<usize>> = Vec::new();
    let mut at = phase;
    while at + w <= len {
        // Skip equal stretches quickly, 64 bytes (a whole number of cells) at a time.
        while at + 64 + w <= len && current[at..at + 64] == original[at..at + 64] {
            at += 64;
        }
        if at + w > len {
            break;
        }
        if current[at..at + w] != original[at..at + w] {
            let keep = match which {
                Change::Any => true,
                _ => {
                    let now = mode.number(crate::decode(current, at, mode).unwrap_or(0), signed);
                    let was = mode.number(crate::decode(original, at, mode).unwrap_or(0), signed);
                    if which == Change::Up { now > was } else { now < was }
                }
            };
            if keep {
                match out.last_mut() {
                    Some(last) if last.end == at => last.end = at + w,
                    _ => out.push(at..at + w),
                }
            }
        }
        at += w;
    }
    out
}

/// Sort and join overlapping or touching ranges.
pub fn merge(mut ranges: Vec<Range<usize>>) -> Vec<Range<usize>> {
    ranges.retain(|r| r.start < r.end);
    ranges.sort_by_key(|r| r.start);
    let mut out: Vec<Range<usize>> = Vec::with_capacity(ranges.len());
    for r in ranges {
        match out.last_mut() {
            Some(last) if r.start <= last.end => last.end = last.end.max(r.end),
            _ => out.push(r),
        }
    }
    out
}

/// A saved selection (`.ltsel`): explicit byte ranges, so it loads the same
/// whatever the columns or origin are when it is opened.
#[derive(Serialize, Deserialize, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct SavedSelection {
    pub schema_version: u32,
    /// The element the offsets belong to, when saved from a project.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub element_id: Option<String>,
    /// Bytes per cell when saved.
    pub cell_width: usize,
    /// `[start, end)` byte offsets.
    pub ranges: Vec<[usize; 2]>,
}

pub const EXTENSION: &str = "ltsel";

/// The format number of a stand-alone `.ltsel` file. It is not the project's
/// [`SCHEMA_VERSION`](crate::project::SCHEMA_VERSION): a selection file lives
/// outside any project and is read only when its number is exactly this one.
/// A bump means: keep reading the old number if the old files should still
/// load (or refuse them, as now), regenerate any `.ltsel` fixture, and update
/// `docs/PROJECT-FORMAT.md` ("Format versions").
pub const SELECTION_VERSION: u32 = 1;

impl SavedSelection {
    pub fn from_selection(sel: &Selection, layout: &Layout, element_id: Option<String>) -> Self {
        Self {
            schema_version: SELECTION_VERSION,
            element_id,
            cell_width: layout.width,
            ranges: sel.ranges(layout).into_iter().map(|r| [r.start, r.end]).collect(),
        }
    }

    pub fn to_json(&self) -> String {
        serde_json::to_string_pretty(self).expect("plain data") + "\n"
    }

    /// Read a saved selection for an image of `len` bytes. Ranges past the end are refused.
    pub fn parse(text: &str, len: usize) -> Result<Vec<Range<usize>>, String> {
        Self::parse_checked(text, len, |_| Ok(()))
    }

    /// An element-aware caller can reject a saved selection from another
    /// memory before checking its offsets against the current image.
    pub fn parse_checked(text: &str, len: usize, check: impl FnOnce(&str) -> Result<(), String>) -> Result<Vec<Range<usize>>, String> {
        Self::parse_for(text, len, None, check)
    }

    /// Check width and origin before replacing the live selection. The
    /// untyped parse entry points remain useful for reading byte ranges.
    pub fn parse_for_layout(
        text: &str,
        layout: &Layout,
        check: impl FnOnce(&str) -> Result<(), String>,
    ) -> Result<Vec<Range<usize>>, String> {
        Self::parse_for(text, layout.len, Some(layout), check)
    }

    fn parse_for(
        text: &str,
        len: usize,
        layout: Option<&Layout>,
        check: impl FnOnce(&str) -> Result<(), String>,
    ) -> Result<Vec<Range<usize>>, String> {
        let saved: SavedSelection = serde_json::from_str(text).map_err(|e| format!("not a selection file: {e}"))?;
        if saved.schema_version != SELECTION_VERSION {
            return Err(format!("selection file version {} is not supported (this build reads {SELECTION_VERSION})", saved.schema_version));
        }
        if let Some(id) = saved.element_id.as_deref() {
            check(id)?;
        }
        let width = saved.cell_width;
        if !matches!(width, 1 | 2 | 4) {
            return Err("Unsupported selection cell width.".into());
        }
        if let Some(l) = layout
            && l.width != width
        {
            return Err(format!("Saved in {}-bit cells. Switch the grid to {}-bit and reload.", width * 8, width * 8));
        }
        let mut out = Vec::with_capacity(saved.ranges.len());
        for [start, end] in saved.ranges {
            if start >= end || end > len {
                return Err(format!("range {start:X}–{end:X} is outside this file ({len:X} bytes)"));
            }
            if !(end - start).is_multiple_of(width) || layout.is_some_and(|l| !(start % width + l.pad % width).is_multiple_of(width)) {
                return Err(format!("Range {start:X}–{end:X} does not fit whole {}-bit cells. Check the grid origin.", width * 8));
            }
            out.push(start..end);
        }
        Ok(merge(out))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn saved_width_and_phase_must_fit_whole_cells() {
        let mut sel = Selection::default();
        sel.add_cells(vec![0..1, 2..3]);
        let narrow = layout(8);
        let wide = Layout { width: 2, ..narrow };
        assert_eq!(sel.cell_count(&wide), 0);
        let saved = SavedSelection::from_selection(&sel, &narrow, None).to_json();
        assert!(SavedSelection::parse_for_layout(&saved, &wide, |_| Ok(())).unwrap_err().contains("8-bit"));
        assert_eq!(SavedSelection::parse_for_layout(&saved, &narrow, |_| Ok(())).unwrap(), vec![0..1, 2..3]);
        let mut aligned = Selection::default();
        aligned.add_cells(vec![1..3]);
        let shifted = Layout { pad: 1, ..wide };
        let saved = SavedSelection::from_selection(&aligned, &shifted, None).to_json();
        assert!(SavedSelection::parse_for_layout(&saved, &wide, |_| Ok(())).is_err());
        assert!(SavedSelection::parse_for_layout(&saved, &shifted, |_| Ok(())).is_ok());
    }

    /// 8 columns of 8-bit, rows at 0, 8, 16, ...
    fn layout(len: usize) -> Layout {
        Layout { pad: 0, bytes_per_row: 8, width: 1, len }
    }

    fn sel(mode: Mode, a: usize, b: usize) -> Selection {
        Selection { mode, blocks: vec![Block { a, b }], cells: Vec::new() }
    }

    #[test]
    fn every_mode_selects_the_expected_cells() {
        let l = layout(64);
        // Corners at row 1 col 6 and row 3 col 2.
        let (a, b) = (8 + 6, 24 + 2);
        assert_eq!(sel(Mode::Consecutive, a, b).ranges(&l), vec![14..27]);
        assert_eq!(sel(Mode::Rectangle, a, b).ranges(&l), vec![10..15, 18..23, 26..31]);
        assert_eq!(sel(Mode::Rows, a, b).ranges(&l), vec![8..32]);
        assert_eq!(sel(Mode::Columns, a, b).ranges(&l), (0..8).map(|r| r * 8 + 2..r * 8 + 7).collect::<Vec<_>>());
        for mode in [Mode::Consecutive, Mode::Rectangle, Mode::Rows, Mode::Columns] {
            let s = sel(mode, a, b);
            let from_ranges: Vec<usize> = s.ranges(&l).into_iter().flatten().collect();
            let from_contains: Vec<usize> = (0..64).filter(|&o| s.contains(&l, o)).collect();
            assert_eq!(from_ranges, from_contains, "{mode:?}: drawn cells and edited bytes agree");
        }
    }

    #[test]
    fn changing_the_mode_rereads_the_same_corners() {
        let l = layout(64);
        let mut s = sel(Mode::Consecutive, 9, 26);
        assert_eq!(s.cell_count(&l), 18);
        s.mode = Mode::Rectangle;
        assert_eq!(s.cell_count(&l), 3 * 2);
        s.mode = Mode::Rows;
        assert_eq!(s.cell_count(&l), 3 * 8);
    }

    #[test]
    fn rectangles_follow_the_origin_and_cell_width() {
        // 16-bit cells, 4 columns, rows starting at 3 (pad 5 in an 8-byte row).
        let l = Layout { pad: 5, bytes_per_row: 8, width: 2, len: 40 };
        assert_eq!(l.row_col(3), (1, 0));
        assert_eq!(l.row_col(13), (2, 1));
        let s = sel(Mode::Rectangle, 5, 13);
        assert_eq!(s.ranges(&l), vec![5..7, 13..15]);
        // The first row is partly padding: only whole cells inside the image count.
        let first_row = sel(Mode::Rows, 1, 1);
        assert_eq!(first_row.ranges(&l), vec![1..3]);
        assert_eq!(sel(Mode::Columns, 3, 3).ranges(&l).last(), Some(&(35..37)));
    }

    #[test]
    fn explicit_cells_and_blocks_combine() {
        let l = layout(64);
        let mut s = sel(Mode::Rectangle, 0, 9);
        s.add_cells(vec![40..42, 41..44, 60..61]);
        assert_eq!(s.cells, vec![40..44, 60..61]);
        assert!(s.contains(&l, 43) && !s.contains(&l, 44) && s.contains(&l, 60));
        assert_eq!(s.ranges(&l), vec![0..2, 8..10, 40..44, 60..61]);
        assert_eq!(s.bounds(&l), Some((0, 60)));
        s.freeze(&l);
        s.mode = Mode::Rows;
        assert_eq!(s.cell_count(&l), 9, "frozen cells ignore the mode");
        s.retain(&l, |o| o % 2 == 0);
        assert_eq!(s.ranges(&l), vec![0..1, 8..9, 40..41, 42..43, 60..61]);
    }

    #[test]
    fn changed_cells_can_be_only_up_or_down() {
        let original = vec![10u8; 300];
        let mut current = original.clone();
        current[5] = 20;
        current[6] = 3;
        current[200] = 11;
        let l = layout(300);
        assert_eq!(changed_cells(&current, &original, &l, DataMode::U8, false, Change::Any), vec![5..7, 200..201]);
        assert_eq!(changed_cells(&current, &original, &l, DataMode::U8, false, Change::Up), vec![5..6, 200..201]);
        assert_eq!(changed_cells(&current, &original, &l, DataMode::U8, false, Change::Down), vec![6..7]);
        // 16-bit cells on odd offsets: a change in byte 6 is the cell at 5.
        let l16 = Layout { pad: 1, bytes_per_row: 16, width: 2, len: 300 };
        assert_eq!(changed_cells(&current, &original, &l16, DataMode::U16HiLo, false, Change::Any), vec![5..7, 199..201]);
    }

    #[test]
    fn saved_selections_round_trip_and_are_checked() {
        let l = layout(64);
        let s = sel(Mode::Rectangle, 9, 26);
        let text = SavedSelection::from_selection(&s, &l, Some("abc".into())).to_json();
        assert_eq!(SavedSelection::parse(&text, 64), Ok(s.ranges(&l)));
        assert!(SavedSelection::parse(&text, 20).unwrap_err().contains("outside"));
        assert!(SavedSelection::parse("{}", 64).is_err());
    }

    #[test]
    fn a_whole_column_of_8_mib_is_quick_and_exact() {
        let l = Layout { pad: 0, bytes_per_row: 16, width: 1, len: 8 << 20 };
        let s = sel(Mode::Columns, 3, 3);
        assert_eq!(s.cell_count(&l), (8 << 20) / 16);
        let empty = changed_cells(&vec![0; 8 << 20], &vec![0; 8 << 20], &l, DataMode::U8, false, Change::Any);
        assert!(empty.is_empty());
    }
}
