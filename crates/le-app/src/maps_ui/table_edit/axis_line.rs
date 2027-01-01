//! One axis as a line of text: its breakpoints copied as the table shows
//! them, and a whole line of breakpoints typed or pasted into an axis that is
//! stored in the file. The line is checked and shown before it is written.
use super::*;
use maps::AxisDir;

/// The breakpoints of an axis as its headings show them, with tabs between.
fn shown_line(map: &MapDef, image: &le_core::Image, dir: AxisDir) -> String {
    let digits = map.axis(dir).digits();
    let shown = map.axis_values(dir, image).into_iter().enumerate().map(|(i, v)| map.axis_text(dir, i, v, digits));
    // A caption is one field of the line, whatever it holds.
    shown.map(|text| text.replace(['\t', '\r', '\n'], " ")).collect::<Vec<_>>().join("\t")
}

pub(super) fn copy_axis(ctx: &egui::Context, map: &MapDef, win: &mut MapWindow, image: &le_core::Image, dir: AxisDir) {
    ctx.copy_text(shown_line(map, image, dir));
    let unit = map.axis(dir).unit.trim();
    let unit = if unit.is_empty() { String::new() } else { format!(" ({unit})") };
    win.note = Some(format!("copied {} {} breakpoints{unit}", map.axis_len(dir), dir.label()));
}

/// A whole axis being typed or pasted, shown above the table until it is applied.
pub(in crate::maps_ui) struct AxisLine {
    dir: AxisDir,
    text: String,
    /// Give the field the keyboard with its text selected, so that a paste replaces the line.
    focus: bool,
}

/// Why the breakpoints of an axis cannot be set here, if they cannot.
fn refusal(map: &MapDef, win: &MapWindow, dir: AxisDir) -> Option<String> {
    if !win.writable {
        return Some("This map is read-only.".into());
    }
    if map.axis(dir).view().is_none() {
        let axis = dir.label();
        return Some(format!("The {axis} axis is not read from the file, so it has no bytes to change. Change it in Properties."));
    }
    map.locked()
}

pub(super) fn open(map: &MapDef, win: &mut MapWindow, image: &le_core::Image, dir: AxisDir) {
    if let Some(why) = refusal(map, win, dir) {
        win.note = Some(why);
        return;
    }
    let digits = map.axis(dir).digits();
    let text = map.axis_values(dir, image).iter().map(|v| format!("{v:.digits$}")).collect::<Vec<_>>().join(" ");
    win.select.axis = Some(AxisLine { dir, text, focus: true });
}

/// The breakpoints typed for a whole axis. One that reads as the axis shows
/// it now keeps its exact value, so that only what was changed is written.
fn typed_line(text: &str, now: &[f64], digits: usize) -> Result<Vec<f64>, String> {
    let fields = text.split(|c: char| c.is_whitespace() || c == ';').filter(|t| !t.is_empty());
    let values: Result<Vec<f64>, String> = fields
        .map(|t| t.replace(',', ".").parse::<f64>().ok().filter(|v| v.is_finite()).ok_or(format!("\"{t}\" is not a number")))
        .collect();
    let mut values = values?;
    if values.len() != now.len() {
        return Err(format!("The axis has {} breakpoints. The line holds {}.", now.len(), values.len()));
    }
    for (value, &old) in values.iter_mut().zip(now) {
        if format!("{old:.digits$}").parse::<f64>().ok() == Some(*value) {
            *value = old;
        }
    }
    Ok(values)
}

/// What the line would write, with the values as they were typed.
fn plan(map: &MapDef, image: &le_core::Image, dir: AxisDir, text: &str) -> Result<(Vec<f64>, maps::AxisPlan), String> {
    map.check_writable()?;
    let typed = typed_line(text, &map.axis_values(dir, image), map.axis(dir).digits())?;
    let changes: Vec<(usize, f64)> = typed.iter().copied().enumerate().collect();
    let plan = map.plan_axis(dir, image, &changes, format!("set the {} axis of {}", dir.label(), map.name))?;
    if !plan.ordered() {
        return Err(format!("The stored {} breakpoints must rise or fall throughout.", dir.label()));
    }
    Ok((typed, plan))
}

/// The bytes a plan changes, in address order, to find the other maps that read them.
fn changed_offsets(plan: &maps::AxisPlan) -> Vec<usize> {
    let patches = plan.proposal.patches.iter();
    let mut at: Vec<usize> = patches
        .flat_map(|p| p.before.iter().zip(&p.after).enumerate().filter_map(|(i, (a, b))| (a != b).then_some(p.offset + i)))
        .collect();
    at.sort_unstable();
    at
}

/// The axis items of the toolbar's menu and the table's right-click menu.
pub(in crate::maps_ui) fn axis_menu(ui: &mut Ui, map: &MapDef, win: &mut MapWindow, grid: &HexGrid) -> bool {
    let mut chosen = None;
    ui.menu_button("Axis breakpoints", |ui| {
        for dir in [AxisDir::X, AxisDir::Y] {
            let axis = dir.label();
            if map.axis_len(dir) < 2 {
                continue;
            }
            let tip = format!("The {axis} breakpoints as shown, in one line with tabs between");
            if ui.button(format!("Copy {axis} axis")).on_hover_text(tip).clicked() {
                chosen = Some(TableCommand::CopyAxis(dir));
            }
            let tip = format!("Type or paste all {axis} breakpoints in one line, and see what changes before it is written");
            let refused = refusal(map, win, dir);
            let set = ui.add_enabled(refused.is_none(), egui::Button::new(format!("Set {axis} axis…"))).on_hover_text(tip);
            if set.on_disabled_hover_text(refused.unwrap_or_default()).clicked() {
                chosen = Some(TableCommand::SetAxis(dir));
            }
        }
    });
    let Some(command) = chosen else { return false };
    command.run(ui.ctx(), map, win, grid);
    true
}

/// The line of breakpoints above the table. True when it has the keyboard or took a click.
pub(in crate::maps_ui) fn axis_box(ui: &mut Ui, map: &MapDef, win: &mut MapWindow, grid: &mut HexGrid, project: &Project) -> bool {
    let Some(mut form) = win.select.axis.take() else { return false };
    let dir = form.dir;
    let (mut took, mut close, mut apply) = (false, false, None);
    egui::Frame::new().fill(crate::theme::pal().checked).corner_radius(4.0).inner_margin(egui::Margin::same(6)).show(ui, |ui| {
        let unit = map.axis(dir).unit.trim();
        let unit = if unit.is_empty() { String::new() } else { format!(" ({unit})") };
        let heading = format!("Set the {} axis: {} breakpoints{unit}", dir.label(), map.axis_len(dir));
        let label = ui.label(egui::RichText::new(heading).strong());
        let id = egui::Id::unique(("map-axis-line", win.serial));
        if std::mem::take(&mut form.focus) {
            let mut state = egui::TextEdit::load_state(ui.ctx(), id).unwrap_or_default();
            state.cursor.set_char_range(Some(egui::text::CCursorRange::select_all_str(&form.text)));
            egui::TextEdit::store_state(ui.ctx(), id, state);
            ui.memory_mut(|m| m.request_focus(id));
        }
        let field = ui.add(egui::TextEdit::singleline(&mut form.text).id(id).desired_width(f32::INFINITY)).labelled_by(label.id);
        let (typing, left) = (field.has_focus(), field.lost_focus());
        took |= typing || left;
        let (enter, escape) = ui.input_mut(|i| {
            if left {
                // Enter returns the keyboard to the table, which must not
                // take what was typed here in the same frame as an entry.
                i.events.retain(|e| !matches!(e, egui::Event::Text(_)));
            }
            // Esc closes the line. The table would also clear the selection on it.
            (left && i.key_pressed(Key::Enter), (typing || left) && i.consume_key(egui::Modifiers::NONE, Key::Escape))
        });
        let now = map.axis_values(dir, &grid.image);
        let planned = plan(map, &grid.image, dir, &form.text);
        match &planned {
            Ok((_, plan)) if plan.proposal.is_empty() => {
                ui.weak("No stored bytes change. Type or paste the breakpoints with spaces or tabs between.");
            }
            Ok((typed, plan)) => {
                egui::ScrollArea::vertical().id_salt("axis_line_changes").max_height(92.0).show(ui, |ui| {
                    for (i, ((&old, &typed), &stored)) in now.iter().zip(typed).zip(&plan.values).enumerate() {
                        if stored != old {
                            let rounded = if stored == typed { String::new() } else { format!(" (stored as {stored})") };
                            ui.monospace(format!("{} {}   {old} → {typed}{rounded}", dir.label(), i + 1));
                        }
                    }
                });
                controls::shared_axes(ui, project, map, &win.pack_id, &changed_offsets(plan), "Setting these breakpoints also changes");
            }
            Err(e) => {
                ui.colored_label(ui.visuals().warn_fg_color, e);
            }
        }
        ui.horizontal(|ui| {
            let ready = planned.as_ref().is_ok_and(|(_, plan)| !plan.proposal.is_empty()) && win.writable && project.is_writable();
            if ui.add_enabled(ready, egui::Button::new("Apply")).clicked() || (enter && ready) {
                apply = planned.ok().map(|(_, plan)| plan);
                took = true;
            }
            if ui.button("Close").clicked() || escape {
                close = true;
                took = true;
            }
        });
    });
    if let Some(plan) = apply {
        let changed = plan.values.iter().zip(map.axis_values(dir, &grid.image)).filter(|&(new, old)| *new != old).count();
        // One undo step of its own, as a single breakpoint is.
        grid.changes.seal();
        grid.commit(plan.proposal);
        win.note = Some(format!("{} axis set: {changed} breakpoints changed", dir.label()));
        close = true;
    }
    if !close {
        win.select.axis = Some(form);
    }
    took
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_line_of_breakpoints_is_copied_as_shown_and_writes_only_what_was_changed() {
        let mut grid = HexGrid::new(le_core::Image::new(vec![100, 123, 140, 0, 0, 0]));
        let mut map = MapDef::new("A", "e", 3, 3, 1, le_core::DataMode::U8);
        map.x_axis.precision = Some(0);
        map.x_axis.source =
            maps::AxisSource::Memory { address: 0, storage: le_core::DataMode::U8, signed: false, factor: 0.1, offset: 0., formula: None };
        // 10, 12.3 and 14 are shown without decimals.
        assert_eq!(shown_line(&map, &grid.image, AxisDir::X), "10\t12\t14");

        // The copied line pasted back changes nothing, although 12 is not 12.3.
        let (_, same) = plan(&map, &grid.image, AxisDir::X, "10\t12\t14").unwrap();
        assert!(same.proposal.is_empty());
        assert!(plan(&map, &grid.image, AxisDir::X, "10 12").err().unwrap().contains("3 breakpoints"));
        assert!(plan(&map, &grid.image, AxisDir::X, "10 15 14").err().unwrap().contains("rise or fall"));
        assert!(plan(&map, &grid.image, AxisDir::X, "10 12 99").err().unwrap().contains("does not fit"));
        assert!(plan(&map, &grid.image, AxisDir::Y, "0").is_err(), "an axis that is not stored in the file");

        let (typed, changed) = plan(&map, &grid.image, AxisDir::X, "10; 12 13,5").unwrap();
        assert_eq!(typed, [10.0, 12.3, 13.5]);
        assert_eq!(changed_offsets(&changed), [2]);
        grid.commit(changed.proposal);
        assert_eq!(grid.image.data(), [100, 123, 135, 0, 0, 0]);
        assert_eq!(grid.changes.len(), 1);
    }
}
