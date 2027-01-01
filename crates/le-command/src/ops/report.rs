//! Inspect the encoded proposal. The requested target can differ from
//! what the formula and storage actually represent, even without clipping.
use super::*;
use std::collections::BTreeMap;

#[derive(Clone, Copy)]
struct Pair {
    before: f64,
    after: f64,
}

impl Pair {
    fn changed(self) -> bool {
        self.before.is_finite() && self.before != self.after
    }
}

#[derive(Default)]
struct Diagnostics {
    lines: usize,
    invalid_lines: usize,
    directed_lines: usize,
    reversed_pairs: usize,
    new_extrema: usize,
    extrema_windows: usize,
    boundary_pairs: usize,
    boundary_before: f64,
    boundary_after: f64,
    worse_joins: usize,
}

impl Diagnostics {
    fn line(&mut self, points: &[Pair], [first, last]: [usize; 2]) {
        if points.len() < 2 || !points.iter().any(|p| p.changed()) {
            return;
        }
        if points.iter().any(|p| !p.before.is_finite() || !p.after.is_finite()) {
            self.invalid_lines += 1;
            return;
        }
        self.lines += 1;
        let mut directed = false;
        for (i, w) in points.windows(2).enumerate() {
            let [a, b] = [w[0], w[1]];
            if !a.changed() && !b.changed() {
                continue;
            }
            let before = b.before - a.before;
            let after = b.after - a.after;
            if before != 0. {
                directed = true;
                self.reversed_pairs += usize::from(after != 0. && before.is_sign_positive() != after.is_sign_positive());
            }
            if i + 1 == first || i == last {
                self.boundary_pairs += 1;
                self.boundary_before = self.boundary_before.max(before.abs());
                self.boundary_after = self.boundary_after.max(after.abs());
                self.worse_joins += usize::from(after.abs() > before.abs());
            }
        }
        self.directed_lines += usize::from(directed);
        for w in points.windows(3) {
            if !w.iter().any(|p| p.changed()) {
                continue;
            }
            self.extrema_windows += 1;
            let extremum = |a: f64, b: f64, c: f64| {
                if b > a.max(c) {
                    1
                } else if b < a.min(c) {
                    -1
                } else {
                    0
                }
            };
            let old = extremum(w[0].before, w[1].before, w[2].before);
            let new = extremum(w[0].after, w[1].after, w[2].after);
            self.new_extrema += usize::from(new != 0 && new != old);
        }
    }

    fn summary(&self) -> Value {
        let status = |checked: usize, errors: usize| {
            if errors > 0 {
                "failed"
            } else if checked == 0 || self.invalid_lines > 0 {
                "unavailable"
            } else {
                "passed"
            }
        };
        json!({
            "checkedLines":self.lines, "invalidLines":self.invalid_lines,
            "reversals":{"status":status(self.directed_lines,self.reversed_pairs),"directedLines":self.directed_lines,"pairs":self.reversed_pairs},
            "newExtrema":{"status":status(self.extrema_windows,self.new_extrema),"checkedTriples":self.extrema_windows,"count":self.new_extrema},
            "boundarySteps":{"status":status(self.boundary_pairs,self.worse_joins),"checkedPairs":self.boundary_pairs,
              "increased":self.worse_joins,"maxBefore":self.boundary_before,"maxAfter":self.boundary_after},
        })
    }
}

fn inspect_lines(map: &MapDef, image: &Image, sel: Selection, stored: &BTreeMap<usize, f64>) -> Value {
    let mut diagnostics = Diagnostics::default();
    let point = |r, c| {
        let before = map.value_at(image, r, c).unwrap_or(f64::NAN);
        Pair { before, after: stored.get(&map.cell_offset(r, c)).copied().unwrap_or(before) }
    };
    let mut line = Vec::new();
    if map.columns > 1 {
        for r in sel.rows[0]..=sel.rows[1] {
            line.clear();
            line.extend((0..map.columns as usize).map(|c| point(r, c)));
            diagnostics.line(&line, sel.columns);
        }
    }
    if map.rows > 1 {
        for c in sel.columns[0]..=sel.columns[1] {
            line.clear();
            line.extend((0..map.rows as usize).map(|r| point(r, c)));
            diagnostics.line(&line, sel.rows);
        }
    }
    diagnostics.summary()
}

// Core emits whole storage words sorted by address, even for bit fields.
fn after_raw(map: &MapDef, p: &Proposal, at: usize) -> Result<Option<u32>, String> {
    let i = p.patches.partition_point(|patch| patch.offset <= at);
    if i == 0 {
        return Ok(None);
    }
    let patch = &p.patches[i - 1];
    let start = at - patch.offset;
    if start >= patch.after.len() {
        return Ok(None);
    }
    let word = le_core::decode(&patch.after, start, map.storage).ok_or("partial cell in proposal")?;
    Ok(Some(map.field(word)))
}

pub(super) fn review(
    map: &MapDef,
    image: &Image,
    sel: Selection,
    s: &Step,
    p: &Proposal,
    targets: Vec<(usize, f64)>,
    summary: &mut Value,
) -> Result<BTreeMap<usize, f64>, String> {
    let targets = targets.into_iter().collect::<BTreeMap<_, _>>();
    let mut stored = BTreeMap::new();
    let mut max_move = 0_f64;
    let mut rounded = 0;
    let mut max_error = 0_f64;
    let mut examples = Vec::new();
    for (r, c) in sel.cells() {
        let at = map.cell_offset(r, c);
        let raw = after_raw(map, p, at)?;
        if raw.is_none() && !targets.contains_key(&at) {
            continue;
        }
        let before = map.value_at(image, r, c).ok_or_else(|| format!("invalid input at [{r},{c}]"))?;
        let after = raw.map_or(before, |x| map.value_of(x));
        let movement = (after - before).abs();
        if !movement.is_finite() || (raw.is_some() && !map.bounds.contains(after)) {
            return Err(format!("stored value at [{r},{c}] is invalid or outside map bounds"));
        }
        if s.max_movement.is_some_and(|n| movement > n.0) {
            return Err(format!("stored movement {movement} at [{r},{c}] exceeds maxMovement"));
        }
        if s.op == Operation::Clamp && (s.min.is_some_and(|n| after < n.0) || s.max.is_some_and(|n| after > n.0)) {
            return Err(format!("the requested clamp cannot be represented at [{r},{c}]"));
        }
        if raw.is_some() {
            stored.insert(at, after);
        }
        let requested = targets.get(&at).copied().unwrap_or(after);
        let error = (after - requested).abs();
        rounded += usize::from(error != 0.);
        max_error = max_error.max(error);
        max_move = max_move.max(movement);
        if examples.len() < 4 && (raw.is_some() || error > 0.) {
            examples.push(json!({"cell":[r,c],"before":before,"requested":requested,"stored":after}));
        }
    }
    summary["changedCells"] = json!(stored.len());
    summary["maxMovement"] = json!(max_move);
    summary["roundedCells"] = json!(rounded);
    summary["maxRoundingError"] = json!(max_error);
    summary["examples"] = json!(examples);
    summary["checks"] = inspect_lines(map, image, sel, &stored);
    summary["checks"]["storage"] = json!({"status":"passed","clipped":0});
    Ok(stored)
}

/// Compare changes of slope in the quantity actually smoothed. Include
/// triples spanning a join to an unchanged area, using the stored result.
pub(super) fn roughness(map: &MapDef, image: &Image, base: &Image, sel: Selection, s: &Step, stored: &BTreeMap<usize, f64>) -> Value {
    let mut result = json!({});
    for (dir, key, [a, b], [first, last]) in [(AxisDir::X, "x", sel.columns, sel.rows), (AxisDir::Y, "y", sel.rows, sel.columns)] {
        if matches!((dir, s.along), (AxisDir::X, Some(Along::Y)) | (AxisDir::Y, Some(Along::X))) {
            continue;
        }
        let n = map.axis_len(dir);
        let by_index = s.spacing == Some(Spacing::Index);
        let points = if by_index { (0..n).map(|i| i as f64).collect() } else { map.axis_values(dir, image) };
        let mut count = 0;
        let mut unavailable = 0;
        let mut before = 0_f64;
        let mut after = 0_f64;
        let mut worst = None;
        for line in first..=last {
            let coord = |i| if dir == AxisDir::X { (line, i) } else { (i, line) };
            let read = |i| {
                let (r, c) = coord(i);
                let current = map.value_at(image, r, c)?;
                let origin = match s.reference {
                    Some(Reference::Original) => map.original_at(image, r, c)?,
                    Some(Reference::Base) => map.value_at(base, r, c)?,
                    _ => 0.,
                };
                let next = stored.get(&map.cell_offset(r, c)).copied().unwrap_or(current);
                Some(Pair { before: current - origin, after: next - origin })
            };
            for i in a.saturating_sub(1).max(1)..=(b + 1).min(n - 2) {
                let (Some(left), Some(here), Some(right)) = (read(i - 1), read(i), read(i + 1)) else {
                    unavailable += 1;
                    continue;
                };
                let slope_difference =
                    |l: f64, m: f64, r: f64| ((r - m) / (points[i + 1] - points[i]) - (m - l) / (points[i] - points[i - 1])).abs();
                let old = slope_difference(left.before, here.before, right.before);
                let new = slope_difference(left.after, here.after, right.after);
                if !old.is_finite() || !new.is_finite() {
                    unavailable += 1;
                    continue;
                }
                count += 1;
                before = before.max(old);
                if worst.is_none() || new > after {
                    worst = Some(coord(i));
                    after = new;
                }
            }
        }
        result[key] = json!({"unit":if by_index {"index"} else {&map.axis(dir).unit},"triples":count,"unavailable":unavailable,
            "before":(count>0).then_some(before),"after":(count>0).then_some(after),"worstAfter":worst});
    }
    result
}
