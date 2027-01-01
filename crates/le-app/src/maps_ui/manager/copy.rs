//! Optional selection after a scan or import. A copy is a reviewed personal
//! definition with its own ID. The source pack keeps the original.
use super::*;
use crate::maps_ui::{DEFAULT_PACK_NAME, default_pack};
use crate::services::plugins::review_scan::{interpretation, summary};
use le_core::maps::{Origin, new_id};
use std::collections::{BTreeMap, HashSet};
type Location = (String, u64);
fn location(m: &MapDef) -> Location {
    (m.element_id.clone(), m.address)
}

/// Single-map edits and bulk copies require the same recognition review.
pub(in crate::maps_ui) fn needs_review(rows: &[MapDef]) -> bool {
    rows.iter().any(|m| m.evidence.as_ref().is_some_and(|e| e.conflict))
        || rows.iter().map(interpretation).collect::<HashSet<_>>().len() > 1
}

pub(in crate::maps_ui) fn personal_map(source: &Pack, target: &mut Pack, mut item: MapDef, reason: &str) -> MapDef {
    if item.text_language.is_none() && source.language != target.language {
        item.text_language.clone_from(&source.language);
    }
    target.adopt_references(source, std::slice::from_mut(&mut item));
    item.map_id = new_id();
    item.potential = false;
    if !reason.trim().is_empty() {
        item.comment.push_str(&format!("\nRecognition review — {}", reason.trim()));
        if let Some(evidence) = &mut item.evidence {
            evidence.conflict = false;
        }
    }
    item
}

pub(super) struct Picker {
    source: String,
    // None creates the local default pack on commit. Existing destinations are keyed by ID,
    // never inferred from the order, visibility or display names of packs.
    destination: Option<String>,
    project_id: String,
    generation: u64,
    selected: Vec<bool>,
    search: String,
    conflicts: BTreeMap<Location, Vec<MapDef>>,
    reasons: BTreeMap<Location, String>,
}

impl Picker {
    fn new(source: &Pack, project: &Project, ids: &[String]) -> Self {
        let mut conflicts: BTreeMap<Location, Vec<MapDef>> = BTreeMap::new();
        for m in &source.maps {
            conflicts.entry(location(m)).or_default();
        }
        for (pack, _) in project.pack_list() {
            for map in &pack.maps {
                if let Some(rows) = conflicts.get_mut(&location(map)) {
                    rows.push(map.clone());
                }
            }
        }
        conflicts.retain(|_, rows| needs_review(rows));
        Self {
            conflicts,
            reasons: BTreeMap::new(),
            source: source.pack_id.clone(),
            destination: default_pack(project).map(|p| p.pack_id.clone()),
            project_id: project.manifest().project_id.clone(),
            generation: project.pack_generation(),
            selected: source.maps.iter().map(|map| ids.contains(&map.map_id)).collect(),
            search: String::new(),
        }
    }
}

impl MapsUi {
    /// All source-copy entry points use the same review and destination picker.
    pub(crate) fn copy_to(&mut self, project: &Project, pack_id: &str, map_id: Option<&str>) {
        let ids: Vec<_> = map_id.into_iter().map(str::to_owned).collect();
        self.copy_maps_to(project, pack_id, &ids);
    }

    pub(in crate::maps_ui) fn copy_maps_to(&mut self, project: &Project, pack_id: &str, ids: &[String]) {
        let Some(source) = project.pack(pack_id) else { return };
        if !project.is_writable() || source.maps.is_empty() || default_pack(project).is_some_and(|p| p.pack_id == pack_id) {
            return;
        }
        self.manager.note = None;
        self.manager.copy = Some(Picker::new(source, project, ids));
    }

    pub(super) fn copy_window(&mut self, ctx: &egui::Context, project: &mut Project) {
        let Some(mut picker) = self.manager.copy.take() else { return };
        // Check the revision before interpreting any row indices. The default
        // can change through reordering or a visibility change, too.
        if !project.is_writable() || project.manifest().project_id != picker.project_id || project.pack_generation() != picker.generation {
            self.manager.note = Some(("Map packs changed. Choose the maps to copy again.".into(), true));
            return;
        }
        let Some(source) = project.pack(&picker.source) else { return };
        let default = default_pack(project);
        let mut destinations = vec![(default.map(|pack| pack.pack_id.clone()), DEFAULT_PACK_NAME.to_string())];
        for (pack, enabled) in project.pack_list() {
            if pack.is_source() || pack.pack_id == source.pack_id || default.is_some_and(|p| p.pack_id == pack.pack_id) {
                continue;
            }
            let name = if enabled { pack.name.clone() } else { format!("{} (hidden)", pack.name) };
            destinations.push((Some(pack.pack_id.clone()), name));
        }
        let mut copy = false;
        let mut cancel = false;
        let id = egui::Id::unique(("copy-maps", ctx.viewport_id(), &picker.source));
        let modal = dialog::modal(ctx, id).show(ctx, |ui| {
            let area = ctx.content_rect().size();
            ui.set_width((area.x - 56.).clamp(260., 780.));
            dialog::heading(ui, "Copy maps");
            ui.horizontal_wrapped(|ui| {
                ui.label(format!("From {}", crate::maps_ui::map_tree::label(source, &self.map_providers)));
                ui.label("Copy to");
                let name = destinations.iter().find(|(id, _)| *id == picker.destination).map_or(DEFAULT_PACK_NAME, |(_, s)| s);
                let combo = egui::ComboBox::from_id_salt("copy-destination").selected_text(name).show_ui(ui, |ui| {
                    for (id, label) in &destinations {
                        let response = ui.selectable_value(&mut picker.destination, id.clone(), label);
                        response.widget_info(|| {
                            egui::WidgetInfo::selected(egui::Role::Button, true, picker.destination == *id, format!("Copy to {label}"))
                        });
                    }
                });
                combo.response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::ComboBox, true, "Destination pack"));
            });
            ui.weak("Copies are marked as reviewed. Existing maps are kept and duplicates are skipped.");
            ui.separator();
            let row = ui.text_style_height(&egui::TextStyle::Body).max(ui.spacing().interact_size.y) + 4.;
            let height = (area.y - 250.).clamp(96., 456.).min(94. + source.maps.len() as f32 * row);
            ui.allocate_ui(egui::vec2(ui.available_width(), height), |ui| {
                ui.set_min_height(height);
                crate::services::plugins::map_table::show(ui, &source.maps, &mut picker.selected, &mut picker.search, height);
            });
            let count = picker.selected.iter().filter(|v| **v).count();
            let mut chosen = HashSet::new();
            let mut resolved = true;
            if !picker.conflicts.is_empty() {
                egui::ScrollArea::vertical().id_salt("copy-conflicts").max_height(145.).show(ui, |ui| {
                    for (map, &selected) in source.maps.iter().zip(&picker.selected) {
                        if !selected {
                            continue;
                        }
                        let key = location(map);
                        if let Some(group) = picker.conflicts.get(&key) {
                            if !chosen.insert(key.clone()) {
                                ui.label("Choose only one interpretation for each conflicting location.");
                                resolved = false;
                                continue;
                            }
                            ui.push_id(&key, |ui| {
                                ui.collapsing(
                                    format!("{} @ {:X} · compare {} interpretations", map.element_id, map.address, group.len()),
                                    |ui| {
                                        for m in group {
                                            ui.label(summary(m));
                                        }
                                    },
                                );
                                let reason = picker.reasons.entry(key.clone()).or_default();
                                let label = ui.label("Reason for this choice");
                                ui.add(egui::TextEdit::singleline(reason).char_limit(180)).labelled_by(label.id);
                                resolved &= !reason.trim().is_empty();
                            });
                        }
                    }
                });
            }
            dialog::actions(ui, |ui| {
                cancel = dialog::secondary(ui, "Cancel", true).clicked();
                copy = crate::kit::command(ui, crate::chrome::icon::IMPORT, "Copy selected", true, count > 0 && resolved).clicked();
                ui.weak(format!("{count} selected"));
            });
        });
        if !copy {
            if !cancel && !modal.should_close() {
                self.manager.copy = Some(picker);
            }
            return;
        }

        let mut after = match picker.destination {
            None if default.is_none() => Pack::new(DEFAULT_PACK_NAME, Origin::User),
            Some(id) => {
                let Some(pack) = project.pack(&id).filter(|p| !p.is_source() && p.pack_id != source.pack_id) else { return };
                pack.clone()
            }
            None => return,
        };
        let name = if default.is_some_and(|p| p.pack_id == after.pack_id) { DEFAULT_PACK_NAME.to_owned() } else { after.name.clone() };
        let mut keys: HashSet<_> = after.maps.iter().map(interpretation).collect();
        let mut added = Vec::new();
        let mut skipped = 0;
        for (map, selected) in source.maps.iter().zip(picker.selected) {
            if !selected {
                continue;
            }
            // Remap conflicting table and symbol IDs before comparing definitions.
            let reason = picker.reasons.get(&location(map)).map_or("", String::as_str);
            let item = personal_map(source, &mut after, map.clone(), reason);
            if !keys.insert(interpretation(&item)) {
                skipped += 1;
                continue;
            }
            added.push(item);
        }
        if added.is_empty() {
            self.manager.note = Some((format!("All selected maps are already in {name}."), false));
            return;
        }
        let label = format!("Copy {} to {name}", packs::map_count(added.len()));
        let mut message = format!("Copied {} to {name}.", packs::map_count(added.len()));
        if skipped > 0 {
            message.push_str(&format!(" Skipped {skipped} duplicate{}.", if skipped == 1 { "" } else { "s" }));
        }
        after.maps.extend(added);
        let copied_to = after.pack_id.clone();
        if self.change_packs(project, &label, vec![(copied_to.clone(), Some(after))]) {
            self.unfold_pack(project, &copied_to);
            self.manager.note = Some((message, false));
        } else {
            self.manager.note = self.problem.clone().map(|text| (text, true));
        }
    }
}
