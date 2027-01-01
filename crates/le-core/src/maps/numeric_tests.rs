//! Generated checks of the block operations (fill, repair, interpolate, smooth,
//! copy and paste). The generator is a fixed-seed xorshift, so a failure
//! repeats. `outputs_are_unchanged` pins every number the operations produce.
use super::*;
use crate::edit::Proposal;

const CASES: usize = 400;

struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }

    fn below(&mut self, n: usize) -> usize {
        (self.next() >> 11) as usize % n
    }

    fn int(&mut self, lo: i64, hi: i64) -> i64 {
        lo + self.below((hi - lo + 1) as usize) as i64
    }
}

struct Hash(u64);

impl Hash {
    fn bytes(&mut self, data: &[u8]) {
        for &b in data {
            self.0 = (self.0 ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3);
        }
    }

    fn num(&mut self, n: usize) {
        self.bytes(&(n as u64).to_le_bytes());
    }

    fn float(&mut self, n: f64) {
        self.bytes(&n.to_bits().to_le_bytes());
    }

    fn text(&mut self, s: &str) {
        self.bytes(s.as_bytes());
        self.bytes(&[0xff]);
    }

    fn changes(&mut self, result: &Result<Vec<(usize, f64)>, String>) {
        match result {
            Ok(list) => list.iter().for_each(|&(at, v)| {
                self.num(at);
                self.float(v);
            }),
            Err(e) => self.text(e),
        }
    }

    fn proposal(&mut self, p: &Proposal) {
        self.num(p.cells);
        self.num(p.clamped);
        for patch in &p.patches {
            self.num(patch.offset);
            self.bytes(&patch.before);
            self.bytes(&patch.after);
        }
    }
}

/// The pasted cells as (row, column, current value, stored value).
fn pasted(p: &paste::Preview) -> Vec<(usize, usize, f64, f64)> {
    p.values.iter().map(|v| (v.row, v.col, v.old, v.stored)).collect()
}

/// The changed breakpoints as (axis, index, current value, new value).
fn headings(p: &paste::Preview) -> Vec<(AxisDir, usize, f64, f64)> {
    p.headings.iter().map(|h| (h.dir, h.index, h.old, h.new)).collect()
}

fn rising(rng: &mut Rng, n: usize) -> Vec<f64> {
    let mut v = rng.int(0, 20);
    let mut out: Vec<f64> = (0..n)
        .map(|_| {
            v += rng.int(1, 9);
            v as f64
        })
        .collect();
    if rng.below(2) == 0 {
        out.reverse();
    }
    out
}

struct Case {
    map: MapDef,
    image: Image,
    first: (usize, usize),
    second: (usize, usize),
}

impl Case {
    fn new(rng: &mut Rng, lo: usize) -> Case {
        let (rows, cols) = (lo + rng.below(7 - lo), lo + rng.below(7 - lo));
        let address = rng.below(4) as u64;
        let mut map = MapDef::new("Gen", "e", address, cols as u32, rows as u32, DataMode::U8);
        map.factor = [1., 1., 0.5, 2., 0.25][rng.below(5)];
        map.offset = [0., 0., 3., -4.][rng.below(4)];
        map.x_axis.source = AxisSource::Fixed { values: rising(rng, cols) };
        map.y_axis.source = AxisSource::Fixed { values: rising(rng, rows) };
        let data = (0..address as usize + rows * cols).map(|_| rng.below(256) as u8).collect();
        let first = (rng.below(rows), rng.below(cols));
        let second = (rng.below(rows), rng.below(cols));
        Case { map, image: Image::new(data), first, second }
    }

    fn corners(&self) -> Corners {
        corners(self.first, self.second)
    }

    /// Top row, left column, bottom row, right column.
    fn bounds(&self) -> (usize, usize, usize, usize) {
        let (a, b) = (self.first, self.second);
        (a.0.min(b.0), a.1.min(b.1), a.0.max(b.0), a.1.max(b.1))
    }

    fn inside(&self, at: usize) -> bool {
        let (r0, c0, r1, c1) = self.bounds();
        (r0..=r1).any(|r| (c0..=c1).any(|c| self.map.cell_offset(r, c) == at))
    }

    fn value(&self, r: usize, c: usize) -> f64 {
        self.map.value_at(&self.image, r, c).unwrap()
    }

    /// The same numbers with rows and columns swapped, and the corners likewise.
    fn transposed(&self) -> Case {
        let (rows, cols) = (self.map.rows as usize, self.map.columns as usize);
        let mut map = MapDef::new("Gen", "e", self.map.address, rows as u32, cols as u32, DataMode::U8);
        map.factor = self.map.factor;
        map.offset = self.map.offset;
        map.x_axis.source = self.map.y_axis.source.clone();
        map.y_axis.source = self.map.x_axis.source.clone();
        let mut data = self.image.data().to_vec();
        for r in 0..rows {
            for c in 0..cols {
                data[map.cell_offset(c, r)] = self.image.data()[self.map.cell_offset(r, c)];
            }
        }
        Case { map, image: Image::new(data), first: (self.first.1, self.first.0), second: (self.second.1, self.second.0) }
    }
}

fn cell_of(case: &Case, at: usize) -> (usize, usize) {
    let (rows, cols) = (case.map.rows as usize, case.map.columns as usize);
    (0..rows).flat_map(|r| (0..cols).map(move |c| (r, c))).find(|&(r, c)| case.map.cell_offset(r, c) == at).unwrap()
}

fn by_cell(case: &Case, changes: &[(usize, f64)], swap: bool) -> Vec<(usize, usize, f64)> {
    let mut out = Vec::new();
    for &(at, v) in changes {
        let (r, c) = cell_of(case, at);
        out.push(if swap { (c, r, v) } else { (r, c, v) });
    }
    out.sort_by_key(|&(r, c, _)| (r, c));
    out
}

fn assert_same(a: &[(usize, usize, f64)], b: &[(usize, usize, f64)]) {
    assert_eq!(a.len(), b.len());
    for (x, y) in a.iter().zip(b) {
        assert_eq!((x.0, x.1), (y.0, y.1));
        assert!((x.2 - y.2).abs() <= 1e-9 * x.2.abs().max(1.), "{x:?} against {y:?}");
    }
}

fn in_range(case: &Case, stored: f64) -> bool {
    let raw = (stored - case.map.offset) / case.map.factor;
    raw.fract() == 0. && (0. ..=255.).contains(&raw)
}

fn weighted(case: &Case, adjustments: [f64; 4], percent: bool, original: bool) -> Result<selection_fill::Preview, String> {
    let fill = selection_fill::Fill::Weighted { adjustments, percent, from_original: original };
    selection_fill::preview(&case.map, &case.image, case.corners(), fill)
}

fn text_block(rng: &mut Rng, rows: usize, cols: usize, mask: bool) -> (String, Vec<Vec<Option<i64>>>) {
    let table: Vec<Vec<Option<i64>>> =
        (0..rows).map(|_| (0..cols).map(|_| if mask && rng.below(4) == 0 { None } else { Some(rng.int(0, 255)) }).collect()).collect();
    let lines: Vec<String> =
        table.iter().map(|row| row.iter().map(|v| v.map_or("x".to_owned(), |n| n.to_string())).collect::<Vec<_>>().join("\t")).collect();
    (lines.join("\n"), table)
}

#[test]
fn outputs_are_unchanged() {
    let mut rng = Rng(0x9E37_79B9_7F4A_7C15);
    let mut hash = Hash(0xcbf2_9ce4_8422_2325);
    for _ in 0..CASES {
        let case = Case::new(&mut rng, 1);
        let (map, image, selection) = (&case.map, &case.image, case.corners());
        hash.changes(&interpolate(map, image, selection, Along::Rows));
        hash.changes(&interpolate(map, image, selection, Along::Columns));
        hash.changes(&interpolate_both(map, image, selection));
        hash.changes(&Ok(smooth(map, image, selection)));
        hash.text(&to_text(map, image, selection, false));
        hash.text(&to_text(map, image, selection, true));
        for method in [selection_fill::Repair::Linear, selection_fill::Repair::Cubic, selection_fill::Repair::Extrapolate] {
            for along in [Along::Rows, Along::Columns] {
                hash.num(usize::from(selection_fill::can_repair(map, selection, along, method)));
                hash.changes(&selection_fill::repair(map, image, selection, along, method));
            }
        }
        let table: Vec<Vec<f64>> = (0..1 + rng.below(3)).map(|_| (0..1 + rng.below(3)).map(|_| rng.int(0, 255) as f64).collect()).collect();
        hash.changes(&paste_cells(map, selection, &table));
        let adjustments = [0, 1, 2, 3].map(|_| rng.int(-30, 30) as f64);
        let fills = [
            selection_fill::Fill::Weighted { adjustments, percent: false, from_original: false },
            selection_fill::Fill::Weighted { adjustments, percent: true, from_original: true },
            selection_fill::Fill::Formula("x * 2 + row - col + current"),
        ];
        for fill in fills {
            match selection_fill::preview(map, image, selection, fill) {
                Ok(p) => {
                    for c in &p.cells {
                        [c.row, c.column].into_iter().for_each(|n| hash.num(n));
                        [c.x, c.y, c.original_x, c.original_y, c.current, c.original, c.requested, c.stored]
                            .into_iter()
                            .for_each(|f| hash.float(f));
                    }
                    hash.proposal(&p.proposal);
                }
                Err(e) => hash.text(&e),
            }
        }
        let (r0, c0, r1, c1) = case.bounds();
        let (rows, cols) = (r1 - r0 + 1, c1 - c0 + 1);
        let (block, _) = text_block(&mut rng, rows, cols, true);
        for text in [block, to_text(map, image, selection, true), format!("[Selection3D]\n{}", to_text(map, image, selection, false))] {
            match paste::prepare(map, image, selection, &text) {
                Ok(Some(p)) => {
                    [p.width, p.height, p.masked, usize::from(p.headers)].into_iter().for_each(|n| hash.num(n));
                    for (r, c, old, stored) in pasted(&p) {
                        [r, c].into_iter().for_each(|n| hash.num(n));
                        hash.float(old);
                        hash.float(stored);
                    }
                    for (dir, index, old, new) in headings(&p) {
                        hash.text(dir.label());
                        hash.num(index);
                        hash.float(old);
                        hash.float(new);
                    }
                    p.stored_headings.iter().for_each(|&f| hash.float(f));
                    hash.proposal(&p.values_only);
                    match &p.axes {
                        Ok(a) => hash.proposal(a),
                        Err(e) => hash.text(e),
                    }
                }
                Ok(None) => hash.num(7),
                Err(e) => hash.text(&e),
            }
        }
    }
    assert_eq!(hash.0, 5_200_827_286_641_448_638, "update the pinned value only if the numbers are meant to change");
}

#[test]
fn smoothing_and_interpolation_stay_inside_the_selection_and_the_neighbouring_values() {
    let mut rng = Rng(0x1234_5678_9ABC_DEF1);
    for _ in 0..CASES {
        let case = Case::new(&mut rng, 1);
        let (r0, c0, r1, c1) = case.bounds();
        let (map, image) = (&case.map, &case.image);
        let smoothed = smooth(map, image, case.corners());
        assert_eq!(smoothed.len(), (r1 - r0 + 1) * (c1 - c0 + 1));
        for &(at, v) in &smoothed {
            assert!(case.inside(at));
            let (rr, cc) = cell_of(&case, at);
            let (rows, cols) = (map.rows as usize, map.columns as usize);
            let near: Vec<f64> = (0..rows)
                .flat_map(|r| (0..cols).map(move |c| (r, c)))
                .filter(|&(r, c)| r.abs_diff(rr) <= 1 && c.abs_diff(cc) <= 1)
                .map(|(r, c)| case.value(r, c))
                .collect();
            let (lo, hi) = near.iter().fold((f64::MAX, f64::MIN), |(l, h), &x| (l.min(x), h.max(x)));
            assert!(v >= lo - 1e-9 && v <= hi + 1e-9);
        }
        for along in [Along::Rows, Along::Columns] {
            let Ok(cells) = interpolate(map, image, case.corners(), along) else { continue };
            let (lines, len) = if along == Along::Rows { (r1 - r0 + 1, c1 - c0 + 1) } else { (c1 - c0 + 1, r1 - r0 + 1) };
            assert_eq!(cells.len(), lines * (len - 2));
            for (at, _) in cells {
                assert!(case.inside(at));
                let (r, c) = cell_of(&case, at);
                if along == Along::Rows {
                    assert!(c > c0 && c < c1, "ends of a row are kept");
                } else {
                    assert!(r > r0 && r < r1, "ends of a column are kept");
                }
            }
        }
        if let Ok(cells) = interpolate_both(map, image, case.corners()) {
            assert_eq!(cells.len(), (r1 - r0 + 1) * (c1 - c0 + 1) - 4);
            let ends = [case.value(r0, c0), case.value(r0, c1), case.value(r1, c0), case.value(r1, c1)];
            let (lo, hi) = ends.iter().fold((f64::MAX, f64::MIN), |(l, h), &x| (l.min(x), h.max(x)));
            for (at, v) in cells {
                assert!(case.inside(at));
                assert!(v >= lo - 1e-9 && v <= hi + 1e-9);
            }
        }
    }
}

#[test]
fn repairs_write_only_selected_cells_between_their_neighbours() {
    let mut rng = Rng(0x0F0F_1234_ABCD_9876);
    let mut seen = 0;
    for _ in 0..CASES {
        let case = Case::new(&mut rng, 2);
        let (r0, c0, r1, c1) = case.bounds();
        for along in [Along::Rows, Along::Columns] {
            let enabled = selection_fill::can_repair(&case.map, case.corners(), along, selection_fill::Repair::Linear);
            let result = selection_fill::repair(&case.map, &case.image, case.corners(), along, selection_fill::Repair::Linear);
            assert_eq!(enabled, result.is_ok());
            let Ok(cells) = result else { continue };
            seen += 1;
            let lines = if along == Along::Rows { r1 - r0 + 1 } else { c1 - c0 + 1 };
            let span = if along == Along::Rows { c1 - c0 + 1 } else { r1 - r0 + 1 };
            assert_eq!(cells.len(), lines * span);
            for (at, v) in cells {
                assert!(case.inside(at));
                let (r, c) = cell_of(&case, at);
                let (before, after) = if along == Along::Rows {
                    (case.value(r, c0 - 1), case.value(r, c1 + 1))
                } else {
                    (case.value(r0 - 1, c), case.value(r1 + 1, c))
                };
                assert!(v >= before.min(after) - 1e-9 && v <= before.max(after) + 1e-9);
            }
        }
    }
    assert!(seen > 100, "{seen}");
}

#[test]
fn weighted_fill_keeps_geometry_and_is_symmetric_when_transposed() {
    let mut rng = Rng(0xDEAD_BEEF_0BAD_F00D);
    let mut seen = 0;
    for _ in 0..CASES {
        let case = Case::new(&mut rng, 1);
        let (r0, c0, r1, c1) = case.bounds();
        let [a, b, d, e] = [0, 1, 2, 3].map(|_| rng.int(-20, 20) as f64);
        let percent = rng.below(2) == 0;
        let Ok(preview) = weighted(&case, [a, b, d, e], percent, false) else { continue };
        seen += 1;
        assert_eq!(preview.cells.len(), (r1 - r0 + 1) * (c1 - c0 + 1));
        for cell in &preview.cells {
            assert!((r0 + 1..=r1 + 1).contains(&cell.row) && (c0 + 1..=c1 + 1).contains(&cell.column));
            let (r, c) = (cell.row - 1, cell.column - 1);
            assert_eq!(cell.current, case.value(r, c));
            assert_eq!(cell.x, case.map.axis_values(AxisDir::X, &case.image)[c]);
            assert_eq!(cell.y, case.map.axis_values(AxisDir::Y, &case.image)[r]);
            assert!(in_range(&case, cell.stored), "{} {}", cell.row, cell.column);
        }
        let corner = |r: usize, c: usize| preview.cells.iter().find(|x| (x.row, x.column) == (r + 1, c + 1)).map(|x| x.requested);
        let delta = |base: f64, adjust: f64| if percent { base * (1. + adjust / 100.) } else { base + adjust };
        if r0 != r1 && c0 != c1 {
            let expected = [(r0, c0, a), (r0, c1, b), (r1, c0, d), (r1, c1, e)];
            for (r, c, adjust) in expected {
                let got = corner(r, c).unwrap();
                assert!((got - delta(case.value(r, c), adjust)).abs() <= 1e-9 * got.abs().max(1.));
            }
        }
        let twin = case.transposed();
        let other = weighted(&twin, [a, d, b, e], percent, false).unwrap();
        let ours: Vec<_> = preview.cells.iter().map(|c| (c.row, c.column, c.requested)).collect();
        let theirs: Vec<_> = other.cells.iter().map(|c| (c.column, c.row, c.requested)).collect();
        let mut theirs = theirs;
        theirs.sort_by_key(|&(r, c, _)| (r, c));
        assert_same(&ours, &theirs);
    }
    assert!(seen > 100, "{seen}");
}

#[test]
fn formula_fill_sees_one_based_row_and_column() {
    let mut rng = Rng(0x5151_5151_2222_3333);
    for _ in 0..CASES {
        let mut case = Case::new(&mut rng, 1);
        case.map.factor = 1.;
        case.map.offset = 0.;
        let (r0, c0, r1, c1) = case.bounds();
        for (formula, pick) in [("row", 0), ("col", 1)] {
            let preview = selection_fill::preview(&case.map, &case.image, case.corners(), selection_fill::Fill::Formula(formula)).unwrap();
            assert_eq!(preview.cells.len(), (r1 - r0 + 1) * (c1 - c0 + 1));
            for cell in &preview.cells {
                assert_eq!(cell.stored, if pick == 0 { cell.row } else { cell.column } as f64);
            }
        }
    }
}

#[test]
fn copy_and_paste_round_trip_inside_the_selection() {
    let mut rng = Rng(0x7777_0000_1111_2222);
    for _ in 0..CASES {
        let mut case = Case::new(&mut rng, 1);
        case.map.factor = 1.;
        case.map.offset = 0.;
        let (r0, c0, r1, c1) = case.bounds();
        let (rows, cols) = (r1 - r0 + 1, c1 - c0 + 1);
        for with_axes in [false, true] {
            let text = to_text(&case.map, &case.image, case.corners(), with_axes);
            if !with_axes {
                let table = parse_table(&text).unwrap();
                assert_eq!((table.len(), table[0].len()), (rows, cols));
                let cells = paste_cells(&case.map, case.corners(), &table).unwrap();
                assert_eq!(cells.len(), rows * cols);
                for (i, row) in table.iter().enumerate() {
                    for (j, &v) in row.iter().enumerate() {
                        assert_eq!(cells[i * cols + j], (case.map.cell_offset(r0 + i, c0 + j), v));
                        assert_eq!(v, case.value(r0 + i, c0 + j));
                    }
                }
                assert!(case.map.propose_values(&case.image, &cells, "paste").unwrap().is_empty());
            } else if let Ok(Some(p)) = paste::prepare(&case.map, &case.image, case.corners(), &text) {
                assert!(p.headers && headings(&p).is_empty());
                assert_eq!((p.width, p.height, p.masked), (cols, rows, 0));
                assert!(p.values_only.is_empty());
            }
        }
        // A block of new numbers, some masked, written onto an equal selection.
        let (block, table) = text_block(&mut rng, rows, cols, true);
        match paste::prepare(&case.map, &case.image, case.corners(), &block) {
            Ok(Some(p)) => {
                let kept = table.iter().flatten().flatten().count();
                assert_eq!((p.width, p.height, p.masked), (cols, rows, rows * cols - kept));
                let cells = pasted(&p);
                assert_eq!(cells.len(), kept);
                let mut at = cells.iter();
                for (i, row) in table.iter().enumerate() {
                    for (j, v) in row.iter().enumerate() {
                        let Some(v) = v else { continue };
                        let &(r, c, old, stored) = at.next().unwrap();
                        assert_eq!((r, c), (r0 + i, c0 + j));
                        assert_eq!(old, case.value(r, c));
                        assert_eq!(stored, *v as f64);
                    }
                }
                for patch in &p.values_only.patches {
                    assert!(case.inside(patch.offset));
                }
            }
            Ok(None) => assert!(table.iter().flatten().all(Option::is_some)),
            Err(e) => assert!(table.iter().flatten().all(Option::is_none), "{e}"),
        }
    }
}

#[test]
fn changed_headings_name_the_axis_and_the_map_index() {
    let mut rng = Rng(0x4242_4242_1357_9BDF);
    let mut seen = 0;
    for _ in 0..CASES {
        let mut case = Case::new(&mut rng, 2);
        case.map.factor = 1.;
        case.map.offset = 0.;
        let (r0, c0, r1, c1) = case.bounds();
        let (rows, cols) = (r1 - r0 + 1, c1 - c0 + 1);
        let (x, y) = (case.map.axis_values(AxisDir::X, &case.image), case.map.axis_values(AxisDir::Y, &case.image));
        let (j, i) = (rng.below(cols), rng.below(rows));
        let mut lines: Vec<Vec<String>> = vec![vec![String::new()]];
        lines[0].extend((c0..=c1).map(|c| if c - c0 == j { (x[c] + 0.5).to_string() } else { x[c].to_string() }));
        for r in r0..=r1 {
            let mut line = vec![if r - r0 == i { (y[r] + 0.5).to_string() } else { y[r].to_string() }];
            line.extend((c0..=c1).map(|c| case.value(r, c).to_string()));
            lines.push(line);
        }
        let text = lines.iter().map(|l| l.join("\t")).collect::<Vec<_>>().join("\n");
        let Ok(Some(p)) = paste::prepare(&case.map, &case.image, case.corners(), &text) else { continue };
        seen += 1;
        assert!(p.headers && (p.width, p.height) == (cols, rows));
        let got = headings(&p);
        assert_eq!(got, [(AxisDir::X, c0 + j, x[c0 + j], x[c0 + j] + 0.5), (AxisDir::Y, r0 + i, y[r0 + i], y[r0 + i] + 0.5)]);
    }
    assert!(seen > 100, "{seen}");
}

#[test]
fn symmetric_operations_give_the_transposed_answer_for_a_transposed_map() {
    let mut rng = Rng(0x0BAD_CAFE_F00D_1111);
    let mut seen = 0;
    for _ in 0..CASES {
        let case = Case::new(&mut rng, 1);
        let twin = case.transposed();
        let ours = by_cell(&case, &smooth(&case.map, &case.image, case.corners()), true);
        let theirs = by_cell(&twin, &smooth(&twin.map, &twin.image, twin.corners()), false);
        assert_same(&ours, &theirs);
        let both = interpolate_both(&case.map, &case.image, case.corners());
        let both_twin = interpolate_both(&twin.map, &twin.image, twin.corners());
        assert_eq!(both.is_ok(), both_twin.is_ok());
        if let (Ok(a), Ok(b)) = (both, both_twin) {
            seen += 1;
            assert_same(&by_cell(&case, &a, true), &by_cell(&twin, &b, false));
        }
        for (along, across) in [(Along::Rows, Along::Columns), (Along::Columns, Along::Rows)] {
            let a = interpolate(&case.map, &case.image, case.corners(), along);
            let b = interpolate(&twin.map, &twin.image, twin.corners(), across);
            assert_eq!(a.is_ok(), b.is_ok());
            if let (Ok(a), Ok(b)) = (a, b) {
                seen += 1;
                assert_same(&by_cell(&case, &a, true), &by_cell(&twin, &b, false));
            }
        }
    }
    assert!(seen > 100, "{seen}");
}

fn one_cell(storage: DataMode, factor: f64, reciprocal: bool, precision: Option<u8>, raws: &[u32]) -> (MapDef, Image) {
    let mut map = MapDef::new("m", "e", 0, raws.len() as u32, 1, storage);
    (map.factor, map.reciprocal, map.precision) = (factor, reciprocal, precision);
    let w = storage.width();
    let mut bytes = vec![0; w * raws.len()];
    for (chunk, &raw) in bytes.chunks_mut(w).zip(raws) {
        storage.encode(raw, chunk);
    }
    (map, Image::new(bytes))
}

#[test]
fn a_stored_or_bulk_set_is_exact_whatever_the_cell_shows() {
    // 6 is 1.5, shown as "2": a recipe or a batch edit that says 2 means 2.
    let (map, image) = one_cell(DataMode::U8, 0.25, false, Some(0), &[6]);
    let p = map.propose(&image, [(0, 0)], &crate::edit::Op::Set(2.0)).unwrap();
    assert_eq!(p.patches[0].after, [8]);
    let preview = batch::Preview::edit(&map, &image, &crate::edit::Op::Set(2.0)).unwrap();
    assert_eq!((preview.changes.len(), preview.changes[0].after), (1, 8));
}

#[test]
fn a_named_number_with_a_space_at_either_end_types_back() {
    let mut map = MapDef::new("m", "e", 0, 1, 1, DataMode::U8);
    map.value_texts = vec![ValueText { stored: 1, text: "On ".into() }, ValueText { stored: 2, text: " Auto".into() }];
    map.validate(16).unwrap();
    for (typed, raw) in [("On ", 1), ("on", 1), (" Auto", 2), ("AUTO ", 2)] {
        assert_eq!(map.raw_for_text(typed), Some(raw), "\"{typed}\"");
    }
}
