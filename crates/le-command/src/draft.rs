//! Compose on a scratch image, then diff ONCE against the initial working bytes.
use super::*;
use le_core::{
    edit::Patch,
    maps::{AxisDir, batch},
};
use serde::Deserialize;
use std::collections::BTreeSet;

pub(super) struct Draft {
    pub summary: Value,
    pub changes: Vec<Value>,
    pub request: Value,
    pub proposal: Proposal,
    created: Instant,
}
impl Draft {
    pub fn expired(&self) -> bool {
        self.created.elapsed() >= Duration::from_secs(900)
    }
}

#[derive(Default, Deserialize)]
#[serde(default, rename_all = "camelCase", deny_unknown_fields)]
struct Constraints {
    max_changed_cells: Option<usize>,
    allow_clipping: bool,
    change_axes: bool,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Request {
    map: Option<String>,
    steps: Vec<Value>,
    #[serde(default)]
    require: Constraints,
}

fn checked<'a>(ws: &Workspace<'a>, i: usize) -> Result<&'a MapDef, String> {
    let map = &ws.maps[i].map;
    if map.element_id != ws.element {
        return Err("Wrong image element".into());
    }
    map.validate(ws.image.len())?;
    if let Some(reason) = blocked(map) {
        return Err(reason);
    }
    Ok(map)
}

fn step(ws: &Workspace<'_>, image: &Image, map: &MapDef, step: &Value) -> Result<(Proposal, Value), String> {
    if step["op"] == "copyVersion" {
        let mut input = step.clone();
        let fields = input.as_object_mut().unwrap();
        let id = fields.remove("version").ok_or("Supply a saved version ID")?;
        if fields.contains_key("reference") {
            return Err("Use version only for copyVersion".into());
        }
        let saved = ws.saved(id.as_str().ok_or("Supply a saved version ID")?)?;
        input["op"] = json!("restore");
        input["reference"] = json!("base");
        let (p, mut report) = ops::propose(map, image, &saved, &input)?;
        report["reference"] = id;
        report["sourceSha256"] = json!(hash(saved.data()));
        return Ok((p, report));
    }
    if step["op"] != "copy" {
        return ops::propose(map, image, ws.image, step);
    }
    if step.as_object().unwrap().keys().any(|k| k != "op" && k != "from") {
        return Err("Copy accepts a source handle in from and replaces the full compatible table.".into());
    }
    let source = checked(ws, resolve(ws, step["from"].as_str().ok_or("Specify a source map handle")?)?)?;
    let proposal = batch::Preview::compare(source, map, image)?.proposal(map, image, |_| true)?;
    let report = json!({"from":step["from"],"changedCells":proposal.cells});
    Ok((proposal, report))
}

pub(super) fn plan(ws: &Workspace<'_>, ctx: &str, request: Value) -> Result<Draft, String> {
    let req: Request = serde_json::from_value(request.clone()).map_err(|e| e.to_string())?;
    if !(1..=32).contains(&req.steps.len()) {
        return Err("Supply 1 to 32 ordered steps".into());
    }
    if req.require.allow_clipping {
        return Err("Clipping is refused. Use an explicit clamp step.".into());
    }
    if let Some(m) = &req.map {
        resolve(ws, m)?;
    }
    let mut image = Image::with_baseline(ws.image.baseline().to_vec(), ws.image.data().to_vec()).unwrap();
    let mut targets = BTreeSet::new();
    let mut steps = vec![];
    let mut warnings = vec![];
    let mut axes = false;
    for (index, mut input) in req.steps.into_iter().enumerate() {
        let name = input.as_object_mut().ok_or("Each step must be an object")?.remove("map");
        let name = match &name {
            Some(v) => v.as_str().ok_or("Invalid map handle")?,
            None => req.map.as_deref().ok_or("Choose a map for each step")?,
        };
        let i = resolve(ws, name)?;
        let map = checked(ws, i)?;
        if targets.insert(i) {
            for &other in &targets {
                if other != i && le_core::maps::overlap(map, &ws.maps[other].map).is_some() {
                    return Err(format!("{} and {} have overlapping definitions. Choose one interpretation.", name, handle(other)));
                }
            }
        }
        if input["op"] == "resample" {
            if !req.require.change_axes || request["steps"].as_array().unwrap().len() != 1 {
                return Err("Resampling requires a separate single step and require.changeAxes=true".into());
            }
            axes = true;
        }
        let (p, mut summary) = step(ws, &image, map, &input).map_err(|e| format!("Step {index} on {name}: {e}"))?;
        if p.clamped > 0 {
            return Err(format!("Step {index} would clip {} cells", p.clamped));
        }
        for patch in p.patches {
            if !image.write(patch.offset, &patch.after) {
                return Err("Proposal exceeds the image".into());
            }
        }
        summary["map"] = json!(name);
        summary["op"] = input["op"].clone();
        summary["index"] = json!(index);
        if let Some(issues) = summary.get("checks").and_then(Value::as_object) {
            for (key, v) in issues {
                if v["status"] == "failed" {
                    warnings.push(format!("{name} step {index}: {key} = {v}"));
                }
            }
        }
        steps.push(summary);
    }
    let mut changes = vec![];
    let mut maps = vec![];
    let limit = req.require.max_changed_cells.unwrap_or(65536).min(65536);
    for &i in &targets {
        let map = &ws.maps[i].map;
        let initial = changes.len();
        let mut max_delta = 0f64;
        for row in 0..map.rows as usize {
            for column in 0..map.columns as usize {
                let before = map.raw_at(ws.image, row, column).ok_or("Invalid cell")?;
                let after = map.raw_at(&image, row, column).ok_or("Invalid result")?;
                if before == after {
                    continue;
                }
                if changes.len() >= limit {
                    return Err(format!("Draft exceeds the {limit} cell limit. Narrow the selection."));
                }
                let value = map.value_of(after);
                if !value.is_finite() || !map.bounds.contains(value) {
                    return Err(format!("Invalid stored value for {} row {row} column {column}", handle(i)));
                }
                let delta = value - map.value_of(before);
                max_delta = max_delta.max(delta.abs());
                changes.push(json!({"map":handle(i),"row":row,"column":column,"before":map.value_of(before),"after":value,
                    "original":map.original_at(ws.image,row,column),"rawBefore":before,"rawAfter":after,"delta":delta}));
            }
        }
        let mut points = 0;
        if axes {
            for (dir, name) in [(AxisDir::X, "x"), (AxisDir::Y, "y")] {
                let old = map.axis_values(dir, ws.image);
                let new = map.axis_values(dir, &image);
                for (index, (a, b)) in old.iter().zip(&new).enumerate() {
                    if a != b {
                        if changes.len() >= limit {
                            return Err("Draft exceeds the change limit including breakpoints".into());
                        }
                        points += 1;
                        changes.push(json!({"map":handle(i),"axis":name,"index":index,"before":a,"after":b}));
                    }
                }
            }
        }
        maps.push(json!({"map":handle(i),"name":map.name,"unit":map.unit,"symbol":map.symbol,
            "bank":map.evidence.as_ref().and_then(|e|e.bank.as_deref()),"packName":ws.maps[i].pack_name,
            "byteOffset":map.address,"changedCells":changes.len()-initial-points,"changedBreakpoints":points,"maxAbsDelta":max_delta}));
    }
    let patches = diff(ws.image.data(), image.data());
    let changed: usize = patches.iter().map(|p| p.after.len()).sum();
    if changed > 0 {
        check_aliases(ws, &image, &targets, &patches, axes)?;
    }
    let proposal = Proposal {
        label: format!("Agent edit · {} steps on {} maps", steps.len(), targets.len()),
        patches,
        cells: changes.len(),
        clamped: 0,
        merge_key: None,
    };
    let token = (!proposal.is_empty()).then(|| uuid::Uuid::new_v4().to_string());
    let page = changes.len().min(12);
    let summary = json!({"context":ctx,"token":token,"approved":false,"expiresInSeconds":900,"applied":false,
        "steps":steps,"maps":maps,"changedCells":changes.len(),"changedBytes":changed,"sha256":hash(image.data()),
        "changes":&changes[..page],"nextOffset":(page<changes.len()).then_some(page),"warnings":warnings,
        "checksum":"not checked","approvalRequired":token.is_some()});
    Ok(Draft { summary, changes, request, proposal, created: Instant::now() })
}

fn diff(before: &[u8], after: &[u8]) -> Vec<Patch> {
    let mut result = vec![];
    let mut i = 0;
    while i < before.len() {
        if before[i] == after[i] {
            i += 1;
            continue;
        }
        let start = i;
        while i < before.len() && before[i] != after[i] {
            i += 1;
        }
        result.push(Patch { offset: start, before: before[start..i].to_vec(), after: after[start..i].to_vec() });
    }
    result
}

// Check actual decoded fields, including partially overlapping axes and adjacent
// bits in a word. A changed breakpoint cannot silently alter a second map.
fn check_aliases(ws: &Workspace<'_>, image: &Image, targets: &BTreeSet<usize>, patches: &[Patch], axes: bool) -> Result<(), String> {
    let touches = |range: std::ops::Range<usize>| {
        let index = patches.partition_point(|p| p.offset + p.after.len() <= range.start);
        patches.get(index).is_some_and(|p| p.offset < range.end)
    };
    let mut consumers = vec![];
    for (i, entry) in ws.maps.iter().enumerate() {
        let m = &entry.map;
        if m.element_id != ws.element {
            continue;
        }
        if !targets.contains(&i)
            && touches(m.extent())
            && (0..m.rows as usize).any(|r| (0..m.columns as usize).any(|c| m.raw_at(ws.image, r, c) != m.raw_at(image, r, c)))
        {
            consumers.push(format!("{} {} (values)", handle(i), m.name));
        }
        for (dir, label) in [(AxisDir::X, "X"), (AxisDir::Y, "Y")] {
            if (!axes || !targets.contains(&i)) && m.axis_ranges(dir).into_iter().any(touches) {
                consumers.push(format!("{} {} ({label} axis)", handle(i), m.name));
            }
        }
    }
    if consumers.is_empty() {
        Ok(())
    } else {
        Err(format!(
            "Edit blocked. {} other storage users affected: {}",
            consumers.len(),
            consumers.iter().take(20).cloned().collect::<Vec<_>>().join(", ")
        ))
    }
}
