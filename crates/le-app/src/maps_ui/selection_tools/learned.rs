//! Learned axis descriptions: "Learn axes from this project", the preview of
//! "Apply learned axes…" and the list of what was learned. The matching is
//! `le_core::maps::axis_profiles`; these show it and take the ticks.
use super::naming::{Changes, Dialog, Outcome, blocked, row_label};
use super::*;
use le_core::maps::AxisDir;
use le_core::maps::axis_profiles::{AxisDescription, AxisVerdict, Learned, LearnedAxis, described, learn, suggest};
use le_core::maps::label_store::Labels;
use le_core::maps::properties::Property;
use std::collections::BTreeMap;
use std::path::PathBuf;

/// Learn from the confirmed maps of the enabled packs, save, and say what came
/// of it.
pub(super) fn learn_project(project: &Project, grid: &HexGrid, store: &Result<PathBuf, String>) -> String {
    let element = element_of(project);
    let maps = || project.pack_list().filter(|(_, on)| *on).flat_map(|(p, _)| p.maps.iter());
    let saved = store
        .as_ref()
        .map_err(Clone::clone)
        .and_then(|path| Labels::update(path, |l| Ok(learn(maps(), &element, &grid.image, &mut l.axes))).map(|(_, got)| got));
    let Learned { added, known, conflicts } = match saved {
        Ok(got) => got,
        Err(e) => return e,
    };
    let mut text = match (added, known) {
        (0, 0) => "No described axis read from memory on a confirmed map. Nothing learned.".to_string(),
        (n, k) => format!("Learned {n} new axis {}; {k} already known.", if n == 1 { "description" } else { "descriptions" }),
    };
    if conflicts > 0 {
        text.push_str(&format!(
            " {conflicts} {} two different descriptions and will not be applied: see List of learned axes.",
            if conflicts == 1 { "run of breakpoints has" } else { "runs of breakpoints have" }
        ));
    }
    if maps().any(|m| !m.potential && m.element_id != element) {
        text.push_str(" Maps of other memories were not read: show each and learn again.");
    }
    text
}

/// "Speed · rpm · x × 0.25", for a preview or a list.
fn description_text(d: &AxisDescription) -> String {
    let scaling = match &d.formula {
        Some(f) => f.to_shown().to_string(),
        None if d.offset == 0.0 => format!("x × {}", d.factor),
        None => format!("x × {} {} {}", d.factor, if d.offset < 0.0 { "−" } else { "+" }, d.offset.abs()),
    };
    let or = |text: &str, none: &str| if text.is_empty() { none.to_string() } else { text.to_string() };
    format!("{} · {} · {scaling}", or(&d.name, "no name"), or(&d.unit, "no unit"))
}

struct Row {
    key: MapIndex,
    dir: AxisDir,
    label: String,
    /// The description to tick, with how it reads, or why there is none.
    change: Result<(AxisDescription, String), String>,
}

/// The axes of the maps asked about that something was learned for.
pub(super) struct Preview {
    keys: Vec<MapIndex>,
    axes: Result<Vec<LearnedAxis>, String>,
    omitted: BTreeSet<(MapIndex, u8)>,
    stamp: Option<DocumentStamp>,
    rows: Vec<Row>,
}

impl Preview {
    pub fn new(keys: Vec<MapIndex>, store: &Result<PathBuf, String>) -> Self {
        let axes = store.as_ref().map_err(Clone::clone).and_then(|p| Labels::read(p)).map(|l| l.axes);
        Preview { keys, axes, omitted: BTreeSet::new(), stamp: None, rows: Vec::new() }
    }

    fn plan(&mut self, packs: Packs<'_>, element: &str, grid: &HexGrid) {
        self.rows.clear();
        let Ok(axes) = &self.axes else { return };
        for &key @ (pi, mi) in &self.keys {
            let (pack, enabled) = packs[pi];
            let map = &pack.maps[mi];
            for dir in [AxisDir::X, AxisDir::Y] {
                // A map that cannot be changed here is listed only if it would have been.
                let change = match suggest(axes, map, dir, &grid.image) {
                    AxisVerdict::Nothing => continue,
                    _ if blocked(pack, enabled, map, element).is_some() => {
                        Err(blocked(pack, enabled, map, element).unwrap_or_default().to_string())
                    }
                    AxisVerdict::Conflict(found) => Err(format!(
                        "Conflict: {} descriptions learned for these breakpoints ({}). Not applied.",
                        found.len(),
                        found.iter().map(description_text).collect::<Vec<_>>().join("; ")
                    )),
                    AxisVerdict::Refused(why) => Err(why),
                    AxisVerdict::Described(d) => {
                        let after = described(map, dir, &d);
                        let text = format!("no description → {}", Property::AxisSource(dir).describe(&after));
                        let text = format!("{text} · {}", Property::AxisScaling(dir).describe(&after));
                        Ok((d, text))
                    }
                };
                self.rows.push(Row { key, dir, label: format!("{} · {} axis", row_label(pack, map), dir.label()), change });
            }
        }
    }

    fn ticked(&self) -> impl Iterator<Item = (&Row, &AxisDescription)> {
        self.rows.iter().filter(|r| !self.omitted.contains(&(r.key, r.dir as u8))).filter_map(|r| Some((r, &r.change.as_ref().ok()?.0)))
    }

    fn changes(&self, packs: Packs<'_>) -> Changes {
        let mut by_pack = BTreeMap::new();
        for (row, description) in self.ticked() {
            let (pi, mi) = row.key;
            let pack: &mut Pack = by_pack.entry(pi).or_insert_with(|| packs[pi].0.clone());
            pack.maps[mi] = described(&pack.maps[mi], row.dir, description);
        }
        by_pack.into_values().map(|p| (p.pack_id.clone(), Some(p))).collect()
    }

    pub fn show(&mut self, ctx: &egui::Context, open: &mut bool, packs: Packs<'_>, project: &Project, grid: &HexGrid) -> Outcome {
        if self.stamp.as_ref().is_none_or(|s| !s.matches(grid, Some(project))) {
            self.plan(packs, &element_of(project), grid);
            self.stamp = Some(DocumentStamp::capture(grid, Some(project)));
        }
        let (mut apply, mut cancel) = (false, false);
        dialog::window(ctx, "Apply learned axes").open(open).default_width(640.).show(ctx, |ui| {
            match &self.axes {
                Err(e) => {
                    ui.colored_label(ui.visuals().error_fg_color, e);
                }
                Ok(axes) if axes.is_empty() => {
                    ui.label("Nothing learned yet. Right-click a pack and choose Learn axes from this project.");
                }
                Ok(_) if self.rows.is_empty() => {
                    ui.label("No axis here without a description has breakpoints that were learned.");
                }
                Ok(_) => {
                    ui.weak("The same breakpoints can mean another quantity: check each axis before you tick it.");
                    egui::ScrollArea::vertical().max_height(360.).show(ui, |ui| {
                        for row in &self.rows {
                            let id = (row.key, row.dir as u8);
                            ui.push_id(id, |ui| {
                                let mut on = row.change.is_ok() && !self.omitted.contains(&id);
                                if ui.add_enabled(row.change.is_ok(), egui::Checkbox::new(&mut on, &row.label)).changed() {
                                    if on {
                                        self.omitted.remove(&id);
                                    } else {
                                        self.omitted.insert(id);
                                    }
                                }
                                match &row.change {
                                    Ok((_, text)) => ui.label(text),
                                    Err(why) => ui.weak(why),
                                };
                            });
                        }
                    });
                }
            }
            let n = self.ticked().count();
            dialog::actions(ui, |ui| {
                cancel = dialog::secondary(ui, "Cancel", true).clicked();
                let label = format!("Describe {n} {}", if n == 1 { "axis" } else { "axes" });
                apply = dialog::primary(ui, &label, n > 0 && project.is_writable()).clicked();
            });
        });
        *open &= !cancel;
        if !apply {
            return Outcome::Stay;
        }
        let n = self.ticked().count();
        let label = format!("describe {n} {} from learned axes", if n == 1 { "axis" } else { "axes" });
        Outcome::Apply(label, self.changes(packs))
    }
}

/// What has been learned, to look through and take entries out of.
pub(super) struct List {
    path: Result<PathBuf, String>,
    axes: Result<Vec<LearnedAxis>, String>,
    /// The entry waiting for "Delete" to be confirmed.
    deleting: Option<usize>,
    message: String,
}

fn key_text(a: &LearnedAxis) -> String {
    let k = &a.key;
    let shown = |w: &u32| k.storage.number(*w, k.signed);
    format!(
        "{}{} · {} breakpoints · stored {} … {}",
        k.storage.label(),
        if k.signed { " signed" } else { "" },
        k.words.len(),
        k.words.first().map_or(0.0, shown),
        k.words.last().map_or(0.0, shown)
    )
}

impl List {
    pub fn open(store: &Result<PathBuf, String>) -> Dialog {
        let axes = store.as_ref().map_err(Clone::clone).and_then(|p| Labels::read(p)).map(|l| l.axes);
        Dialog::Learned(List { path: store.clone(), axes, deleting: None, message: String::new() })
    }

    fn delete(&mut self, entry: &LearnedAxis) {
        let saved = self.path.as_ref().map_err(Clone::clone).and_then(|p| Labels::update(p, |l| l.remove_axis(entry)));
        match saved {
            Ok((saved, ())) => (self.axes, self.message) = (Ok(saved.axes), String::new()),
            Err(e) => self.message = e,
        }
    }

    pub fn show(&mut self, ctx: &egui::Context, open: &mut bool) -> Outcome {
        let (mut delete, mut close) = (None, false);
        dialog::window(ctx, "Learned axes").open(open).default_width(560.).show(ctx, |ui| {
            match &self.axes {
                Err(e) => {
                    ui.colored_label(ui.visuals().error_fg_color, e);
                }
                Ok(axes) if axes.is_empty() => {
                    ui.label("Nothing learned yet. Right-click a pack and choose Learn axes from this project.");
                }
                Ok(axes) => {
                    egui::ScrollArea::vertical().max_height(360.).show(ui, |ui| {
                        for (i, a) in axes.iter().enumerate() {
                            ui.push_id(i, |ui| {
                                ui.horizontal(|ui| {
                                    ui.label(description_text(&a.description));
                                    if self.deleting != Some(i) {
                                        if ui.button("Delete").clicked() {
                                            self.deleting = Some(i);
                                        }
                                    } else {
                                        if ui.button("Delete this entry").clicked() {
                                            delete = Some(a.clone());
                                        }
                                        if ui.button("Keep").clicked() {
                                            self.deleting = None;
                                        }
                                    }
                                });
                                ui.weak(key_text(a));
                                if axes.iter().filter(|other| other.key == a.key).nth(1).is_some() {
                                    ui.colored_label(crate::theme::pal().warning(), "Conflicts with another description: not applied");
                                }
                            });
                        }
                    });
                }
            }
            if !self.message.is_empty() {
                ui.label(&self.message);
            }
            dialog::actions(ui, |ui| close = dialog::secondary(ui, "Close", true).clicked());
        });
        *open &= !close;
        if let Some(entry) = delete {
            self.delete(&entry);
            self.deleting = None;
        }
        Outcome::Stay
    }
}
