//! The search itself: tables and curves that carry their own sizes.
//!
//! Two layouts, every part of a record in one cell kind (8 bit, 16 bit high
//! byte first, 16 bit low byte first):
//!
//! - a table: `[nx][ny][X: nx values][Y: ny values][Z: nx*ny values]`;
//! - a curve: `[n][X: n values][Z: n values]`.
//!
//! A start is tested cheapest first: the counts are in range and the record
//! fits, each axis rises over exactly as many values as its count says, and
//! then the values are looked at. Values with no pattern end the claim, however
//! good the counts and axes are. What is left gets a confidence from the
//! evidence, and of two finds that share a byte the better one is kept.
//!
//! Nothing here knows a name, a unit or a factor, and nothing follows a
//! pointer. The code works on a slice of bytes and uses the standard library
//! only, so it runs the same in the sandbox and in a native test.

use std::collections::BTreeMap;

/// How the cells of one record are stored.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Kind {
    U8,
    /// 16 bit, high byte first.
    U16HiLo,
    /// 16 bit, low byte first.
    U16LoHi,
}

impl Kind {
    /// Bytes per cell.
    pub fn width(self) -> usize {
        match self {
            Kind::U8 => 1,
            Kind::U16HiLo | Kind::U16LoHi => 2,
        }
    }

    #[inline]
    fn get(self, bytes: &[u8], at: usize) -> u32 {
        match self {
            Kind::U8 => bytes[at] as u32,
            Kind::U16HiLo => (bytes[at] as u32) << 8 | bytes[at + 1] as u32,
            Kind::U16LoHi => (bytes[at + 1] as u32) << 8 | bytes[at] as u32,
        }
    }

    /// The fewest columns or rows of a table, and the fewest points of a
    /// curve. A byte is a plausible count far more often than a 16-bit cell
    /// is, so 8-bit records have to be larger before they are looked at.
    fn least(self) -> (usize, usize) {
        match self {
            Kind::U8 => (4, 6),
            Kind::U16HiLo | Kind::U16LoHi => (2, 4),
        }
    }
}

/// The largest count a record may state.
const MOST: usize = 32;

/// What to look for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Options {
    /// 16-bit records, high byte first.
    pub hi_lo: bool,
    /// 16-bit records, low byte first.
    pub lo_hi: bool,
    /// 8-bit records.
    pub eight: bool,
    /// Let a 16-bit record start at an odd address too.
    pub odd_starts: bool,
    /// A find below this confidence is not reported.
    pub min_confidence: u32,
    /// At most this many finds are reported, the best ones.
    pub max_maps: usize,
}

impl Default for Options {
    fn default() -> Options {
        Options { hi_lo: true, lo_hi: true, eight: true, odd_starts: false, min_confidence: 50, max_maps: 2000 }
    }
}

/// One record found. Addresses are offsets in the file.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Found {
    pub kind: Kind,
    /// The first count.
    pub start: u64,
    /// One past the last value.
    pub end: u64,
    pub columns: u32,
    /// 1 for a curve.
    pub rows: u32,
    /// A table (two counts, two axes); otherwise a curve.
    pub table: bool,
    /// The values are stored a column at a time.
    pub column_major: bool,
    /// 0 to 95: how sure the structure is.
    pub confidence: u8,
    /// Another record starts where this one ends, or ends where it starts.
    pub chained: bool,
    /// Every value is the same number.
    pub flat: bool,
    /// The values alone would look like this by chance too often: the find
    /// counts only in a chain.
    weak: bool,
}

impl Found {
    pub fn x_axis(&self) -> u64 {
        self.start + (if self.table { 2 } else { 1 }) * self.kind.width() as u64
    }

    pub fn y_axis(&self) -> Option<u64> {
        self.table.then(|| self.x_axis() + self.columns as u64 * self.kind.width() as u64)
    }

    /// Where the values start.
    pub fn values(&self) -> u64 {
        self.end - self.columns as u64 * self.rows as u64 * self.kind.width() as u64
    }
}

/// The search gave up: the file holds more candidates than can be weighed
/// inside the limits a plugin runs under.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TooDense;

/// The most candidates kept while searching.
const MOST_CANDIDATES: usize = 100_000;

/// How much work a run may do on top of visiting every start once: one unit
/// for each cell read while testing axes and values. A plugin has no clock, so
/// this count is its brake. An ordinary image needs a small part of it. The
/// top of 96 million keeps the longest search inside the fuel a plugin has:
/// a unit costs about 90 units of fuel, and visiting every start of a long
/// file takes a few thousand million more.
fn budget(len: u64) -> u64 {
    (24_000_000 + 2 * len).min(96_000_000)
}

/// A search over one or more pieces of a file.
pub struct Search<'a> {
    options: &'a Options,
    work: u64,
    budget: u64,
    candidates: Vec<Found>,
    /// The values of the record being weighed, in stored order.
    z: Vec<u32>,
    sorted: Vec<u32>,
}

impl<'a> Search<'a> {
    /// `len` is the number of bytes that will be searched in all.
    pub fn new(options: &'a Options, len: u64) -> Search<'a> {
        Search {
            options,
            work: 0,
            budget: budget(len),
            candidates: Vec::new(),
            z: Vec::with_capacity(MOST * MOST),
            sorted: Vec::with_capacity(MOST * MOST),
        }
    }

    /// The work done so far, in the units of the brake.
    pub fn work(&self) -> u64 {
        self.work
    }

    /// Search `bytes`, which lie at `base` in the file. A record is found only
    /// when all of it lies in `bytes`.
    pub fn add(&mut self, bytes: &[u8], base: u64) -> Result<(), TooDense> {
        let len = bytes.len();
        if self.options.hi_lo || self.options.lo_hi {
            let (hi_lo, lo_hi) = (self.options.hi_lo, self.options.lo_hi);
            let step = if self.options.odd_starts { 1 } else { 2 };
            // Even addresses of the file, wherever this piece starts.
            let mut p = if self.options.odd_starts { 0 } else { (base % 2) as usize };
            // The shortest record: a curve of four points.
            while p + 18 <= len {
                let (a, b) = (bytes[p], bytes[p + 1]);
                // A small count has one zero byte: which one says the byte order.
                if a == 0 && hi_lo && (2..=MOST as u8).contains(&b) {
                    self.examine(bytes, base, Kind::U16HiLo, p, b as usize)?;
                }
                if b == 0 && lo_hi && (2..=MOST as u8).contains(&a) {
                    self.examine(bytes, base, Kind::U16LoHi, p, a as usize)?;
                }
                p += step;
            }
            self.spend((len / step) as u64)?;
        }
        if self.options.eight {
            let mut p = 0;
            while p + 13 <= len {
                let count = bytes[p];
                if (4..=MOST as u8).contains(&count) {
                    self.examine(bytes, base, Kind::U8, p, count as usize)?;
                }
                p += 1;
            }
            self.spend(len as u64)?;
        }
        Ok(())
    }

    fn spend(&mut self, units: u64) -> Result<(), TooDense> {
        self.work += units;
        if self.work > self.budget { Err(TooDense) } else { Ok(()) }
    }

    /// `count` cells from `at` rise strictly.
    fn rises(&mut self, bytes: &[u8], kind: Kind, at: usize, count: usize) -> bool {
        let w = kind.width();
        let mut before = kind.get(bytes, at);
        for i in 1..count {
            let cell = kind.get(bytes, at + i * w);
            if cell <= before {
                self.work += i as u64;
                return false;
            }
            before = cell;
        }
        self.work += count as u64;
        true
    }

    /// Where the table that starts at `p` ends, when its counts are in range,
    /// it fits and both axes rise.
    fn table_at(&mut self, bytes: &[u8], kind: Kind, p: usize) -> Option<(usize, usize, usize)> {
        let w = kind.width();
        if p + 2 * w > bytes.len() {
            return None;
        }
        let (nx, ny) = (kind.get(bytes, p) as usize, kind.get(bytes, p + w) as usize);
        let least = kind.least().0;
        if !(least..=MOST).contains(&nx) || !(least..=MOST).contains(&ny) {
            return None;
        }
        let x = p + 2 * w;
        let y = x + nx * w;
        let end = y + (ny + nx * ny) * w;
        (end <= bytes.len() && self.rises(bytes, kind, x, nx) && self.rises(bytes, kind, y, ny)).then_some((nx, ny, end))
    }

    /// The cells at `p` read as two counts and an X axis that rises but for
    /// one step, as far as the bytes go; with `both`, a Y axis as well.
    fn nearly_table(&mut self, bytes: &[u8], kind: Kind, p: usize, both: bool) -> bool {
        let w = kind.width();
        if p + 2 * w > bytes.len() {
            return false;
        }
        let (nx, ny) = (kind.get(bytes, p) as usize, kind.get(bytes, p + w) as usize);
        let least = kind.least().0;
        if !(least..=MOST).contains(&nx) || !(least..=MOST).contains(&ny) {
            return false;
        }
        for (at, count) in [(p + 2 * w, nx), (p + (2 + nx) * w, if both { ny } else { 0 })] {
            let count = count.min(bytes.len().saturating_sub(at) / w);
            self.work += count as u64;
            let mut flaws = 0;
            for i in 1..count {
                if kind.get(bytes, at + i * w) <= kind.get(bytes, at + (i - 1) * w) {
                    flaws += 1;
                    if flaws > 1 {
                        return false;
                    }
                }
            }
        }
        true
    }

    /// The head of a record at `p` (`counts` counts, and with its axes
    /// `cells` cells) is better read as numbers of something longer: a ramp,
    /// or one axis of another record.
    fn misread(&mut self, bytes: &[u8], kind: Kind, p: usize, counts: usize, cells: usize) -> bool {
        let w = kind.width();
        let cell = |i: usize| kind.get(bytes, p + i * w);
        // The counts lead into the axis in steps like its own, or the whole
        // head changes in even steps: a counter or a smooth ramp.
        if runs_on(bytes, kind, p + 2 * w) || one_run(bytes, kind, p, cells) {
            return true;
        }
        // The count repeats the cell before it, or the one before that: the
        // end of a filler of one small number.
        if (1..=2).any(|i| p >= i * w && kind.get(bytes, p - i * w) == cell(0)) {
            return true;
        }
        let before = if p >= w { kind.get(bytes, p - w) } else { 0 };
        if counts == 1 {
            // A curve. Its count ends a rising run of three cells or leads
            // from the cell before into the axis like a ramp, as a number
            // inside a longer axis does; or its first breakpoint repeats it;
            // or it lies one cell into the head of a table that holds but for
            // a flaw, where the second count and the X axis read as a curve.
            let run = p >= 2 * w && before != 0 && kind.get(bytes, p - 2 * w) < before && before < cell(0);
            return run || cell(1) == cell(0) || runs_on(bytes, kind, p + w) || (p >= w && self.nearly_table(bytes, kind, p - w, true));
        }
        // A table whose second count, X axis and Y axis are one rising run,
        // and whose first count either carries that run on from the cell
        // before or follows a cell that could be the first count of a table.
        let through = (2..cells).all(|i| cell(i - 1) < cell(i));
        through && ((before != 0 && before < cell(0) && cell(0) < cell(1)) || (p >= w && self.nearly_table(bytes, kind, p - w, false)))
    }

    /// Weigh the record that may start at `p`, whose first count is `c0`.
    fn examine(&mut self, bytes: &[u8], base: u64, kind: Kind, p: usize, c0: usize) -> Result<(), TooDense> {
        let w = kind.width();
        if let Some(shape) = self.table_at(bytes, kind, p) {
            // The same cells also read as a curve: its axis would be the
            // second count and the start of X. The table is the better reading.
            self.table(bytes, base, kind, p, shape)?;
            return self.spend(0);
        }
        let n = c0;
        let end = p + (1 + 2 * n) * w;
        if n < kind.least().1 || end > bytes.len() || !self.rises(bytes, kind, p + w, n) {
            return Ok(());
        }
        let values = p + (1 + n) * w;
        // Where the same cells are, but for a flaw, the head of a table, they
        // are not read as a curve: its axis would be a count and part of an
        // axis of that table.
        if self.nearly_table(bytes, kind, p, true) || self.misread(bytes, kind, p, 1, 1 + n) || runs_on(bytes, kind, values) {
            return self.spend(0);
        }
        // The axis rises on through all the values and past them: one long
        // axis of something else. Or it rises in steps that never double or
        // halve, and the first two values keep to that: a ramp with no header.
        let step = |i: usize| kind.get(bytes, p + (i + 1) * w).saturating_sub(kind.get(bytes, p + i * w));
        if (end + w <= bytes.len() && (n..=2 * n).all(|i| step(i) > 0))
            || (1..=n + 1).all(|i| step(i) > 0 && (i == 1 || (step(i) <= 2 * step(i - 1) + 1 && step(i - 1) <= 2 * step(i) + 1)))
        {
            return self.spend(0);
        }
        self.z.clear();
        self.z.extend((0..n).map(|i| kind.get(bytes, values + i * w)));
        self.spend(2 * n as u64)?;
        if (counter(&self.z, kind) && self.z[0] != self.z[1]) || twin_bytes(&bytes[p + w..end], kind) {
            return Ok(());
        }
        // The values never fall and start no further above the axis than one
        // of its own steps: they carry the axis on, as a ramp does.
        let axis_end = kind.get(bytes, values - w);
        let widest = (1..n).map(|i| kind.get(bytes, p + (i + 1) * w) - kind.get(bytes, p + i * w)).max().unwrap_or(0);
        if self.z[0] > axis_end && self.z[0] - axis_end <= widest && self.z.windows(2).all(|p| p[0] <= p[1]) {
            return Ok(());
        }
        let x = axis_points(n) - if counts_up(bytes, kind, p + w, n) { 10 } else { 0 };
        let (evidence, weak) = match Stats::of(&self.z, n, 1, &mut self.sorted) {
            None => (FLAT, false),
            Some(stats) => match stats.curve_points(&self.z) {
                Some(points) => points,
                None => return Ok(()),
            },
        };
        let score = kind_points(kind) + x + evidence;
        self.keep(Found {
            kind,
            start: base + p as u64,
            end: base + end as u64,
            columns: n as u32,
            rows: 1,
            table: false,
            column_major: false,
            confidence: score.clamp(0, 95) as u8,
            chained: false,
            flat: evidence == FLAT,
            weak,
        })
    }

    /// Weigh the table at `p`, whose counts and end `table_at` gave.
    fn table(&mut self, bytes: &[u8], base: u64, kind: Kind, p: usize, (nx, ny, end): (usize, usize, usize)) -> Result<(), TooDense> {
        let w = kind.width();
        let (x, y) = (p + 2 * w, p + (2 + nx) * w);
        let values = y + ny * w;
        if self.misread(bytes, kind, p, 2, 2 + nx + ny) || (runs_on(bytes, kind, y) && runs_on(bytes, kind, values)) {
            return Ok(());
        }
        self.z.clear();
        self.z.extend((0..nx * ny).map(|i| kind.get(bytes, values + i * w)));
        self.spend(4 * (nx * ny) as u64)?;
        if (counter(&self.z, kind) && self.z[0] != self.z[1]) || twin_bytes(&bytes[x..end], kind) {
            return Ok(());
        }
        let mut axes = axis_points(nx) + axis_points(ny);
        axes -= if counts_up(bytes, kind, x, nx) { 10 } else { 0 };
        axes -= if counts_up(bytes, kind, y, ny) { 10 } else { 0 };
        // Stored a row at a time the lines are nx long, a column at a time ny.
        // Either way the same cells are neighbours in a square table, so
        // nothing tells the two apart there: it is read a row at a time.
        let (evidence, column_major) = match Stats::of(&self.z, nx, ny, &mut self.sorted) {
            None => (FLAT, false),
            Some(by_rows) => {
                let by_columns = if nx == ny { None } else { Stats::of(&self.z, ny, nx, &mut self.sorted) };
                let (stats, column_major) = match by_columns {
                    Some(by_columns) if by_columns.bends < by_rows.bends => (by_columns, true),
                    _ => (by_rows, false),
                };
                match stats.table_points(nx * ny) {
                    Some(points) => (points, column_major),
                    None => return Ok(()),
                }
            }
        };
        let score = kind_points(kind) + axes + evidence;
        self.keep(Found {
            kind,
            start: base + p as u64,
            end: base + end as u64,
            columns: nx as u32,
            rows: ny as u32,
            table: true,
            column_major,
            confidence: score.clamp(0, 95) as u8,
            chained: false,
            flat: evidence == FLAT,
            weak: false,
        })
    }

    fn keep(&mut self, found: Found) -> Result<(), TooDense> {
        // A record in a chain gets ten points more, so one that is ten short
        // stays for now. A higher lowest confidence drops nothing here: a
        // neighbour that will not be proposed still makes the chain, so a
        // find scores the same whatever the user asks for.
        if found.confidence as u32 + CHAIN >= self.options.min_confidence.min(Options::default().min_confidence) {
            if self.candidates.len() >= MOST_CANDIDATES {
                return Err(TooDense);
            }
            self.candidates.push(found);
        }
        Ok(())
    }

    /// The finds, in address order, and whether more than `max_maps` were
    /// found (only the best are returned then).
    pub fn finish(self) -> (Vec<Found>, bool) {
        let mut all = self.candidates;
        // Chains: a record that starts exactly where another ends.
        all.sort_by_key(|f| (f.start, f.kind));
        let starts: Vec<u64> = all.iter().map(|f| f.start).collect();
        let mut chained = vec![false; all.len()];
        for i in 0..all.len() {
            let next = starts.partition_point(|s| *s < all[i].end);
            let mut j = next;
            while j < all.len() && starts[j] == all[i].end {
                if all[j].kind == all[i].kind {
                    (chained[i], chained[j]) = (true, true);
                }
                j += 1;
            }
        }
        for (found, chained) in all.iter_mut().zip(chained) {
            if chained {
                found.chained = true;
                found.confidence = (found.confidence as u32 + CHAIN).min(95) as u8;
            }
        }
        all.retain(|f| f.confidence as u32 >= self.options.min_confidence && (f.chained || !f.weak));

        // Of finds that share a byte the best stays: the surer, then the
        // larger, then the one at the lower address.
        all.sort_by_key(|f| (std::cmp::Reverse(f.confidence), std::cmp::Reverse(f.columns * f.rows), f.start, f.kind));
        let mut taken: BTreeMap<u64, u64> = BTreeMap::new();
        let mut kept = Vec::new();
        let mut more = false;
        for found in all {
            let before = taken.range(..found.end).next_back();
            if before.is_some_and(|(_, end)| *end > found.start) {
                continue;
            }
            if kept.len() >= self.options.max_maps {
                more = true;
                break;
            }
            taken.insert(found.start, found.end);
            kept.push(found);
        }
        kept.sort_by_key(|f| (f.start, f.kind));
        (kept, more)
    }
}

/// Search a whole image.
pub fn find(bytes: &[u8], options: &Options) -> Result<(Vec<Found>, bool), TooDense> {
    let mut search = Search::new(options, bytes.len() as u64);
    search.add(bytes, 0)?;
    Ok(search.finish())
}

/// Points for a record in a chain.
const CHAIN: u32 = 10;
/// Points for values that are all one number: nothing in them speaks for a map.
const FLAT: i32 = -20;

/// Points for counts in range: a 16-bit cell is a small count by chance far
/// less often than a byte is.
fn kind_points(kind: Kind) -> i32 {
    match kind {
        Kind::U8 => 15,
        Kind::U16HiLo | Kind::U16LoHi => 30,
    }
}

/// Points for an axis that rises over exactly `n` values.
fn axis_points(n: usize) -> i32 {
    (3 * (n as i32 - 2)).min(20)
}

/// The axis only counts: 0, 1, 2, … or 1, 2, 3, …
fn counts_up(bytes: &[u8], kind: Kind, at: usize, n: usize) -> bool {
    let first = kind.get(bytes, at);
    first <= 1 && kind.get(bytes, at + (n - 1) * kind.width()) == first + n as u32 - 1
}

/// Two neighbouring steps of one even ramp: a quarter apart at most, or two.
fn like(a: u32, b: u32) -> bool {
    a.abs_diff(b) <= 2 + a.max(b) / 4
}

/// `cells` cells from `p` (the counts and the axes of a record) never fall
/// and change in even steps: a counter or a smooth ramp, not a record.
fn one_run(bytes: &[u8], kind: Kind, p: usize, cells: usize) -> bool {
    let w = kind.width();
    let mut before = kind.get(bytes, p);
    let mut step = 0u32;
    for i in 1..cells {
        let cell = kind.get(bytes, p + i * w);
        if cell < before {
            return false;
        }
        let now = cell - before;
        if i > 1 && !like(now, step) {
            return false;
        }
        (before, step) = (cell, now);
    }
    true
}

/// The cells at `at` carry on the rising run that ends just before them, in
/// steps like its last one. An axis ends before `at` here, so its numbers
/// and what follows are one ramp: a counter or a smooth curve with no header,
/// read as a record. (A table: only when both of its axes are carried on.)
fn runs_on(bytes: &[u8], kind: Kind, at: usize) -> bool {
    let w = kind.width();
    if at < 2 * w || at + 2 * w > bytes.len() {
        return false;
    }
    let cells = [kind.get(bytes, at - 2 * w), kind.get(bytes, at - w), kind.get(bytes, at), kind.get(bytes, at + w)];
    cells.windows(2).all(|p| p[0] < p[1])
        && like(cells[1] - cells[0], cells[2] - cells[1])
        && like(cells[2] - cells[1], cells[3] - cells[2])
}

/// Every value is the one before plus the same step, wrapping round at the
/// width of a cell: a counter.
fn counter(z: &[u32], kind: Kind) -> bool {
    let mask = if kind == Kind::U8 { 0xFF } else { 0xFFFF };
    let step = z[1].wrapping_sub(z[0]) & mask;
    z.windows(2).all(|p| p[1].wrapping_sub(p[0]) & mask == step)
}

/// Every 16-bit cell but one at most is two bytes that are nearly the same
/// number: 8-bit data that changes slowly, read two bytes at a time.
fn twin_bytes(cells: &[u8], kind: Kind) -> bool {
    kind != Kind::U8 && cells.as_chunks::<2>().0.iter().filter(|pair| pair[0].abs_diff(pair[1]) > 4).count() <= 1
}

/// The values never fall, or never rise.
fn monotone(z: &[u32]) -> bool {
    z.windows(2).all(|p| p[0] <= p[1]) || z.windows(2).all(|p| p[0] >= p[1])
}

/// How often the values turn round, from rising to falling or back, not
/// counting a wiggle of `slack` or less.
fn turns(z: &[u32], slack: u32) -> usize {
    let (mut turns, mut rising) = (0, None);
    let (mut low, mut high, mut extreme) = (z[0], z[0], z[0]);
    for &v in &z[1..] {
        match rising {
            None => {
                (low, high) = (low.min(v), high.max(v));
                if v > low + slack {
                    (rising, extreme) = (Some(true), v);
                } else if v + slack < high {
                    (rising, extreme) = (Some(false), v);
                }
            }
            Some(true) if v > extreme => extreme = v,
            Some(false) if v < extreme => extreme = v,
            Some(true) if v + slack < extreme => (turns, rising, extreme) = (turns + 1, Some(false), v),
            Some(false) if v > extreme + slack => (turns, rising, extreme) = (turns + 1, Some(true), v),
            Some(_) => {}
        }
    }
    turns
}

/// How the values of a record change from cell to cell, with the cells laid
/// out in lines of `line` values.
#[derive(Clone, Copy, Debug)]
pub struct Stats {
    /// The mean step along a line plus the mean step from line to line,
    /// against the mean difference of any two values of the record: about 1
    /// for numbers with no pattern, well under 1 for a surface.
    pub rough: f64,
    /// How much the step along a line changes from one line to the next (a
    /// curve: from one cell to the next), against the steps themselves:
    /// about 0.7 (a curve: 0.85) for numbers with no pattern, near 0 for a
    /// smooth surface.
    pub twist: f64,
    /// The mean change of a step, along the lines, from line to line and
    /// both at once, not set against anything. Of two ways to lay the same
    /// cells out, the right one has the lower figure.
    pub bends: f64,
}

impl Stats {
    /// `None` when every value is the same.
    pub fn of(z: &[u32], line: usize, lines: usize, sorted: &mut Vec<u32>) -> Option<Stats> {
        let n = z.len();
        sorted.clear();
        sorted.extend_from_slice(z);
        sorted.sort_unstable();
        if sorted[0] == sorted[n - 1] {
            return None;
        }
        // The sum of the differences of all pairs, from the sorted values.
        let pairs: i64 = sorted.iter().enumerate().map(|(i, v)| (2 * i as i64 - n as i64 + 1) * *v as i64).sum();
        let spread = pairs as f64 * 2.0 / (n as f64 * (n as f64 - 1.0));
        let bend = |a: u32, b: u32, c: u32| (a as i64 - 2 * b as i64 + c as i64).unsigned_abs();

        let (mut along, mut across, mut twist, mut bends) = (0u64, 0u64, 0u64, 0u64);
        for l in 0..lines {
            let row = &z[l * line..(l + 1) * line];
            along += row.windows(2).map(|p| p[0].abs_diff(p[1]) as u64).sum::<u64>();
            bends += row.windows(3).map(|t| bend(t[0], t[1], t[2])).sum::<u64>();
            if l + 1 < lines {
                let next = &z[(l + 1) * line..(l + 2) * line];
                across += row.iter().zip(next).map(|(a, b)| a.abs_diff(*b) as u64).sum::<u64>();
                twist += (0..line - 1)
                    .map(|i| (next[i + 1] as i64 - next[i] as i64 - row[i + 1] as i64 + row[i] as i64).unsigned_abs())
                    .sum::<u64>();
            }
        }
        let along_mean = along as f64 / ((line - 1) * lines) as f64;
        if lines == 1 {
            let bend_mean = bends as f64 / (n - 2) as f64;
            return Some(Stats { rough: along_mean / spread, twist: bend_mean / (2.0 * along_mean), bends: bend_mean });
        }
        bends += (0..n.saturating_sub(2 * line)).map(|i| bend(z[i], z[i + line], z[i + 2 * line])).sum::<u64>();
        let terms = (line - 1) * (lines - 1) + line.saturating_sub(2) * lines + line * lines.saturating_sub(2);
        let first = along_mean + across as f64 / (line * (lines - 1)) as f64;
        let twist_mean = twist as f64 / ((line - 1) * (lines - 1)) as f64;
        Some(Stats { rough: first / (2.0 * spread), twist: twist_mean / first, bends: (bends + twist) as f64 / terms as f64 })
    }

    /// Points for the values of a table of `cells` cells, or `None` when
    /// they have no pattern.
    ///
    /// Numbers with no pattern give `rough + twist` of about 1.7. Sixteen of
    /// them come out under 1 once in ten thousand times; fewer do so more
    /// often, so a table that small gets fewer points.
    fn table_points(&self, cells: usize) -> Option<i32> {
        let noise = self.rough + self.twist;
        if noise >= 1.0 {
            return None;
        }
        Some(if cells < 16 { cells as i32 } else { 35 - (30.0 * (noise - 0.5)).clamp(0.0, 15.0) as i32 })
    }

    /// Points for the values of a curve, and whether they are weak evidence,
    /// or `None` when they have no pattern.
    ///
    /// A curve has few values, and a few numbers with no pattern often look
    /// like a curve. Strong evidence is a shape that such numbers take about
    /// once in a thousand times or less: for 6 points only values that never
    /// turn, from 7 points also values that turn once, and the smoother the
    /// fewer points there are. Weak evidence (up to once in twenty) counts
    /// only for a record in a chain.
    fn curve_points(&self, z: &[u32]) -> Option<(i32, bool)> {
        let n = z.len();
        let range = z.iter().max().unwrap_or(&0) - z.iter().min().unwrap_or(&0);
        let one_turn = turns(z, range * 12 / 100) <= 1;
        let smooth = self.twist < 0.6;
        let strong = match n {
            12.. => one_turn,
            11 => one_turn && smooth,
            9..=10 => one_turn && smooth && self.rough < 4.4 / (n as f64 - 1.0),
            8 => monotone(z) || (one_turn && self.twist < 0.4),
            7 => monotone(z) || (one_turn && self.twist < 0.4 && self.rough < 0.6),
            6 => monotone(z),
            _ => false,
        };
        let weak = match n {
            9.. => one_turn,
            6..=8 => one_turn && smooth,
            5 => monotone(z),
            _ => false,
        };
        if strong {
            Some((15, false))
        } else if weak {
            Some((5, true))
        } else {
            None
        }
    }
}
