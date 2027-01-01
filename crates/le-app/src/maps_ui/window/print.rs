//! "Print…" in a map window: the table as the window shows it, as a sheet for
//! the PDF writer, and the small window that prints or saves it.
use super::*;
use crate::app::report::map_page::{Cell, Head, MAX_CELLS, MapSheet};
use crate::app::report::output::{self, belongs_to};
use crate::theme::{Colours, ThemeKind};

/// Which map window the "Print map" window prints.
pub(in crate::maps_ui) struct PrintAsk {
    pack_id: String,
    map_id: String,
    message: String,
}

/// A wash as it looks on white paper.
fn on_white(c: Color32) -> Color32 {
    let over = |v: u8| v.saturating_add(255 - c.a());
    Color32::from_rgb(over(c.r()), over(c.g()), over(c.b()))
}

/// The table of `win` as it is shown: `map` in the window's own units.
fn sheet(map: &MapDef, win: &mut MapWindow, grid: &HexGrid, project: &Project) -> MapSheet {
    update_table_scale(map, win, grid);
    let show = win.show(map);
    let (rows, columns) = (map.rows as usize, map.columns as usize);
    let (lo, hi, most) = win.scale.as_ref().map_or((0.0, 0.0, 0.0), |s| (s.lo, s.hi, s.change));
    let most_percent = win.scale.as_ref().map_or(0.0, |s| s.percent);
    let colours = win.colours.on(map);
    let paper = Colours::for_theme(ThemeKind::Light).changed;

    let axis = |dir, count: usize| -> Vec<Head> {
        let now = map.axis_values(dir, &grid.image);
        let was = map.axis_values_in(dir, grid.image.baseline());
        let digits = if dir == maps::AxisDir::X { map.x_axis.digits() } else { map.y_axis.digits() };
        (0..count)
            .map(|i| {
                let (v, w) = (now.get(i).copied().unwrap_or(f64::NAN), was.get(i).copied().unwrap_or(f64::NAN));
                Head { text: axis_text(map, dir, i, v, digits), changed: v != w && !(v.is_nan() && w.is_nan()) }
            })
            .collect()
    };

    // A sheet past the limit is refused, so only that much of it is worked out.
    let count = (rows * columns).min(MAX_CELLS + 1);
    let mut cells = Vec::with_capacity(count);
    for i in 0..count {
        let (r, c) = (i / columns, i % columns);
        let Some(raw) = map.raw_at(&grid.image, r, c) else {
            cells.push(Cell::default());
            continue;
        };
        let original = map.original_raw_at(&grid.image, r, c).unwrap_or(raw);
        let tint = match colours {
            CellColours::Off => None,
            CellColours::Percent => shading::percent_tint(map, raw, original, most_percent),
            CellColours::Value => {
                map.shown(show, raw, original).map(|v| heat(if hi > lo { ((v - lo) / (hi - lo)) as f32 } else { 0.5 }, false))
            }
            CellColours::Change => {
                let d = map.value_of(raw) - map.value_of(original);
                (d != 0.0 && most > 0.0).then(|| change_colour(d > 0.0).gamma_multiply(0.14 + 0.3 * (d.abs() / most) as f32))
            }
        };
        let named = named_raw(show, raw, original)
            .filter(|_| win.colours == CellColours::Value)
            .and_then(|raw| map.colour_of(raw))
            .map(|[r, g, b]| Color32::from_rgb(r, g, b));
        let mut text = String::new();
        display_value(map, show, raw, original, &mut text);
        // Coloured by change, the tint says it, as on screen.
        let changed = raw != original && !matches!(colours, CellColours::Change | CellColours::Percent);
        cells.push(Cell { text, changed, fill: named.or(tint).map(on_white), ink: named.map(legible_on) });
    }

    let mut facts = belongs_to(project, grid.image.data());
    let mut fact = |label: &str, value: String| {
        if !value.is_empty() {
            facts.push((label.into(), value));
        }
    };
    let offset = map.address as i64;
    let logical = if grid.marks.logical { format!("   /   logical {}", grid.address_label(offset)) } else { String::new() };
    fact("Address", format!("{:X}{logical}", map.address));
    fact("Size", map.size_text().to_string());
    fact("Unit", map.unit.trim().to_string());
    let described = |dir| {
        let a = map.axis(dir);
        format!("{} {}", a.name.trim(), a.unit.trim()).trim().to_string()
    };
    fact("Columns (X)", described(maps::AxisDir::X));
    fact("Rows (Y)", described(maps::AxisDir::Y));
    fact("Storage", map.storage.label().to_string());
    if win.units.alternative() {
        fact("Scale", win.units.scale().to_string());
    }
    let shown = match show {
        Show::Current => "Current values".to_string(),
        Show::Original => grid.image.baseline_label().to_string(),
        Show::Difference => format!("Difference from {}", grid.image.baseline_label()),
        Show::Percent => format!("Percent change from {}", grid.image.baseline_label()),
    };
    fact("Showing", shown);

    // A single line that only counts has no axis to print, as in the window.
    let x = if columns > 1 || !described(maps::AxisDir::X).is_empty() { axis(maps::AxisDir::X, columns) } else { vec![] };
    let y = if rows > 1 || !described(maps::AxisDir::Y).is_empty() { axis(maps::AxisDir::Y, rows) } else { vec![] };
    MapSheet { name: map.name.clone(), facts, columns, x, y, cells, changed: paper }
}

impl MapsUi {
    /// Open "Print map" when a map window asked for it, and draw it.
    pub(in crate::maps_ui) fn print_window(&mut self, ctx: &egui::Context, project: &Project, grid: &HexGrid) {
        for w in &mut self.windows {
            if w.requests.take_if(|r| *r == WindowRequest::Print).is_some() {
                self.print = Some(PrintAsk { pack_id: w.pack_id.clone(), map_id: w.map_id.clone(), message: String::new() });
                if w.native.is_some() {
                    // The print window belongs to the editor's own window.
                    ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
                    ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
                }
            }
        }
        let Some(mut ask) = self.print.take() else { return };
        let Some(map) = project.pack(&ask.pack_id).and_then(|p| p.maps.iter().find(|m| m.map_id == ask.map_id)) else { return };
        let win = self.windows.iter_mut().find(|w| w.pack_id == ask.pack_id && w.map_id == ask.map_id);
        // Closed with its map window.
        let Some(win) = win.filter(|_| map.element_id == project.active_element().element_id) else { return };
        let mut open = true;
        egui::Window::new("Print map").open(&mut open).resizable(false).show(ctx, |ui| {
            ui.label(&map.name);
            ui.weak("The table as its window shows it now.");
            output::buttons(ui, true, &map.name, &mut ask.message, || {
                let display = units::view(win, map, project.pack_generation());
                sheet(display.as_deref().unwrap_or(map), win, grid, project).pdf()
            });
            if !ask.message.is_empty() {
                ui.label(&ask.message);
            }
        });
        if open {
            self.print = Some(ask);
        }
    }
}

#[cfg(test)]
mod tests;
