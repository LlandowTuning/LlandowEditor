use super::*;

impl MapDef {
    /// The op for `n` presses of `+` (or `-`, negative): fine, or coarse
    /// (Ctrl) at [`MapDef::coarse_steps`] steps a press.
    pub fn step_op(&self, n: i64, coarse: bool) -> crate::edit::Op {
        let k = if coarse { self.coarse_steps.unwrap_or(COARSE_STEPS).max(1) as i64 } else { 1 };
        crate::edit::Op::Step(n * k)
    }

    /// Refuse an edit of a read-only map: one locked in Properties, or one whose
    /// formula has no way back from a shown value to a stored number.
    pub fn check_writable(&self) -> Result<(), String> {
        if self.read_only {
            return Err(format!("{} is read-only; untick it in Properties to edit", self.name));
        }
        if let Some(Editing::ReadOnly(why)) = self.formula_editing() {
            return Err(format!("{} is read-only: {why}", self.name));
        }
        Ok(())
    }

    /// Whether edits are refused, and why: locked in Properties, or a formula
    /// with no way back.
    pub fn locked(&self) -> Option<String> {
        self.check_writable().err()
    }

    /// A relative edit needs a meaningful zero in the selected scale.
    /// Use exactly the same policy as a relative map transfer.
    pub fn check_percentage(&self) -> Result<(), String> {
        if let Some(reason) = crate::transfer::ratio_refusal(self) {
            return Err(format!("Percentage requires a ratio scale. {reason}. Use an absolute change instead."));
        }
        Ok(())
    }

    /// Work out `op` on the given cells, in the map's shown values (through its
    /// whole conversion). Nothing is changed. A bit field keeps the other bits
    /// of its word. A change that takes any cell past the map's bounds is
    /// refused; restoring the original is always allowed.
    pub fn propose(
        &self,
        image: &Image,
        cells: impl IntoIterator<Item = (usize, usize)>,
        op: &crate::edit::Op,
    ) -> Result<crate::edit::Proposal, String> {
        use crate::edit::Op;
        if *op != Op::Original {
            self.check_writable()?;
        }
        if matches!(op, Op::Percent(_)) {
            self.check_percentage()?;
        }
        if let Op::Shift { by, wrap } = *op {
            return self.propose_shift(image, cells, by, wrap);
        }
        if *op == Op::Interpolate {
            if !self.is_linear() {
                return Err(format!(
                    "{} converts its numbers by a formula or a reciprocal; interpolate its cells in the map window",
                    self.name
                ));
            }
            // The hex view's run interpolation; the map window has its own (by axis values).
            let ranges = self.ranges(cells);
            return crate::edit::propose_bits(image, &ranges, &self.view(Show::Current), self.bits, op, crate::edit::Source::Current);
        }
        if let Op::Limit { min: Some(a), max: Some(b) } = op
            && a > b
        {
            return Err(format!("the lowest value {a} is above the highest {b}"));
        }
        let mut cells: Vec<(usize, usize)> = cells.into_iter().collect();
        cells.sort_by_key(|&(r, c)| self.cell_offset(r, c));
        cells.dedup_by_key(|&mut (r, c)| self.cell_offset(r, c));
        let mut writes = Vec::with_capacity(cells.len());
        let mut clamped = 0;
        for (r, c) in cells {
            let Some(cur) = self.raw_at(image, r, c) else { return Err("the selection runs past the end of the file".into()) };
            let v = self.value_of(cur);
            // A formula that shows no number here (an error cell) leaves nothing to work from.
            let place = |e: String| format!("row {} column {}: {e}", r + 1, c + 1);
            // Numeric edits preserve the original encoding of equivalent
            // values, including -0. Only SetRaw explicitly selects the bits.
            let work = |x: f64| if x.is_finite() && x == v { Ok((cur, false)) } else { self.try_raw_for(x).map_err(place) };
            if self.formula.is_some() && !v.is_finite() && matches!(op, Op::Add(_) | Op::Percent(_) | Op::Round(_) | Op::Limit { .. }) {
                return Err(place(format!("{} shows no number there, so {} cannot be applied", self.name, op.label())));
            }
            let (new, clip) = match op {
                Op::Set(x) => work(*x)?,
                Op::SetRaw(raw) => (*raw, false),
                Op::Add(d) => work(v + d)?,
                Op::Percent(p) => work(v * (1.0 + p / 100.0))?,
                Op::Step(n) => match self.step {
                    // A step in shown units, the map's own.
                    Some(s) => self.shown_step(cur, v, *n as f64 * s).map_err(place)?,
                    None => self.raw_for_stored(self.storage.number(cur, self.signed) + *n as f64),
                },
                Op::Round(d) => {
                    let k = 10f64.powi(*d as i32);
                    let rounded = (v * k).round() / k;
                    if rounded == v { (cur, false) } else { work(rounded)? }
                }
                Op::Limit { min, max } => {
                    let l = Bounds { min: *min, max: *max }.clamp(v);
                    // A cell that holds no number has nothing to limit.
                    if v.is_nan() || l == v { (cur, false) } else { work(l)? }
                }
                Op::Original | Op::Reference => {
                    let bytes = if matches!(op, Op::Original) {
                        image.original()
                    } else {
                        image.reference().ok_or("Choose a comparison reference first.")?
                    };
                    let word = crate::decode(bytes, self.cell_offset(r, c), self.storage).ok_or("Missing restore bytes")?;
                    (self.field(word), false)
                }
                Op::Interpolate | Op::Shift { .. } => unreachable!(),
            };
            clamped += clip as usize;
            writes.push((self.cell_offset(r, c), cur, new));
        }
        if *op != Op::Original {
            self.check_bounds(&writes)?;
        }
        let raws: Vec<(usize, u32)> = writes.iter().map(|&(at, _, new)| (at, new)).collect();
        let mut p = crate::edit::propose_fields(image, self.storage, self.bits, &raws, op.label())?;
        p.clamped = clamped;
        p.merge_key = matches!(op, Op::Step(_)).then_some("step");
        Ok(p)
    }

    /// [`crate::edit::Op::Shift`] on a map: the values of each selected row,
    /// as the map shows it, move `by` columns (back when negative), whatever
    /// the storage order. Keep raw fields intact but enforce bounds at each
    /// changed destination before proposing any writes.
    fn propose_shift(
        &self,
        image: &Image,
        cells: impl IntoIterator<Item = (usize, usize)>,
        by: i64,
        wrap: bool,
    ) -> Result<crate::edit::Proposal, String> {
        let mut rows: std::collections::BTreeMap<usize, Vec<usize>> = std::collections::BTreeMap::new();
        for (r, c) in cells {
            rows.entry(r).or_default().push(c);
        }
        let mut writes = Vec::new();
        for (r, mut cols) in rows {
            cols.sort_unstable();
            cols.dedup();
            let vals = cols
                .iter()
                .map(|&c| self.raw_at(image, r, c).ok_or("the selection runs past the end of the file"))
                .collect::<Result<Vec<u32>, _>>()?;
            let n = cols.len() as i128;
            for (i, &c) in cols.iter().enumerate() {
                let from = i as i128 - i128::from(by);
                let from = if wrap { from.rem_euclid(n) } else { from.clamp(0, n - 1) };
                writes.push((self.cell_offset(r, c), vals[i], vals[from as usize]));
            }
        }
        self.check_bounds(&writes)?;
        let raws: Vec<_> = writes.into_iter().map(|(at, _, new)| (at, new)).collect();
        crate::edit::propose_fields(image, self.storage, self.bits, &raws, crate::edit::Op::Shift { by, wrap }.label())
    }

    /// `cur` (showing `v`) moved by `d` in shown units. A step finer than the
    /// stored resolution still moves one stored count, the right way.
    fn shown_step(&self, cur: u32, v: f64, d: f64) -> Result<(u32, bool), String> {
        let (new, clip) = self.try_raw_for(v + d)?;
        if d == 0.0 {
            return Ok((cur, false));
        }
        let moves = |raw| {
            let shown = self.value_of(raw);
            shown.is_finite() && if d > 0.0 { shown > v } else { shown < v }
        };
        if new != cur && moves(new) {
            return Ok((new, clip));
        }
        // A saturated probe says nothing about the sign of the conversion.
        // Try both neighbours, and never step through a pole or reverse course.
        let n = self.storage.number(cur, self.signed);
        let neighbours = if self.storage.is_float() {
            let n = n as f32;
            [f64::from(n.next_up()), f64::from(n.next_down())]
        } else {
            [n + 1.0, n - 1.0]
        };
        for neighbour in neighbours {
            let (raw, clipped) = self.raw_for_stored(neighbour);
            if !clipped && moves(raw) {
                return Ok((raw, false));
            }
        }
        Ok((cur, true))
    }

    /// Refuse writes (offset, raw now, raw new) that take a cell past the bounds.
    fn check_bounds(&self, writes: &[(usize, u32, u32)]) -> Result<(), String> {
        if self.bounds.is_none() {
            return Ok(());
        }
        let past = writes.iter().filter(|&&(_, cur, new)| new != cur && !self.bounds.contains(self.value_of(new))).count();
        if past > 0 {
            return Err(format!(
                "{past} cell{} would go past this map's bounds ({}{}); nothing was changed",
                if past == 1 { "" } else { "s" },
                self.bounds.label(),
                if self.unit.is_empty() { String::new() } else { format!(" {}", self.unit) }
            ));
        }
        Ok(())
    }

    /// Set cells, by byte offset, to shown values, through the map's whole
    /// conversion. Rounded (ties to even) and clamped as [`crate::edit::Op::Set`]
    /// is; cells that would not change are left out (MAP-7); a bit field keeps
    /// the other bits of its word; values past the bounds are refused.
    pub fn propose_values(&self, image: &Image, cells: &[(usize, f64)], label: impl Into<String>) -> Result<crate::edit::Proposal, String> {
        self.check_writable()?;
        let mut sorted: Vec<(usize, f64)> = cells.to_vec();
        sorted.sort_by_key(|c| c.0);
        sorted.dedup_by_key(|c| c.0);
        let mut writes = Vec::with_capacity(sorted.len());
        let mut clamped = 0;
        for (at, v) in sorted {
            let Some(word) = image.read(at, self.storage) else { return Err("a cell lies past the end of the file".into()) };
            if !v.is_finite() {
                return Err("a value is not a number".into());
            }
            let cur = self.field(word);
            // A displayed value may have multiple encodings (for instance signed zero).
            // An unchanged physical value must keep its original bytes.
            if self.value_of(cur) == v {
                continue;
            }
            let (new, clip) = self.try_raw_for(v)?;
            clamped += clip as usize;
            writes.push((at, cur, new));
        }
        self.check_bounds(&writes)?;
        let raws: Vec<(usize, u32)> = writes.iter().map(|&(at, _, new)| (at, new)).collect();
        let mut p = crate::edit::propose_fields(image, self.storage, self.bits, &raws, label)?;
        p.clamped = clamped;
        Ok(p)
    }
}

/// A block of cells: (row, column) of two opposite corners, inclusive.
/// A cell of a shown map, counted from zero.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct CellPos {
    pub row: usize,
    pub col: usize,
}

impl CellPos {
    pub const fn new(row: usize, col: usize) -> CellPos {
        CellPos { row, col }
    }
}

/// Two opposite corners of a block of cells, in either order.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Corners {
    pub from: CellPos,
    pub to: CellPos,
}

/// The outer rows and columns of a block, all inclusive.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Edges {
    pub top: usize,
    pub left: usize,
    pub bottom: usize,
    pub right: usize,
}

impl Edges {
    /// The top left and bottom right cells.
    pub fn corners(self) -> Corners {
        Corners::new(CellPos::new(self.top, self.left), CellPos::new(self.bottom, self.right))
    }
}

impl Corners {
    pub const fn new(from: CellPos, to: CellPos) -> Corners {
        Corners { from, to }
    }

    /// The block's edges, whichever way round the corners were given.
    pub fn edges(self) -> Edges {
        let (a, b) = (self.from, self.to);
        Edges { top: a.row.min(b.row), left: a.col.min(b.col), bottom: a.row.max(b.row), right: a.col.max(b.col) }
    }
}

/// Which way a block is worked along.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Along {
    /// Across each row, by the X axis.
    Rows,
    /// Down each column, by the Y axis.
    Columns,
}

impl MapDef {
    /// A cell's current shown value.
    pub fn value_at(&self, image: &Image, row: usize, col: usize) -> Option<f64> {
        self.raw_at(image, row, col).map(|raw| self.value_of(raw)).filter(|v| v.is_finite())
    }

    /// A cell's shown value in the original.
    pub fn original_at(&self, image: &Image, row: usize, col: usize) -> Option<f64> {
        self.original_raw_at(image, row, col).map(|raw| self.value_of(raw)).filter(|v| v.is_finite())
    }

    /// Where each column (or row) sits along its axis: the axis values when they
    /// are numbers that rise or fall throughout, otherwise 0, 1, 2, ….
    pub fn positions(&self, along: Along, image: &Image) -> Vec<f64> {
        let (dir, n) = match along {
            Along::Rows => (AxisDir::X, self.columns as usize),
            Along::Columns => (AxisDir::Y, self.rows as usize),
        };
        let v = self.axis_values(dir, image);
        let rising = v.windows(2).all(|w| w[1] > w[0]);
        let falling = v.windows(2).all(|w| w[1] < w[0]);
        if v.iter().all(|x| x.is_finite()) && (rising || falling) { v } else { (0..n).map(|i| i as f64).collect() }
    }
}

/// Interpolate the block by axis values: in each row (or column) of it, the
/// cells between the first and last are put on the straight line between those
/// two, spaced by where they sit on the axis. The end cells are not changed
/// (MAP-5); going beyond them is not done here.
pub fn interpolate(map: &MapDef, image: &Image, corners: Corners, along: Along) -> Result<Vec<(usize, f64)>, String> {
    let Edges { top: r0, left: c0, bottom: r1, right: c1 } = corners.edges();
    if r1 >= map.rows as usize || c1 >= map.columns as usize {
        return Err("the selection runs past the map's edge".into());
    }
    let pos = map.positions(along, image);
    let (lines, from, to) = match along {
        Along::Rows => ((r0..=r1).collect::<Vec<_>>(), c0, c1),
        Along::Columns => ((c0..=c1).collect::<Vec<_>>(), r0, r1),
    };
    if to < from + 2 {
        return Err(match along {
            Along::Rows => "select at least three cells across a row to interpolate between the outer two",
            Along::Columns => "select at least three cells down a column to interpolate between the outer two",
        }
        .into());
    }
    let cell = |line: usize, i: usize| match along {
        Along::Rows => (line, i),
        Along::Columns => (i, line),
    };
    let mut out = Vec::new();
    for line in lines {
        let (ra, ca) = cell(line, from);
        let (rb, cb) = cell(line, to);
        let (Some(a), Some(b)) = (map.value_at(image, ra, ca), map.value_at(image, rb, cb)) else {
            return Err("an end cell is not a number".into());
        };
        let (pa, pb) = (pos[from], pos[to]);
        for i in from + 1..to {
            let t = (pos[i] - pa) / (pb - pa);
            let (r, c) = cell(line, i);
            out.push((map.cell_offset(r, c), a + (b - a) * t));
        }
    }
    Ok(out)
}

/// Bilinearly fill the selection, including its edges, from its four corners.
/// Keep the corners byte-exact and only round once, when proposing the edit.
pub fn interpolate_both(map: &MapDef, image: &Image, corners: Corners) -> Result<Vec<(usize, f64)>, String> {
    let Edges { top: r0, left: c0, bottom: r1, right: c1 } = corners.edges();
    if r1 >= map.rows as usize || c1 >= map.columns as usize {
        return Err("the selection runs past the map's edge".into());
    }
    if r1 - r0 < 2 || c1 - c0 < 2 {
        return Err("select at least three rows and three columns to interpolate in both directions".into());
    }
    let value = |r, c| map.value_at(image, r, c).ok_or("a corner cell is not a number");
    let anchors = [vec![value(r0, c0)?, value(r0, c1)?], vec![value(r1, c0)?, value(r1, c1)?]];
    let x = map.positions(Along::Rows, image);
    let y = map.positions(Along::Columns, image);
    let (values, _) = resample_grid(&[x[c0], x[c1]], &[y[r0], y[r1]], &anchors, &x[c0..=c1], &y[r0..=r1]);
    let mut out = Vec::new();
    for (r, row) in (r0..=r1).zip(values) {
        for (c, v) in (c0..=c1).zip(row) {
            if (r != r0 && r != r1) || (c != c0 && c != c1) {
                out.push((map.cell_offset(r, c), v));
            }
        }
    }
    Ok(out)
}

/// Smooth the block: each cell becomes the weighted mean of itself and its
/// neighbours (weights 1-2-1 each way; neighbours outside the map are left out).
/// Cells outside the block are read but not changed.
pub fn smooth(map: &MapDef, image: &Image, corners: Corners) -> Vec<(usize, f64)> {
    let Edges { top: r0, left: c0, bottom: r1, right: c1 } = corners.edges();
    let (rows, cols) = (map.rows as i64, map.columns as i64);
    let mut out = Vec::new();
    for r in r0..=r1 {
        for c in c0..=c1 {
            let (mut sum, mut wsum) = (0.0, 0.0);
            for dr in -1i64..=1 {
                for dc in -1i64..=1 {
                    let (rr, cc) = (r as i64 + dr, c as i64 + dc);
                    if rr < 0 || cc < 0 || rr >= rows || cc >= cols {
                        continue;
                    }
                    let w = (2 - dr.abs()) as f64 * (2 - dc.abs()) as f64;
                    if let Some(v) = map.value_at(image, rr as usize, cc as usize) {
                        sum += w * v;
                        wsum += w;
                    }
                }
            }
            if wsum > 0.0 {
                out.push((map.cell_offset(r, c), sum / wsum));
            }
        }
    }
    out
}

/// Keep the familiar display precision where it round-trips, otherwise use
/// the shortest text which parses back to the same physical number.
fn clipboard_number(value: f64, digits: usize) -> String {
    let shown = format!("{value:.digits$}");
    if shown.parse::<f64>().ok() == Some(value) { shown } else { value.to_string() }
}

/// The block as text for a spreadsheet: tab between values, one row per line,
/// with the axis values first when `with_axes` (MAP-9).
pub fn to_text(map: &MapDef, image: &Image, corners: Corners, with_axes: bool) -> String {
    let Edges { top: r0, left: c0, bottom: r1, right: c1 } = corners.edges();
    let cell = |r: usize, c: usize| map.value_at(image, r, c).map_or_else(|| "NaN".to_owned(), |v| clipboard_number(v, map.digits()));
    let x = map.axis_values(AxisDir::X, image);
    let y = map.axis_values(AxisDir::Y, image);
    let (xd, yd) = (map.x_axis.digits(), map.y_axis.digits());
    let mut out = String::new();
    if with_axes {
        let head: Vec<String> = (c0..=c1).map(|c| clipboard_number(x[c], xd)).collect();
        out.push_str(&format!("\t{}\n", head.join("\t")));
    }
    for r in r0..=r1 {
        let mut line: Vec<String> = Vec::new();
        if with_axes {
            line.push(clipboard_number(y[r], yd));
        }
        line.extend((c0..=c1).map(|c| cell(r, c)));
        out.push_str(&line.join("\t"));
        out.push('\n');
    }
    out
}

/// Read pasted values: rows on lines, values split by tabs (a spreadsheet), or
/// else by semicolons or spaces. With tabs or semicolons a decimal comma is read
/// as a point. Every row must have the same number of values.
pub fn parse_table(text: &str) -> Result<Vec<Vec<f64>>, String> {
    let mut rows = Vec::new();
    for line in text.lines().map(str::trim_end).filter(|l| !l.trim().is_empty()) {
        let parts: Vec<&str> = if line.contains('\t') {
            line.split('\t').collect()
        } else if line.contains(';') {
            line.split(';').collect()
        } else {
            line.split_whitespace().collect()
        };
        let row: Result<Vec<f64>, String> = parts
            .iter()
            .map(|p| {
                let t = p.trim().replace(',', ".");
                t.parse::<f64>().ok().filter(|v| v.is_finite()).ok_or_else(|| format!("\"{}\" is not a number", p.trim()))
            })
            .collect();
        rows.push(row?);
    }
    if rows.is_empty() {
        return Err("the clipboard holds no values".into());
    }
    let w = rows[0].len();
    if let Some(bad) = rows.iter().position(|r| r.len() != w) {
        return Err(format!("row {} has {} values, the first has {w}", bad + 1, rows[bad].len()));
    }
    Ok(rows)
}

/// Where pasted values go: onto a block of the same size, or from a single
/// selected cell onwards if they fit in the map.
pub fn paste_cells(map: &MapDef, corners: Corners, table: &[Vec<f64>]) -> Result<Vec<(usize, f64)>, String> {
    let Edges { top: r0, left: c0, bottom: r1, right: c1 } = corners.edges();
    let (th, tw) = (table.len(), table.first().map_or(0, Vec::len));
    let (bh, bw) = (r1 - r0 + 1, c1 - c0 + 1);
    let single = bh == 1 && bw == 1;
    if !single && (th, tw) != (bh, bw) {
        return Err(format!("the clipboard holds {tw} × {th} values; the selection is {bw} × {bh}"));
    }
    if r0 + th > map.rows as usize || c0 + tw > map.columns as usize {
        return Err(format!("{tw} × {th} values from row {}, column {} run past the map's edge", r0 + 1, c0 + 1));
    }
    Ok(table
        .iter()
        .enumerate()
        .flat_map(|(i, row)| row.iter().enumerate().map(move |(j, v)| (map.cell_offset(r0 + i, c0 + j), *v)))
        .collect())
}

/// Factor and offset from two stored numbers and the values they stand for
/// (the two-point scaling wizard, MAP-11).
pub fn two_point(stored_a: f64, value_a: f64, stored_b: f64, value_b: f64) -> Result<(f64, f64), String> {
    if ![stored_a, value_a, stored_b, value_b].iter().all(|v| v.is_finite()) {
        return Err("all four must be numbers".into());
    }
    if stored_a == stored_b {
        return Err("the two stored numbers must differ".into());
    }
    let factor = (value_b - value_a) / (stored_b - stored_a);
    if factor == 0.0 {
        return Err("the two values are the same, so the factor would be 0".into());
    }
    Ok((factor, value_a - factor * stored_a))
}
