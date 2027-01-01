//! User-local, named edit sets. No executable text, address matching or file picker.
use super::*;
use le_core::{Image, limits::MAX_SMALL_FILE_BYTES, maps::recipe::SavedEdit, project::fsio};
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
};

type Sets = BTreeMap<String, Vec<SavedEdit>>;

#[derive(Default)]
pub(super) struct Library {
    sets: Sets,
    selected: String,
}

fn path() -> Result<PathBuf, String> {
    Ok(crate::app::settings::config_dir().ok_or("Cannot find the editor settings folder.")?.join("saved-edits.json"))
}

fn read(path: &Path) -> Result<Sets, String> {
    match fsio::read_bounded(path, MAX_SMALL_FILE_BYTES) {
        Ok(bytes) => serde_json::from_slice(&bytes).map_err(|e| format!("Cannot read saved edits. {e}")),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Sets::default()),
        Err(e) => Err(e.to_string()),
    }
}

fn save(path: &Path, name: &str, steps: Vec<SavedEdit>) -> Result<(), String> {
    let mut sets = read(path)?;
    if name.is_empty() || steps.is_empty() {
        return Err("Enter a name and select changes to save.".into());
    }
    if sets.contains_key(name) {
        return Err("That name already exists. Choose another name.".into());
    }
    sets.insert(name.into(), steps);
    let bytes = serde_json::to_vec(&sets).map_err(|e| e.to_string())?;
    if bytes.len() as u64 > MAX_SMALL_FILE_BYTES {
        return Err("The saved edits exceed the local settings file size limit.".into());
    }
    std::fs::create_dir_all(path.parent().ok_or("Missing settings folder.")?).map_err(|e| e.to_string())?;
    fsio::atomic_write(path, &bytes).map_err(|e| e.to_string())
}

pub(super) fn open() -> Dialog {
    match path().and_then(|file| read(&file)) {
        Ok(sets) => {
            let selected = sets.keys().next().cloned().unwrap_or_default();
            Dialog::new(Task::Replay(Library { sets, selected }))
        }
        Err(e) => {
            let mut d = Dialog::new(Task::Replay(Library::default()));
            d.error = Some(e);
            d
        }
    }
}

fn locate(packs: Packs<'_>, element: &str, step: &SavedEdit) -> Result<MapIndex, String> {
    let mut found = None;
    for (pi, (pack, enabled)) in packs.iter().enumerate() {
        if !enabled || pack.is_source() {
            continue;
        }
        for (mi, m) in pack.maps.iter().enumerate() {
            if m.element_id == element && step.matches(m) && found.replace((pi, mi)).is_some() {
                return Err("Ambiguous match in enabled, editable packs.".into());
            }
        }
    }
    found.ok_or("No matching definition in enabled, editable packs.".into())
}

impl Library {
    pub(super) fn controls(&mut self, ui: &mut Ui) -> (bool, bool) {
        if self.sets.is_empty() {
            ui.label("No saved edits. Select maps, preview a numeric edit and choose Save edit set.");
            return (false, false);
        }
        let mut changed = false;
        let mut run = false;
        ui.horizontal_wrapped(|ui| {
            egui::ComboBox::from_label("Edit set").width(220.).selected_text(&self.selected).show_ui(ui, |ui| {
                for name in self.sets.keys() {
                    changed |= ui.selectable_value(&mut self.selected, name.clone(), name).changed();
                }
            });
            run = dialog::secondary(ui, "Preview saved edits", true).clicked();
        });
        ui.weak("Matches confirmed maps by exact ID or, without an ID, exact name. Review the target, units and values before applying.");
        let steps = &self.sets[&self.selected];
        let height = ui.text_style_height(&egui::TextStyle::Body);
        egui::ScrollArea::vertical().id_salt("edit-set-steps").max_height(66.).show_rows(ui, height, steps.len(), |ui, range| {
            for i in range {
                ui.add(egui::Label::new(steps[i].label()).truncate());
            }
        });
        (changed, run)
    }

    pub(super) fn review(&self, packs: Packs<'_>, project: &Project, image: &Image) -> (Vec<Target>, Vec<String>) {
        let mut rows = Vec::new();
        let mut blocked = Vec::new();
        let Some(steps) = self.sets.get(&self.selected) else {
            return (rows, vec!["No saved edit selected.".into()]);
        };
        let element = &project.active_element().element_id;
        let mut seen = HashSet::new();
        for step in steps {
            let review = || -> Result<Target, String> {
                let key = locate(packs, element, step)?;
                let m = packs[key.0].0.with_table(get(packs, key));
                let result = step.review(&m, image)?;
                let mut row = Target::new(key, "", Ok(result.preview), true);
                if result.already_applied > 0 {
                    row.reason = format!("{} already applied", result.already_applied);
                }
                Ok(row)
            };
            match review() {
                Ok(row) if seen.insert(row.key) => rows.push(row),
                Ok(_) => blocked.push(format!("{} · Repeated map", step.label())),
                Err(e) => blocked.push(format!("{} · {e}", step.label())),
            }
        }
        (rows, blocked)
    }
}

impl Dialog {
    fn record(
        &self,
        packs: Packs<'_>,
        project: &Project,
        grid: &HexGrid,
        registry: &le_core::checksum::Registry,
        path: &Path,
    ) -> Result<(), String> {
        let Task::Edit { op, .. } = self.task else { return Err("Choose a numeric edit.".into()) };
        let _ = self.proposal(packs, project, grid, registry)?;
        let operation = entry_op(op, &self.text)?;
        let element = &project.active_element().element_id;
        let mut saved = Vec::new();
        for row in self.rows.iter().filter(|row| row.checked && row.count() > 0) {
            let map = packs[row.key.0].0.with_table(get(packs, row.key));
            let reviewed = &row.preview.as_ref().map_err(String::clone)?.changes;
            let selected = reviewed.iter().enumerate().filter_map(|(i, c)| (!row.omitted.contains(&i)).then_some(c));
            let step = SavedEdit::capture(&map, &grid.image, &operation, selected)?;
            if locate(packs, element, &step)? != row.key {
                return Err("Choose an enabled map in this element.".into());
            }
            saved.push(step);
        }
        save(path, self.save_name.trim(), saved)
    }

    pub(super) fn save_controls(
        &mut self,
        ui: &mut Ui,
        packs: Packs<'_>,
        project: &Project,
        grid: &HexGrid,
        registry: &le_core::checksum::Registry,
    ) {
        ui.horizontal_wrapped(|ui| {
            let l = ui.label("Edit set name");
            ui.add(egui::TextEdit::singleline(&mut self.save_name).desired_width(170.)).labelled_by(l.id);
            if ui
                .add_enabled(!self.save_name.trim().is_empty(), egui::Button::new("Save edit set"))
                .on_hover_text("Remember only checked maps and cells on this computer. Leave project bytes unchanged.")
                .clicked()
            {
                self.saved = None;
                self.error = None;
                match path().and_then(|file| self.record(packs, project, grid, registry, &file)) {
                    Ok(()) => {
                        self.saved =
                            Some(format!("Saved “{}”. Right-click a map and choose Saved edits to preview it.", self.save_name.trim()))
                    }
                    Err(why) => self.error = Some(why),
                }
            }
        });
        if let Some(message) = &self.saved {
            ui.weak(message);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use le_core::DataMode;

    #[test]
    fn saved_set_dry_runs_on_moved_map_and_blocks_duplicate_or_missing_matches() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("saved-edits.json");
        let p = Project::create(&dir.path().join("p.ltproj"), "P", vec![1; 8]).unwrap();
        let element = &p.manifest().elements[0].element_id;
        let mut pack = Pack::new("Test", Origin::User);
        let mut m = MapDef::new("Curve", element, 0, 2, 1, DataMode::U8);
        m.unit = "K".into();
        pack.maps.push(m.clone());
        let grid = HexGrid::new(Image::new(vec![1; 8]));
        let mut record = Dialog::new(Task::Edit { targets: BTreeSet::from([(0, 0)]), op: EntryOp::Add });
        record.text = "2".into();
        record.save_name = "Test".into();
        record.preview(&[(&pack, true)], &p, &grid);
        record.rows[0].omitted.insert(1);
        let registry = le_core::checksum::Registry::default();
        record.record(&[(&pack, true)], &p, &grid, &registry, &path).unwrap();
        assert!(record.record(&[(&pack, true)], &p, &grid, &registry, &path).is_err());
        let p = Project::create(&dir.path().join("target.ltproj"), "Target", vec![1; 8]).unwrap();
        let grid = HexGrid::new(Image::new(vec![1; 8]));
        m.element_id = p.active_element().element_id.clone();
        let mut pack = Pack::new("Target definitions", Origin::User);
        pack.maps.push(m.clone());
        let mut replay = Dialog::new(Task::Replay(Library { sets: read(&path).unwrap(), selected: "Test".into() }));
        pack.maps[0].address = 4;
        replay.preview(&[(&pack, true)], &p, &grid);
        let proposal = replay.proposal(&[(&pack, true)], &p, &grid, &registry).unwrap();
        assert_eq!(proposal.patches.len(), 1);
        assert_eq!(proposal.patches[0].offset, 4);
        assert_eq!(proposal.patches[0].after, [3]);
        assert_eq!(grid.image.data(), &[1; 8]);
        // A source pack with the same identifiers is neither a replay
        // destination nor an ambiguous match for its editable copy.
        let mut source = Pack::new("Source", Origin::Imported);
        source.maps.push(m.clone());
        let both = [(&source, true), (&pack, true)];
        replay.preview(&both, &p, &grid);
        assert_eq!(replay.rows[0].key, (1, 0));
        assert!(replay.proposal(&both, &p, &grid, &registry).is_ok());
        replay.preview(&[(&source, true)], &p, &grid);
        assert!(replay.rows.is_empty() && !replay.blocked.is_empty());
        let mut edit = Dialog::new(Task::Edit { targets: BTreeSet::from([(0, 0)]), op: EntryOp::Add });
        edit.text = "2".into();
        edit.preview(&both, &p, &grid);
        assert!(!edit.rows[0].checked);
        edit.rows[0].checked = true;
        assert!(edit.proposal(&both, &p, &grid, &registry).unwrap_err().contains("source maps"));
        pack.maps.push(m);
        replay.preview(&[(&pack, true)], &p, &grid);
        assert!(replay.blocked[0].contains("Ambiguous"));
        assert!(replay.proposal(&[(&pack, true)], &p, &grid, &registry).is_err());
        replay.preview(&[(&pack, false)], &p, &grid);
        assert!(replay.blocked[0].contains("No matching"));
    }
}
