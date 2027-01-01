//! Read-only chains of existing definitions. Resolve maps afresh on every
//! evaluation. There is no edit target, proposal, or mutable image here.
use super::MapWindow;
use eframe::egui::{self, Ui};
use le_core::{
    Image,
    expr::{Expr, Var, typed},
    maps::{AxisDir, AxisSource, MapDef},
    project::Project,
};
use le_telemetry::Point;

type Key = (String, String);

struct Step {
    key: Key,
    inputs: [String; 2],
    linked: AxisDir,
    expression: String,
    result_unit: String,
}

impl Step {
    fn new(pack: &str, map: &MapDef) -> Self {
        Self {
            key: (pack.into(), map.map_id.clone()),
            inputs: Default::default(),
            linked: if map.columns > 1 { AxisDir::X } else { AxisDir::Y },
            expression: "x".into(),
            result_unit: String::new(),
        }
    }
}

pub(super) struct Flow {
    steps: Vec<Step>,
    trace: bool,
    search: String,
}

impl Flow {
    pub(super) fn new(pack: &str, map: &MapDef) -> Self {
        Self { steps: vec![Step::new(pack, map)], trace: false, search: String::new() }
    }
}

struct ResultRow {
    inputs: [f64; 2],
    // Calculated intermediate before unit conversion into the linked axis.
    intermediate: Option<(f64, String)>,
    cells: Vec<(usize, usize, f64, f64)>,
    value: f64,
}

fn quantity(unit: &str) -> &str {
    if unit.trim().is_empty() { "unlabelled" } else { unit.trim() }
}

fn axis_unit(map: &MapDef, dir: AxisDir) -> &str {
    if matches!(map.axis(dir).source, AxisSource::Index) { "index" } else { map.axis(dir).unit.trim() }
}

fn axis_label(map: &MapDef, dir: AxisDir) -> String {
    let a = map.axis(dir);
    format!("{} {} ({})", dir.label(), a.name.trim(), quantity(axis_unit(map, dir)))
}

fn manual(text: &str, dir: AxisDir) -> Result<f64, String> {
    text.trim()
        .replace(',', ".")
        .parse::<f64>()
        .ok()
        .filter(|v| v.is_finite())
        .ok_or_else(|| format!("Enter a finite {} input.", dir.label()))
}

fn calculate(step: &Step, previous: f64, from: &str, to: &str) -> Result<(f64, String, f64), String> {
    let formula = typed(step.expression.trim());
    let value = Expr::parse(&formula, Var::X)?.eval(previous);
    if !value.is_finite() {
        return Err("The intermediate calculation has no finite result.".into());
    }
    let unit = if step.result_unit.trim().is_empty() { from.trim() } else { step.result_unit.trim() };
    if unit.is_empty() || to.is_empty() {
        return Err("The link needs labelled units for its result and destination axis.".into());
    }
    if formula == "x" && unit != from.trim() {
        return Err("The identity formula retains the preceding output unit. Clear the result unit for automatic conversion.".into());
    }
    let (factor, offset) =
        le_telemetry::conversion(unit, to).ok_or_else(|| format!("Cannot convert the intermediate result from {unit} to {to}."))?;
    let input = factor * value + offset;
    if !input.is_finite() {
        return Err("The converted input is outside the numeric range.".into());
    }
    Ok((value, unit.into(), input))
}

fn weights(axis: &[f64], input: f64, dir: AxisDir) -> Result<Vec<(usize, f64)>, String> {
    if axis.is_empty()
        || !axis.iter().all(|v| v.is_finite())
        || !(axis.windows(2).all(|p| p[0] < p[1]) || axis.windows(2).all(|p| p[0] > p[1]))
    {
        return Err(format!("{} needs finite breakpoints in strict order.", dir.label()));
    }
    if axis.len() == 1 {
        return Ok(vec![(0, 1.)]);
    }
    let (a, b) = (axis[0], axis[axis.len() - 1]);
    if !input.is_finite() || input < a.min(b) || input > a.max(b) {
        return Err(format!("{} input {input} is outside {}…{}.", dir.label(), a.min(b), a.max(b)));
    }
    let hi = axis.partition_point(|&v| if a < b { v < input } else { v > input });
    if axis[hi] == input {
        return Ok(vec![(hi, 1.)]);
    }
    let span = axis[hi] - axis[hi - 1];
    let fraction = (input - axis[hi - 1]) / span;
    if !span.is_finite() || !fraction.is_finite() {
        return Err("Axis spacing exceeds the numeric range.".into());
    }
    Ok(vec![(hi - 1, 1. - fraction), (hi, fraction)])
}

fn trace_input(axis: &[f64], index: f64) -> Result<f64, String> {
    if !index.is_finite() || index < 0. || index > axis.len().saturating_sub(1) as f64 {
        return Err("The logged point falls outside this map.".into());
    }
    let i = index as usize;
    let first = *axis.get(i).ok_or("Missing logged coordinate.")?;
    let next = axis.get(i + 1).copied().unwrap_or(first);
    Ok(first + (next - first) * index.fract())
}

fn lookup(step: &Step, map: &MapDef, image: &Image, upstream: Option<(f64, &str)>, trace: Option<Point>) -> Result<ResultRow, String> {
    if map.potential {
        return Err("Confirm the map before linking it.".into());
    }
    let axes = [map.axis_values(AxisDir::X, image), map.axis_values(AxisDir::Y, image)];
    let mut inputs = [0.; 2];
    let mut intermediate = None;
    for (i, dir) in [AxisDir::X, AxisDir::Y].into_iter().enumerate() {
        if axes[i].len() == 1 {
            if upstream.is_some() && step.linked == dir {
                return Err("The linked axis has only one point.".into());
            }
            inputs[i] = axes[i][0];
        } else if let Some((previous, unit)) = upstream.filter(|_| step.linked == dir) {
            let (result, result_unit, input) = calculate(step, previous, unit, axis_unit(map, dir))?;
            intermediate = Some((result, result_unit));
            inputs[i] = input;
        } else if let Some(point) = trace {
            inputs[i] = trace_input(&axes[i], if i == 0 { point.col } else { point.row })?;
        } else {
            inputs[i] = manual(&step.inputs[i], dir)?;
        }
    }
    let xs = weights(&axes[0], inputs[0], AxisDir::X)?;
    let ys = weights(&axes[1], inputs[1], AxisDir::Y)?;
    let mut value = 0.;
    let mut cells = Vec::new();
    for (r, ry) in ys {
        for &(c, cx) in &xs {
            let v = map.value_at(image, r, c).ok_or_else(|| format!("Missing value at R{} C{}.", r + 1, c + 1))?;
            let weight = ry * cx;
            value += v * weight;
            cells.push((r, c, v, weight));
        }
    }
    if !value.is_finite() {
        return Err("The lookup has no finite result.".into());
    }
    Ok(ResultRow { inputs, intermediate, cells, value })
}

fn evaluate(flow: &Flow, maps: &[Option<&MapDef>], image: &Image, trace: Option<Point>) -> (Vec<ResultRow>, Option<String>) {
    let mut rows: Vec<ResultRow> = vec![];
    for (i, step) in flow.steps.iter().enumerate() {
        let result = (|| {
            if flow.steps[..i].iter().any(|s| s.key == step.key) {
                return Err("Cycle detected. Remove the repeated map.".into());
            }
            let map = maps.get(i).copied().flatten().ok_or("The selected map is no longer available.")?;
            let point = if i == 0 && flow.trace { Some(trace.ok_or("No live logged point is visible.")?) } else { None };
            let upstream = rows.last().map(|r| (r.value, maps[i - 1].unwrap().unit.as_str()));
            lookup(step, map, image, upstream, point)
        })();
        match result {
            Ok(row) => rows.push(row),
            Err(e) => return (rows, Some(format!("Step {} · {e}", i + 1))),
        }
    }
    (rows, None)
}

fn step_controls(ui: &mut Ui, step: &mut Step, map: &MapDef, first: bool, trace: bool) {
    if !first {
        ui.horizontal_wrapped(|ui| {
            ui.label("Feed");
            for dir in [AxisDir::X, AxisDir::Y] {
                if map.axis_len(dir) > 1 {
                    ui.selectable_value(&mut step.linked, dir, dir.label());
                }
            }
            ui.label("x = prior output");
            ui.add(egui::TextEdit::singleline(&mut step.expression).desired_width(110.).hint_text("e.g. x * 1.1"));
            ui.label("Result unit");
            ui.add(egui::TextEdit::singleline(&mut step.result_unit).desired_width(80.).hint_text("inherited")).on_hover_text(
                "Leave blank for automatic conversion. Supply the calculated unit only when the formula changes the quantity.",
            );
        });
    }
    ui.horizontal_wrapped(|ui| {
        for (i, dir) in [AxisDir::X, AxisDir::Y].into_iter().enumerate() {
            if map.axis_len(dir) == 1 {
                continue;
            }
            let label = ui.label(axis_label(map, dir));
            if !first && dir == step.linked {
                ui.weak("calculated");
            } else if first && trace {
                ui.weak("logged");
            } else {
                ui.add(egui::TextEdit::singleline(&mut step.inputs[i]).desired_width(80.).hint_text("required")).labelled_by(label.id);
            }
        }
    });
}

fn result(ui: &mut Ui, map: &MapDef, row: &ResultRow, final_row: bool) {
    let mut text = String::new();
    if let Some((value, unit)) = &row.intermediate {
        text.push_str(&format!("Intermediate {value} {unit}   ·   "));
    }
    for (i, dir) in [AxisDir::X, AxisDir::Y].into_iter().enumerate() {
        if map.axis_len(dir) > 1 {
            text.push_str(&format!("{} {} {}   ", dir.label(), row.inputs[i], quantity(axis_unit(map, dir))));
        }
    }
    let label = if final_row { "Final" } else { "Output" };
    ui.strong(format!("{text}  ·  {label} {} {}", row.value, quantity(&map.unit)));
    let cells: Vec<_> = row.cells.iter().map(|&(r, c, v, w)| format!("R{} C{}  {v} x {:.2}%", r + 1, c + 1, w * 100.)).collect();
    ui.monospace(cells.join("   +   "));
}

pub(super) fn panel(ui: &mut Ui, map: &MapDef, win: &mut MapWindow, project: &Project, image: &Image) -> bool {
    let Some(flow) = &mut win.flow else { return false };
    let mut close = false;
    let trace = win.analysis.visible().and_then(|trace| trace.sample.point);
    let panel = egui::Frame::group(ui.style()).show(ui, |ui| {
        ui.horizontal_wrapped(|ui| {
            ui.strong("Map chain · read only");
            ui.checkbox(&mut flow.trace, "Use visible log point");
            close = ui.small_button("Close chain").clicked();
        });
        let mut added = None;
        let mut remove = false;
        ui.horizontal_wrapped(|ui| {
            egui::ComboBox::from_id_salt("flow-add").selected_text("Add lookup…").show_ui(ui, |ui| {
                ui.add(egui::TextEdit::singleline(&mut flow.search).hint_text("Search maps"));
                let needle = flow.search.to_lowercase();
                for (pack, enabled) in project.pack_list() {
                    if !enabled {
                        continue;
                    }
                    for m in &pack.maps {
                        if m.element_id != map.element_id || m.potential || m.cells() == 1 {
                            continue;
                        }
                        let title = format!("{} · {} · {:X}", pack.name, m.name, m.address);
                        if !title.to_lowercase().contains(&needle) {
                            continue;
                        }
                        if ui.selectable_label(false, title).clicked() {
                            added = Some(Step::new(&pack.pack_id, m));
                        }
                    }
                }
            });
            remove = ui.add_enabled(flow.steps.len() > 1, egui::Button::new("Remove last")).clicked();
        });
        if remove {
            flow.steps.pop();
        }
        if let Some(step) = added {
            flow.steps.push(step);
            flow.search.clear();
        }
        let maps: Vec<_> = flow
            .steps
            .iter()
            .enumerate()
            .map(|(i, step)| {
                if i == 0 {
                    Some(map)
                } else {
                    project
                        .pack_list()
                        .find(|(p, enabled)| *enabled && p.pack_id == step.key.0)
                        .and_then(|(pack, _)| pack.map(&step.key.1))
                        .filter(|m| m.element_id == map.element_id && !m.potential)
                }
            })
            .collect();
        egui::ScrollArea::vertical().id_salt("flow-body").max_height(220.).show(ui, |ui| {
            for (i, step) in flow.steps.iter_mut().enumerate() {
                let Some(m) = maps[i] else {
                    continue;
                };
                ui.push_id(i, |ui| {
                    ui.strong(format!("{} · {} · {:X} · {}", i + 1, m.name, m.address, quantity(&m.unit)));
                    step_controls(ui, step, m, i == 0, flow.trace);
                });
            }
            ui.separator();
            let (rows, error) = evaluate(flow, &maps, image, trace);
            for (i, row) in rows.iter().enumerate() {
                ui.label(format!("{} · {}", i + 1, maps[i].unwrap().name));
                result(ui, maps[i].unwrap(), row, i + 1 == flow.steps.len());
            }
            if let Some(e) = error {
                ui.colored_label(ui.visuals().warn_fg_color, e);
            }
        });
    });
    if close {
        win.flow = None;
    }
    close || (panel.response.contains_pointer() && ui.input(|i| i.pointer.any_pressed()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use le_core::DataMode;

    fn example() -> (Flow, MapDef, MapDef, Image) {
        let mut first = MapDef::new("First", "e", 0, 2, 2, DataMode::U8);
        first.x_axis.source = AxisSource::Fixed { values: vec![0., 10.] };
        first.y_axis.source = AxisSource::Fixed { values: vec![20., 0.] };
        first.x_axis.unit = "s".into();
        first.y_axis.unit = "%".into();
        first.unit = "kPa".into();
        let mut second = MapDef::new("Second", "e", 4, 2, 1, DataMode::U8);
        second.x_axis.source = AxisSource::Fixed { values: vec![0., 100.] };
        second.x_axis.unit = "kPa".into();
        second.unit = "s".into();
        let mut flow = Flow::new("p", &first);
        flow.steps[0].inputs = ["5".into(), "10".into()];
        let mut step = Step::new("p", &second);
        step.expression = "x * 2".into();
        flow.steps.push(step);
        (flow, first, second, Image::new(vec![10, 20, 30, 40, 5, 15]))
    }

    #[test]
    fn known_map_chain_reports_weights_intermediate_and_output_without_writes() {
        let (mut flow, a, b, image) = example();
        let maps = [Some(&a), Some(&b)];
        let (rows, error) = evaluate(&flow, &maps, &image, None);
        assert!(error.is_none(), "{error:?}");
        assert_eq!(rows[0].cells.len(), 4);
        assert_eq!(rows[0].value, 25.);
        assert_eq!(rows[1].intermediate, Some((50., "kPa".into())));
        assert_eq!(rows[1].value, 10.);
        flow.trace = true;
        let log = Point { col: 0.5, row: 0.5, value: 0. };
        let (rows, error) = evaluate(&flow, &maps, &image, Some(log));
        assert!(error.is_none());
        assert_eq!(rows[0].inputs, [5., 10.]);
        assert_eq!(rows[1].value, 10.);
        assert_eq!(image.data(), [10, 20, 30, 40, 5, 15]);
    }

    #[test]
    fn map_chain_stops_at_the_first_missing_invalid_or_cyclic_link() {
        let (mut flow, a, b, image) = example();
        let maps = [Some(&a), Some(&b)];
        let problem = |flow: &Flow| evaluate(flow, &maps, &image, None).1.unwrap();
        flow.trace = true;
        assert!(problem(&flow).contains("logged point"));
        flow.trace = false;
        flow.steps[0].inputs[0].clear();
        assert!(problem(&flow).contains("finite X"));
        flow.steps[0].inputs[0] = "12".into();
        assert!(problem(&flow).contains("outside"));
        flow.steps[0].inputs[0] = "2".into();
        flow.steps[1].result_unit = "s".into();
        assert!(problem(&flow).contains("Cannot convert"));
        flow.steps[1].result_unit.clear();
        flow.steps[1].expression = "x / 0".into();
        assert!(problem(&flow).contains("finite"));
        flow.steps[1].key = flow.steps[0].key.clone();
        assert!(problem(&flow).contains("Cycle"));
    }
}
