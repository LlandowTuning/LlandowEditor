//! Made-up images for measuring the map finder.
//!
//! [`make`] builds an image from a seed alone: planted records whose place and
//! shape are known (the truths), between blocks that must never be proposed
//! (the decoys). No byte comes from a real ECU file.
//!
//! One [`Spec`] always gives the same bytes. The only randomness is the small
//! generator at the end of this file, and the arithmetic is add, multiply and
//! round, which give the same result on every machine.
//!
//! Standard library only, and no link to the rest of the plugin, so a test of
//! another crate can include this file with `#[path]`.

/// How the cells of one record are stored. Its counts, axes and values share it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Cells {
    U8,
    /// 16 bit, high byte first.
    U16HiLo,
    /// 16 bit, low byte first.
    U16LoHi,
}

impl Cells {
    pub const ALL: [Cells; 3] = [Cells::U8, Cells::U16HiLo, Cells::U16LoHi];

    /// Bytes per cell.
    pub fn width(self) -> usize {
        match self {
            Cells::U8 => 1,
            Cells::U16HiLo | Cells::U16LoHi => 2,
        }
    }

    /// The largest number a cell holds.
    pub fn max(self) -> u16 {
        match self {
            Cells::U8 => 0xFF,
            Cells::U16HiLo | Cells::U16LoHi => 0xFFFF,
        }
    }

    /// The cell that starts at byte `at`.
    pub fn read(self, bytes: &[u8], at: usize) -> u16 {
        match self {
            Cells::U8 => bytes[at] as u16,
            Cells::U16HiLo => u16::from_be_bytes([bytes[at], bytes[at + 1]]),
            Cells::U16LoHi => u16::from_le_bytes([bytes[at], bytes[at + 1]]),
        }
    }

    fn write(self, out: &mut Vec<u8>, value: u16) {
        match self {
            Cells::U8 => out.push(value as u8),
            Cells::U16HiLo => out.extend_from_slice(&value.to_be_bytes()),
            Cells::U16LoHi => out.extend_from_slice(&value.to_le_bytes()),
        }
    }
}

/// How a record lies in the file. Every part has the record's cell width.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Layout {
    /// `[nx][ny][X: nx][Y: ny][Z: nx*ny]`: a table with its sizes.
    Table,
    /// `[n][X: n][Z: n]`: a curve with its size.
    Curve,
    /// `[X][Y][Z]`: a table with no counts. Its sizes are the lengths of the
    /// two rising runs, so the cell before X is not lower than its first
    /// breakpoint, and the cell after each axis does not carry on its rise.
    TableWithoutSizes,
}

/// How far a value may lie from its formula, as a share of the range of the
/// record's values. Every cell moves by an even draw between minus and plus that.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Noise {
    None,
    OnePercent,
    FivePercent,
}

impl Noise {
    pub const ALL: [Noise; 3] = [Noise::None, Noise::OnePercent, Noise::FivePercent];

    pub fn share(self) -> f64 {
        match self {
            Noise::None => 0.0,
            Noise::OnePercent => 0.01,
            Noise::FivePercent => 0.05,
        }
    }
}

/// The formula behind a record's values.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Surface {
    Plane,
    Saddle,
    /// Rises to a ceiling; past a cut a limiter holds it lower.
    Plateau,
    /// Every row rises to a peak and falls again.
    RiseAndFall,
}

impl Surface {
    pub const ALL: [Surface; 4] = [Surface::Plane, Surface::Saddle, Surface::Plateau, Surface::RiseAndFall];
}

/// One planted record: where it is and what it holds.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Truth {
    pub layout: Layout,
    pub cells: Cells,
    /// The record's first byte: its first count, or the X axis when it has no counts.
    pub start: u64,
    /// One past the record's last byte.
    pub end: u64,
    /// Where the counts are: `nx` then `ny` for a table, `n` for a curve.
    pub counts: Option<u64>,
    pub x_axis: u64,
    /// A curve has no Y axis.
    pub y_axis: Option<u64>,
    /// Where the values start.
    pub values: u64,
    pub columns: u32,
    /// 1 for a curve.
    pub rows: u32,
    /// The values are stored a column at a time (down the rows first).
    pub column_major: bool,
    pub noise: Noise,
    pub surface: Surface,
    /// Another planted record starts where this one ends, or ends where it starts.
    pub chained: bool,
    /// The X breakpoints as stored.
    pub x: Vec<u16>,
    /// The Y breakpoints as stored; empty for a curve.
    pub y: Vec<u16>,
    /// The values row by row, whatever order the file holds them in.
    pub z: Vec<u16>,
}

/// The kinds of block that hold no map. None of them may be proposed.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Decoy {
    /// Erased flash: 0xFF.
    Erased,
    Zeros,
    /// Instructions of 2 and 4 bytes from a made-up set, a few of them far more common than the rest.
    Code,
    /// Made-up part numbers and words.
    Text,
    /// Rising 32-bit addresses with one fixed high half, in either byte order.
    Pointers,
    /// Numbers that count up: 8-bit identity tables and 16-bit counters.
    Counter,
    /// 256 values of one turn of a sine, with no header.
    Sine,
    /// Bytes with no pattern.
    Entropy,
    /// One small value repeated.
    Filler,
    /// A record whose count is one more than its axis holds.
    CountTooLarge,
    /// A record with one axis in which two neighbours are equal.
    EqualPair,
    /// A record with one axis that falls once.
    FallsOnce,
    /// A record that the end of the file cuts short. Always the last block.
    CutByEnd,
    /// Correct counts and axes, and values with no pattern.
    OverNoise,
}

impl Decoy {
    pub const ALL: [Decoy; 14] = [
        Decoy::Erased,
        Decoy::Zeros,
        Decoy::Code,
        Decoy::Text,
        Decoy::Pointers,
        Decoy::Counter,
        Decoy::Sine,
        Decoy::Entropy,
        Decoy::Filler,
        Decoy::CountTooLarge,
        Decoy::EqualPair,
        Decoy::FallsOnce,
        Decoy::CutByEnd,
        Decoy::OverNoise,
    ];
}

/// One decoy block of an image, `[start, end)`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Block {
    pub kind: Decoy,
    pub start: u64,
    pub end: u64,
    /// For a decoy made from a record: the layout and cell kind it was written in.
    pub shape: Option<(Layout, Cells)>,
}

/// What to build.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Spec {
    pub seed: u64,
    /// Length of the image in bytes, [`MIN_LEN`] or more.
    pub len: usize,
    /// Plant maps between the decoys. Without it the image is decoys only.
    pub maps: bool,
    /// The cell kinds the planted maps are drawn from.
    pub cells: Vec<Cells>,
    /// Let a 16-bit record start at an odd address as well. Without it every
    /// 16-bit record starts at an even one, as the finder expects unless told
    /// otherwise. 8-bit records start at odd and even addresses either way.
    pub odd_starts: bool,
    /// Plant tables without sizes too ([`Layout::TableWithoutSizes`]).
    pub without_sizes: bool,
}

impl Spec {
    /// Maps of every cell kind between decoys of every kind.
    pub fn mixed(seed: u64, len: usize) -> Spec {
        Spec { seed, len, maps: true, cells: Cells::ALL.to_vec(), odd_starts: false, without_sizes: false }
    }

    /// Decoys of every kind and no map.
    pub fn decoys_only(seed: u64, len: usize) -> Spec {
        Spec { maps: false, ..Spec::mixed(seed, len) }
    }
}

/// A made-up image and what is in it. The truths and the decoys are in address
/// order, and together they cover every byte once.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Made {
    pub bytes: Vec<u8>,
    pub truths: Vec<Truth>,
    pub decoys: Vec<Block>,
}

impl Made {
    /// The kind of decoy `address` lies in, or `None` inside a planted record.
    pub fn decoy_at(&self, address: u64) -> Option<Decoy> {
        let after = self.decoys.partition_point(|b| b.start <= address);
        self.decoys[..after].last().filter(|b| address < b.end).map(|b| b.kind)
    }
}

/// The shortest image [`make`] builds: room for one decoy of every kind.
pub const MIN_LEN: usize = 64 * 1024;

/// The longest record: counts, two axes and 24 by 20 values of 16 bit.
const LONGEST_RECORD: usize = (2 + 24 + 20 + 24 * 20) * 2;
/// The longest table of pointers, in bytes: a longer one would overflow its low half.
const MOST_POINTERS: usize = 1024;
/// Of a hundred blocks that follow a decoy, how many hold maps when the image has maps.
const MAP_BLOCKS: u32 = 60;

/// Build the image `spec` describes.
///
/// It starts with one decoy of every kind, in an order the seed decides and
/// with other blocks between them, so every kind is in every image. Then
/// blocks are drawn until the image is full: a map alone, a chain of maps, or
/// a decoy, and always a decoy after maps. The last block is a record cut by
/// the end of the file.
pub fn make(spec: &Spec) -> Made {
    assert!(spec.len >= MIN_LEN, "an image needs {MIN_LEN} bytes or more to hold every kind of decoy");
    assert!(!spec.maps || !spec.cells.is_empty(), "an image with maps needs a cell kind to plant");
    let mut rng = Rng(spec.seed);
    let code = CodeSet::new(&mut rng);
    let (tail, shape) = cut_record(&mut rng, spec);
    let body = spec.len - tail.len();
    let mut image = Image {
        bytes: Vec::with_capacity(spec.len),
        truths: Vec::new(),
        decoys: Vec::new(),
        odd_starts: spec.odd_starts,
        after_maps: false,
    };

    let mut due: Vec<Decoy> = Decoy::ALL.into_iter().filter(|k| *k != Decoy::CutByEnd).collect();
    for i in (1..due.len()).rev() {
        due.swap(i, rng.below(i + 1));
    }
    // What one decoy of the first round takes at most, with the byte that may come before it.
    let each = LONGEST_RECORD + 1;
    let mut turn = false;
    while image.bytes.len() < body {
        let room = body - image.bytes.len();
        // Room for the decoys still due is never given to another block.
        let free = room - due.len() * each;
        turn = !turn;
        match due.pop() {
            Some(kind) if turn || free == 0 => {
                let (bytes, shape) = decoy(&mut rng, kind, LONGEST_RECORD, &code);
                image.decoy(kind, &bytes, shape);
            }
            Some(kind) => {
                due.push(kind);
                image.draw(&mut rng, spec, &code, free, false);
            }
            None => image.draw(&mut rng, spec, &code, room, true),
        }
    }
    image.decoy(Decoy::CutByEnd, &tail, Some(shape));
    debug_assert_eq!(image.bytes.len(), spec.len);
    Made { bytes: image.bytes, truths: image.truths, decoys: image.decoys }
}

/// An image with no map in it, built to cost a finder as much work as bytes
/// can: table heads back to back, each stating 32 by 32 values with two axes
/// that rise in uneven steps. The values of each head are the heads that
/// follow, so every 66 cells make a finder weigh 1,024. `wide` writes the
/// cells as 16 bit, high byte first; otherwise they are 8 bit.
///
/// Not every start of an image can pass the cheap tests (a count's axis would
/// have to consist of counts that rise), so this is the dense case there is.
pub fn hostile(len: usize, wide: bool) -> Vec<u8> {
    let mut unit = vec![32u8, 32];
    for axis in 0..2u8 {
        let mut value = 40 + 3 * axis;
        for i in 0..32 {
            unit.push(value);
            value += if i % 2 == 0 { 1 } else { 5 };
        }
    }
    if wide {
        unit = unit.iter().flat_map(|&cell| [0, cell]).collect();
    }
    unit.iter().copied().cycle().take(len).collect()
}

/// The image while it grows.
struct Image {
    bytes: Vec<u8>,
    truths: Vec<Truth>,
    decoys: Vec<Block>,
    odd_starts: bool,
    /// The last block holds maps. The next one is a decoy, so that a map
    /// outside a chain touches no other map.
    after_maps: bool,
}

impl Image {
    /// How many bytes come before a record of `cells` here: one where a 16-bit
    /// record has to start at an even address and the next address is odd.
    fn gap(&self, cells: Cells) -> usize {
        usize::from(cells.width() == 2 && !self.odd_starts && !self.bytes.len().is_multiple_of(2))
    }

    /// Fill the gap before a record with erased flash.
    fn pad(&mut self, cells: Cells) {
        if self.gap(cells) == 1 {
            self.decoy(Decoy::Erased, &[0xFF], None);
        }
    }

    /// One cell of erased flash before a table without sizes, when the cell
    /// before it is lower than its first breakpoint: the rising run of its X
    /// axis would start a cell early, and nothing could tell its length.
    fn guard(&mut self, rec: &Record) {
        let width = rec.cells.width();
        let at = self.bytes.len();
        if rec.layout == Layout::TableWithoutSizes && at >= width && rec.cells.read(&self.bytes, at - width) < rec.x[0] {
            self.decoy(Decoy::Erased, &vec![0xFF; width], None);
        }
    }

    fn decoy(&mut self, kind: Decoy, bytes: &[u8], shape: Option<(Layout, Cells)>) {
        if let Some((_, cells)) = shape {
            self.pad(cells);
        }
        let start = self.bytes.len() as u64;
        self.bytes.extend_from_slice(bytes);
        self.decoys.push(Block { kind, start, end: self.bytes.len() as u64, shape });
        self.after_maps = false;
    }

    /// Draw one block and add it when it fits in `room` bytes. When it does
    /// not and `close` is set, erased flash takes all of the room instead.
    fn draw(&mut self, rng: &mut Rng, spec: &Spec, code: &CodeSet, room: usize, close: bool) {
        if room == 0 {
            return;
        }
        if spec.maps && !self.after_maps && rng.chance(MAP_BLOCKS) {
            let cells = spec.cells[rng.below(spec.cells.len())];
            // A chain is two to six records of one cell kind, each starting where the one before ends.
            let chain = rng.chance(25);
            let count = if chain { 2 + rng.below(5) } else { 1 };
            let records: Vec<Record> = (0..count)
                .map(|_| {
                    let layout = if spec.without_sizes && !chain && rng.chance(25) {
                        Layout::TableWithoutSizes
                    } else if rng.chance(60) {
                        Layout::Table
                    } else {
                        Layout::Curve
                    };
                    record(rng, layout, cells)
                })
                .collect();
            // The gap, and the cell a table without sizes may need before it.
            let before = self.gap(cells) + cells.width();
            if records.iter().map(Record::len).sum::<usize>() + before <= room {
                self.pad(cells);
                self.guard(&records[0]);
                for r in &records {
                    self.truths.push(r.truth(self.bytes.len() as u64, chain));
                    self.bytes.extend_from_slice(&r.bytes());
                }
                self.after_maps = true;
                return;
            }
        } else {
            let mut pick = rng.below(KINDS.iter().map(|(_, often)| often).sum());
            let mut kind = KINDS[0].0;
            for (next, often) in KINDS {
                kind = next;
                if pick < often {
                    break;
                }
                pick -= often;
            }
            let (bytes, shape) = decoy(rng, kind, room, code);
            if bytes.len() + shape.map_or(0, |(_, cells)| self.gap(cells)) <= room {
                self.decoy(kind, &bytes, shape);
                return;
            }
        }
        if close {
            self.decoy(Decoy::Erased, &vec![0xFF; room], None);
        }
    }
}

/// How often each kind of decoy is drawn, of 25: code is most of an image, and
/// the near misses are rare.
const KINDS: [(Decoy, usize); 13] = [
    (Decoy::Code, 6),
    (Decoy::Erased, 3),
    (Decoy::Entropy, 2),
    (Decoy::Pointers, 2),
    (Decoy::Text, 2),
    (Decoy::Zeros, 2),
    (Decoy::Counter, 1),
    (Decoy::Sine, 1),
    (Decoy::Filler, 1),
    (Decoy::CountTooLarge, 1),
    (Decoy::EqualPair, 1),
    (Decoy::FallsOnce, 1),
    (Decoy::OverNoise, 2),
];

/// A record before it has a place.
struct Record {
    layout: Layout,
    cells: Cells,
    column_major: bool,
    noise: Noise,
    surface: Surface,
    x: Vec<u16>,
    /// Empty for a curve.
    y: Vec<u16>,
    /// Row by row.
    z: Vec<u16>,
}

impl Record {
    fn columns(&self) -> usize {
        self.x.len()
    }

    fn rows(&self) -> usize {
        self.y.len().max(1)
    }

    /// How many counts the layout starts with.
    fn counts(&self) -> usize {
        match self.layout {
            Layout::Table => 2,
            Layout::Curve => 1,
            Layout::TableWithoutSizes => 0,
        }
    }

    fn len(&self) -> usize {
        (self.counts() + self.x.len() + self.y.len() + self.z.len()) * self.cells.width()
    }

    /// The values in the order the file holds them.
    fn stored(&self) -> Vec<u16> {
        let (columns, rows) = (self.columns(), self.rows());
        if self.column_major {
            (0..columns).flat_map(|c| (0..rows).map(move |r| self.z[r * columns + c])).collect()
        } else {
            self.z.clone()
        }
    }

    fn bytes(&self) -> Vec<u8> {
        self.bytes_counting(self.columns() as u16, self.rows() as u16)
    }

    /// The record as bytes, with these numbers where its counts go.
    fn bytes_counting(&self, columns: u16, rows: u16) -> Vec<u8> {
        let mut out = Vec::with_capacity(self.len());
        let counts = [columns, rows];
        for v in counts[..self.counts()].iter().chain(&self.x).chain(&self.y).chain(&self.stored()) {
            self.cells.write(&mut out, *v);
        }
        out
    }

    fn truth(&self, start: u64, chained: bool) -> Truth {
        let width = self.cells.width() as u64;
        let x_axis = start + self.counts() as u64 * width;
        let after_x = x_axis + self.x.len() as u64 * width;
        let values = after_x + self.y.len() as u64 * width;
        Truth {
            layout: self.layout,
            cells: self.cells,
            start,
            end: start + self.len() as u64,
            counts: (self.counts() > 0).then_some(start),
            x_axis,
            y_axis: (!self.y.is_empty()).then_some(after_x),
            values,
            columns: self.columns() as u32,
            rows: self.rows() as u32,
            column_major: self.column_major,
            noise: self.noise,
            surface: self.surface,
            chained,
            x: self.x.clone(),
            y: self.y.clone(),
            z: self.z.clone(),
        }
    }
}

/// A well-formed record: tables of 4 by 4 to 24 by 20, and curves of 4 to 32,
/// short ones more often than long ones.
fn record(rng: &mut Rng, layout: Layout, cells: Cells) -> Record {
    let (columns, rows) = match layout {
        Layout::Curve => (4 + rng.low(29), 1),
        Layout::Table | Layout::TableWithoutSizes => (4 + rng.below(21), 4 + rng.below(17)),
    };
    let noise = Noise::ALL[rng.below(Noise::ALL.len())];
    let surface = Surface::ALL[rng.below(Surface::ALL.len())];
    let z = values(rng, surface, columns, rows, cells, noise);
    let x = axis(rng, columns, cells.max());
    let y = if layout == Layout::Curve { Vec::new() } else { axis(rng, rows, cells.max()) };
    let column_major = layout != Layout::Curve && rng.chance(30);
    let mut rec = Record { layout, cells, column_major, noise, surface, x, y, z };
    if layout == Layout::TableWithoutSizes {
        // Without counts only the end of a rising run says where an axis ends.
        let first = rec.stored()[0];
        lift(rng, &mut rec.y, first, cells.max());
        let first = rec.y[0];
        lift(rng, &mut rec.x, first, cells.max());
    }
    rec
}

/// A strictly rising axis of `n` breakpoints (4 or more) with uneven steps.
fn axis(rng: &mut Rng, n: usize, max: u16) -> Vec<u16> {
    let steps = n - 1;
    // A span of two per step leaves room for steps that differ.
    let least = 2 * steps;
    let most = (max as usize >> rng.below(6)).max(least);
    let span = least + rng.below(most - least + 1);
    let first = rng.below(max as usize - span + 1);
    // Every step is 1 and a share of what is left over, by a weight of its own.
    let weights: Vec<usize> = (0..steps).map(|_| 1 + rng.below(8)).collect();
    let total: usize = weights.iter().sum();
    let spare = span - steps;
    let mut sizes: Vec<usize> = weights.iter().map(|w| 1 + spare * w / total).collect();
    for _ in sizes.iter().sum::<usize>()..span {
        sizes[rng.below(steps)] += 1;
    }
    if sizes.iter().all(|s| *s == sizes[0]) {
        // Equal steps are at least 2 each, so one can give to another.
        sizes[0] -= 1;
        sizes[steps - 1] += 1;
    }
    let mut at = first;
    let mut out = vec![at as u16];
    for s in sizes {
        at += s;
        out.push(at as u16);
    }
    out
}

/// Move a rising axis up, when it has to be, so that it ends at `floor` or
/// above: a value of `floor` right after it then does not carry on its rise.
fn lift(rng: &mut Rng, axis: &mut [u16], floor: u16, max: u16) {
    let last = axis[axis.len() - 1];
    if last < floor {
        let by = floor - last + rng.below((max - floor) as usize + 1) as u16;
        for v in axis {
            *v += by;
        }
    }
}

/// The values of a record, row by row: the formula on a unit square, stretched
/// to a range that fits the cells, with noise, rounded.
fn values(rng: &mut Rng, surface: Surface, columns: usize, rows: usize, cells: Cells, noise: Noise) -> Vec<u16> {
    let (a, b, c, d) = (rng.unit(), rng.unit(), rng.unit(), rng.unit());
    // Never flat along a row, so a curve of a plane is never one value.
    let tilt = if b < 0.5 { -0.3 - 0.7 * a } else { 0.3 + 0.7 * a };
    let mut grid = Vec::with_capacity(columns * rows);
    for row in 0..rows {
        let v = if rows > 1 { row as f64 / (rows - 1) as f64 } else { 0.0 };
        for column in 0..columns {
            let u = column as f64 / (columns - 1) as f64;
            grid.push(match surface {
                Surface::Plane => tilt * u + (2.0 * c - 1.0) * v,
                Surface::Saddle => {
                    let (du, dv) = (u - (0.3 + 0.4 * a), v - (0.3 + 0.4 * b));
                    du * du - dv * dv
                }
                Surface::Plateau => {
                    let ceiling = 0.5 + 0.4 * b;
                    if u >= 0.75 + 0.2 * a { 0.4 * ceiling } else { ((1.0 + 1.5 * c) * u + d * v).min(ceiling) }
                }
                Surface::RiseAndFall => {
                    let t = (u - (0.3 + 0.4 * a + 0.2 * (b - 0.5) * v)) / (0.6 + 0.4 * c);
                    (0.6 + 0.4 * d * v) * (1.0 - t * t)
                }
            });
        }
    }
    let low = grid.iter().copied().fold(f64::INFINITY, f64::min);
    let high = grid.iter().copied().fold(f64::NEG_INFINITY, f64::max);
    let range = (high - low).max(1e-9);
    let max = cells.max() as usize;
    let span = match cells {
        Cells::U8 => 40 + rng.below(216),
        Cells::U16HiLo | Cells::U16LoHi => {
            let size = 256 << rng.below(8);
            size + rng.below(size)
        }
    };
    let base = rng.below(max - span + 1) as f64;
    let span = span as f64;
    grid.iter()
        .map(|f| {
            let off = if noise == Noise::None { 0.0 } else { noise.share() * span * (2.0 * rng.unit() - 1.0) };
            (base + (f - low) / range * span + off).round().clamp(0.0, max as f64) as u16
        })
        .collect()
}

/// A decoy of `kind`, `most` bytes at the longest, and for one made from a
/// record what it was written as. Those have their own length and may come
/// out longer than `most`: the caller then leaves them out.
fn decoy(rng: &mut Rng, kind: Decoy, most: usize, code: &CodeSet) -> (Vec<u8>, Option<(Layout, Cells)>) {
    // Most blocks are short; a few are up to 32 KiB.
    let drawn = if rng.chance(6) { 4096 + rng.below(28_673) } else { 16 + rng.low(4081) };
    let len = drawn.min(most);
    let mut out = Vec::with_capacity(len);
    match kind {
        Decoy::Erased => out.resize(len, 0xFF),
        Decoy::Zeros => out.resize(len, 0),
        Decoy::Entropy => {
            while out.len() < len {
                out.extend_from_slice(&rng.next().to_le_bytes());
            }
        }
        Decoy::Code => {
            while out.len() < len {
                // The lowest of three draws: the first entries of the set come up far more often.
                let i = rng.below(32).min(rng.below(32)).min(rng.below(32));
                out.push(code.first[i]);
                out.push((rng.below(8) << 4 | rng.below(8)) as u8);
                if code.long[i] {
                    let operand = if rng.chance(60) { rng.below(64) } else { rng.below(0x1_0000) };
                    code.operands.write(&mut out, operand as u16);
                }
            }
        }
        Decoy::Text => text(rng, len, &mut out),
        Decoy::Pointers => {
            // Some high halves are small numbers, which read as a plausible count.
            let high = if rng.chance(30) { 4 + rng.below(29) } else { rng.below(0x1_0000) };
            let big = rng.chance(50);
            let mut low = rng.below(0x4000) as u32;
            while out.len() < len.min(MOST_POINTERS) {
                let address = (high as u32) << 16 | low;
                out.extend_from_slice(&if big { address.to_be_bytes() } else { address.to_le_bytes() });
                low += 4 * (1 + rng.below(16)) as u32;
            }
            out.truncate(len);
            return (out, None);
        }
        Decoy::Counter => {
            let cells = Cells::ALL[rng.below(3)];
            let step = [1, 1, 1, 2, 4][rng.below(5)];
            // From 0 in steps of 1 it is an identity table.
            let mut at = if rng.chance(50) { 0 } else { rng.below(300) as u16 };
            while out.len() < len {
                cells.write(&mut out, at & cells.max());
                at = at.wrapping_add(step);
            }
        }
        Decoy::Filler => {
            let cells = Cells::ALL[rng.below(3)];
            let value = 1 + rng.below(32) as u16;
            while out.len() < len {
                cells.write(&mut out, value);
            }
        }
        Decoy::Sine => {
            let cells = Cells::ALL[rng.below(3)];
            let max = cells.max() as usize;
            let swing = max / 8 + rng.below(max / 2 - max / 8 + 1);
            let middle = swing + rng.below(max - 2 * swing + 1);
            let phase = rng.unit();
            for i in 0..256 {
                let v = middle as f64 + swing as f64 * sine(phase + i as f64 / 256.0);
                cells.write(&mut out, v.round().clamp(0.0, max as f64) as u16);
            }
            return (out, None);
        }
        Decoy::CountTooLarge | Decoy::EqualPair | Decoy::FallsOnce | Decoy::OverNoise => {
            let (rec, columns, rows) = near_miss(rng, kind);
            return (rec.bytes_counting(columns, rows), Some((rec.layout, rec.cells)));
        }
        Decoy::CutByEnd => unreachable!("the cut record is built once, for the end of the image"),
    }
    out.truncate(len);
    (out, None)
}

/// A record with one thing wrong, and the counts to write into it.
fn near_miss(rng: &mut Rng, kind: Decoy) -> (Record, u16, u16) {
    let cells = Cells::ALL[rng.below(3)];
    let layout = if rng.chance(70) { Layout::Table } else { Layout::Curve };
    let mut rec = record(rng, layout, cells);
    let (mut columns, mut rows) = (rec.columns() as u16, rec.rows() as u16);
    let second = layout == Layout::Table && rng.chance(50);
    match kind {
        Decoy::CountTooLarge => {
            // The longer axis would take in the value after the true one. That
            // value must not carry on the rise, or the larger count would be right.
            if second {
                let next = rec.stored()[0];
                lift(rng, &mut rec.y, next, cells.max());
                rows += 1;
            } else {
                let next = if layout == Layout::Table { rec.y[0] } else { rec.stored()[0] };
                lift(rng, &mut rec.x, next, cells.max());
                columns += 1;
            }
        }
        Decoy::EqualPair | Decoy::FallsOnce => {
            let axis = if second { &mut rec.y } else { &mut rec.x };
            let i = rng.below(axis.len() - 1);
            if kind == Decoy::EqualPair {
                axis[i + 1] = axis[i];
            } else {
                axis.swap(i, i + 1);
            }
        }
        _ => {
            for v in &mut rec.z {
                *v = rng.below(cells.max() as usize + 1) as u16;
            }
        }
    }
    (rec, columns, rows)
}

/// The start of a well-formed record whose rest lies past the end of the
/// file, and what it was written as: at least one cell after its counts is
/// there, and at least one byte is missing.
fn cut_record(rng: &mut Rng, spec: &Spec) -> (Vec<u8>, (Layout, Cells)) {
    let cells = Cells::ALL[rng.below(3)];
    let layout = if rng.chance(70) { Layout::Table } else { Layout::Curve };
    let rec = record(rng, layout, cells);
    let mut bytes = rec.bytes();
    let counts = rec.counts() * cells.width();
    let least = counts + cells.width();
    let mut keep = least + rng.below(bytes.len() - least);
    if cells.width() == 2 && !spec.odd_starts && !(spec.len - keep).is_multiple_of(2) {
        // A 16-bit record starts at an even address: one byte fewer, or one more at the low end.
        keep = if keep > least { keep - 1 } else { keep + 1 };
    }
    bytes.truncate(keep);
    (bytes, (layout, cells))
}

/// Made-up part numbers, words and version marks, ended by a zero, a space or
/// a line end, or padded with zeros to a field of 16 bytes.
fn text(rng: &mut Rng, len: usize, out: &mut Vec<u8>) {
    const CONSONANTS: &[u8] = b"BDFGKLMNPRSTVZ";
    const VOWELS: &[u8] = b"AEIOU";
    while out.len() < len {
        match rng.below(4) {
            0 => {
                for group in [2, 3, 4] {
                    for _ in 0..group {
                        out.push(if group == 2 { b'A' + rng.below(26) as u8 } else { b'0' + rng.below(10) as u8 });
                    }
                    out.push(b'-');
                }
                out.push(b'A' + rng.below(26) as u8);
            }
            1 => {
                out.extend_from_slice(format!("V{}.{:02}", rng.below(10), rng.below(100)).as_bytes());
            }
            _ => {
                for _ in 0..2 + rng.below(3) {
                    out.push(CONSONANTS[rng.below(CONSONANTS.len())]);
                    out.push(VOWELS[rng.below(VOWELS.len())]);
                }
            }
        }
        match rng.below(4) {
            0 => out.push(b' '),
            1 => out.extend_from_slice(b"\r\n"),
            2 => out.push(0),
            _ => out.resize(out.len().next_multiple_of(16), 0),
        }
    }
}

/// A made-up instruction set: the first byte of each of 32 instructions,
/// whether it is 4 bytes long instead of 2, and the byte order of its operand.
struct CodeSet {
    first: [u8; 32],
    long: [bool; 32],
    operands: Cells,
}

impl CodeSet {
    fn new(rng: &mut Rng) -> CodeSet {
        let mut set = CodeSet { first: [0; 32], long: [false; 32], operands: if rng.chance(50) { Cells::U16HiLo } else { Cells::U16LoHi } };
        for i in 0..32 {
            set.first[i] = rng.below(256) as u8;
            set.long[i] = rng.chance(35);
        }
        set
    }
}

/// The sine of `turns` whole turns, from a short series: only add and
/// multiply, so every machine gives the same bits. Within 0.00001 of the true value.
fn sine(turns: f64) -> f64 {
    let t = turns - turns.floor();
    // Fold onto the first quarter turn, where the series is accurate.
    let (t, sign) = if t >= 0.5 { (t - 0.5, -1.0) } else { (t, 1.0) };
    let t = if t > 0.25 { 0.5 - t } else { t };
    let x = t * std::f64::consts::TAU;
    let xx = x * x;
    sign * x * (1.0 - xx / 6.0 * (1.0 - xx / 20.0 * (1.0 - xx / 42.0 * (1.0 - xx / 72.0))))
}

/// SplitMix64: small, well spread, and the same on every machine.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    /// A whole number from 0 to `n - 1`; `n` is at most 2^32.
    fn below(&mut self, n: usize) -> usize {
        (((self.next() >> 32) * n as u64) >> 32) as usize
    }

    /// As [`Rng::below`], with low numbers more often: the lower of two draws.
    fn low(&mut self, n: usize) -> usize {
        self.below(n).min(self.below(n))
    }

    fn chance(&mut self, percent: u32) -> bool {
        self.below(100) < percent as usize
    }

    /// From 0 up to, not including, 1.
    fn unit(&mut self) -> f64 {
        (self.next() >> 11) as f64 / (1u64 << 53) as f64
    }
}
