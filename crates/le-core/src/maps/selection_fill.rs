//! Work from one immutable image. Every result passes through the same
//! packed-field, scaling, bounds and writability checks as ordinary map edits.
use super::{Along, AxisDir, Corners, MapDef, editing::Edges};
use crate::{Image, edit::Proposal, expr::CellExpression};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Repair {
    Linear,
    Cubic,
    Extrapolate,
}

fn axes(map: &MapDef, image: &Image, along: Along) -> Result<Vec<f64>, String> {
    let dir = match along {
        Along::Rows => AxisDir::X,
        Along::Columns => AxisDir::Y,
    };
    let values = map.axis_values(dir, image);
    if values.len() != map.axis_len(dir)
        || values.iter().any(|n| !n.is_finite())
        || !(values.windows(2).all(|p| p[0] < p[1]) || values.windows(2).all(|p| p[0] > p[1]))
    {
        return Err(format!("{} needs distinct, finite breakpoints in order.", dir.label()));
    }
    Ok(values)
}

/// Return the physical neighbours used by the requested method. Extrapolate
/// only at an edge and only on explicit request.
fn anchors(start: usize, end: usize, count: usize, method: Repair) -> Option<Vec<usize>> {
    if start > end || end >= count {
        return None;
    }
    match method {
        Repair::Linear if start >= 1 && count - end >= 2 => Some(vec![start - 1, end + 1]),
        Repair::Cubic if start >= 2 && count - end >= 3 => Some(vec![start - 2, start - 1, end + 1, end + 2]),
        Repair::Extrapolate if start == 0 && count - end >= 3 => Some(vec![end + 1, end + 2]),
        Repair::Extrapolate if end + 1 == count && start >= 2 => Some(vec![start - 2, start - 1]),
        _ => None,
    }
}

pub fn can_repair(map: &MapDef, selection: Corners, along: Along, method: Repair) -> bool {
    let Edges { top: r0, left: c0, bottom: r1, right: c1 } = selection.edges();
    if r1 >= map.rows as usize || c1 >= map.columns as usize {
        return false;
    }
    match along {
        Along::Rows => anchors(c0, c1, map.columns as usize, method),
        Along::Columns => anchors(r0, r1, map.rows as usize, method),
    }
    .is_some()
}

pub fn repair(map: &MapDef, image: &Image, selection: Corners, along: Along, method: Repair) -> Result<Vec<(usize, f64)>, String> {
    if !can_repair(map, selection, along, method) {
        return Err("The selected cells need more unselected neighbours for this method.".into());
    }
    let Edges { top: r0, left: c0, bottom: r1, right: c1 } = selection.edges();
    let (lines, start, end) = match along {
        Along::Rows => (r0..=r1, c0, c1),
        Along::Columns => (c0..=c1, r0, r1),
    };
    let axis = axes(map, image, along)?;
    let neighbours = anchors(start, end, axis.len(), method).ok_or("Missing neighbours.")?;
    let cell = |line, i| if along == Along::Rows { (line, i) } else { (i, line) };
    let mut out = Vec::new();
    for line in lines {
        let mut points = Vec::with_capacity(neighbours.len());
        for &i in &neighbours {
            let (r, c) = cell(line, i);
            points.push((axis[i], map.value_at(image, r, c).ok_or("A neighbouring cell has no finite value.")?));
        }
        for (i, &x) in axis.iter().enumerate().take(end + 1).skip(start) {
            // Lagrange basis through two or four unselected points. Works on
            // descending and irregular axes without assuming a uniform step.
            let mut value = 0.;
            for &(a, v) in &points {
                let mut term = v;
                for &(b, _) in &points {
                    if a != b {
                        term *= (x - b) / (a - b);
                    }
                }
                value += term;
            }
            if !value.is_finite() {
                return Err("Interpolation did not produce a finite value.".into());
            }
            let (r, c) = cell(line, i);
            out.push((map.cell_offset(r, c), value));
        }
    }
    Ok(out)
}

pub enum Fill<'a> {
    Formula(&'a str),
    /// Top left, top right, bottom left, bottom right in displayed order.
    Weighted {
        adjustments: [f64; 4],
        percent: bool,
        from_original: bool,
    },
}

pub struct Cell {
    pub row: usize,
    pub column: usize,
    pub x: f64,
    pub y: f64,
    pub original_x: f64,
    pub original_y: f64,
    pub current: f64,
    pub original: f64,
    pub requested: f64,
    pub stored: f64,
}

pub struct Preview {
    pub cells: Vec<Cell>,
    pub proposal: Proposal,
}

pub fn preview(map: &MapDef, image: &Image, selection: Corners, fill: Fill<'_>) -> Result<Preview, String> {
    map.check_writable()?;
    let Edges { top: r0, left: c0, bottom: r1, right: c1 } = selection.edges();
    if r1 >= map.rows as usize || c1 >= map.columns as usize {
        return Err("The selection runs past the map's edge.".into());
    }
    let (xs, ys, expr, label) = match fill {
        Fill::Formula(text) => {
            (map.axis_values(AxisDir::X, image), map.axis_values(AxisDir::Y, image), Some(CellExpression::parse(text)?), "formula fill")
        }
        Fill::Weighted { adjustments, percent, .. } => {
            if percent {
                map.check_percentage()?;
            }
            if adjustments.iter().any(|n| !n.is_finite()) {
                return Err("Enter finite corner adjustments.".into());
            }
            (axes(map, image, Along::Rows)?, axes(map, image, Along::Columns)?, None, "weighted fill")
        }
    };
    if xs.len() <= c1 || ys.len() <= r1 {
        return Err("The selection has missing axis values.".into());
    }
    let original_xs = map.axis_values_in(AxisDir::X, image.original());
    let original_ys = map.axis_values_in(AxisDir::Y, image.original());
    let fraction = |a: &[f64], start, end, i| if start == end { 0. } else { (a[i] - a[start]) / (a[end] - a[start]) };
    let mut cells = Vec::new();
    let mut changes = Vec::new();
    for r in r0..=r1 {
        for c in c0..=c1 {
            let at = map.cell_offset(r, c);
            let (x, y) = (xs[c], ys[r]);
            let current = map.value_at(image, r, c).ok_or("A selected value is unavailable.")?;
            let original =
                image.read_original(at, map.storage).map(|raw| map.value_of(map.field(raw))).ok_or("Original is unavailable.")?;
            let (row, column) = (r + 1, c + 1);
            let (original_x, original_y) = (original_xs[c], original_ys[r]);
            if expr.is_some() && (!original_x.is_finite() || !original_y.is_finite()) {
                let axis = if !original_x.is_finite() { "X" } else { "Y" };
                return Err(format!("Original {axis} breakpoint unavailable at row {row}, column {column}."));
            }
            let inputs = [x, y, row as f64, column as f64, current, original, original_x, original_y];
            if inputs[..6].iter().any(|v| !v.is_finite()) {
                return Err(format!("Non-finite input at row {row}, column {column}."));
            }
            let requested = match fill {
                Fill::Formula(_) => expr.as_ref().unwrap().eval(&inputs),
                Fill::Weighted { adjustments: [a, b, d, e], percent, from_original } => {
                    let u = fraction(&xs, c0, c1, c);
                    let v = fraction(&ys, r0, r1, r);
                    let delta = (1. - v) * (a + u * (b - a)) + v * (d + u * (e - d));
                    let base = if from_original { original } else { current };
                    if percent { base * (1. + delta / 100.) } else { base + delta }
                }
            };
            if !requested.is_finite() {
                return Err(format!("Non-finite result at row {row}, column {column}."));
            }
            let stored = map.value_of(map.try_raw_for(requested)?.0);
            cells.push(Cell { row, column, x, y, original_x, original_y, current, original, requested, stored });
            changes.push((at, requested));
        }
    }
    let proposal = map.propose_values(image, &changes, label)?;
    Ok(Preview { cells, proposal })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        DataMode,
        edit::History,
        maps::{AxisSource, BitField, corners},
    };

    #[test]
    fn repairs_interpolate_only_selected_cells_on_physical_axes() {
        let mut map = MapDef::new("Line", "e", 0, 3, 1, DataMode::U8);
        let image = Image::new(vec![10, 99, 30]);
        let selected = corners((0, 1), (0, 1));
        assert_eq!(repair(&map, &image, selected, Along::Rows, Repair::Linear).unwrap(), [(1, 20.)]);
        map.x_axis.source = AxisSource::Fixed { values: vec![10., 8., 2.] };
        let line = repair(&map, &image, selected, Along::Rows, Repair::Linear).unwrap();
        assert_eq!(line, [(1, 15.)]);
        assert!(repair(&map, &image, selected, Along::Rows, Repair::Extrapolate).is_err());
        assert!(repair(&map, &image, selected, Along::Rows, Repair::Cubic).is_err());
        map.x_axis.source = AxisSource::Fixed { values: vec![10., 10., 2.] };
        assert!(repair(&map, &image, selected, Along::Rows, Repair::Linear).is_err());
    }

    #[test]
    fn cubic_uses_four_unselected_anchors_and_edges_require_explicit_extrapolation() {
        let map = MapDef::new("Column", "e", 0, 1, 5, DataMode::U8);
        let image = Image::new(vec![0, 1, 99, 27, 64]);
        let cells = repair(&map, &image, corners((2, 0), (2, 0)), Along::Columns, Repair::Cubic).unwrap();
        assert!((cells[0].1 - 8.).abs() < 1e-9);
        let edge = corners((1, 0), (0, 0));
        assert!(repair(&map, &image, edge, Along::Columns, Repair::Linear).is_err());
        let image = Image::new(vec![90, 91, 20, 30, 40]);
        let line = repair(&map, &image, edge, Along::Columns, Repair::Extrapolate).unwrap();
        assert_eq!(line, [(0, 0.), (1, 10.)]);
    }

    #[test]
    fn formulas_use_marked_original_coordinates_independent_of_the_reference() {
        let mut map = MapDef::new("Test", "e", 2, 1, 1, DataMode::U8);
        let axis = |address| AxisSource::Memory { address, storage: DataMode::U8, signed: false, factor: 1., offset: 0., formula: None };
        map.x_axis.source = axis(0);
        map.y_axis.source = axis(1);
        let mut image = Image::new(vec![15, 40, 20]);
        for reference in [vec![10, 20, 20], vec![90, 90, 90]] {
            image.set_sources(&[10, 20, 20], reference, true);
            let selection = corners((0, 0), (0, 0));
            let p = preview(&map, &image, selection, Fill::Formula("X - original_X")).unwrap();
            assert_eq!(p.cells[0].stored, 5.);
            assert_eq!(preview(&map, &image, selection, Fill::Formula("y - original_y")).unwrap().cells[0].stored, 20.);
        }
        map.x_axis.source = axis(9);
        let e = preview(&map, &image, corners((0, 0), (0, 0)), Fill::Formula("original_x")).err().unwrap();
        assert!(e.contains("Original X breakpoint unavailable"));
    }

    #[test]
    fn formula_previews_both_axes_and_the_marked_original_and_preserves_packed_neighbours() {
        let mut map = MapDef::new("Packed", "e", 0, 2, 2, DataMode::U8);
        map.bits = Some(BitField { offset: 0, width: 4 });
        map.x_axis.source = AxisSource::Fixed { values: vec![1., 2.] };
        map.y_axis.source = AxisSource::Fixed { values: vec![3., 5.] };
        let mut image = Image::new(vec![0xa3; 4]);
        image.set_sources(&[0xa1; 4], vec![0xa9; 4], true);
        let block = corners((1, 1), (0, 0));
        let p = preview(&map, &image, block, Fill::Formula("X + Y")).unwrap();
        assert_eq!(p.cells.iter().map(|c| c.stored).collect::<Vec<_>>(), [4., 5., 6., 7.]);
        assert_eq!(image.data(), &[0xa3; 4]);
        let mut history = History::default();
        history.apply(&mut image, p.proposal);
        assert_eq!(image.data(), &[0xa4, 0xa5, 0xa6, 0xa7]);
        history.undo(&mut image).unwrap();
        assert_eq!(image.data(), &[0xa3; 4]);
        let p = preview(&map, &image, block, Fill::Formula("row + col + original + current")).unwrap();
        assert_eq!(p.cells[3].stored, 8.);
        for invalid in ["current / (X - 2)", "sqrt(-1)", "unknown"] {
            assert!(preview(&map, &image, block, Fill::Formula(invalid)).is_err());
        }
        assert!(crate::expr::Expr::parse("x + y", crate::expr::Var::X).is_err());
        assert_eq!(image.data(), &[0xa3; 4]);
    }

    #[test]
    fn independent_weighted_adjustments_respect_nonuniform_axes() {
        let mut map = MapDef::new("Weights", "e", 0, 3, 2, DataMode::U8);
        map.unit = "kPa".into();
        map.x_axis.source = AxisSource::Fixed { values: vec![0., 1., 4.] };
        let image = Image::with_baseline(vec![100; 6], vec![50; 6]).unwrap();
        let fill = Fill::Weighted { adjustments: [0., 40., -10., 10.], percent: true, from_original: true };
        let p = preview(&map, &image, corners((0, 0), (1, 2)), fill).unwrap();
        assert_eq!(p.cells.iter().map(|c| c.stored).collect::<Vec<_>>(), [100., 110., 140., 90., 95., 110.]);
    }
}
