//! A step resolves logical coordinates and proposes changes on the current
//! draft. No step owns the history or writes to the working image.
use le_core::{
    Image,
    edit::{self, Proposal},
    maps::{self, AxisDir, AxisSource, MapDef},
};
use serde::{Deserialize, Deserializer};
use serde_json::{Value, json};

mod report;
mod shaping;
#[cfg(test)]
mod tests;

#[derive(Clone, Copy)]
struct Number(f64);

impl<'de> Deserialize<'de> for Number {
    fn deserialize<D: Deserializer<'de>>(input: D) -> Result<Self, D::Error> {
        let v = Value::deserialize(input)?;
        v.as_f64()
            .or_else(|| v.as_str()?.parse().ok())
            .filter(|x| x.is_finite())
            .map(Self)
            .ok_or_else(|| serde::de::Error::custom("expected a finite number or decimal string"))
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PhysicalRange {
    min: Option<Number>,
    max: Option<Number>,
    unit: String,
}

#[derive(Clone, Copy, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
enum Operation {
    Set,
    Add,
    Percent,
    Clamp,
    Restore,
    Interpolate,
    Bilinear,
    Blend,
    Smooth,
    Resample,
}

#[derive(Clone, Copy, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
enum Along {
    X,
    Y,
    Both,
}

#[derive(Clone, Copy, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
enum Spacing {
    Axis,
    Index,
}

#[derive(Clone, Copy, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
enum Curve {
    Linear,
    Smoothstep,
}

#[derive(Clone, Copy, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
enum Reference {
    Absolute,
    Original,
    Base,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Step {
    op: Operation,
    unit: Option<String>,
    cell: Option<[usize; 2]>,
    rows: Option<[usize; 2]>,
    columns: Option<[usize; 2]>,
    x: Option<PhysicalRange>,
    y: Option<PhysicalRange>,
    value: Option<Number>,
    min: Option<Number>,
    max: Option<Number>,
    along: Option<Along>,
    curve: Option<Curve>,
    spacing: Option<Spacing>,
    strength: Option<Number>,
    passes: Option<usize>,
    reference: Option<Reference>,
    locked: Option<Vec<[usize; 2]>>,
    lock_edges: Option<bool>,
    max_movement: Option<Number>,
    x_values: Option<Vec<Number>>,
    y_values: Option<Vec<Number>>,
}

impl Step {
    fn parse(input: &Value, map: &MapDef) -> Result<Self, String> {
        let step: Self = serde_json::from_value(input.clone()).map_err(|e| format!("invalid step: {e}"))?;
        use Operation::*;
        let options: &[&str] = match step.op {
            Set | Add | Percent => &["value"],
            Clamp => &["min", "max"],
            Restore => &["reference"],
            Interpolate => &["along", "spacing", "strength", "locked"],
            Bilinear => &["spacing", "strength", "locked"],
            Blend => &["along", "spacing", "strength", "locked", "curve"],
            Smooth => &["along", "spacing", "strength", "locked", "reference", "passes", "lockEdges"],
            Resample => &["xValues", "yValues"],
        };
        for (key, v) in input.as_object().ok_or("expected a step object")? {
            let common = matches!(key.as_str(), "op" | "unit" | "maxMovement");
            let coord = step.op != Resample && matches!(key.as_str(), "rows" | "columns" | "cell" | "x" | "y");
            if v.is_null()
                || (matches!(key.as_str(), "x" | "y") && !v.is_object())
                || v.as_object().is_some_and(|fields| fields.values().any(Value::is_null))
                || !(common || coord || options.contains(&key.as_str()))
            {
                return Err(format!("unexpected or null option {key} for {}", input["op"]));
            }
        }
        if step.unit.as_ref().is_some_and(|unit| unit != &map.unit) {
            return Err(format!("expected displayed map unit {:?}", map.unit));
        }
        if step.max_movement.is_some_and(|n| n.0 < 0.0) {
            return Err("maxMovement must be nonnegative".into());
        }
        if matches!(step.op, Smooth | Interpolate | Bilinear | Blend | Resample)
            && (map.bits.is_some() || !map.value_texts.is_empty() || map.value_table.is_some() || map.cells() == 1)
        {
            return Err("surface operations need continuous numeric values, without bits or labels".into());
        }
        Ok(step)
    }
}

#[derive(Clone, Copy)]
struct Selection {
    rows: [usize; 2],
    columns: [usize; 2],
}

impl Selection {
    fn resolve(map: &MapDef, image: &Image, s: &Step) -> Result<Self, String> {
        if s.op != Operation::Resample && s.cell.is_none() && s.rows.is_none() && s.columns.is_none() && s.x.is_none() && s.y.is_none() {
            return Err("supply a cell, rows/columns or x/y ranges".into());
        }
        let range = |dir, logical: Option<[usize; 2]>, physical: &Option<PhysicalRange>, index: Option<usize>| {
            let n = map.axis_len(dir);
            if (logical.is_some() && physical.is_some()) || (index.is_some() && (logical.is_some() || physical.is_some())) {
                return Err(format!("ambiguous {} selection", dir.label()));
            }
            if let Some(p) = physical {
                return crate::catalog::select_axis(map, image, dir, p.min.map(|v| v.0), p.max.map(|v| v.0), &p.unit);
            }
            let [a, b] = index.map(|i| [i, i]).or(logical).unwrap_or([0, n - 1]);
            if a > b || b >= n {
                return Err(format!("expected ascending {} indices in 0..={}", dir.label(), n - 1));
            }
            Ok([a, b])
        };
        Ok(Self {
            rows: range(AxisDir::Y, s.rows, &s.y, s.cell.map(|p| p[0]))?,
            columns: range(AxisDir::X, s.columns, &s.x, s.cell.map(|p| p[1]))?,
        })
    }

    fn cells(self) -> impl Iterator<Item = (usize, usize)> {
        (self.rows[0]..=self.rows[1]).flat_map(move |r| (self.columns[0]..=self.columns[1]).map(move |c| (r, c)))
    }

    fn contains(self, r: usize, c: usize) -> bool {
        (self.rows[0]..=self.rows[1]).contains(&r) && (self.columns[0]..=self.columns[1]).contains(&c)
    }

    fn summary(self, map: &MapDef, image: &Image) -> Value {
        let axis = |dir, [a, b]: [usize; 2]| {
            let coords = map.axis_values(dir, image);
            json!({"unit":map.axis(dir).unit, "index":matches!(map.axis(dir).source,AxisSource::Index),
                "first":coords[a],"last":coords[b],"count":b-a+1,
                "breakpoints":&coords[a..=b.min(a+31)],"truncated":b-a>=32})
        };
        json!({"rows":self.rows,"columns":self.columns,"x":axis(AxisDir::X,self.columns),"y":axis(AxisDir::Y,self.rows)})
    }
}

/// Restore raw fields so that even a non-unique conversion keeps the exact
/// reference. The caller already checked project and definition permissions.
fn restore(map: &MapDef, image: &Image, base: &Image, sel: Selection, reference: Reference) -> Result<Proposal, String> {
    if reference == Reference::Absolute {
        return Err("restore requires reference original or base".into());
    }
    shaping::check_reference_axes(map, image, base, reference)?;
    let mut writes = Vec::new();
    for (r, c) in sel.cells() {
        let raw = if reference == Reference::Original { map.original_raw_at(image, r, c) } else { map.raw_at(base, r, c) };
        writes.push((map.cell_offset(r, c), raw.ok_or("reference cell unavailable")?));
    }
    edit::propose_fields(image, map.storage, map.bits, &writes, "restore")
}

fn elementary(map: &MapDef, image: &Image, sel: Selection, s: &Step) -> Result<Vec<(usize, f64)>, String> {
    let min = s.min.map_or(f64::NEG_INFINITY, |n| n.0);
    let max = s.max.map_or(f64::INFINITY, |n| n.0);
    if s.op == Operation::Clamp && (min > max || (s.min.is_none() && s.max.is_none())) {
        return Err("clamp needs a min and/or max, with min <= max".into());
    }
    let amount = match s.value {
        Some(n) => n.0,
        None if s.op == Operation::Clamp => 0.0,
        None => return Err("supply value in displayed units or a percentage for percent".into()),
    };
    let mut out = Vec::new();
    for (r, c) in sel.cells() {
        let v = map.value_at(image, r, c).ok_or_else(|| format!("no numeric value at [{r},{c}]"))?;
        let target = match s.op {
            Operation::Set => amount,
            Operation::Add => v + amount,
            Operation::Percent => v * (1.0 + amount / 100.0),
            Operation::Clamp => v.clamp(min, max),
            _ => unreachable!(),
        };
        if target != v {
            out.push((map.cell_offset(r, c), target));
        }
    }
    Ok(out)
}

// Axis and value patches are joined into one proposal by the core.
// A shared byte could alter a second field even if it has no patch of its own.
fn resample_layout(map: &MapDef) -> Result<(), String> {
    let mut occupied = map.cell_ranges();
    occupied.extend(map.axis_ranges(AxisDir::X));
    occupied.extend(map.axis_ranges(AxisDir::Y));
    occupied.sort_by_key(|r| r.start);
    if occupied.windows(2).any(|pair| pair[0].end > pair[1].start) {
        return Err("resampling requires non-overlapping cell and axis storage".into());
    }
    Ok(())
}

pub fn propose(map: &MapDef, image: &Image, base: &Image, step: &Value) -> Result<(Proposal, Value), String> {
    map.validate(image.len())?;
    map.check_writable()?;
    if base.len() != image.len() || map.potential {
        return Err("confirm the map definition and use the matching base image before editing".into());
    }
    let s = Step::parse(step, map)?;
    let sel = Selection::resolve(map, image, &s)?;
    let mut summary = json!({"op":step["op"], "selection":sel.summary(map,image),"unit":map.unit});
    // Include the operation that produced the preview without echoing
    // full breakpoint arrays or a potentially large list of locked cells.
    if let Some(limit) = s.max_movement {
        summary["movementLimit"] = json!(limit.0);
    }
    match s.op {
        Operation::Set | Operation::Add | Operation::Percent => summary["value"] = step["value"].clone(),
        Operation::Clamp => summary["limits"] = json!({"min":step["min"],"max":step["max"]}),
        Operation::Restore => summary["reference"] = step.get("reference").cloned().unwrap_or(json!("original")),
        Operation::Blend | Operation::Interpolate | Operation::Bilinear => {
            summary["along"] = step.get("along").cloned().unwrap_or(json!("both"));
            summary["spacing"] = step.get("spacing").cloned().unwrap_or(json!("axis"));
            summary["strength"] = json!(s.strength.map_or(1., |n| n.0));
            summary["lockedCells"] = json!(s.locked.as_ref().map_or(0, Vec::len));
            if s.op == Operation::Blend {
                summary["curve"] = step.get("curve").cloned().unwrap_or(json!("linear"));
            }
        }
        Operation::Smooth | Operation::Resample => {}
    }
    let mut requested = Vec::new();
    let proposal = match s.op {
        Operation::Restore => restore(map, image, base, sel, s.reference.unwrap_or(Reference::Original))?,
        Operation::Resample => {
            if s.x_values.is_none() && s.y_values.is_none() {
                return Err("resample needs xValues or yValues".into());
            }
            resample_layout(map)?;
            let values = |v: &Vec<Number>| v.iter().map(|n| n.0).collect::<Vec<_>>();
            let x = s.x_values.as_ref().map(values);
            let y = s.y_values.as_ref().map(values);
            let plan = maps::resample(map, image, x.as_deref(), y.as_deref())?;
            if !plan.x.iter().chain(&plan.y).all(|n| n.is_finite()) {
                return Err("resampling requires finite stored breakpoints".into());
            }
            requested = sel.cells().map(|(r, c)| (map.cell_offset(r, c), plan.values[r][c])).collect();
            let axis = |dir, new: &[f64]| map.axis_values(dir, image).iter().zip(new).filter(|(a, b)| a != b).count();
            summary["axisChanges"] = json!({"x":axis(AxisDir::X,&plan.x),"y":axis(AxisDir::Y,&plan.y),
                "changedBytes":plan.changed_axis_offsets().len(),"held":plan.held,"method":plan.method});
            plan.proposal(map, image)?
        }
        op => {
            requested = match op {
                Operation::Set | Operation::Add | Operation::Percent | Operation::Clamp => elementary(map, image, sel, &s)?,
                _ => shaping::shape(map, image, base, sel, &s)?,
            };
            // A zero-strength operation cannot rewrite a raw representation
            // on a non-unique conversion, including signed floating zero.
            if s.strength.is_some_and(|n| n.0 == 0.) {
                requested.clear();
            }
            map.propose_values(image, &requested, step["op"].as_str().unwrap_or("edit"))?
        }
    };
    if proposal.clamped != 0 {
        return Err(format!("{} value(s) would be clipped to storage", proposal.clamped));
    }
    if s.op != Operation::Resample {
        let touches = |range: std::ops::Range<usize>| {
            let i = proposal.patches.partition_point(|p| p.offset + p.after.len() <= range.start);
            proposal.patches[i..].iter().take_while(|p| p.offset < range.end).any(|p| {
                let from = range.start.saturating_sub(p.offset);
                let to = p.after.len().min(range.end - p.offset);
                p.before[from..to] != p.after[from..to]
            })
        };
        if map.axis_ranges(AxisDir::X).into_iter().chain(map.axis_ranges(AxisDir::Y)).any(touches) {
            return Err("a value change would also modify one of this map's axes".into());
        }
    }
    let stored = report::review(map, image, sel, &s, &proposal, requested, &mut summary)?;
    if s.op == Operation::Smooth {
        summary["smoothing"] = json!({
            "along": step["along"],
            "spacing":if s.spacing==Some(Spacing::Index) {"index"} else {"axis"},
            "passes":s.passes.unwrap_or(1),
            "strength":s.strength.map_or(1.,|n|n.0),
            "lockEdges":s.lock_edges.unwrap_or(true),
            "lockedCells":s.locked.as_ref().map_or(0,Vec::len),
            "reference":step.get("reference").cloned().unwrap_or(json!("absolute")),
            "maxSlopeChange":report::roughness(map,image,base,sel,&s,&stored),
        });
    }
    Ok((proposal, summary))
}

pub fn schema() -> Value {
    let number =
        json!({"oneOf":[{"type":"number"},{"type":"string","pattern":r"^[+-]?(?:[0-9]+(?:\.[0-9]*)?|\.[0-9]+)(?:[eE][+-]?[0-9]+)?$"}]});
    let pair = json!({"type":"array","items":{"type":"integer","minimum":0},"minItems":2,"maxItems":2});
    let physical = json!({"type":"object","additionalProperties":false,"required":["unit"],"anyOf":[{"required":["min"]},{"required":["max"]}],
        "properties":{"min":number,"max":number,"unit":{"type":"string","minLength":1}}});
    let array = json!({"type":"array","minItems":1,"maxItems":maps::MAX_CELLS,"items":number});
    json!({
        "type":"object","additionalProperties":false,"required":["op"],
        "description":"Select explicitly by cell [row,column], inclusive index ranges or physical x/y ranges with exact units. Omitted dimension spans the map. set/add/percent take value, clamp min and/or max, restore reference original or base. interpolate, blend and smooth require along. bilinear fixes four corners, blend fixes edges. resample takes complete xValues and/or yValues instead of a selection.",
        "properties":{
            "op":{"type":"string","enum":["set","add","percent","clamp","restore","interpolate","bilinear","blend","smooth","resample"]},
            "unit":{"type":"string","description":"Expected displayed unit of map values."},
            "cell":pair,"rows":pair,"columns":pair,"x":physical,"y":physical,
            "value":number,"min":number,"max":number,
            "along":{"type":"string","enum":["x","y","both"],"description":"X across columns or Y down rows. For both use blend, smooth or bilinear."},
            "spacing":{"type":"string","enum":["axis","index"],"default":"axis","description":"Index explicitly allows generated or irregular labels."},
            "curve":{"type":"string","enum":["linear","smoothstep"],"default":"linear"},
            "strength":{"description":"Blend fraction from 0 to 1 for each pass, defaults to 1.","oneOf":number["oneOf"]},
            "passes":{"type":"integer","minimum":1,"maximum":32,"default":1},
            "reference":{"type":"string","enum":["absolute","original","base"],"description":"Smooth values (absolute, default) or changes vs original or pre-draft base. Restore defaults to original."},
            "locked":{"type":"array","items":pair,"maxItems":maps::MAX_CELLS,"uniqueItems":true,
                "description":"Selected [row,column] cells whose original bytes stay fixed during this step. They can still be read as neighbours."},
            "lockEdges":{"type":"boolean","default":true,"description":"Keep the endpoints or perimeter fixed when smoothing."},
            "maxMovement":{"description":"Reject stored movement of any cell above this nonnegative amount in displayed units.","oneOf":number["oneOf"]},
            "xValues":array,"yValues":array
        }
    })
}
