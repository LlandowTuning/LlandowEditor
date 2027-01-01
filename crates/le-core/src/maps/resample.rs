use super::*;

/// Error in physical map units if one interior point were removed and
/// its entire row or column reconstructed from the two neighbours.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BreakpointError {
    pub index: usize,
    pub position: f64,
    pub maximum: f64,
    pub mean: f64,
}

fn monotonic(v: &[f64]) -> bool {
    v.iter().all(|x| x.is_finite()) && (v.windows(2).all(|w| w[1] > w[0]) || v.windows(2).all(|w| w[1] < w[0]))
}

/// Rank the least destructive removal first. Use actual axis spacing,
/// including descending axes, and compare at the original coordinates.
pub fn rank_breakpoints(map: &MapDef, image: &Image, dir: AxisDir) -> Result<Vec<BreakpointError>, String> {
    let axis = map.axis_values(dir, image);
    if axis.len() < 3 {
        return Ok(Vec::new());
    }
    if !monotonic(&axis) {
        return Err(format!("{} breakpoints must rise or fall throughout.", dir.label()));
    }
    let n = match dir {
        AxisDir::X => map.rows,
        AxisDir::Y => map.columns,
    } as usize;
    if n == 0 {
        return Err("The map has no values.".into());
    }
    let value = |i, j| {
        let (r, c) = match dir {
            AxisDir::X => (j, i),
            AxisDir::Y => (i, j),
        };
        map.value_at(image, r, c).filter(|v| v.is_finite()).ok_or_else(|| format!("Cannot reconstruct row {}, column {}.", r + 1, c + 1))
    };
    let mut scores = Vec::with_capacity(axis.len() - 2);
    for (start, points) in axis.windows(3).enumerate() {
        let t = (points[1] - points[0]) / (points[2] - points[0]);
        let mut maximum = 0.0_f64;
        let mut mean = 0.0;
        for j in 0..n {
            let lower = value(start, j)?;
            let reconstructed = lower + (value(start + 2, j)? - lower) * t;
            let error = (reconstructed - value(start + 1, j)?).abs();
            if !error.is_finite() {
                return Err("The reconstruction exceeds the numeric range.".into());
            }
            maximum = maximum.max(error);
            mean += (error - mean) / (j + 1) as f64;
        }
        scores.push(BreakpointError { index: start + 1, position: points[1], maximum, mean });
    }
    scores.sort_by(|a, b| a.maximum.total_cmp(&b.maximum).then_with(|| a.mean.total_cmp(&b.mean)).then(a.index.cmp(&b.index)));
    Ok(scores)
}

/// Where `v` falls on rising or falling breakpoints: the segment and how far
/// along it (0…1). Beyond the ends the edge is held (and `true` says so).
fn locate(axis: &[f64], v: f64) -> (usize, f64, bool) {
    let n = axis.len();
    if n < 2 {
        return (0, 0.0, false);
    }
    let rising = axis[n - 1] > axis[0];
    let before = |a: f64| if rising { v <= a } else { v >= a };
    if before(axis[0]) {
        return (0, 0.0, v != axis[0]);
    }
    if !before(axis[n - 1]) {
        return (n - 2, 1.0, true);
    }
    let i = (0..n - 1).find(|&i| before(axis[i + 1])).unwrap_or(n - 2);
    (i, (v - axis[i]) / (axis[i + 1] - axis[i]), false)
}

/// Values at new breakpoints from a grid over old ones: linear along a curve,
/// bilinear over a table (MAP-9). `values[row][column]`; X runs along a row.
/// Outside the old ends the edge value is held. Also returns how many new
/// breakpoints fell outside.
pub fn resample_grid(old_x: &[f64], old_y: &[f64], values: &[Vec<f64>], new_x: &[f64], new_y: &[f64]) -> (Vec<Vec<f64>>, usize) {
    sample(old_x, old_y, values, Some(new_x), Some(new_y))
}

pub(super) fn sample(
    old_x: &[f64],
    old_y: &[f64],
    values: &[Vec<f64>],
    new_x: Option<&[f64]>,
    new_y: Option<&[f64]>,
) -> (Vec<Vec<f64>>, usize) {
    // A dimension left alone is indexed by position. Labels may repeat, or
    // be out of order, without identifying the same row or column.
    let positions = |old: &[f64], new: Option<&[f64]>| -> Vec<_> {
        match new {
            Some(axis) => axis.iter().map(|&v| locate(old, v)).collect(),
            None => (0..old.len()).map(|i| (i, 0.0, false)).collect(),
        }
    };
    let xs = positions(old_x, new_x);
    let ys = positions(old_y, new_y);
    let held = xs.iter().chain(&ys).filter(|l| l.2).count();
    let at = |r: usize, c: usize| values[r.min(values.len() - 1)][c.min(values[0].len() - 1)];
    let out = ys
        .iter()
        .map(|&(r, ty, _)| {
            xs.iter()
                .map(|&(c, tx, _)| {
                    let row = |i| {
                        let left = at(i, c);
                        if tx == 0.0 { left } else { left + (at(i, c + 1) - left) * tx }
                    };
                    let top = row(r);
                    if ty == 0.0 { top } else { top + (row(r + 1) - top) * ty }
                })
                .collect()
        })
        .collect();
    (out, held)
}

/// A resampling worked out, before it is applied (MAP-9).
#[derive(Clone, Debug)]
pub struct Resampled {
    /// The breakpoints as they will be stored (rounded to what the axis holds).
    pub x: Vec<f64>,
    pub y: Vec<f64>,
    /// The new values, `[row][column]`.
    pub values: Vec<Vec<f64>>,
    /// New breakpoints outside the old ends, whose values hold the edge.
    pub held: usize,
    /// "linear" or "bilinear".
    pub method: &'static str,
    cells: Vec<(usize, f64)>,
    axes: crate::edit::Proposal,
}

impl Resampled {
    /// The bytes it writes, values and breakpoints together, as one step.
    pub fn proposal(&self, map: &MapDef, image: &Image) -> Result<crate::edit::Proposal, String> {
        let label = format!("resample {}", map.name);
        let values = map.propose_values(image, &self.cells, label.clone())?;
        crate::edit::join(label, vec![values, self.axes.clone()])
    }

    /// The same sorted byte offsets as a checkpoint restore, excluding any
    /// unchanged bytes within a multi-byte breakpoint.
    pub fn changed_axis_offsets(&self) -> Vec<usize> {
        self.axes
            .patches
            .iter()
            .flat_map(|p| p.before.iter().zip(&p.after).enumerate().filter_map(|(i, (a, b))| (a != b).then_some(p.offset + i)))
            .collect()
    }
}

/// Resample a map onto new breakpoints (MAP-9): the values the map would have
/// at `new_x` (columns) and `new_y` (rows), worked out from its current values
/// over its current breakpoints. An axis given new breakpoints must be stored
/// in the file (they are written there too) and keep its count; both old and
/// new must rise or fall throughout.
pub fn resample(map: &MapDef, image: &Image, new_x: Option<&[f64]>, new_y: Option<&[f64]>) -> Result<Resampled, String> {
    let (rows, cols) = (map.rows as usize, map.columns as usize);
    let mut axes = Vec::new();
    let mut new_axis = |dir: AxisDir, given: Option<&[f64]>| -> Result<(Vec<f64>, Vec<f64>), String> {
        let old = map.axis_values(dir, image);
        let Some(given) = given else { return Ok((old.clone(), old)) };
        let name = dir.label();
        if given.len() != old.len() {
            return Err(format!("the {name} axis has {} breakpoints; {} were given", old.len(), given.len()));
        }
        if old.len() > 1 && !monotonic(&old) {
            return Err(format!("the {name} axis's breakpoints now do not rise or fall throughout, so there is nothing to resample from"));
        }
        let axis = map.axis(dir);
        if !axis.is_stored() {
            return Err(format!("the {name} axis is not stored in the file, so new breakpoints cannot be written for it"));
        }
        let changes: Vec<_> = given.iter().copied().enumerate().collect();
        let plan = map.plan_axis(dir, image, &changes, name)?;
        if !plan.ordered() {
            return Err(format!("the new {name} breakpoints must rise or fall throughout (as stored)"));
        }
        axes.push(plan.proposal);
        let stored = plan.values;
        Ok((old, stored))
    };
    let (old_x, x) = new_axis(AxisDir::X, new_x)?;
    let (old_y, y) = new_axis(AxisDir::Y, new_y)?;
    let mut values = vec![vec![0.0; cols]; rows];
    for (r, row) in values.iter_mut().enumerate() {
        for (c, v) in row.iter_mut().enumerate() {
            *v = map.value_at(image, r, c).ok_or_else(|| format!("the cell in row {}, column {} is not a number", r + 1, c + 1))?;
        }
    }
    let axes = crate::edit::join("breakpoints", axes)?;
    let (values, held) = sample(&old_x, &old_y, &values, new_x.map(|_| x.as_slice()), new_y.map(|_| y.as_slice()));
    let cells = (0..rows).flat_map(|r| (0..cols).map(move |c| (r, c))).map(|(r, c)| (map.cell_offset(r, c), values[r][c])).collect();
    let method = if rows > 1 && cols > 1 && new_x.is_some() && new_y.is_some() { "bilinear" } else { "linear" };
    Ok(Resampled { x, y, values, held, method, cells, axes })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ranks_columns_and_rows_by_physical_error_and_real_spacing() {
        let mut map = MapDef::new("Test", "e", 0, 4, 3, DataMode::U8);
        map.x_axis.source = AxisSource::Fixed { values: vec![10., 8., 4., 0.] };
        map.y_axis.source = AxisSource::Fixed { values: vec![1., 2., 5.] };
        map.factor = 0.5;
        let image = Image::new(vec![0, 2, 6, 10, 0, 4, 12, 28, 0, 6, 18, 30]);
        let x = rank_breakpoints(&map, &image, AxisDir::X).unwrap();
        assert_eq!(x.len(), 2);
        assert_eq!(x[0], BreakpointError { index: 1, position: 8., maximum: 0., mean: 0. });
        assert_eq!(x[1].index, 2);
        assert_eq!(x[1].maximum, 2.);
        assert!((x[1].mean - 2. / 3.).abs() < 1e-12);
        let y = rank_breakpoints(&map, &image, AxisDir::Y).unwrap();
        assert_eq!(y, [BreakpointError { index: 1, position: 2., maximum: 6.5, mean: 2.125 }]);
        map.x_axis.source = AxisSource::Fixed { values: vec![1., 2., 2., 4.] };
        assert!(rank_breakpoints(&map, &image, AxisDir::X).is_err());
    }

    #[test]
    fn reconstruction_reorders_non_linear_candidates_and_leaves_endpoints_out() {
        let map = MapDef::new("Curve", "e", 0, 5, 1, DataMode::U8);
        let image = Image::new(vec![10, 20, 10, 8, 6]);
        let scores = rank_breakpoints(&map, &image, AxisDir::X).unwrap();
        assert_eq!(scores.iter().map(|s| s.index).collect::<Vec<_>>(), [3, 2, 1]);
        assert_eq!(scores.iter().map(|s| s.mean).collect::<Vec<_>>(), [0., 4., 10.]);
        assert!(rank_breakpoints(&map, &image, AxisDir::Y).unwrap().is_empty());
    }
}
