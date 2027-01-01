//! One in-memory checkpoint per map, shared by every view of the same map.

use super::*;
use le_core::maps::MapCheckpoint;

pub(super) type Checkpoints = std::collections::HashMap<(String, String), MapCheckpoint>;

pub(super) fn menu(
    ui: &mut Ui,
    map: &MapDef,
    win: &mut MapWindow,
    grid: &mut HexGrid,
    project: &Project,
    points: &mut Checkpoints,
) -> bool {
    if !project.is_writable() || project.pack(&win.pack_id).is_none_or(Pack::is_source) {
        return false;
    }
    let key = (win.pack_id.clone(), win.map_id.clone());
    let saved = points.contains_key(&key);
    let label = if saved { "Checkpoint ✓" } else { "Checkpoint" };
    let button = ui.button(label).on_hover_text("Keep a temporary restore point for this map without changing the project Original");
    let mut took = button.clicked();
    egui::Popup::menu(&button).show(|ui| {
        ui.set_min_width(210.0);
        ui.weak("Temporary for this working version");
        if map.x_axis.is_stored() || map.y_axis.is_stored() {
            ui.weak("Includes stored axes");
        }
        ui.separator();
        let capture = if saved { "Replace checkpoint" } else { "Set checkpoint" };
        if ui.button(capture).on_hover_text("Remember the current working values of the entire map").clicked() {
            match MapCheckpoint::capture(map, &grid.image) {
                Ok(point) => {
                    points.insert(key.clone(), point);
                    grid.changes.seal();
                    win.note = Some(if saved { "Checkpoint replaced" } else { "Checkpoint set" }.into());
                }
                Err(e) => win.note = Some(e),
            }
            took = true;
        }
        if let Some(point) = points.get(&key) {
            let locked = map.locked();
            if locked.is_none() {
                controls::shared_axes(
                    ui,
                    project,
                    map,
                    &win.pack_id,
                    &point.changed_axis_offsets(&grid.image),
                    "Restoring shared axes also changes",
                );
            }
            let restore = ui.add_enabled(locked.is_none(), egui::Button::new("Restore checkpoint"));
            if restore.on_disabled_hover_text(locked.unwrap_or_default()).clicked() {
                match point.proposal(map, &grid.image).and_then(|p| win.check_cells(p)) {
                    Ok(p) if p.is_empty() => win.note = Some("This map already matches the checkpoint".into()),
                    Ok(p) => {
                        win.pending = None;
                        win.confirm = None;
                        win.axis_edit = None;
                        win.resample = None;
                        // A bank group kept in step lists its maps first.
                        if let Some(p) = win.keep_in_step(grid, p) {
                            grid.commit(p);
                            win.note = Some("Checkpoint restored".into());
                        }
                    }
                    Err(e) => win.note = Some(e),
                }
                took = true;
            }
            if ui.button("Clear checkpoint").on_hover_text("Forget this restore point and keep the current values").clicked() {
                points.remove(&key);
                win.note = Some("Checkpoint cleared".into());
                took = true;
            }
        }
    });
    took
}
