use super::*;
use le_ui::dialog;

/// Deleting definitions leaves the ECU bytes untouched. Keep that distinction
/// and the undo guidance visible beside the decision in both delete flows.
fn confirm_removal(ctx: &egui::Context, title: &str, question: &str, details: &str, verb: &str) -> Option<bool> {
    let mut answer = None;
    dialog::window(ctx, title).collapsible(false).resizable(false).default_width(416.).show(ctx, |ui| {
        dialog::heading(ui, question);
        ui.label(details);
        dialog::actions(ui, |ui| {
            let cancel = dialog::secondary(ui, "Cancel", true).clicked() || ui.input(|i| i.key_pressed(Key::Escape));
            if dialog::danger(ui, verb, true).clicked() {
                answer = Some(true);
            }
            if cancel {
                answer = Some(false);
            }
        });
    });
    answer
}

impl MapsUi {
    /// The merge preview: every incoming map, what it meets, and what to do with it.
    pub(super) fn merge_window(&mut self, ctx: &egui::Context, project: &mut Project) {
        use crate::maps_ui::list::{Choice, Clash};
        let Some(m) = &mut self.merging else { return };
        let (Some(source), Some(target)) = (project.pack(&m.source), project.pack(&m.target)) else {
            self.merging = None;
            return;
        };
        if !project.is_writable() || source.is_source() || target.is_source() {
            self.merging = None;
            return;
        }
        let mut answer = None;
        dialog::window(ctx, "Merge packs").collapsible(false).resizable(true).default_size([640.0, 420.0]).show(ctx, |ui| {
            dialog::heading(ui, &format!("{} → {}", source.name, target.name));
            let clashes = m.plan.iter().filter(|i| i.clash != Clash::None).count();
            if clashes == 0 {
                ui.weak("No conflicts with existing maps.");
            } else {
                ui.colored_label(ui.visuals().warn_fg_color, format!("Review the action for each matching map ({clashes})."));
            }
            let height = (ui.available_height() - 115.).max(96.);
            egui::ScrollArea::both().max_height(height).auto_shrink([false, true]).show(ui, |ui| {
                egui::Grid::new("merge").striped(true).num_columns(4).spacing([12.0, 4.0]).show(ui, |ui| {
                    ui.strong("Map");
                    ui.strong("Address and size");
                    ui.strong("Existing map");
                    ui.strong("Action");
                    ui.end_row();
                    for (i, inc) in m.plan.iter_mut().enumerate() {
                        ui.label(&inc.map.name);
                        ui.monospace(format!("{:X}  {}", inc.map.address, inc.map.size_text()));
                        match &inc.clash {
                            Clash::None => ui.weak("—"),
                            Clash::Same(n) => ui.label(format!("the same map: {n}")),
                            Clash::Name => ui.label("the same name elsewhere"),
                            Clash::Review(reason) => ui.label(reason),
                            Clash::Overlap(n) => ui.label(format!("shares bytes with {n}")),
                        };
                        let combo = egui::ComboBox::from_id_salt(("merge-choice", i)).selected_text(inc.choice.label()).show_ui(ui, |ui| {
                            for c in crate::maps_ui::list::choices(&inc.clash) {
                                ui.selectable_value(&mut inc.choice, *c, c.label());
                            }
                        });
                        let name = format!("What to do with {}", inc.map.name);
                        combo.response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::ComboBox, true, &name));
                        ui.end_row();
                    }
                });
            });
            ui.add_space(4.0);
            let count = |c: Choice| m.plan.iter().filter(|i| i.choice == c).count();
            ui.weak(format!(
                "{} added, {} renamed, {} replaced, {} skipped",
                count(Choice::Add),
                count(Choice::Rename),
                count(Choice::Replace),
                count(Choice::Skip)
            ));
            if let Some(text) = crate::maps_ui::list::extras(target, source).text() {
                ui.weak(text);
            }
            ui.checkbox(&mut m.keep_source, format!("Keep \"{}\" as well", source.name));
            dialog::actions(ui, |ui| {
                let cancel = dialog::secondary(ui, "Cancel", true).clicked() || ui.input(|i| i.key_pressed(Key::Escape));
                if dialog::primary(ui, "Merge", true).clicked() {
                    answer = Some(true);
                }
                if cancel {
                    answer = Some(false);
                }
            });
        });
        match answer {
            Some(true) => {
                let m = self.merging.take().unwrap();
                let merged = crate::maps_ui::list::apply_merge(target, source, &m.plan);
                let mut changes = vec![(m.target, Some(merged))];
                if !m.keep_source {
                    changes.push((m.source, None));
                }
                let label = format!("merge {} into {}", source.name, target.name);
                self.change_packs(project, &label, changes);
            }
            Some(false) => self.merging = None,
            None => {}
        }
    }

    pub(super) fn pack_delete_window(&mut self, ctx: &egui::Context, project: &mut Project) {
        let Some(id) = self.confirm_pack_delete.clone() else { return };
        let Some(pack) = project.pack(&id).filter(|_| project.is_writable()) else {
            self.confirm_pack_delete = None;
            return;
        };
        let (name, n) = (pack.name.clone(), pack.maps.len());
        let noun = if n == 1 { "map definition" } else { "map definitions" };
        let answer = confirm_removal(
            ctx,
            "Delete pack",
            &format!("Delete “{name}” and its {n} {noun}?"),
            "The file bytes stay unchanged. Press Ctrl+Z to restore the pack.",
            "Delete",
        );
        match answer {
            Some(true) => {
                self.confirm_pack_delete = None;
                self.change_packs(project, &format!("delete pack {name}"), vec![(id, None)]);
            }
            Some(false) => self.confirm_pack_delete = None,
            None => {}
        }
    }

    pub(super) fn delete_window(&mut self, ctx: &egui::Context, project: &mut Project) {
        let Some((pack_id, map_id)) = self.confirm_delete.clone() else { return };
        let Some(pack) = project.pack(&pack_id).filter(|p| project.is_writable() && !p.is_source()).cloned() else {
            self.confirm_delete = None;
            return;
        };
        let Some(map) = pack.map(&map_id).cloned() else {
            self.confirm_delete = None;
            return;
        };
        // A potential map stays on the dismissed list so the detector skips it.
        let answer = if map.potential {
            confirm_removal(
                ctx,
                "Dismiss potential map",
                &format!("Dismiss “{}” from “{}”?", map.name, pack.name),
                "Detection will skip this map. Right-click the pack to restore it. The file bytes stay unchanged.",
                "Dismiss",
            )
        } else {
            confirm_removal(
                ctx,
                "Delete map",
                &format!("Delete the definition of “{}” from “{}”?", map.name, pack.name),
                "The file bytes stay unchanged. Press Ctrl+Z to restore the definition.",
                "Delete",
            )
        };
        match answer {
            Some(true) if map.potential => {
                self.confirm_delete = None;
                if let Some(after) = pack.with_dismissed(std::slice::from_ref(&map_id)) {
                    let r = project.save_pack(after.clone());
                    if r.is_ok() {
                        self.record(format!("dismiss {}", map.name), Some(pack.clone()), &after);
                    }
                    self.report(r);
                    self.windows.retain(|w| w.map_id != map_id);
                }
            }
            Some(true) => {
                let before = pack.clone();
                let mut pack = pack;
                pack.maps.retain(|m| m.map_id != map_id);
                let after = pack.clone();
                let r = project.save_pack(pack);
                if r.is_ok() {
                    self.record(format!("delete {}", map.name), Some(before), &after);
                }
                self.report(r);
                self.windows.retain(|w| w.map_id != map_id);
                self.confirm_delete = None;
            }
            Some(false) => self.confirm_delete = None,
            None => {}
        }
    }
}
