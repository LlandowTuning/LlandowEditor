//! A third project supplies an immutable, saved baseline. No image is
//! transposed or re-encoded to fit the edited donor. The core samples each
//! defined grid in the recipient's physical units at the final coordinates.
use super::*;
use crate::compare::maps::enabled_maps_for;
use le_core::project::Project;
use std::path::{Path, PathBuf};

pub(super) struct Baseline {
    pub(super) input: Input,
    root: PathBuf,
    project: String,
    version: String,
    element: usize,
    element_id: String,
    versions: Vec<(String, String)>,
    elements: Vec<String>,
    maps: Vec<Arc<MapDef>>,
    protected: Vec<Range<usize>>,
    pairs: Vec<Option<usize>>,
}

fn initial(donor: &MapDef, maps: &[Arc<MapDef>]) -> Option<usize> {
    let mut matches = maps.iter().enumerate().filter(|(_, m)| {
        if !donor.symbol.is_empty() { m.symbol == donor.symbol } else { m.name == donor.name && !donor.name.trim().is_empty() }
    });
    let (first, _) = matches.next()?;
    matches.next().is_none().then_some(first)
}

impl Baseline {
    fn open(root: &Path, choice: Option<(&str, usize)>, items: &[Item]) -> Result<Self, String> {
        let p = Project::open_read_only(root).map_err(|e| e.to_string())?;
        let (version, element) = choice.unwrap_or((&p.versions().original_version_id, p.active_index()));
        let el = p.manifest().elements.get(element).ok_or("Missing stock memory")?;
        let v = p.version(version).ok_or("Missing stock version")?;
        let expected = v.elements.get(&el.element_id).ok_or("Stock memory absent from that version")?;
        let data = p.rebuild_version(version, element).map_err(|e| e.to_string())?;
        if expected.length != data.len() as u64 || expected.sha256 != sha256_hex(&data) {
            return Err("Stock version hash mismatch".into());
        }
        let protected = protection::Location::new(&p, element).read(&le_core::checksum::Registry::default())?;
        let maps: Vec<_> = enabled_maps_for(&p, element).into_iter().filter(|m| !m.potential).map(Arc::new).collect();
        let pairs = items.iter().map(|it| initial(&it.map.a_map, &maps)).collect();
        Ok(Self {
            input: Input {
                name: format!("Independent stock · {} · {} · {}", p.manifest().name, v.name, el.name), bytes: Arc::new(data)
            },
            root: root.to_owned(),
            project: p.manifest().project_id.clone(),
            version: version.into(),
            element,
            element_id: el.element_id.clone(),
            versions: p.versions().versions.iter().map(|v| (v.version_id.clone(), v.name.clone())).collect(),
            elements: p.manifest().elements.iter().map(|e| e.name.clone()).collect(),
            maps,
            protected,
            pairs,
        })
    }
    pub(super) fn recheck(&self) -> Result<(), String> {
        let other = Self::open(&self.root, Some((&self.version, self.element)), &[])?;
        if self.project != other.project
            || self.element_id != other.element_id
            || self.input.bytes != other.input.bytes
            || self.protected != other.protected
            || self.maps != other.maps
            || self.input.name != other.input.name
            || self.maps.iter().zip(&other.maps).any(|(a, b)| a.table.0 != b.table.0)
        {
            Err("Independent stock changed. Select and review it again.".into())
        } else {
            Ok(())
        }
    }
    fn selected(&self, i: usize) -> Result<Arc<MapDef>, String> {
        let map = self.pairs.get(i).copied().flatten().and_then(|k| self.maps.get(k)).ok_or("Select one stock map. No unique match.")?;
        if map
            .cell_ranges()
            .into_iter()
            .chain(map.axis_ranges(AxisDir::X))
            .chain(map.axis_ranges(AxisDir::Y))
            .any(|r| protection::hit(&self.protected, r))
        {
            return Err("Stock map overlaps checksum storage".into());
        }
        map.validate(self.input.bytes.len())?;
        Ok(map.clone())
    }
}

impl ImportChanges {
    fn sync_stock(&mut self) {
        if let Some(inputs) = self.inputs.as_mut()
            && let Some(saved) = self.own_original.as_ref()
        {
            inputs.donor_original = self.stock.as_ref().map_or(saved, |s| &s.input).clone();
        }
        for (i, it) in self.items.iter_mut().enumerate() {
            it.stock = self.stock.as_ref().map(|s| s.selected(i));
            it.units_reviewed = false;
            it.axes = AxisPolicy::Refuse;
        }
        self.choices += 1;
        self.built = None;
    }
    pub(super) fn replace_stock(&mut self, stock: Option<Baseline>) {
        if self.stock.is_none() && stock.is_none() {
            return;
        }
        self.stock = stock;
        self.sync_stock();
    }
    pub(super) fn stock_ui(&mut self, ui: &mut egui::Ui) {
        let mut request = None;
        let mut remove = false;
        ui.horizontal_wrapped(|ui| {
            if ui
                .button("Independent stock…")
                .on_hover_text("Select a saved .ltproj directory as the baseline for A. Only B receives changes.")
                .clicked()
                && let Some(path) = rfd::FileDialog::new().set_title("Select stock project (.ltproj)").pick_folder()
            {
                request = Some((path, None));
            }
            if let Some(s) = &self.stock {
                let mut version = s.version.clone();
                let mut element = s.element;
                egui::ComboBox::from_id_salt("baseline version")
                    .selected_text(s.versions.iter().find(|v| v.0 == version).map_or("Version", |v| v.1.as_str()))
                    .show_ui(ui, |ui| {
                        for (id, name) in &s.versions {
                            ui.selectable_value(&mut version, id.clone(), format!("{name} · {id}"));
                        }
                    });
                egui::ComboBox::from_id_salt("baseline element").selected_text(&s.elements[element]).show_ui(ui, |ui| {
                    for (i, name) in s.elements.iter().enumerate() {
                        ui.selectable_value(&mut element, i, name);
                    }
                });
                if version != s.version || element != s.element {
                    request = Some((s.root.clone(), Some((version, element))));
                }
                remove = ui.button("Use A’s own reference").clicked();
            }
        });
        if remove {
            self.replace_stock(None);
            self.refused = None;
        }
        if let Some((path, selection)) = request {
            match Baseline::open(&path, selection.as_ref().map(|(v, e)| (v.as_str(), *e)), &self.items) {
                Ok(s) => {
                    self.replace_stock(Some(s));
                    self.refused = None;
                }
                Err(e) => {
                    self.refuse(format!("Could not switch stock. Previous selection retained. {e}"));
                }
            }
        }
        let Some(s) = &mut self.stock else { return };
        ui.weak("Difference uses B’s reference plus A minus independent stock. Changed B cells are preserved. Verify the stock definition for each row.");
        let mut changed = false;
        egui::ScrollArea::vertical().id_salt("stock-pairs").max_height(135.).show_rows(ui, 25., self.items.len(), |ui, range| {
            for i in range {
                ui.horizontal(|ui| {
                    ui.label(format!("A · {}", self.items[i].map.a_map.name));
                    let caption = |m: &MapDef| format!("{} · {} · {:X}h · {}", m.name, m.symbol, m.address, m.size_text());
                    let sel = &mut s.pairs[i];
                    let text = sel.map_or_else(|| "Choose stock map".into(), |j| caption(&s.maps[j]));
                    egui::ComboBox::from_id_salt(("stock-map", i)).selected_text(text).width(340.).show_ui(ui, |ui| {
                        changed |= ui.selectable_value(sel, None, "Unmatched").changed();
                        for (j, m) in s.maps.iter().enumerate() {
                            changed |= ui.selectable_value(sel, Some(j), caption(m)).changed();
                        }
                    });
                });
            }
        });
        if changed {
            self.sync_stock();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use le_core::DataMode;
    use le_core::maps::{Origin, Pack};

    #[test]
    fn independent_stock_plan_loads_defined_memory_rechecks_and_reports_hashes() {
        let tmp = crate::services::extensions::tests::TempDir::new("stock-baseline");
        let path = tmp.0.join("source.ltproj");
        let mut p = Project::create(&path, "Stock", vec![0, 0, 100]).unwrap();
        let def = |at, element: &str| {
            let mut m = MapDef::new("Torque", element, at, 1, 1, DataMode::U8);
            m.unit = "Nm".into();
            m
        };
        let mut pack = Pack::new("Known", Origin::User);
        pack.maps.push(def(2, &p.active_element().element_id));
        p.save_pack(pack.clone()).unwrap();
        drop(p);
        let a = def(1, "a");
        let b = def(0, "b");
        let sides = Sides {
            a: SideInput::new("Edited", vec![a.clone()], vec![0, 110]),
            b: SideInput::new("Target", vec![b.clone()], vec![80]).with_reference("Original", vec![80]),
        };
        let mut dialog = ImportChanges::default();
        dialog.set_inputs(Inputs::from_sides(&sides, 0, vec![]));
        dialog.start(vec![TickedMap { a: 0, a_map: a, how: compare::How::ByName, b_map: Some(b), same_structure: true }]);
        let s = Baseline::open(&path, None, &dialog.items).unwrap();
        assert_eq!(s.selected(0).unwrap().address, 2);
        dialog.set_axes(0, AxisPolicy::ByIndex);
        dialog.replace_stock(Some(s));
        assert_eq!(dialog.items[0].axes, AxisPolicy::Refuse);
        let built = dialog.built().unwrap();
        assert_eq!(built.plan.proposal.patches[0].after, [90]);
        let report = dialog.report_text("after");
        assert!(report.contains("Independent stock") && report.contains(&sha256_hex(&[0, 0, 100])));
        dialog.apply();
        assert!(matches!(dialog.effects.pop(), Some(Effect::Apply { .. })));
        let mut p = Project::open(&path).unwrap();
        pack.maps[0].address = 1;
        p.save_pack(pack).unwrap();
        drop(p);
        dialog.apply();
        assert!(dialog.effects.is_empty());
        assert!(dialog.refused.as_deref().unwrap().contains("changed"));
        dialog.replace_stock(None);
        assert!(dialog.built().unwrap().plan.proposal.is_empty());
    }
}
