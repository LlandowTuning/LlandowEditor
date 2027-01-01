//! The vehicle, engine, ECU, client and notes fields, on tabs. Used by the
//! new-project dialog and by Project properties, so both look the same.
//! Values are kept as typed; empty ones are not stored. A last tab holds the
//! user's own fields (`le_core::index::own`), when there are any.

use std::collections::BTreeMap;

use eframe::egui;
use le_core::index::own::{self, Kind, OwnFields, OwnKey};
use le_core::index::{OWN_GROUP, keys};
use le_services::identify::Identity;

use crate::chrome::icon;
use crate::kit::{TabItem, tabs};

#[derive(Default)]
pub struct Details {
    pub values: BTreeMap<&'static str, String>,
    tab: usize,
    /// The own fields as the project held them when the form was filled. A
    /// value left as it was is never refused or rewritten, whatever kind this
    /// computer gives its field.
    own_opened: BTreeMap<&'static str, String>,
    /// What is wrong with a value typed into an own field, as last drawn.
    own_problem: Option<String>,
}

impl Details {
    /// The editor's fields, and every own field `properties` holds, whether
    /// this computer has a field of that name or not.
    pub fn from_properties(properties: &BTreeMap<String, String>) -> Self {
        let mut values: BTreeMap<&'static str, String> =
            keys::all().map(|(k, _)| (k, properties.get(k).cloned().unwrap_or_default())).collect();
        let own_opened: BTreeMap<&'static str, String> =
            own::keys_in(properties.keys()).into_iter().map(|k| (k.property(), properties[k.property()].clone())).collect();
        values.extend(own_opened.iter().map(|(k, v)| (*k, v.clone())));
        Self { values, tab: 0, own_opened, own_problem: None }
    }

    /// The non-empty values, trimmed, as stored in `project.json`.
    pub fn properties(&self) -> BTreeMap<String, String> {
        self.values.iter().map(|(k, v)| (k.to_string(), v.trim().to_string())).filter(|(_, v)| !v.is_empty()).collect()
    }

    #[cfg(test)]
    pub fn get(&self, key: &str) -> &str {
        self.values.get(key).map_or("", |v| v.trim())
    }

    /// Fill the ECU fields the user has left empty from what identification
    /// found. Never overwrites a typed value. Returns how many were filled.
    pub fn prefill(&mut self, fields: Vec<(&'static str, String)>) -> usize {
        let mut filled = 0;
        for (key, value) in fields {
            let slot = self.values.entry(key).or_default();
            if slot.trim().is_empty() {
                *slot = value;
                filled += 1;
            }
        }
        filled
    }

    /// Why the form cannot be saved as it is: a value typed into an own field
    /// that its kind does not take. Known once the form has been drawn.
    pub fn problem(&self) -> Option<&str> {
        self.own_problem.as_deref()
    }

    /// The own fields to show: the user's, in their order, then those the
    /// project holds that this computer has no field for.
    fn own_keys(&self, defined: &OwnFields) -> Vec<(OwnKey, Option<Kind>)> {
        let mut keys: Vec<(OwnKey, Option<Kind>)> = defined.fields.iter().filter_map(|f| Some((f.key()?, Some(f.kind)))).collect();
        // Already in order of their names: the values are kept sorted by key.
        for key in self.values.keys().filter_map(|k| OwnKey::of_property(k)) {
            if !keys.iter().any(|(k, _)| *k == key) {
                keys.push((key, None));
            }
        }
        keys
    }

    /// Bring what was typed into the form it is stored in ("3,5" as 3.5), and
    /// note the first value its field does not take. A value the project
    /// already held is left alone.
    fn check_own(&mut self, own: &[(OwnKey, Option<Kind>)], editing: Option<OwnKey>) {
        self.own_problem = None;
        for &(key, kind) in own {
            let (Some(kind), Some(value)) = (kind, self.values.get_mut(key.property())) else { continue };
            if self.own_opened.get(key.property()).is_some_and(|was| *was == *value) {
                continue;
            }
            match kind.check(value) {
                Ok(stored) if editing != Some(key) => *value = stored,
                Ok(_) => {}
                Err(why) => {
                    self.own_problem.get_or_insert_with(|| format!("{}: {why}.", key.name()));
                }
            }
        }
    }

    /// Draw the tabs and the current tab's fields.
    pub fn show(&mut self, ui: &mut egui::Ui, id: &str, enabled: bool) {
        let defined = crate::project::own_fields::get(ui.ctx());
        let own = self.own_keys(&defined);
        let icons: [_; keys::GROUPS.len()] = [icon::CAR, icon::ENGINE, icon::CHIP, icon::PERSON, icon::NOTE];
        let wide = ui.available_width() >= 480.0;
        let mut items: Vec<TabItem<'_, usize>> = (0..keys::GROUPS.len())
            .map(|i| {
                let item = TabItem::new(i, keys::GROUPS[i].0);
                if wide { item.icon(icons[i]) } else { item }
            })
            .collect();
        // The tab is only there when there is something on it.
        let own_tab = keys::GROUPS.len();
        if !own.is_empty() {
            let item = TabItem::new(own_tab, OWN_GROUP);
            items.push(if wide { item.icon(icon::LIST) } else { item });
        }
        if self.tab >= items.len() {
            self.tab = 0;
        }
        if let Some(tab) = tabs(ui, self.tab, &items) {
            self.tab = tab;
        }
        ui.add_space(6.0);
        let mut editing = None;
        ui.add_enabled_ui(enabled, |ui| {
            ui.push_id((id, self.tab), |ui| {
                ui.spacing_mut().item_spacing.y = 6.0;
                if self.tab == own_tab {
                    editing = self.show_own(ui, &own);
                    return;
                }
                let (_, fields) = keys::GROUPS[self.tab];
                for &(key, label) in fields {
                    let value = self.values.entry(key).or_default();
                    if key == keys::NOTES {
                        let l = ui.label(label);
                        ui.add(egui::TextEdit::multiline(value).desired_width(f32::INFINITY).desired_rows(8)).labelled_by(l.id);
                        continue;
                    }
                    field_row(ui, label, |ui, id| {
                        let mut field = egui::TextEdit::singleline(value).desired_width(f32::INFINITY);
                        if matches!(key, keys::VIN | keys::ENGINE_CODE | keys::ECU_HARDWARE | keys::ECU_SOFTWARE | keys::ECU_VEHICLE_NUMBER)
                        {
                            field = field.font(egui::TextStyle::Monospace);
                        }
                        ui.add(field).labelled_by(id);
                    });
                }
            });
        });
        self.check_own(&own, editing);
        if let Some(problem) = &self.own_problem {
            ui.colored_label(ui.visuals().error_fg_color, problem);
        }
    }

    /// The own fields, each with the editor of its kind. Returns the field
    /// being typed in, which is not tidied until the typing is over.
    fn show_own(&mut self, ui: &mut egui::Ui, own: &[(OwnKey, Option<Kind>)]) -> Option<OwnKey> {
        let mut editing = None;
        for &(key, kind) in own {
            let mut value = self.values.get(key.property()).cloned().unwrap_or_default();
            let mut response = None;
            field_row(ui, key.name(), |ui, id| {
                response = Some(crate::project::own_fields::value_editor(ui, kind.unwrap_or(Kind::Text), &mut value, id));
            });
            let Some(response) = response else { continue };
            if kind.is_none() {
                response.clone().on_hover_text("This computer has no field of this name, so it is shown as text.");
            }
            if response.has_focus() {
                editing = Some(key);
            }
            if !response.changed() {
                continue;
            }
            // A field the project does not hold and nobody filled in is not
            // in the form at all, so the form does not count as changed.
            if value.trim().is_empty() && !self.own_opened.contains_key(key.property()) {
                self.values.remove(key.property());
            } else {
                self.values.insert(key.property(), value);
            }
        }
        ui.weak("Fields are added and removed in Preferences, on the Project fields page.");
        editing
    }
}

/// Align project names and file metadata with the same fields on every tab.
pub(super) fn field_row(ui: &mut egui::Ui, label: &str, value: impl FnOnce(&mut egui::Ui, egui::Id)) {
    let label_width = (egui::TextStyle::Body.resolve(ui.style()).size * 13.0).min(ui.available_width() * 0.4);
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 12.0;
        let l = ui.allocate_ui_with_layout(
            egui::vec2(label_width, ui.spacing().interact_size.y),
            egui::Layout::left_to_right(egui::Align::Center),
            |ui| {
                ui.set_width(label_width);
                ui.add(egui::Label::new(label).wrap())
            },
        );
        value(ui, l.inner.id);
    });
}

/// Where the project's first file came from (UX-12), kept as a project
/// property so the browser can show it from the index.
/// Also: who created the project from that file.
pub use le_core::index::keys::{IMPORT_SOURCE, IMPORTED_BY};

pub use le_core::project::versions::{add_import_note, import_record, os_user};

/// The project fields identification can fill, from one identity.
pub fn identity_fields(identity: &Identity) -> Vec<(&'static str, String)> {
    let model = identity.model.clone().or_else(|| identity.family.clone());
    [
        (keys::ECU_MAKER, identity.maker.clone()),
        (keys::ECU_MODEL, model),
        (keys::ECU_HARDWARE, identity.hardware.clone()),
        (keys::ECU_SOFTWARE, identity.software.clone()),
        (keys::ECU_VEHICLE_NUMBER, identity.vehicle_number.clone()),
        (keys::PROCESSOR, identity.processor.clone()),
    ]
    .into_iter()
    .filter_map(|(k, v)| v.map(|v| v.trim().to_string()).filter(|v| !v.is_empty()).map(|v| (k, v)))
    .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prefill_keeps_what_was_typed() {
        let mut d = Details::from_properties(&BTreeMap::new());
        *d.values.get_mut(keys::ECU_SOFTWARE).unwrap() = "typed".into();
        let id =
            Identity { maker: Some("Bosch".into()), family: Some("ME7".into()), software: Some("1037359305".into()), ..Default::default() };
        assert_eq!(d.prefill(identity_fields(&id)), 2);
        assert_eq!(d.get(keys::ECU_MAKER), "Bosch");
        assert_eq!(d.get(keys::ECU_MODEL), "ME7");
        assert_eq!(d.get(keys::ECU_SOFTWARE), "typed");
        assert_eq!(d.properties().len(), 3);
    }

    #[test]
    fn the_ecu_fields_are_read_under_their_own_names_only() {
        let old: BTreeMap<String, String> = [("ecu".to_string(), "ME7.0".to_string())].into();
        assert_eq!(Details::from_properties(&old).get(keys::ECU_MODEL), "");
    }
}
