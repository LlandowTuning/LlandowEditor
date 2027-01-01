//! Controls common to map properties, manager forms and edit previews.

use super::{MapDef, Project, Ui, egui, maps};
use le_core::DataMode;

/// MAP-8. Check each other axis once against the sorted changed offsets,
/// including axes embedded between rows and partial overlaps between packs.
pub(super) fn shared_axes(ui: &mut Ui, project: &Project, map: &MapDef, pack_id: &str, changed: &[usize], heading: &str) {
    if changed.is_empty() {
        return;
    }
    let touches = |range: std::ops::Range<usize>| {
        let i = changed.partition_point(|&at| at < range.start);
        changed.get(i).is_some_and(|&at| at < range.end)
    };
    let mut users = Vec::new();
    for (pack, _) in project.pack_list() {
        for other in &pack.maps {
            if other.element_id != map.element_id || (pack.pack_id == pack_id && other.map_id == map.map_id) {
                continue;
            }
            for dir in [maps::AxisDir::X, maps::AxisDir::Y] {
                let axis = other.axis(dir);
                let affected = match axis.extent(other.axis_len(dir)) {
                    Some(range) => touches(range),
                    None => axis.is_stored() && other.axis_ranges(dir).into_iter().any(touches),
                };
                if affected {
                    users.push((&pack.name, &other.name, dir));
                }
            }
        }
    }
    if !users.is_empty() {
        ui.strong(heading);
        egui::ScrollArea::vertical().max_height(150.0).show(ui, |ui| {
            for (pack, name, dir) in users {
                ui.label(format!("{pack} · {name} ({} axis)", dir.label()));
            }
        });
    }
}

const STORAGES: [DataMode; 7] =
    [DataMode::U8, DataMode::U16HiLo, DataMode::U16LoHi, DataMode::U32HiLo, DataMode::U32LoHi, DataMode::F32HiLo, DataMode::F32LoHi];

/// Keep the form's own widget ID and width. Report changing either field to
/// forms which track dirty drafts, even when the popup consumed the click.
pub(super) fn storage_picker(ui: &mut Ui, combo: egui::ComboBox, storage: &mut DataMode, signed: Option<&mut bool>) -> egui::Response {
    let previous = *storage;
    let mut response = combo
        .selected_text(storage.label())
        .show_ui(ui, |ui| {
            for mode in STORAGES {
                ui.selectable_value(storage, mode, mode.label());
            }
        })
        .response;
    let sign_changed = signed.is_some_and(|sign| ui.add_enabled(!storage.is_float(), egui::Checkbox::new(sign, "signed")).changed());
    if previous != *storage || sign_changed {
        response.mark_changed();
    }
    response
}

fn table_label<'a>(id: &'a str, name: &'a str) -> &'a str {
    if name.trim().is_empty() { id } else { name }
}

/// Keep an unresolved ID visible until the user explicitly clears or replaces it.
pub(super) fn value_table_picker<'a>(
    ui: &mut Ui,
    combo: egui::ComboBox,
    selected: &mut Option<String>,
    tables: impl Iterator<Item = (&'a str, &'a str)> + Clone,
    none: &str,
) -> egui::Response {
    let label = match selected.as_deref() {
        None => "none",
        Some(id) => tables.clone().find(|(key, _)| *key == id).map_or(id, |(key, name)| table_label(key, name)),
    };
    let mut changed = false;
    let mut response = combo
        .selected_text(label)
        .show_ui(ui, |ui| {
            changed |= ui.selectable_value(selected, None, none).changed();
            for (id, name) in tables {
                if ui.selectable_label(selected.as_deref() == Some(id), table_label(id, name)).clicked() && selected.as_deref() != Some(id)
                {
                    *selected = Some(id.to_owned());
                    changed = true;
                }
            }
        })
        .response;
    if changed {
        response.mark_changed();
    }
    response
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui_kittest::{
        Harness,
        kittest::{NodeT, Queryable},
    };

    #[test]
    fn storage_changes_only_the_selected_row_and_floats_disable_signed() {
        let mut h = Harness::builder().with_size([500., 500.]).build_ui_state(
            |ui, state: &mut [(DataMode, bool, bool); 2]| {
                for (i, (mode, signed, dirty)) in state.iter_mut().enumerate() {
                    ui.horizontal(|ui| {
                        let label = ui.label(format!("Row {i}"));
                        let response = storage_picker(ui, egui::ComboBox::from_id_salt(("storage", i)), mode, Some(signed));
                        *dirty |= response.labelled_by(label.id).changed();
                    });
                }
            },
            [(DataMode::U8, false, false); 2],
        );
        h.run();
        h.get_all_by_label("Row 1").last().unwrap().click();
        h.run();
        h.get_by_label("float HiLo").click();
        h.run();
        assert_eq!(h.state()[0], (DataMode::U8, false, false));
        assert_eq!(h.state()[1], (DataMode::F32HiLo, false, true));
        assert!(h.get_all_by_label("signed").last().unwrap().accesskit_node().is_disabled());
    }

    #[test]
    fn value_table_falls_back_to_the_id_and_reports_changes_including_none() {
        assert_eq!(table_label("units", "  "), "units");
        let mut h = Harness::builder().with_size([400., 400.]).build_ui_state(
            |ui, state: &mut (Option<String>, bool)| {
                let label = ui.label("Table");
                let picker = value_table_picker(
                    ui,
                    egui::ComboBox::from_id_salt("table"),
                    &mut state.0,
                    [("units", "   "), ("gear", "Gears")].into_iter(),
                    "no table",
                );
                state.1 |= picker.labelled_by(label.id).changed();
            },
            (Some("unresolved".into()), false),
        );
        h.run();
        assert_eq!(h.state().0.as_deref(), Some("unresolved"));
        h.get_all_by_label("Table").last().unwrap().click();
        h.run();
        h.get_by_label("units").click();
        h.run();
        assert_eq!(*h.state(), (Some("units".into()), true));
        h.state_mut().1 = false;
        h.get_all_by_label("Table").last().unwrap().click();
        h.run();
        h.get_by_label("no table").click();
        h.run();
        assert_eq!(*h.state(), (None, true));
    }
}
