//! Copy chosen properties of one map, then paste them onto the selected maps
//! after a preview of every change.
use super::*;
use le_core::maps::ValueTable;
use le_core::maps::properties::{Overlaps, Property, paste_properties, paste_warnings};
use std::collections::BTreeMap;

type Changes = Vec<(String, Option<Pack>)>;

/// A snapshot of the copied map: later changes to it are not pasted.
#[derive(Clone)]
pub(super) struct Copied {
    pack_id: String,
    map: MapDef,
    table: Option<ValueTable>,
    properties: Vec<Property>,
}

impl Copied {
    pub fn summary(&self) -> String {
        let names: Vec<_> = self.properties.iter().map(|p| p.label().to_lowercase()).collect();
        format!("{} of {}", names.join(", ").replace("x axis", "X axis").replace("y axis", "Y axis"), self.map.name)
    }

    /// Point the map at the copied value table in its own pack, adding the
    /// table when that pack has no equal one.
    fn adopt_table(&self, pack: &mut Pack, map: &mut MapDef) {
        let Some(table) = self.table.as_ref().filter(|_| self.properties.contains(&Property::ValueTable)) else { return };
        if pack.pack_id == self.pack_id && pack.table(&table.id).is_some() {
            return;
        }
        let mut from = Pack::new("", Origin::User);
        from.value_tables.push(table.clone());
        pack.adopt_tables(&from, std::slice::from_mut(map));
    }
}

/// The tick boxes: which properties of the map to copy.
pub(super) struct Copier {
    copied: Copied,
}

impl Copier {
    /// The boxes ticked last time are ticked again.
    pub fn new(pack: &Pack, map: &MapDef, last: Option<&Copied>) -> Self {
        let map = pack.with_table(map);
        let properties = last.map_or_else(|| vec![Property::Scaling, Property::Unit, Property::Precision], |c| c.properties.clone());
        let table = map.value_table.as_deref().and_then(|id| pack.table(id)).cloned();
        Copier { copied: Copied { pack_id: pack.pack_id.clone(), map, table, properties } }
    }

    pub fn show(&mut self, ctx: &egui::Context, open: &mut bool) -> Option<Copied> {
        let mut done = false;
        let mut cancel = false;
        dialog::window(ctx, "Copy properties").open(open).default_width(460.).show(ctx, |ui| {
            let copied = &mut self.copied;
            ui.label(format!("From {} at {:X}", copied.map.name, copied.map.address));
            egui::Grid::new("copy-properties").num_columns(2).spacing([12., 5.]).show(ui, |ui| {
                for p in Property::ALL {
                    let mut on = copied.properties.contains(&p);
                    if ui.checkbox(&mut on, p.label()).changed() {
                        copied.properties.retain(|x| *x != p);
                        if on {
                            copied.properties.push(p);
                            copied.properties.sort_unstable();
                        }
                    }
                    ui.add(egui::Label::new(egui::RichText::new(p.describe(&copied.map)).weak()).truncate());
                    ui.end_row();
                }
            });
            ui.weak("An axis source is its name, address, data type and layout. Its scaling includes the unit and decimals.");
            dialog::actions(ui, |ui| {
                cancel = dialog::secondary(ui, "Cancel", true).clicked();
                done = dialog::primary(ui, "Copy", !copied.properties.is_empty()).clicked();
            });
        });
        *open &= !cancel;
        done.then(|| self.copied.clone())
    }
}

/// One target: its new definition, or why it is left out.
struct Line {
    key: MapIndex,
    after: Result<Option<MapDef>, String>,
    warnings: Vec<String>,
}

/// The preview of a paste.
pub(super) struct Paster {
    copied: Copied,
    keys: Vec<MapIndex>,
    omitted: BTreeSet<MapIndex>,
    /// Worked out again when a map is ticked or unticked, as the changed maps
    /// may also overlap each other.
    lines: Option<Vec<Line>>,
}

impl Paster {
    pub fn new(copied: Copied, keys: Vec<MapIndex>) -> Self {
        Paster { copied, keys, omitted: BTreeSet::new(), lines: None }
    }

    fn after(&self, packs: Packs<'_>, key: MapIndex, element: &str, len: usize) -> Result<Option<MapDef>, String> {
        let (pack, enabled) = packs[key.0];
        let old = map(packs, key);
        if !enabled || old.element_id != element {
            return Err("Outside the active memory or disabled".into());
        }
        if pack.is_source() || old.read_only {
            return Err("Read-only definition".into());
        }
        let m = paste_properties(&self.copied.map, &old, &self.copied.properties)?;
        if m == old {
            return Ok(None);
        }
        m.validate(len)?;
        Ok(Some(m))
    }

    fn plan(&self, packs: Packs<'_>, element: &str, len: usize) -> Vec<Line> {
        let mut lines: Vec<_> = self
            .keys
            .iter()
            .map(|&key| {
                let after = self.after(packs, key, element, len);
                let warnings = match &after {
                    Ok(Some(m)) => paste_warnings(&self.copied.map, &map(packs, key), m),
                    _ => Vec::new(),
                };
                Line { key, after, warnings }
            })
            .collect();
        // Every map as it would be, so changed maps are checked against each other too.
        let changed: BTreeMap<MapIndex, &MapDef> = lines
            .iter()
            .filter(|l| !self.omitted.contains(&l.key))
            .filter_map(|l| Some((l.key, l.after.as_ref().ok()?.as_ref()?)))
            .collect();
        let all = |new: bool| {
            let changed = &changed;
            Overlaps::new(packs.iter().enumerate().flat_map(move |(pi, (pack, _))| {
                pack.maps.iter().enumerate().map(move |(mi, m)| if new { changed.get(&(pi, mi)).copied().unwrap_or(m) } else { m })
            }))
        };
        let (before, after) = (all(false), all(true));
        let found: Vec<_> = lines
            .iter()
            .map(|line| {
                let Ok(Some(m)) = &line.after else { return None };
                if self.omitted.contains(&line.key) {
                    return None;
                }
                let known: HashSet<_> =
                    before.with(&packs[line.key.0].0.maps[line.key.1]).into_iter().map(|(o, _)| o.map_id.as_str()).collect();
                let new: Vec<_> = after.with(m).into_iter().filter(|(o, _)| !known.contains(o.map_id.as_str())).collect();
                let (first, range) = new.first()?;
                let more = if new.len() > 1 { format!(" and {} more", new.len() - 1) } else { String::new() };
                Some(format!("overlaps {} at {:X}–{:X}{more}", first.name, range.start, range.end - 1))
            })
            .collect();
        for (line, text) in lines.iter_mut().zip(found) {
            line.warnings.extend(text);
        }
        lines
    }

    fn changes(&self, packs: Packs<'_>, lines: &[Line]) -> Changes {
        let mut by_pack: BTreeMap<usize, Pack> = BTreeMap::new();
        for line in lines.iter().filter(|l| !self.omitted.contains(&l.key)) {
            if let Ok(Some(m)) = &line.after {
                let pack = by_pack.entry(line.key.0).or_insert_with(|| packs[line.key.0].0.clone());
                let mut m = m.clone();
                self.copied.adopt_table(pack, &mut m);
                pack.maps[line.key.1] = m;
            }
        }
        by_pack.into_values().map(|p| (p.pack_id.clone(), Some(p))).collect()
    }

    /// The preview table. Returns the undo label and the changed packs once
    /// they are to be saved.
    pub fn show(
        &mut self,
        ctx: &egui::Context,
        open: &mut bool,
        packs: Packs<'_>,
        project: &Project,
        grid: &HexGrid,
    ) -> Option<(String, Changes)> {
        let lines = self.lines.take().unwrap_or_else(|| self.plan(packs, &element_of(project), grid.image.len()));
        let mut refresh = false;
        let mut apply = false;
        let mut cancel = false;
        let ticked =
            |omitted: &BTreeSet<MapIndex>| lines.iter().filter(|l| matches!(l.after, Ok(Some(_))) && !omitted.contains(&l.key)).count();
        dialog::window(ctx, "Paste properties").open(open).default_width(680.).show(ctx, |ui| {
            ui.label(format!(
                "From {}: {}",
                self.copied.map.name,
                self.copied.properties.iter().map(|p| p.label()).collect::<Vec<_>>().join(", ")
            ));
            ui.weak("Only the definitions change. The stored bytes stay as they are.");
            ui.separator();
            egui::ScrollArea::vertical().max_height(380.).show(ui, |ui| {
                egui::Grid::new("paste-properties").num_columns(3).striped(true).spacing([12., 4.]).show(ui, |ui| {
                    for title in ["Map", "Property", "Old → new"] {
                        ui.strong(title);
                    }
                    ui.end_row();
                    for line in &lines {
                        let old = map(packs, line.key);
                        let valid = matches!(line.after, Ok(Some(_)));
                        let mut on = valid && !self.omitted.contains(&line.key);
                        if ui.add_enabled(valid, egui::Checkbox::new(&mut on, format!("{} · {:X}", old.name, old.address))).changed() {
                            if on {
                                self.omitted.remove(&line.key);
                            } else {
                                self.omitted.insert(line.key);
                            }
                            refresh = true;
                        }
                        let new = match &line.after {
                            Ok(Some(m)) => m,
                            Ok(None) => {
                                ui.weak("unchanged");
                                ui.end_row();
                                continue;
                            }
                            Err(why) => {
                                ui.label("");
                                ui.colored_label(crate::theme::pal().warning(), format!("Left out: {why}"));
                                ui.end_row();
                                continue;
                            }
                        };
                        let mut first = true;
                        for p in &self.copied.properties {
                            let (was, now) = (p.describe(&old), p.describe(new));
                            if was == now {
                                continue;
                            }
                            if !std::mem::take(&mut first) {
                                ui.label("");
                            }
                            ui.label(p.label());
                            ui.label(format!("{was} → {now}"));
                            ui.end_row();
                        }
                        if first {
                            // A difference too small for the short description.
                            ui.label("Details");
                            ui.label("changed");
                            ui.end_row();
                        }
                        for warning in &line.warnings {
                            ui.label("");
                            ui.label("");
                            ui.colored_label(crate::theme::pal().warning(), warning);
                            ui.end_row();
                        }
                    }
                });
            });
            dialog::actions(ui, |ui| {
                cancel = dialog::secondary(ui, "Cancel", true).clicked();
                let count = ticked(&self.omitted);
                let label = format!("Paste onto {count} {}", if count == 1 { "map" } else { "maps" });
                apply = dialog::primary(ui, &label, count > 0 && project.is_writable()).clicked();
            });
        });
        *open &= !cancel;
        let result = apply.then(|| (format!("paste properties of {}", self.copied.map.name), self.changes(packs, &lines)));
        if !refresh {
            self.lines = Some(lines);
        }
        result
    }
}
