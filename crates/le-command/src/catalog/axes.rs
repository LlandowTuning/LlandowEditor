use super::*;
use le_core::maps::{Axis, resample_grid};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Band {
    min: Option<Value>,
    max: Option<Value>,
    unit: String,
}

fn number(v: &Value) -> Result<f64, String> {
    v.as_f64().or_else(|| v.as_str()?.parse().ok()).filter(|v| v.is_finite()).ok_or_else(|| "Use a finite number or decimal string.".into())
}

fn order(points: &[f64]) -> &'static str {
    if points.iter().any(|p| !p.is_finite()) {
        "invalid"
    } else if points.len() <= 1 {
        "single"
    } else if points.windows(2).all(|w| w[1] > w[0]) {
        "ascending"
    } else if points.windows(2).all(|w| w[1] < w[0]) {
        "descending"
    } else {
        "nonMonotonic"
    }
}

fn physical(axis: &Axis, points: &[f64]) -> bool {
    !matches!(axis.source, AxisSource::Index)
        && !axis.unit.trim().is_empty()
        && matches!(order(points), "ascending" | "descending" | "single")
}

/// Physical selectors refer to actual breakpoints. Never infer units from a
/// name, silently snap to a nearby row, or include gaps on a folded axis.
pub(crate) fn select_axis(
    m: &MapDef,
    image: &Image,
    dir: AxisDir,
    min: Option<f64>,
    max: Option<f64>,
    unit: &str,
) -> Result<[usize; 2], String> {
    let axis = m.axis(dir);
    let values = m.axis_values(dir, image);
    if !physical(axis, &values) {
        return Err(format!("{} requires explicit units and finite, strictly ordered breakpoints. Use indices instead.", dir.label()));
    }
    if unit != axis.unit {
        return Err(format!("Expected {} unit {:?}.", dir.label(), axis.unit));
    }
    if min.is_none() && max.is_none()
        || min.is_some_and(|v| !v.is_finite())
        || max.is_some_and(|v| !v.is_finite())
        || min.zip(max).is_some_and(|(a, b)| a > b)
    {
        return Err(format!("Specify min and/or max in increasing order for {}.", dir.label()));
    }
    let mut selected = (0..values.len()).filter(|&i| min.is_none_or(|n| values[i] >= n) && max.is_none_or(|n| values[i] <= n));
    let first = selected.next().ok_or_else(|| format!("No {} breakpoints in the requested interval.", dir.label()))?;
    Ok([first, selected.next_back().unwrap_or(first)])
}

pub(super) fn range(
    m: &MapDef,
    image: &Image,
    dir: AxisDir,
    indices: Option<[usize; 2]>,
    band: Option<&Band>,
) -> Result<[usize; 2], String> {
    if let Some(band) = band {
        if indices.is_some() {
            return Err(format!("Specify {} by indices or by unit, not both.", dir.label()));
        }
        return select_axis(
            m,
            image,
            dir,
            band.min.as_ref().map(number).transpose()?,
            band.max.as_ref().map(number).transpose()?,
            &band.unit,
        );
    }
    let len = m.axis_len(dir);
    let [a, b] = indices.unwrap_or([0, len - 1]);
    if a > b || b >= len {
        return Err(format!("Use ascending {} indices in 0..={}.", dir.label(), len - 1));
    }
    Ok([a, b])
}

pub(super) struct AxisValues {
    pub(super) current: Vec<f64>,
    pub(super) original: Vec<f64>,
    changed: Vec<bool>,
}

impl AxisValues {
    pub(super) fn new(m: &MapDef, image: &Image, dir: AxisDir) -> Self {
        let axis = m.axis(dir);
        let current = m.axis_values(dir, image);
        if axis.cumulative() {
            let original = m.axis_values_in(dir, image.baseline());
            let changed = current.iter().zip(&original).map(|(v, o)| v != o).collect();
            return Self { current, original, changed };
        }
        let mut original = current.clone();
        let mut changed = vec![false; current.len()];
        if let Some(view) = axis.view() {
            for (i, value) in original.iter_mut().enumerate() {
                if m.breakpoint_changed(dir, i, image) {
                    changed[i] = true;
                    *value =
                        m.axis_offset(dir, i).and_then(|at| image.read_baseline(at, view.mode)).map_or(f64::NAN, |raw| axis.shown(raw));
                }
            }
        }
        Self { current, original, changed }
    }

    pub(super) fn summary(&self, axis: &Axis, [first, last]: [usize; 2]) -> Value {
        let selected = &self.current[first..=last];
        let source = match axis.source {
            AxisSource::Index => "index",
            AxisSource::Fixed { .. } => "fixed",
            AxisSource::Memory { .. } => "memory",
            AxisSource::EmbeddedInRow { .. } => "embeddedInRow",
        };
        let mut out = json!({
            "name":axis.name,"unit":axis.unit,"source":source,
            "order":order(&self.current),"physicalSelector":physical(axis,&self.current),
            "count":self.current.len(),"changed":self.changed.iter().filter(|&&b| b).count(),
            "first":selected[0],"last":selected[last-first],
        });
        if let Some(view) = axis.view() {
            out["storage"] = json!({"type":view.mode,"signed":view.signed});
            if axis.cumulative() {
                out["storage"]["encoding"] = json!(axis.encoding);
            }
            out["conversion"] = if let Some(formula) = axis.formula() {
                json!({"kind":"formula","expression":formula.to_shown()})
            } else {
                json!({"kind":"linear","factor":view.factor,"offset":view.offset})
            };
        }
        if selected.len() <= 32 {
            out["values"] = json!(selected);
        } else {
            out["more"] = json!("Use detail=axes for paged breakpoints.");
        }
        out
    }
}

pub(super) fn points(region: &Region, offset: usize, limit: usize) -> (Vec<Value>, usize) {
    let mut out = vec![];
    let mut total = 0usize;
    for (name, axis, [a, b]) in [("x", &region.x, region.columns), ("y", &region.y, region.rows)] {
        for i in a..=b {
            if total >= offset && out.len() < limit {
                out.push(json!({"axis":name,"index":i,"current":axis.current[i],"original":axis.original[i],"changed":axis.changed[i]}));
            }
            total += 1;
        }
    }
    (out, total)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Sample {
    x: Option<Value>,
    y: Option<Value>,
}

/// A single-point axis does not need a coordinate. Exact hits only read
/// that point so an invalid neighbouring cell cannot poison the result.
fn bracket(axis: &Axis, values: &[f64], [a, b]: [usize; 2], point: &Option<Value>, name: &str) -> Result<(usize, usize, f64), String> {
    if values.len() == 1 && point.is_none() {
        return Ok((a, a, values[a]));
    }
    if !physical(axis, values) {
        return Err(format!("Sampling requires an ordered {name} axis with known units."));
    }
    let v = number(point.as_ref().ok_or_else(|| format!("Supply {name} in {}.", axis.unit))?)?;
    if let Some(i) = (a..=b).find(|&i| values[i] == v) {
        return Ok((i, i, v));
    }
    if let Some(i) = (a..b).find(|&i| (values[i] < v) != (values[i + 1] < v)) {
        if !(values[i + 1] - values[i]).is_finite() {
            return Err(format!("Cannot represent the {name} interval."));
        }
        return Ok((i, i + 1, v));
    }
    Err(format!("{name} is outside the selected breakpoints. No extrapolation was performed."))
}

impl Sample {
    fn interpolate(&self, m: &MapDef, image: &Image, region: &Region, original: bool) -> Result<f64, String> {
        let (x, y) = if original { (&region.x.original, &region.y.original) } else { (&region.x.current, &region.y.current) };
        let (c0, c1, xp) = bracket(&m.x_axis, x, region.columns, &self.x, "x")?;
        let (r0, r1, yp) = bracket(&m.y_axis, y, region.rows, &self.y, "y")?;
        let mut grid = Vec::new();
        for r in r0..=r1 {
            let mut row = Vec::new();
            for c in c0..=c1 {
                let raw = if original { m.original_raw_at(image, r, c) } else { m.raw_at(image, r, c) };
                row.push(m.value_of(raw.ok_or("Cannot decode the sample.")?));
            }
            grid.push(row);
        }
        let (values, _) = resample_grid(&x[c0..=c1], &y[r0..=r1], &grid, &[xp], &[yp]);
        let v = values[0][0];
        if !v.is_finite() {
            return Err("Cannot interpolate through invalid values.".into());
        }
        Ok(v)
    }

    pub(super) fn read(&self, m: &MapDef, image: &Image, region: &Region) -> Result<Value, String> {
        if m.bits.is_some() || m.value_table.is_some() || !m.value_texts.is_empty() || m.cells() == 1 {
            return Err("Sampling requires a continuous numeric curve or table.".into());
        }
        let current = self.interpolate(m, image, region, false)?;
        let original = self.interpolate(m, image, region, true);
        let method = if m.rows == 1 || m.columns == 1 { "linear" } else { "bilinear" };
        Ok(json!({"x":self.x,"y":self.y,"method":method,"current":current,
            "original":original.as_ref().ok(),"delta":original.as_ref().ok().map(|v| current-v),
            "originalUnavailable":original.err()}))
    }
}
