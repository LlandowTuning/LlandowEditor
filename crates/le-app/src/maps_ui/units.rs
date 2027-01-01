//! Units belong to a window. Always project from the pack's own definition,
//! even after several changes, so conversions never accumulate.

use super::{MapDef, MapWindow, Ui, egui, maps};
use std::sync::Arc;

type Selection = [Option<&'static str>; 3];

#[derive(Default)]
pub(super) struct Display {
    scale: String,
    selected: Selection,
    generation: u64,
    map: Option<Arc<MapDef>>,
}

impl Display {
    pub(super) fn scale(&self) -> &str {
        if self.scale.is_empty() { "Definition" } else { &self.scale }
    }

    pub(super) fn alternative(&self) -> bool {
        !self.scale.is_empty()
    }
}

/// Use the same physical conversions as the linked log channels. Unknown,
/// blank or qualified units (such as gauge vs absolute) are never guessed.
use le_telemetry::choices;

fn sources(map: &MapDef) -> [&str; 3] {
    let axis = |dir| {
        let a = map.axis(dir);
        if map.axis_len(dir) > 1 && !matches!(a.source, maps::AxisSource::Index) { a.unit.trim() } else { "" }
    };
    [map.unit.trim(), axis(maps::AxisDir::X), axis(maps::AxisDir::Y)]
}

fn project(map: &MapDef, selected: Selection) -> Result<Option<Arc<MapDef>>, String> {
    if selected == [None; 3] {
        return Ok(None);
    }
    let mut units = [None; 3];
    for (i, from) in sources(map).into_iter().enumerate() {
        let Some(unit) = selected[i] else { continue };
        let Some((scale, offset)) = le_telemetry::conversion(from, unit).filter(|_| choices(from).contains(&unit)) else {
            return Err("The selected display units no longer match this map.".into());
        };
        units[i] = Some(maps::DisplayUnit { unit, scale, offset });
    }
    map.in_display_units(units).map(|m| Some(Arc::new(m)))
}

fn select(win: &mut MapWindow, map: &MapDef, scale: String, selected: Selection, generation: u64) -> Result<(), String> {
    let scaled = (!scale.is_empty()).then(|| map.in_scale(&scale)).transpose()?;
    let display = project(scaled.as_ref().unwrap_or(map), selected)?.or_else(|| scaled.map(Arc::new));
    win.units = Display { scale, selected, generation, map: display };
    // Never apply a value, range or clipping confirmation in different units
    // from those shown when the user entered it.
    // A draft retains its original target for review. Clear only a previous result.
    if win.entry_target.is_none() {
        win.entry.clear();
    }
    win.focus_entry = false;
    win.wheel_part = 0.;
    win.wheel_until = 0.;
    win.confirm = None;
    win.pending = None;
    win.paste_review = None;
    win.fill = None;
    win.axis_edit = None;
    win.resample = None;
    win.dragging = None;
    win.note = None;
    win.scale = None;
    win.analysis.display_units_changed();
    Ok(())
}

pub(super) fn view(win: &mut MapWindow, map: &MapDef, generation: u64) -> Option<Arc<MapDef>> {
    if win.units.map.as_ref().is_some_and(|m| m.map_id != map.map_id) {
        let _ = select(win, map, String::new(), [None; 3], generation);
    } else if win.units.map.is_some()
        && win.units.generation != generation
        && let Err(e) = select(win, map, win.units.scale.clone(), win.units.selected, generation)
    {
        // A new pack or edited definition might no longer have a compatible
        // quantity. Drop the old view before any further edits.
        let _ = select(win, map, String::new(), [None; 3], generation);
        win.note = Some(e);
    }
    win.units.map.clone()
}

pub(super) fn menu(ui: &mut Ui, map: &MapDef, win: &mut MapWindow, generation: u64) -> bool {
    let _ = view(win, map, generation);
    // Only the output conversion changes. X and Y selections are independent.
    let mut base = sources(map);
    if win.units.alternative() {
        base[0] = map.scales.iter().find(|s| s.name == win.units.scale).map_or("raw", |s| s.unit.trim());
    }
    let has_units = base.iter().any(|s| !choices(s).is_empty());
    let label = match win.units.selected[0] {
        Some(u) => format!("Units · {u}"),
        None if win.units.alternative() => format!("Scale · {}", win.units.scale.chars().take(14).collect::<String>()),
        None if win.units.selected != [None; 3] => "Units ✓".into(),
        None if !has_units => "Scale".into(),
        None => "Units".into(),
    };
    let button =
        ui.button(label).on_hover_text(format!("Current scale · {}\nChoose the scale and units for this window", win.units.scale()));
    let mut took = button.clicked();
    egui::Popup::menu(&button).show(|ui| {
        ui.strong("Value scale");
        ui.weak("Applies to display, comparison, copy and entry in this window.");
        let mut scale = win.units.scale.clone();
        ui.horizontal(|ui| {
            ui.selectable_value(&mut scale, String::new(), "Definition");
            ui.selectable_value(&mut scale, "Raw".into(), "Raw");
        });
        if !map.scales.is_empty() {
            egui::ScrollArea::vertical().max_height(180.).show(ui, |ui| {
                for s in &map.scales {
                    ui.horizontal(|ui| {
                        ui.selectable_value(&mut scale, s.name.clone(), &s.name).on_hover_text(s.formula.to_shown());
                        ui.weak(&s.unit);
                        if s.read_only || (s.name == win.units.scale && win.units.map.as_ref().is_some_and(|m| m.locked().is_some())) {
                            ui.weak("Read-only");
                        }
                    });
                }
            });
        }
        if has_units {
            ui.separator();
            ui.strong("Display units");
        }
        let mut selected = win.units.selected;
        for (i, label) in ["Values", "X axis", "Y axis"].into_iter().enumerate() {
            let from = base[i];
            let options = choices(from);
            if options.is_empty() {
                continue;
            }
            ui.horizontal(|ui| {
                ui.label(label);
                ui.selectable_value(&mut selected[i], None, from).on_hover_text("Definition unit");
                for &target in options {
                    if !target.eq_ignore_ascii_case(from) {
                        ui.selectable_value(&mut selected[i], Some(target), target);
                    }
                }
            });
        }
        if win.units.selected != [None; 3] && ui.button("Use definition units").clicked() {
            selected = [None; 3];
        }
        if scale != win.units.scale {
            selected[0] = None;
        }
        if scale != win.units.scale || selected != win.units.selected {
            if let Err(e) = select(win, map, scale, selected, generation) {
                win.note = Some(e);
            }
            took = true;
            ui.close();
        }
    });
    took
}

#[cfg(test)]
mod tests {
    use super::*;
    use le_core::DataMode;

    #[test]
    fn changing_units_discards_old_input_and_never_reuses_a_stale_projection() {
        let mut m = MapDef::new("Pressure", "e", 0, 2, 2, DataMode::U8);
        m.unit = "  KPA ".into();
        let mut win = MapWindow::new("pack", &m.map_id);
        win.entry = "100".into();
        select(&mut win, &m, String::new(), [Some("bar"), None, None], 1).unwrap();
        assert!(win.entry.is_empty());
        assert_eq!(view(&mut win, &m, 1).unwrap().format_number(100), "1.00");
        m.factor = 2.;
        assert_eq!(view(&mut win, &m, 2).unwrap().format_number(100), "2.00");
        m.unit = "rpm".into();
        assert!(view(&mut win, &m, 3).is_none());
        assert_eq!(win.units.selected, [None; 3]);
        for u in ["", "rpm", "psi (gauge)", "bar abs", "kPa/s"] {
            m.unit = u.into();
            assert!(project(&m, [Some("kPa"), None, None]).is_err());
        }
    }
}
