//! A reviewed set of independent, exact property replacements. Blank-field
//! suggestions require an explicit matching key and a single agreed value.

use super::*;
use le_core::index::keys;
use le_core::project::{MANIFEST, Project, fsio::Fingerprint};
use std::collections::BTreeMap;

#[derive(Clone)]
pub(super) struct Edit {
    field: &'static str,
    fill: bool,
    key: &'static str,
    second: &'static str,
    before: String,
    after: String,
}
impl Default for Edit {
    fn default() -> Self {
        Self { field: keys::CLIENT_NAME, fill: false, key: "", second: "", before: String::new(), after: String::new() }
    }
}

fn label(name: &str) -> &'static str {
    keys::all().find(|(key, _)| *key == name).map_or("Choose a key", |(_, label)| label)
}

#[derive(Clone, PartialEq, Eq)]
struct Record {
    path: PathBuf,
    name: String,
    manifest: String,
    versions: String,
    value: String,
    key: Vec<String>,
}

impl Record {
    fn read(project: &Project, edit: &Edit) -> Result<Self, String> {
        let property = |key: &str| project.manifest().properties.get(key).map(|s| s.trim().to_owned()).unwrap_or_default();
        Ok(Self {
            path: project.root().to_path_buf(),
            name: project.manifest().name.clone(),
            manifest: project.manifest_fingerprint().ok_or("Cannot confirm project properties.")?.to_string(),
            versions: project.versions_fingerprint().ok_or("Cannot confirm saved version history.")?.to_string(),
            value: property(edit.field),
            key: [edit.key, edit.second].into_iter().filter(|key| edit.fill && !key.is_empty()).map(property).collect(),
        })
    }
}

fn placeholder(value: &str) -> bool {
    let compact: String = value.chars().filter(|c| c.is_alphanumeric()).flat_map(char::to_lowercase).collect();
    compact.chars().all(|c| c == '0')
        || matches!(
            compact.as_str(),
            "na" | "none" | "unknown" | "unset" | "null" | "tbc" | "tbd" | "notapplicable" | "notavailable" | "notset" | "missing"
        )
        || compact.len() >= 3 && compact.chars().all(|c| c == 'x')
}

struct Row {
    old: Record,
    proposal: Option<String>,
    donors: Vec<usize>,
    reason: String,
    apply: bool,
}

pub(super) struct Plan {
    edit: Edit,
    rows: Vec<Row>,
}

impl Plan {
    fn preview(paths: Vec<PathBuf>, edit: Edit, progress: &Progress) -> Result<Self, String> {
        if edit.fill {
            if edit.key.is_empty() || edit.key == edit.field || edit.second == edit.field || edit.key == edit.second {
                return Err("Choose a separate, nonempty matching key.".into());
            }
        } else if edit.before.trim().is_empty() || edit.after.trim().is_empty() || edit.before.trim() == edit.after.trim() {
            return Err("Enter the exact current value and a different replacement.".into());
        }
        let mut rows = Vec::new();
        let mut by_key = BTreeMap::<Vec<String>, Vec<usize>>::new();
        for (i, path) in paths.into_iter().enumerate() {
            progress.step(i)?;
            let p = Project::open_read_only(&path).map_err(|e| format!("{} · {e}", path.display()))?;
            let old = Record::read(&p, &edit)?;
            if edit.fill && old.key.iter().all(|v| !placeholder(v)) && !placeholder(&old.value) {
                by_key.entry(old.key.clone()).or_default().push(i);
            }
            rows.push(Row { old, proposal: None, donors: Vec::new(), reason: String::new(), apply: false });
        }
        for i in 0..rows.len() {
            let old = &rows[i].old;
            let mut donors = Vec::new();
            let mut proposal = None;
            let reason = if !edit.fill {
                if old.value == edit.before.trim() {
                    proposal = Some(edit.after.trim().to_owned());
                    "Exact match".to_owned()
                } else {
                    "Different value kept".into()
                }
            } else if !old.value.is_empty() {
                "Existing value kept".into()
            } else if let Some(index) = old.key.iter().position(|v| placeholder(v)) {
                format!("Missing or placeholder {}", label([edit.key, edit.second][index]))
            } else if let Some(indices) = by_key.get(&old.key) {
                let value = &rows[indices[0]].old.value;
                if indices.iter().all(|&j| &rows[j].old.value == value) {
                    proposal = Some(value.clone());
                    donors = indices.clone();
                    let names = indices
                        .iter()
                        .map(|&j| format!("{} ({})", rows[j].old.name, rows[j].old.path.display()))
                        .collect::<Vec<_>>()
                        .join(", ");
                    let keys = [edit.key, edit.second]
                        .into_iter()
                        .zip(&old.key)
                        .map(|(k, v)| format!("{} {v}", label(k)))
                        .collect::<Vec<_>>()
                        .join(" + ");
                    format!("{keys} · from {names}")
                } else {
                    "Conflicting values for the matching key".into()
                }
            } else {
                "No matching value".into()
            };
            let row = &mut rows[i];
            row.donors = donors;
            row.reason = reason;
            row.apply = proposal.is_some();
            row.proposal = proposal;
        }
        Ok(Self { edit, rows })
    }

    fn update(&self, i: usize, latest: &Self) -> Result<(), String> {
        let row = &self.rows[i];
        let proposed = row.proposal.as_deref().ok_or("No reviewed value.")?;
        let now = &latest.rows[i];
        if now.old != row.old || now.proposal != row.proposal || now.donors != row.donors {
            return Err("Project or matching values changed. Review again.".into());
        }
        let mut p = Project::open(&row.old.path).map_err(|e| e.to_string())?;
        if !p.is_writable() {
            return Err("Project is locked or read-only.".into());
        }
        if Record::read(&p, &self.edit)? != row.old {
            return Err("Project changed since review.".into());
        }
        for &donor in &row.donors {
            let source = &self.rows[donor].old;
            let current = Fingerprint::of_file(&source.path.join(MANIFEST)).map_err(|e| e.to_string())?;
            if current.is_none_or(|f| f.sha256 != source.manifest) {
                return Err("A matching source changed. Review again.".into());
            }
        }
        p.set_property(self.edit.field, proposed).map_err(|e| e.to_string())
    }

    fn apply(self, progress: &Progress) -> Result<Vec<String>, String> {
        let paths = self.rows.iter().map(|r| r.old.path.clone()).collect();
        let latest = Self::preview(paths, self.edit.clone(), progress)?;
        let mut result = Vec::new();
        for (i, row) in self.rows.iter().enumerate().filter(|(_, row)| row.apply) {
            if progress.step(i + self.rows.len()).is_err() {
                result.push("Stopped. Remaining projects were left unchanged.".into());
                break;
            }
            let status = match self.update(i, &latest) {
                Ok(()) => {
                    format!("Updated {} · {} → {}", label(self.edit.field), row.old.value, row.proposal.as_deref().unwrap_or_default())
                }
                Err(e) => format!("Skipped or could not save · {e}"),
            };
            result.push(format!("{} · {status}", row.old.path.display()));
        }
        Ok(result)
    }
}

impl Library {
    pub(super) fn edit_fields(&mut self, ui: &mut egui::Ui, paths: &[PathBuf]) {
        ui.collapsing("Edit project fields…", |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.label("Field");
                egui::ComboBox::from_id_salt("edit-field").selected_text(label(self.edit.field)).show_ui(ui, |ui| {
                    for (key, text) in keys::all().filter(|(key, _)| *key != keys::NOTES) {
                        ui.selectable_value(&mut self.edit.field, key, text);
                    }
                });
                ui.selectable_value(&mut self.edit.fill, false, "Replace exact value");
                ui.selectable_value(&mut self.edit.fill, true, "Suggest missing values");
            });
            ui.horizontal_wrapped(|ui| {
                if self.edit.fill {
                    ui.label("Match selected projects by");
                    egui::ComboBox::from_id_salt("match-by").selected_text(label(self.edit.key)).show_ui(ui, |ui| {
                        for key in [keys::CLIENT_NUMBER, keys::VIN, keys::LICENCE_PLATE, keys::ECU_HARDWARE, keys::ECU_SOFTWARE] {
                            if key != self.edit.field {
                                ui.selectable_value(&mut self.edit.key, key, label(key));
                            }
                        }
                    });
                    if self.edit.second == self.edit.key || self.edit.second == self.edit.field {
                        self.edit.second = "";
                    }
                    ui.label("And");
                    egui::ComboBox::from_id_salt("match-also").selected_text(if self.edit.second.is_empty() { "Optional" } else { label(self.edit.second) }).show_ui(ui, |ui| {
                        ui.selectable_value(&mut self.edit.second, "", "Optional");
                        for key in [keys::CLIENT_NUMBER, keys::VIN, keys::LICENCE_PLATE, keys::ECU_HARDWARE, keys::ECU_SOFTWARE] {
                            if key != self.edit.field && key != self.edit.key {
                                ui.selectable_value(&mut self.edit.second, key, label(key));
                            }
                        }
                    });
                } else {
                    field(ui, "Current", &mut self.edit.before, 150.);
                    field(ui, "Replacement", &mut self.edit.after, 150.);
                }
                if dialog::secondary(ui, "Preview field changes", !paths.is_empty()).clicked() {
                    let paths = paths.to_vec();
                    let edit = self.edit.clone();
                    self.start(ui.ctx(), "Checking saved fields", paths.len(), move |progress| {
                        Plan::preview(paths, edit, progress).map(Outcome::Metadata)
                    });
                }
            });
            ui.weak("Only selected projects participate. All selected keys must match and sources must agree. Blank or placeholder keys are skipped.");
        });
    }
    pub(super) fn metadata_ui(&mut self, ui: &mut egui::Ui) {
        let Some(plan) = self.metadata.as_mut() else { return };
        ui.heading(format!("Review {} · {} selected projects", label(plan.edit.field), plan.rows.len()));
        ui.weak("Clear any exceptions. Each project is rechecked before saving. Locked and changed rows are skipped.");
        egui::ScrollArea::vertical().max_height(360.).id_salt("metadata-review").show(ui, |ui| {
            for (i, row) in plan.rows.iter_mut().enumerate() {
                ui.push_id(i, |ui| {
                    ui.horizontal_wrapped(|ui| {
                        let value = if row.old.value.is_empty() { "(empty)" } else { &row.old.value };
                        let before_after = if let Some(after) = &row.proposal { format!("{value} → {after}") } else { value.to_owned() };
                        ui.add_enabled(row.proposal.is_some(), egui::Checkbox::new(&mut row.apply, &row.old.name))
                            .on_hover_text(row.old.path.display().to_string());
                        ui.label(before_after);
                        ui.weak(&row.reason);
                    });
                });
            }
        });
        let count = plan.rows.iter().filter(|r| r.apply).count();
        ui.horizontal_wrapped(|ui| {
            if dialog::secondary(ui, "Back", true).clicked() {
                self.metadata = None;
            }
            if dialog::primary(ui, &format!("Apply to {count} projects"), count > 0).clicked()
                && let Some(plan) = self.metadata.take()
            {
                self.start(ui.ctx(), "Checking and saving fields", plan.rows.len() * 2, move |progress| {
                    plan.apply(progress).map(Outcome::Updated)
                });
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::services::extensions::tests::TempDir;
    fn project(dir: &TempDir, name: &str, client: &str, job: &str) -> PathBuf {
        let path = dir.0.join(format!("{name}.ltproj"));
        let props = BTreeMap::from([(keys::CLIENT_NAME.to_owned(), client.to_owned()), (keys::CLIENT_NUMBER.to_owned(), job.to_owned())]);
        Project::create_with(&path, name, vec![0; 16], props).unwrap();
        path
    }
    fn clients(paths: &[PathBuf]) -> Vec<String> {
        paths
            .iter()
            .map(|p| Project::open_read_only(p).unwrap().manifest().properties.get(keys::CLIENT_NAME).cloned().unwrap_or_default())
            .collect()
    }
    #[test]
    fn exact_replacement_preserves_exceptions_and_rejects_stale_rows() {
        let dir = TempDir::new("metadata-replace");
        let paths = vec![
            project(&dir, "a", "Jones Ltd.", "1"),
            project(&dir, "b", "Jones Ltd.", "2"),
            project(&dir, "c", "Jones Ltd.", "3"),
            project(&dir, "d", "Other", "4"),
        ];
        let edit = Edit { before: "Jones Ltd.".into(), after: "Jones Ltd".into(), ..Default::default() };
        let mut plan = Plan::preview(paths.clone(), edit, &Progress::default()).unwrap();
        plan.rows[1].apply = false;
        Project::open(&paths[2]).unwrap().set_property(keys::CLIENT_NAME, "Changed").unwrap();
        let report = plan.apply(&Progress::default()).unwrap();
        assert_eq!(report.len(), 2);
        assert!(report[1].contains("changed"), "{report:?}");
        assert_eq!(clients(&paths), ["Jones Ltd", "Jones Ltd.", "Changed", "Other"]);
    }
    #[test]
    fn placeholder_jobs_are_never_donors_and_composite_keys_partition_candidates() {
        let dir = TempDir::new("metadata-keys");
        let paths = vec![
            project(&dir, "a", "Wrong", "N/A"),
            project(&dir, "b", "", "N/A"),
            project(&dir, "c", "Alpha", "11"),
            project(&dir, "d", "Beta", "11"),
            project(&dir, "e", "", "11"),
        ];
        let mut edit = Edit { fill: true, key: keys::CLIENT_NUMBER, ..Default::default() };
        let plan = Plan::preview(paths.clone(), edit.clone(), &Progress::default()).unwrap();
        assert!(plan.rows.iter().all(|r| r.proposal.is_none()));
        for (index, vin) in [(2, "VIN-A"), (3, "VIN-B"), (4, "VIN-B")] {
            Project::open(&paths[index]).unwrap().set_property(keys::VIN, vin).unwrap();
        }
        edit.second = keys::VIN;
        let plan = Plan::preview(paths, edit, &Progress::default()).unwrap();
        assert_eq!(plan.rows[4].proposal.as_deref(), Some("Beta"));
        assert_eq!(plan.rows[4].donors, vec![3]);
        assert!(plan.rows[4].reason.contains("d.ltproj"));
    }

    #[test]
    fn suggestions_require_consistent_nonempty_keys_and_fresh_sources() {
        let dir = TempDir::new("metadata-fill");
        let paths = vec![
            project(&dir, "a", "Acme", "1"),
            project(&dir, "b", "", "1"),
            project(&dir, "c", "", ""),
            project(&dir, "d", "First", "2"),
            project(&dir, "e", "Second", "2"),
            project(&dir, "f", "", "2"),
        ];
        let edit = Edit { fill: true, key: keys::CLIENT_NUMBER, ..Default::default() };
        let plan = Plan::preview(paths.clone(), edit.clone(), &Progress::default()).unwrap();
        assert!(plan.rows[1].apply);
        assert!(!plan.rows[2].apply && !plan.rows[5].apply);
        Project::open(&paths[0]).unwrap().set_property(keys::CLIENT_NAME, "Replacement").unwrap();
        plan.apply(&Progress::default()).unwrap();
        assert_eq!(clients(&paths)[1], "");
        Plan::preview(paths.clone(), edit, &Progress::default()).unwrap().apply(&Progress::default()).unwrap();
        assert_eq!(clients(&paths), ["Replacement", "Replacement", "", "First", "Second", ""]);
    }
}
