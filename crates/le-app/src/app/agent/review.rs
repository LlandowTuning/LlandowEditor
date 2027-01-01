//! Show the engine's complete list of stored changes, not just the first MCP page.
use super::Link;
use eframe::egui;
use le_core::{
    Image,
    maps::{AxisDir, AxisSource, MapDef},
    project::Project,
};
use le_ui::dialog;
use serde_json::Value;

#[derive(PartialEq)]
enum Action {
    Approve,
    Discard,
    None,
}

impl Link {
    pub(super) fn review(&mut self, ui: &mut egui::Ui, project: &Project, image: &Image) {
        let Some(summary) = self.session.review() else { return };
        let Some(token) = summary["token"].as_str() else { return };
        let approved = summary["approved"] == true;
        // A replacement draft gets new widget IDs, even between pointer down/up.
        let action = ui.push_id(token, |ui| {
            summary_ui(ui, summary);
            inspect(ui, project, image, summary, self.session.changes());
            if approved {
                ui.label("Approved. The client can apply this exact preview once. Discard to withdraw approval.");
            } else {
                ui.label("Approval lets the client apply this preview to the working copy in one undo step. Checksums will remain unchecked.");
            }
            dialog::actions(ui, |ui| {
                if dialog::secondary(ui, "Discard preview", true).clicked() {
                    Action::Discard
                } else if !approved && dialog::primary(ui, "Approve preview", self.allow_edits).clicked() {
                    Action::Approve
                } else {
                    Action::None
                }
            }).inner
        }).inner;
        match action {
            Action::Discard => self.discard("Preview discarded."),
            Action::Approve => {
                let token = token.to_owned();
                if !self.session.approve(&token) {
                    self.discard("Preview expired. Request another preview.");
                }
            }
            Action::None => {}
        }
    }
}

fn text(v: &Value) -> &str {
    v.as_str().unwrap_or("—")
}

#[derive(Clone, Default)]
struct View {
    map: usize,
    row: Option<usize>,
    delta: bool,
    cells: bool,
}

fn inspect(ui: &mut egui::Ui, project: &Project, image: &Image, summary: &Value, changes: &[Value]) {
    let Some(targets) = summary["maps"].as_array().filter(|m| !m.is_empty()) else { return changes_ui(ui, changes) };
    let id = ui.make_persistent_id("agent-profile");
    let mut view = ui.data_mut(|d| d.get_temp::<View>(id)).unwrap_or_default();
    ui.horizontal_wrapped(|ui| {
        ui.selectable_value(&mut view.cells, false, "Profile");
        ui.selectable_value(&mut view.cells, true, "All changes");
        if targets.len() > 1 && !view.cells {
            egui::ComboBox::new("target", "Map").selected_text(text(&targets[view.map]["map"])).show_ui(ui, |ui| {
                for (i, target) in targets.iter().enumerate() {
                    if ui.selectable_value(&mut view.map, i, text(&target["map"])).changed() {
                        view.row = None;
                    }
                }
            });
        }
    });
    let target = &targets[view.map];
    let handle = text(&target["map"]);
    let map = handle
        .strip_prefix('m')
        .and_then(|s| s.parse::<usize>().ok())
        .and_then(|n| n.checked_sub(1))
        .and_then(|index| super::definitions(project, &project.active_element().element_id).nth(index))
        .map(|(_, m)| m)
        .filter(|m| m.name == target["name"] && m.cells() > 1);
    if !view.cells
        && let Some(map) = map
    {
        let row = view.row.get_or_insert_with(|| {
            changes.iter().find(|c| c["map"] == handle && c["row"].is_number()).and_then(|c| c["row"].as_u64()).unwrap_or(0) as usize
        });
        ui.horizontal_wrapped(|ui| {
            if map.columns > 1 && map.rows > 1 {
                let label = ui.label("Row");
                ui.add(crate::spin::Spin::new(row).range(0..=map.rows as usize - 1)).labelled_by(label.id);
                if !matches!(map.y_axis.source, AxisSource::Index)
                    && let Some(y) = map.axis_values(AxisDir::Y, image).get(*row).filter(|n| n.is_finite())
                {
                    ui.label(format!("{} {y} {}", map.y_axis.name, map.y_axis.unit));
                }
            }
            ui.checkbox(&mut view.delta, "Difference from Original");
        });
        if let Some(values) = profile(map, image, handle, changes, *row) {
            plot(ui, map, image, &values, view.delta);
        } else {
            ui.weak("No continuous profile available. Inspect the stored changes.");
            changes_ui(ui, changes);
        }
    } else {
        changes_ui(ui, changes);
    }
    ui.data_mut(|d| d.insert_temp(id, view));
}

/// Logical order is the editor's order even for a reversed or strided table.
/// A column curve runs down Y. Leave unedited points in place as anchors.
pub(super) fn profile(map: &MapDef, image: &Image, handle: &str, changes: &[Value], row: usize) -> Option<Vec<[f64; 3]>> {
    let column = map.columns == 1;
    let n = if column { map.rows } else { map.columns } as usize;
    if n > 8192 || row >= map.rows as usize || map.bits.is_some() || map.value_table.is_some() || !map.value_texts.is_empty() {
        return None;
    }
    let mut values = Vec::with_capacity(n);
    for i in 0..n {
        let (r, c) = if column { (i, 0) } else { (row, i) };
        let before = map.value_at(image, r, c)?;
        let original =
            image.read_original(map.cell_offset(r, c), map.storage).map(|word| map.value_of(map.field(word))).filter(|v| v.is_finite())?;
        values.push([original, before, before]);
    }
    for change in changes.iter().filter(|c| c["map"] == handle && c.get("axis").is_none()) {
        let r = change["row"].as_u64()? as usize;
        if !column && r != row {
            continue;
        }
        let i = if column { r } else { change["column"].as_u64()? as usize };
        let point = values.get_mut(i)?;
        if point[1] != change["before"].as_f64()? {
            return None;
        }
        point[2] = change["after"].as_f64()?;
    }
    Some(values)
}

fn plot(ui: &mut egui::Ui, map: &MapDef, image: &Image, values: &[[f64; 3]], delta: bool) {
    use egui::{Align2, FontId, Sense, Shape, Stroke, pos2, vec2};
    let p = crate::theme::pal();
    let dir = if map.columns == 1 { AxisDir::Y } else { AxisDir::X };
    let axis = map.axis(dir);
    let coords = map.axis_values(dir, image);
    let colors = [p.muted, ui.visuals().warn_fg_color, p.accent];
    ui.horizontal_wrapped(|ui| {
        for (label, color) in ["Original", "Before", "Stored"].into_iter().zip(colors) {
            ui.colored_label(color, format!("━ {label}"));
        }
        ui.weak(format!("{} index  ·  {}", dir.label(), map.unit));
    });
    let value = |v: &[f64; 3], i: usize| if delta { v[i] - v[0] } else { v[i] };
    let mut lo = f64::INFINITY;
    let mut hi = f64::NEG_INFINITY;
    for v in values {
        for k in 0..3 {
            lo = lo.min(value(v, k));
            hi = hi.max(value(v, k));
        }
    }
    if !(hi - lo).is_finite() {
        return;
    }
    let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), 112.), Sense::hover());
    let painter = ui.painter_at(rect);
    let area = rect.shrink2(vec2(9., 12.));
    let x = |i: usize| area.left() + area.width() * i as f32 / (values.len() - 1) as f32;
    let y = |v: f64| if hi == lo { area.center().y } else { area.bottom() - area.height() * ((v - lo) / (hi - lo)) as f32 };
    painter.rect_filled(rect, 4., p.surface);
    for k in 0..=4 {
        painter.hline(area.x_range(), area.top() + k as f32 * area.height() / 4., Stroke::new(1., p.line));
    }
    for (k, color) in colors.into_iter().enumerate() {
        let points = values.iter().enumerate().map(|(i, v)| pos2(x(i), y(value(v, k)))).collect();
        painter.add(Shape::line(points, Stroke::new([3.5, 2.5, 1.5][k], color)));
    }
    for (i, v) in values.iter().enumerate().filter(|(_, v)| v[1] != v[2]) {
        painter.circle_filled(pos2(x(i), y(value(v, 2))), 2.8, p.accent);
    }
    for (pt, align, num) in [(rect.left_top(), Align2::LEFT_TOP, hi), (rect.left_bottom(), Align2::LEFT_BOTTOM, lo)] {
        painter.text(pt, align, format!("{num:.3}"), FontId::monospace(10.), p.muted);
    }
    if let Some(pos) = response.hover_pos() {
        let i = (((pos.x - area.left()) / area.width()).clamp(0., 1.) * (values.len() - 1) as f32).round() as usize;
        painter.vline(x(i), area.y_range(), Stroke::new(1., p.ink));
        let mut tip = format!("{} index {i}", dir.label());
        if !matches!(axis.source, AxisSource::Index)
            && let Some(c) = coords.get(i).filter(|c| c.is_finite())
        {
            tip.push_str(&format!("   ·   working {} {c} {}", axis.name, axis.unit));
        }
        let [a, b, c] = values[i];
        response.on_hover_text(format!("{tip}\nOriginal {a}   ·   Before {b}   ·   Stored {c} {}", map.unit));
    }
}

fn summary_ui(ui: &mut egui::Ui, summary: &Value) {
    dialog::heading(ui, &format!("Review {} changes  ·  {} bytes", summary["changedCells"], summary["changedBytes"]));
    for map in summary["maps"].as_array().into_iter().flatten() {
        let label =
            format!("{}    {}    {}    ·    {} cells", text(&map["map"]), text(&map["name"]), text(&map["unit"]), map["changedCells"]);
        ui.label(label);
        let mut source = text(&map["packName"]).to_owned();
        if let Some(symbol) = map["symbol"].as_str().filter(|s| !s.is_empty()) {
            source.push_str(&format!("    ·    {symbol}"));
        }
        if let Some(bank) = map["bank"].as_str().filter(|s| !s.is_empty()) {
            source.push_str(&format!("    ·    Bank {bank}"));
        }
        if let Some(at) = map["byteOffset"].as_u64() {
            source.push_str(&format!("    ·    0x{at:X}"));
        }
        ui.weak(source);
        if let Some(count) = map["changedBreakpoints"].as_u64().filter(|n| *n != 0) {
            ui.colored_label(ui.visuals().warn_fg_color, format!("This changes {count} axis breakpoints."));
        }
    }
    for warning in summary["warnings"].as_array().into_iter().flatten() {
        ui.colored_label(ui.visuals().warn_fg_color, text(warning));
    }
    for step in summary["steps"].as_array().into_iter().flatten() {
        let mut label = format!("{}    {}", text(&step["map"]), text(&step["op"]));
        if let Some(s) = step.get("selection") {
            label.push_str(&format!("    rows {}    columns {}", s["rows"], s["columns"]));
        }
        if let Some(n) = step["roundedCells"].as_u64().filter(|n| *n > 0) {
            label.push_str(&format!("    ·    {n} rounded"));
        }
        ui.push_id(step["index"].as_u64(), |ui| {
            ui.collapsing(label, |ui| {
                let checks = &step["checks"];
                for (key, name) in [("reversals", "Reversals"), ("newExtrema", "New peaks or dips"), ("boundarySteps", "Boundary jumps")] {
                    if let Some(status) = checks[key]["status"].as_str() {
                        ui.label(format!("{name}    {status}"));
                    }
                }
                if let Some(error) = step.get("maxRoundingError") {
                    ui.label(format!("Largest rounding error    {error}"));
                }
                ui.monospace(serde_json::to_string_pretty(step).unwrap_or_default());
            });
        });
    }
}

fn changes_ui(ui: &mut egui::Ui, changes: &[Value]) {
    ui.weak("Zero-based rows and columns    ·    Before → stored value    ·    Original");
    let line = ui.text_style_height(&egui::TextStyle::Monospace);
    egui::ScrollArea::both().id_salt("stored-changes").max_height(210.).auto_shrink([false, true]).show_rows(
        ui,
        line,
        changes.len(),
        |ui, range| {
            for c in &changes[range] {
                let coordinate = if let Some(axis) = c["axis"].as_str() {
                    format!("{}[{}]", axis.to_ascii_uppercase(), c["index"])
                } else {
                    format!("R{} C{}", c["row"], c["column"])
                };
                let mut row = format!("{:<7} {coordinate:<13} {} → {}", text(&c["map"]), c["before"], c["after"]);
                if let Some(original) = c.get("original") {
                    row.push_str(&format!("    ·    {original}"));
                }
                if let (Some(a), Some(b)) = (c["rawBefore"].as_u64(), c["rawAfter"].as_u64()) {
                    row.push_str(&format!("    ·    0x{a:X} → 0x{b:X}"));
                }
                ui.add(egui::Label::new(egui::RichText::new(row).monospace()).extend());
            }
        },
    );
}
