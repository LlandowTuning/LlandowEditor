//! Each recording has an independent setup in local preferences. Recipes
//! store names and required units, never a fallback from a previous run.
use super::*;

#[derive(Clone, Serialize, Deserialize)]
pub(super) struct Parameter {
    name: String,
    pub(super) unit: String,
}

#[derive(Default)]
pub(super) struct Form {
    draft: Setup,
    key: Option<String>,
    name: String,
    value: f64,
    unit: String,
}

impl Recipe {
    pub(super) fn bind_setup(&self, setup: &Setup) -> Result<(Expr, bool), String> {
        let (mut tree, verified) = self.compile()?;
        fn substitute(expr: &mut Expr, start: usize, values: &[f64]) {
            match expr {
                Expr::Input(index) if *index >= start => *expr = Expr::Constant(values[*index - start]),
                Expr::Neg(n) => substitute(n, start, values),
                Expr::Binary(_, a, b) => {
                    substitute(a, start, values);
                    substitute(b, start, values);
                }
                _ => (),
            }
        }
        let mut values = vec![];
        for p in &self.parameters {
            let (value, unit) = setup.values.get(&p.name).ok_or_else(|| format!("Missing setup value · {} [{}]", p.name, p.unit))?;
            let (mul, add) =
                conversion(unit, &p.unit).ok_or_else(|| format!("Setup value {} needs {} or compatible units", p.name, p.unit))?;
            let v = mul * value + add;
            if !v.is_finite() {
                return Err(format!("Invalid setup value · {}", p.name));
            }
            values.push(v);
        }
        substitute(&mut tree, self.inputs.len(), &values);
        Ok((tree, verified))
    }

    pub(super) fn parameters_ui(&mut self, ui: &mut egui::Ui, setup: &Setup) {
        let mut remove = None;
        for (i, slot) in self.parameters.iter().enumerate() {
            ui.horizontal_wrapped(|ui| {
                ui.label(char::from(b'A' + (self.inputs.len() + i) as u8).to_string());
                ui.label(format!("Setup · {} [{}]", slot.name, slot.unit));
                if let Some((v, unit)) = setup.values.get(&slot.name) {
                    ui.monospace(format!("{v} {unit}"));
                } else {
                    ui.colored_label(ui::warning(), "Missing from this setup");
                }
                if ui.small_button("Remove constant").clicked() {
                    remove = Some(i);
                }
            });
        }
        if let Some(i) = remove {
            self.parameters.remove(i);
        }
        if !setup.values.is_empty() && self.inputs.len() + self.parameters.len() < MAX_INPUTS {
            ui.menu_button("Add setup constant", |ui| {
                for (name, (v, unit)) in &setup.values {
                    if !self.parameters.iter().any(|p| p.name == *name) && ui.button(format!("{name} · {v} {unit}")).clicked() {
                        self.parameters.push(Parameter { name: name.clone(), unit: unit.clone() });
                        ui.close();
                    }
                }
            });
        }
    }
}

impl Panel {
    pub(crate) fn load_setup(&mut self, log: &Log, prefs: &Preferences) {
        if prefs.setups.is_empty() || log.channels.is_empty() {
            return;
        }
        let key = recording_key(log);
        self.setup = prefs.setups.get(&key).cloned().unwrap_or_default();
        self.form.draft = self.setup.clone();
        self.form.key = Some(key);
    }

    pub(crate) fn version(&self) -> &str {
        &self.setup.version
    }

    fn save_setup(&mut self, prefs: &mut Preferences, log: &mut Log) -> Result<(), String> {
        let next = &self.form.draft;
        let mut replacements = vec![];
        for (name, a) in &self.active {
            if !a.recipe.parameters.is_empty() {
                replacements.push((name.clone(), a.recipe.bind_setup(next).map_err(|e| format!("{name} · {e}"))?.0));
            }
        }
        let key = self.form.key.get_or_insert_with(|| recording_key(log)).clone();
        let old = prefs.setups.insert(key.clone(), next.clone());
        if let Err(e) = prefs.save() {
            if let Some(previous) = old {
                prefs.setups.insert(key, previous);
            } else {
                prefs.setups.remove(&key);
            }
            return Err(e);
        }
        if next.values != self.setup.values {
            for i in self.quick_setups.drain() {
                let ch = &mut log.channels[i];
                ch.samples.clear();
                ch.name.push_str(" · setup changed, recalculate");
            }
        }
        self.setup = next.clone();
        let now = log.duration();
        for (name, tree) in replacements {
            let active = self.active.get_mut(&name).unwrap();
            active.tree = tree;
            active.tails.clear();
            active.expires = None;
            active.update(log, now, &mut HashSet::new());
        }
        Ok(())
    }
}

impl App {
    pub(super) fn run_setup(&mut self, ui: &mut egui::Ui) {
        if !self.live.sources.is_empty() || self.log.channels.is_empty() {
            return;
        }
        let mut save = false;
        let form = &mut self.derived.form;
        ui.collapsing("Recording setup", |ui| {
            ui.label(format!("{} · saved locally by recording content", self.log.name));
            ui.horizontal(|ui| {
                let l = ui.label("Calibration version");
                ui.add(egui::TextEdit::singleline(&mut form.draft.version).desired_width(180.).char_limit(96)).labelled_by(l.id);
            });
            let mut remove = None;
            for (name, (v, u)) in &mut form.draft.values {
                ui.push_id(name, |ui| {
                    ui.horizontal(|ui| {
                        let l = ui.label(name);
                        ui.add(egui::DragValue::new(v).speed(0.001).max_decimals(9)).labelled_by(l.id);
                        let unit = ui.label("Unit");
                        ui.add(egui::TextEdit::singleline(u).desired_width(75.).char_limit(32)).labelled_by(unit.id);
                        if ui.small_button("Remove").clicked() {
                            remove = Some(name.clone());
                        }
                    })
                });
            }
            if let Some(name) = remove {
                form.draft.values.remove(&name);
            }
            ui.horizontal_wrapped(|ui| {
                ui.add(egui::TextEdit::singleline(&mut form.name).desired_width(135.).char_limit(64).hint_text("Gear ratio"));
                let label = ui.label("Value");
                ui.add(egui::DragValue::new(&mut form.value).speed(0.001).max_decimals(9)).labelled_by(label.id);
                ui.add(egui::TextEdit::singleline(&mut form.unit).desired_width(75.).char_limit(32).hint_text("ratio"));
                let name = form.name.trim();
                let valid =
                    !name.is_empty() && !form.unit.trim().is_empty() && form.value.is_finite() && !form.draft.values.contains_key(name);
                if ui.add_enabled(valid && form.draft.values.len() < 32, egui::Button::new("Add constant")).clicked() {
                    form.draft.values.insert(name.into(), (form.value, form.unit.trim().into()));
                    form.name.clear();
                }
            });
            ui.horizontal_wrapped(|ui| {
                let valid = form.draft.values.values().all(|(v, u)| v.is_finite() && !u.trim().is_empty());
                if ui.add_enabled(valid && form.draft != self.derived.setup, egui::Button::new("Save setup and recalculate")).clicked() {
                    save = true;
                }
                if ui.small_button("Revert setup").clicked() {
                    form.draft = self.derived.setup.clone();
                }
            });
            ui.weak("Use a unit for each value. Add saved constants to the expression after its channels.");
        });
        if save {
            let result = self.derived.save_setup(&mut self.prefs, Arc::make_mut(&mut self.log));
            self.derived.message = match result {
                Ok(()) => {
                    self.chart.reset_traces();
                    for map in &mut self.maps {
                        map.reset();
                    }
                    "Recording setup saved. Active saved calculations refreshed.".into()
                }
                Err(e) => e,
            };
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn setup_follows_contents_not_filenames_and_missing_values_do_not_reuse_the_last_run() {
        let make = |v| Log {
            channels: vec![Channel { id: "wheel".into(), unit: "rpm".into(), samples: vec![numeric(0., v)], ..Default::default() }],
            ..Default::default()
        };
        let mut a = make(500.);
        let b = make(600.);
        let recipe = Recipe {
            inputs: vec![Input::from(&a.channels[0])],
            parameters: vec![Parameter { name: "gear".into(), unit: "ratio".into() }],
            expression: "A*B".into(),
            unit: "rpm".into(),
            ..Default::default()
        };
        let mut prefs = Preferences::default();
        let key = recording_key(&a);
        prefs.setups.insert(key.clone(), Setup { version: "A".into(), values: [("gear".into(), (3., "ratio".into()))].into() });
        prefs.setups.insert(recording_key(&b), Setup { version: "B".into(), values: [("gear".into(), (400., "%".into()))].into() });
        let prefs: Preferences = serde_json::from_slice(&serde_json::to_vec(&prefs).unwrap()).unwrap();
        a.name = "Renamed run".into();
        a.marks.push(Mark { t: 0., label: "Annotation".into() });
        for (mut log, result) in [(a.clone(), 1500.), (b, 2400.), (a, 1500.)] {
            let old = recording_key(&log);
            let mut p = Panel::default();
            p.load_setup(&log, &prefs);
            let i = p.activate("engine", &recipe, &mut log).unwrap();
            assert_eq!(log.channels[i].at(0., &[]), Some(result));
            assert_eq!(recording_key(&log), old);
            assert!(p.review_setup().contains("gear"));
        }
        assert!(recipe.bind_setup(&Setup::default()).is_err());
        let mut invalid = prefs.setups[&key].clone();
        invalid.values.get_mut("gear").unwrap().1 = "kPa".into();
        assert!(recipe.bind_setup(&invalid).is_err());
    }
}
