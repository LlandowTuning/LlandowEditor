use super::*;
use std::collections::BTreeSet;

struct Grid {
    along: Along,
    x: Vec<f64>,
    y: Vec<f64>,
    locked: BTreeSet<(usize, usize)>,
    strength: f64,
}

impl Grid {
    fn new(map: &MapDef, image: &Image, sel: Selection, s: &Step) -> Result<Self, String> {
        let along = if s.op == Operation::Bilinear { Along::Both } else { s.along.ok_or("supply along: x, y, or both")? };
        if along == Along::Both && s.op == Operation::Interpolate {
            return Err("use bilinear for four fixed corners or blend for four fixed edges".into());
        }
        let strength = s.strength.map_or(1.0, |n| n.0);
        if !(0.0..=1.0).contains(&strength) {
            return Err("strength must be in 0..=1".into());
        }
        let mut locked = BTreeSet::new();
        for &[r, c] in s.locked.as_deref().unwrap_or_default() {
            if !sel.contains(r, c) || !locked.insert((r, c)) {
                return Err(format!("locked cell [{r},{c}] is repeated or outside the selection"));
            }
        }
        let positions = |dir, active: bool, [a, b]: [usize; 2]| -> Result<Vec<f64>, String> {
            if !active {
                return Ok(Vec::new());
            }
            if map.axis_len(dir) < 2 || (b - a < 2 && !(s.op == Operation::Smooth && s.lock_edges == Some(false))) {
                return Err(format!("select at least three points along {} to keep fixed endpoints", dir.label()));
            }
            if s.spacing == Some(Spacing::Index) {
                return Ok((0..map.axis_len(dir)).map(|i| i as f64).collect());
            }
            let v = map.axis_values(dir, image);
            let monotone = v.windows(2).all(|w| w[0] < w[1]) || v.windows(2).all(|w| w[0] > w[1]);
            if matches!(map.axis(dir).source, AxisSource::Index)
                || !monotone
                || !v.iter().all(|n| n.is_finite())
                || !(v[0] - v[v.len() - 1]).is_finite()
            {
                return Err(format!("{} needs real, strictly rising or falling breakpoints or explicit spacing=index", dir.label()));
            }
            Ok(v)
        };
        Ok(Self {
            along,
            x: positions(AxisDir::X, along != Along::Y, sel.columns)?,
            y: positions(AxisDir::Y, along != Along::X, sel.rows)?,
            locked,
            strength,
        })
    }

    fn edge(&self, sel: Selection, r: usize, c: usize) -> bool {
        (self.along != Along::Y && sel.columns.contains(&c)) || (self.along != Along::X && sel.rows.contains(&r))
    }
}

pub(super) fn shape(map: &MapDef, image: &Image, base: &Image, sel: Selection, s: &Step) -> Result<Vec<(usize, f64)>, String> {
    let grid = Grid::new(map, image, sel, s)?;
    if s.op == Operation::Smooth {
        return smooth(map, image, base, sel, s, &grid);
    }
    let [r0, r1] = sel.rows;
    let [c0, c1] = sel.columns;
    let corners = maps::Corners::new(maps::CellPos::new(r0, c0), maps::CellPos::new(r1, c1));
    let mut out = Vec::new();
    if s.op == Operation::Blend {
        let fraction = |v: &[f64], i: usize, [a, b]: [usize; 2]| {
            let t = (v[i] - v[a]) / (v[b] - v[a]);
            if s.curve == Some(Curve::Smoothstep) { t * t * (3.0 - 2.0 * t) } else { t }
        };
        let at = |r, c| map.value_at(image, r, c).ok_or_else(|| format!("invalid blend anchor at [{r},{c}]"));
        let mix = |a: f64, b: f64, t: f64| a + (b - a) * t;
        for (r, c) in sel.cells() {
            if grid.edge(sel, r, c) || grid.locked.contains(&(r, c)) {
                continue;
            }
            let x = || fraction(&grid.x, c, sel.columns);
            let y = || fraction(&grid.y, r, sel.rows);
            let target = match grid.along {
                Along::X => mix(at(r, c0)?, at(r, c1)?, x()),
                Along::Y => mix(at(r0, c)?, at(r1, c)?, y()),
                Along::Both => {
                    // Coons patch: retain all four edges, including nonlinear edges.
                    let (u, v) = (x(), y());
                    let bilinear = mix(mix(at(r0, c0)?, at(r0, c1)?, u), mix(at(r1, c0)?, at(r1, c1)?, u), v);
                    mix(at(r, c0)?, at(r, c1)?, u) + mix(at(r0, c)?, at(r1, c)?, v) - bilinear
                }
            };
            out.push((map.cell_offset(r, c), target));
        }
    } else {
        // Reuse the editor's interpolation. Its automatic fallback to indices
        // has been excluded by Grid::new unless explicitly requested.
        let mut indexed;
        let source = if s.spacing == Some(Spacing::Index) {
            indexed = map.clone();
            indexed.x_axis.source = AxisSource::Index;
            indexed.y_axis.source = AxisSource::Index;
            &indexed
        } else {
            map
        };
        out = match grid.along {
            Along::X => maps::interpolate(source, image, corners, maps::Along::Rows)?,
            Along::Y => maps::interpolate(source, image, corners, maps::Along::Columns)?,
            Along::Both => maps::interpolate_both(source, image, corners)?,
        };
        let offsets = grid.locked.iter().map(|&(r, c)| map.cell_offset(r, c)).collect::<BTreeSet<_>>();
        out.retain(|(at, _)| !offsets.contains(at));
    }
    for (at, target) in &mut out {
        let current = map.value_of(map.field(image.read(*at, map.storage).ok_or("cell outside image")?));
        if !current.is_finite() {
            return Err("selected cell has no numeric value".into());
        }
        if grid.strength != 1.0 {
            *target = current + grid.strength * (*target - current);
        }
    }
    Ok(out)
}

pub(super) fn check_reference_axes(map: &MapDef, image: &Image, base: &Image, reference: Reference) -> Result<(), String> {
    for dir in [AxisDir::X, AxisDir::Y] {
        let Some(view) = map.axis(dir).view() else {
            continue;
        };
        for i in 0..map.axis_len(dir) {
            let at = map.axis_offset(dir, i).ok_or("axis breakpoint unavailable")?;
            let raw = match reference {
                Reference::Original => image.read_baseline(at, view.mode),
                Reference::Base => base.read(at, view.mode),
                Reference::Absolute => return Ok(()),
            };
            if raw.is_none() || raw != image.read(at, view.mode) {
                return Err(format!("{} axis differs from the requested reference", dir.label()));
            }
        }
    }
    Ok(())
}

/// Half the weight on the centre, half on its prediction from the
/// neighbouring breakpoints. For equal spacing these are 1:2:1. When an
/// unlocked map edge has only one neighbour, renormalise like maps::smooth.
fn weights(axis: &[f64], i: usize) -> [(usize, f64); 3] {
    if axis.is_empty() {
        return [(i, 0.), (i, 1.), (i, 0.)];
    }
    if i == 0 {
        return [(0, 0.), (0, 2. / 3.), (1, 1. / 3.)];
    }
    if i + 1 == axis.len() {
        return [(i - 1, 1. / 3.), (i, 2. / 3.), (i, 0.)];
    }
    let t = (axis[i] - axis[i - 1]) / (axis[i + 1] - axis[i - 1]);
    [(i - 1, (1. - t) * 0.5), (i, 0.5), (i + 1, t * 0.5)]
}

fn smooth(map: &MapDef, image: &Image, base: &Image, sel: Selection, s: &Step, grid: &Grid) -> Result<Vec<(usize, f64)>, String> {
    let passes = s.passes.unwrap_or(1);
    if !(1..=32).contains(&passes) {
        return Err("passes must be between 1 and 32".into());
    }
    let reference = s.reference.unwrap_or(Reference::Absolute);
    check_reference_axes(map, image, base, reference)?;
    let columns = map.columns as usize;
    let index = |r: usize, c: usize| r * columns + c;
    let mut values = vec![0.; map.cells()];
    let mut baseline = vec![0.; map.cells()];
    let halo = |[a, b]: [usize; 2], n: usize| a.saturating_sub(1)..=(b + 1).min(n - 1);
    for r in halo(sel.rows, map.rows as usize) {
        for c in halo(sel.columns, columns) {
            let i = index(r, c);
            let origin = match reference {
                Reference::Absolute => Some(0.),
                Reference::Original => map.original_at(image, r, c),
                Reference::Base => map.value_at(base, r, c),
            };
            let (Some(v), Some(z)) = (map.value_at(image, r, c), origin) else {
                values[i] = f64::NAN;
                continue;
            };
            baseline[i] = z;
            values[i] = v - z;
        }
    }
    let active = sel
        .cells()
        .filter(|&(r, c)| !grid.locked.contains(&(r, c)) && !(s.lock_edges.unwrap_or(true) && grid.edge(sel, r, c)))
        .collect::<Vec<_>>();
    // Frozen input per pass. Locked cells are retained as samples, and never
    // sent through the inverse conversion, even if a conversion has ties.
    let mut next = values.clone();
    for _ in 0..passes {
        for &(r, c) in &active {
            let mut target = 0.;
            for (row, wy) in weights(&grid.y, r) {
                if wy == 0. {
                    continue;
                }
                for (col, wx) in weights(&grid.x, c) {
                    if wx == 0. {
                        continue;
                    }
                    let sample = values[index(row, col)];
                    if !sample.is_finite() {
                        return Err(format!("invalid smoothing sample at [{row},{col}]"));
                    }
                    target += wx * wy * sample;
                }
            }
            let i = index(r, c);
            next[i] = values[i] + grid.strength * (target - values[i]);
        }
        std::mem::swap(&mut next, &mut values);
    }
    Ok(active
        .into_iter()
        .map(|(r, c)| {
            let i = index(r, c);
            (map.cell_offset(r, c), baseline[i] + values[i])
        })
        .collect())
}
