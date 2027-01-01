use super::*;
mod units;
use std::collections::BTreeMap;

type Changes = Vec<(String, Option<Pack>)>;

pub(super) struct Editor {
    keys: Vec<MapIndex>,
    omitted: BTreeSet<MapIndex>,
    precision: bool,
    automatic: bool,
    digits: u8,
    convert: bool,
    units: units::Units,
    change_unit: bool,
    unit: String,
    change_folder: bool,
    folder: String,
}

impl Editor {
    pub fn new(keys: Vec<MapIndex>) -> Self {
        Self {
            keys,
            omitted: BTreeSet::new(),
            precision: false,
            automatic: false,
            digits: 2,
            convert: false,
            units: units::Units { targets: [true; 3], ..Default::default() },
            change_unit: false,
            unit: String::new(),
            change_folder: false,
            folder: String::new(),
        }
    }

    fn update(&self, m: &mut MapDef) {
        if self.precision {
            m.precision = (!self.automatic).then_some(self.digits);
        }
        if self.change_unit {
            m.unit = self.unit.trim().into();
        }
        if self.change_folder {
            m.folder = self.folder.trim().into();
        }
    }

    fn change(&self, packs: Packs<'_>, (pi, mi): MapIndex, element: &str, len: usize) -> Result<Option<MapDef>, String> {
        let (pack, enabled) = packs[pi];
        let old = &pack.maps[mi];
        if !enabled || old.element_id != element {
            return Err("Outside the active memory or disabled".into());
        }
        if pack.is_source() || old.read_only {
            return Err("Read-only definition".into());
        }
        let mut m = old.clone();
        if self.convert {
            self.units.apply(&mut m)?;
        } else {
            self.update(&mut m);
        }
        if &m == old {
            return Ok(None);
        }
        m.validate(len)?;
        Ok(Some(m))
    }

    fn changes(&self, packs: Packs<'_>, element: &str, len: usize) -> Changes {
        let mut by_pack = BTreeMap::new();
        for &key @ (pi, mi) in &self.keys {
            if !self.omitted.contains(&key)
                && let Ok(Some(m)) = self.change(packs, key, element, len)
            {
                by_pack.entry(pi).or_insert_with(|| packs[pi].0.clone()).maps[mi] = m;
            }
        }
        by_pack.into_values().map(|p| (p.pack_id.clone(), Some(p))).collect()
    }

    pub fn show(&mut self, ctx: &egui::Context, open: &mut bool, packs: Packs<'_>, project: &Project, grid: &HexGrid) -> Option<Changes> {
        let element = element_of(project);
        let len = grid.image.len();
        let mut result = None;
        dialog::window(ctx, "Edit map properties").open(open).default_width(610.).show(ctx, |ui| {
            ui.horizontal(|ui| {
                ui.selectable_value(&mut self.convert, false, "Properties");
                ui.selectable_value(&mut self.convert, true, "Convert units and scaling");
            });
            if self.convert {
                self.units.controls(ui);
            } else {
                ui.horizontal_wrapped(|ui| {
                    ui.checkbox(&mut self.precision, "Precision");
                    ui.add_enabled_ui(self.precision, |ui| {
                        ui.checkbox(&mut self.automatic, "Automatic");
                        let label = ui.label("Decimals");
                        ui.add_enabled(!self.automatic, egui::DragValue::new(&mut self.digits).range(0..=8)).labelled_by(label.id);
                    });
                });
                ui.horizontal_wrapped(|ui| {
                    let label = ui.checkbox(&mut self.change_unit, "Value unit");
                    ui.add_enabled(self.change_unit, egui::TextEdit::singleline(&mut self.unit).char_limit(64)).labelled_by(label.id);
                });
                if self.change_unit {
                    ui.weak("This changes the unit label only. Stored values and scaling stay the same.");
                }
                ui.horizontal_wrapped(|ui| {
                    let label = ui.checkbox(&mut self.change_folder, "Folder");
                    ui.add_enabled(self.change_folder, egui::TextEdit::singleline(&mut self.folder).char_limit(256)).labelled_by(label.id);
                });
            }
            ui.separator();
            let describe = |m: &MapDef| {
                format!(
                    "{} · {} · {}",
                    m.precision.map_or_else(|| "Auto".into(), |n| format!("{n} dp")),
                    if m.unit.is_empty() { "No unit" } else { &m.unit },
                    if m.folder.is_empty() { "Root" } else { &m.folder }
                )
            };
            let mut count = 0;
            egui::ScrollArea::vertical().max_height(350.).show(ui, |ui| {
                for &key @ (pi, mi) in &self.keys {
                    let p = packs[pi].0;
                    let old = &p.maps[mi];
                    let changed = self.change(packs, key, &element, len);
                    let valid = matches!(&changed, Ok(Some(_)));
                    let mut selected = valid && !self.omitted.contains(&key);
                    ui.push_id(key, |ui| {
                        if ui
                            .add_enabled(
                                valid,
                                egui::Checkbox::new(&mut selected, format!("{} · {} · {:X}h", p.name, old.name, old.address)),
                            )
                            .changed()
                        {
                            if selected {
                                self.omitted.remove(&key);
                            } else {
                                self.omitted.insert(key);
                            }
                        }
                        match changed {
                            Ok(Some(m)) => {
                                ui.label(format!("{} → {}", describe(old), describe(&m)));
                                if self.convert {
                                    units::details(ui, old, &m);
                                }
                            }
                            Ok(None) => {
                                ui.weak(format!("{} · unchanged", describe(old)));
                            }
                            Err(e) => {
                                ui.weak(e);
                            }
                        }
                    });
                    count += usize::from(selected);
                }
            });
            if ui.add_enabled(count > 0 && project.is_writable(), egui::Button::new(format!("Apply to {count} maps"))).clicked() {
                result = Some(self.changes(packs, &element, len));
            }
        });
        result
    }
}
