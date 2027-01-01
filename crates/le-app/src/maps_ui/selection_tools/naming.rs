//! Rules that name maps: "Create rule from this map…", the preview of
//! "Apply naming rules…" and the list of rules. What a rule fits and what it
//! changes is decided in `le_core::maps::rules`; these windows show it, take
//! the ticks and save the per-user file.
use super::learned;
use super::*;
use crate::maps_ui::controls::storage_picker;
use le_core::maps::label_store::Labels;
use le_core::maps::properties::paste_warnings;
use le_core::maps::rules::{AxisEnds, NamingRule, RuleScaling, Verdict, name_map};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

pub(super) type Changes = Vec<(String, Option<Pack>)>;

/// What a naming window asks for after a frame.
pub(super) enum Outcome {
    Stay,
    /// Show this window instead.
    Show(Box<Dialog>),
    /// Save these packs as one undo step with this label.
    Apply(String, Changes),
    Done(String),
}

pub(super) enum Dialog {
    /// Make a rule from this map, once its bytes are at hand.
    Capture(MapIndex),
    Rule(Box<RuleForm>),
    Preview(Box<Preview>),
    Rules(RuleList),
    Axes(Box<learned::Preview>),
    Learned(learned::List),
}

impl Dialog {
    pub fn show(
        &mut self,
        ctx: &egui::Context,
        open: &mut bool,
        store: &Result<PathBuf, String>,
        packs: Packs<'_>,
        project: &Project,
        grid: &HexGrid,
    ) -> Outcome {
        match self {
            Dialog::Capture(key) => match RuleForm::capture(packs, *key, project, grid) {
                Ok(form) => Outcome::Show(Box::new(Dialog::Rule(Box::new(form)))),
                Err(e) => Outcome::Done(e),
            },
            Dialog::Rule(form) => form.show(ctx, open, store),
            Dialog::Preview(preview) => preview.show(ctx, open, packs, project, grid),
            Dialog::Rules(list) => list.show(ctx, open),
            Dialog::Axes(preview) => preview.show(ctx, open, packs, project, grid),
            Dialog::Learned(list) => list.show(ctx, open),
        }
    }
}

fn number(what: &str, text: &str) -> Result<f64, String> {
    text.trim().replace(',', ".").parse().ok().filter(|v: &f64| v.is_finite()).ok_or_else(|| format!("{what}: type a number"))
}

#[derive(Default)]
struct Ends {
    on: bool,
    first: String,
    last: String,
}

impl Ends {
    fn of(ends: Option<AxisEnds>) -> Ends {
        ends.map_or_else(Ends::default, |e| Ends { on: true, first: e.first.to_string(), last: e.last.to_string() })
    }

    fn get(&self, axis: &str) -> Result<Option<AxisEnds>, String> {
        if !self.on {
            return Ok(None);
        }
        Ok(Some(AxisEnds { first: number(&format!("{axis} first"), &self.first)?, last: number(&format!("{axis} last"), &self.last)? }))
    }
}

/// A rule being made or edited, as typed.
pub(super) struct RuleForm {
    /// The name the rule is saved under now; `None` for a new one.
    replacing: Option<String>,
    rule: NamingRule,
    low: String,
    high: String,
    x: Ends,
    y: Ends,
    scale: bool,
    factor: String,
    offset: String,
    note: Option<&'static str>,
    error: Option<String>,
}

impl RuleForm {
    fn new(rule: NamingRule, replacing: Option<String>) -> Self {
        let scaling = rule.scaling.unwrap_or(RuleScaling { factor: 1.0, offset: 0.0 });
        RuleForm {
            replacing,
            low: rule.low.to_string(),
            high: rule.high.to_string(),
            x: Ends::of(rule.x_ends),
            y: Ends::of(rule.y_ends),
            scale: rule.scaling.is_some(),
            factor: scaling.factor.to_string(),
            offset: scaling.offset.to_string(),
            rule,
            note: None,
            error: None,
        }
    }

    fn capture(packs: Packs<'_>, (pi, mi): MapIndex, project: &Project, grid: &HexGrid) -> Result<Self, String> {
        let map = &packs.get(pi).and_then(|p| p.0.maps.get(mi)).ok_or("The map is no longer there.")?;
        if map.element_id != element_of(project) {
            return Err(format!("{} belongs to another memory. Show that memory first.", map.name));
        }
        let mut form = RuleForm::new(NamingRule::capture(map, &grid.image)?, None);
        if map.formula.is_some() || map.reciprocal {
            form.note = Some("This map's conversion is a formula or reciprocal, which a rule cannot carry. The rule leaves scaling alone.");
        }
        Ok(form)
    }

    /// The rule as typed.
    fn read(&self) -> Result<NamingRule, String> {
        let mut rule = self.rule.clone();
        rule.low = number("Lowest stored number", &self.low)?;
        rule.high = number("Highest stored number", &self.high)?;
        rule.x_ends = self.x.get("X axis")?;
        rule.y_ends = self.y.get("Y axis")?;
        rule.scaling = match self.scale {
            true => Some(RuleScaling { factor: number("Factor", &self.factor)?, offset: number("Offset", &self.offset)? }),
            false => None,
        };
        rule.signed &= !rule.storage.is_float();
        Ok(rule)
    }

    fn show(&mut self, ctx: &egui::Context, open: &mut bool, store: &Result<PathBuf, String>) -> Outcome {
        let (mut save, mut cancel) = (false, false);
        let title = if self.replacing.is_some() { "Edit naming rule" } else { "New naming rule" };
        dialog::window(ctx, title).open(open).default_width(470.).show(ctx, |ui| {
            let text = |ui: &mut Ui, label: &str, value: &mut String| {
                let l = ui.label(label);
                ui.add(egui::TextEdit::singleline(value).desired_width(260.)).labelled_by(l.id);
                ui.end_row();
            };
            egui::Grid::new("rule-name").num_columns(2).spacing([12., 5.]).show(ui, |ui| text(ui, "Rule name", &mut self.rule.name));
            dialog::heading(ui, "Fits a map with");
            egui::Grid::new("rule-match").num_columns(2).spacing([12., 5.]).show(ui, |ui| {
                let l = ui.label("Columns × rows");
                ui.horizontal(|ui| {
                    ui.add(crate::spin::Spin::new(&mut self.rule.columns).range(1..=le_core::maps::MAX_CELLS as u32)).labelled_by(l.id);
                    ui.label("×");
                    ui.add(crate::spin::Spin::new(&mut self.rule.rows).range(1..=le_core::maps::MAX_CELLS as u32)).labelled_by(l.id);
                });
                ui.end_row();
                let l = ui.label("Storage");
                ui.horizontal(|ui| {
                    let combo = egui::ComboBox::from_id_salt("rule-storage").width(110.0);
                    storage_picker(ui, combo, &mut self.rule.storage, Some(&mut self.rule.signed)).labelled_by(l.id);
                    if let Some(bits) = self.rule.bits {
                        ui.weak(bits.label());
                    }
                });
                ui.end_row();
                text(ui, "Lowest stored number", &mut self.low);
                text(ui, "Highest stored number", &mut self.high);
                for (name, ends) in [("X", &mut self.x), ("Y", &mut self.y)] {
                    ui.checkbox(&mut ends.on, format!("{name} axis ends"));
                    ui.add_enabled_ui(ends.on, |ui| {
                        ui.horizontal(|ui| {
                            let l = ui.label("first");
                            ui.add(egui::TextEdit::singleline(&mut ends.first).desired_width(80.)).labelled_by(l.id);
                            let l = ui.label("last");
                            ui.add(egui::TextEdit::singleline(&mut ends.last).desired_width(80.)).labelled_by(l.id);
                        });
                    });
                    ui.end_row();
                }
            });
            ui.weak("All numbers here are stored numbers, before any factor.");
            dialog::heading(ui, "Gives it");
            egui::Grid::new("rule-apply").num_columns(2).spacing([12., 5.]).show(ui, |ui| {
                text(ui, "Map name", &mut self.rule.map_name);
                text(ui, "Unit", &mut self.rule.unit);
                ui.checkbox(&mut self.scale, "Scaling");
                ui.add_enabled_ui(self.scale, |ui| {
                    ui.horizontal(|ui| {
                        let l = ui.label("factor");
                        ui.add(egui::TextEdit::singleline(&mut self.factor).desired_width(80.)).labelled_by(l.id);
                        let l = ui.label("offset");
                        ui.add(egui::TextEdit::singleline(&mut self.offset).desired_width(80.)).labelled_by(l.id);
                    });
                });
                ui.end_row();
                text(ui, "Folder", &mut self.rule.folder);
            });
            ui.weak("An empty unit or folder, or scaling not ticked, leaves the map's own.");
            if let Some(note) = self.note {
                ui.colored_label(crate::theme::pal().warning(), note);
            }
            if let Some(e) = &self.error {
                ui.colored_label(ui.visuals().error_fg_color, e);
            }
            dialog::actions(ui, |ui| {
                cancel = dialog::secondary(ui, "Cancel", true).clicked();
                save = dialog::primary(ui, "Save rule", true).clicked();
            });
        });
        *open &= !cancel;
        if !save {
            return Outcome::Stay;
        }
        let saved = self.read().and_then(|rule| {
            let name = rule.name.trim().to_string();
            Labels::update(store.as_ref()?, |l| l.put_rule(self.replacing.as_deref(), rule)).map(|_| name)
        });
        match saved {
            Ok(name) if self.replacing.is_some() => {
                Outcome::Show(Box::new(Dialog::Rules(RuleList::open(store, format!("Saved “{name}”.")))))
            }
            Ok(name) => Outcome::Done(format!("Saved the rule “{name}”. Select maps and choose Apply naming rules…")),
            Err(e) => {
                self.error = Some(e);
                Outcome::Stay
            }
        }
    }
}

struct Change {
    after: MapDef,
    text: String,
    notes: Vec<String>,
}

struct Row {
    key: MapIndex,
    label: String,
    /// The change to tick, or why there is none.
    change: Result<Change, String>,
}

/// The maps asked about, each with what the rules would do to it.
pub(super) struct Preview {
    keys: Vec<MapIndex>,
    rules: Result<Vec<NamingRule>, String>,
    omitted: BTreeSet<MapIndex>,
    /// What the rows were worked out from; `None` until they are.
    stamp: Option<DocumentStamp>,
    rows: Vec<Row>,
    unfitted: usize,
}

fn described(map: &MapDef) -> String {
    let or = |text: &str, none: &str| if text.trim().is_empty() { none.to_string() } else { text.to_string() };
    format!("{} · {} · {} · {}", map.name, map.formula_text(), or(&map.unit, "no unit"), or(&map.folder, "top level"))
}

/// Why a map cannot be changed here at all.
pub(super) fn blocked(pack: &Pack, enabled: bool, map: &MapDef, element: &str) -> Option<&'static str> {
    if !enabled {
        Some("Its pack is switched off")
    } else if map.element_id != element {
        Some("Belongs to another memory")
    } else if pack.is_source() || map.read_only {
        Some("Read-only definition")
    } else {
        None
    }
}

pub(super) fn row_label(pack: &Pack, map: &MapDef) -> String {
    format!("{} · {} · {:X}h", pack.name, map.name, map.address)
}

impl Preview {
    pub fn new(keys: Vec<MapIndex>, store: &Result<PathBuf, String>) -> Self {
        let rules = store.as_ref().map_err(Clone::clone).and_then(|p| Labels::read(p)).map(|l| l.rules);
        Preview { keys, rules, omitted: BTreeSet::new(), stamp: None, rows: Vec::new(), unfitted: 0 }
    }

    fn plan(&mut self, packs: Packs<'_>, element: &str, grid: &HexGrid) {
        let Ok(rules) = &self.rules else { return };
        (self.rows, self.unfitted) = (Vec::new(), 0);
        for &key @ (pi, mi) in &self.keys {
            let (pack, enabled) = packs[pi];
            let map = &pack.maps[mi];
            let change = match blocked(pack, enabled, map, element) {
                // Which rule would fit cannot be told without its bytes.
                Some(why) => Err(why.to_string()),
                None => match name_map(rules, map, &grid.image) {
                    Verdict::NoRule => {
                        self.unfitted += 1;
                        continue;
                    }
                    Verdict::Ambiguous(names) => Err(format!("Ambiguous: fits more than one rule ({}). Not changed.", names.join(", "))),
                    Verdict::Unchanged(rule) => Err(format!("Already as the rule “{rule}” says")),
                    Verdict::Refused(rule, why) => Err(format!("Rule “{rule}”: {why}")),
                    Verdict::Named { rule, after } => Ok(Change {
                        text: format!("{} → {}  (rule “{rule}”)", described(map), described(&after)),
                        notes: paste_warnings(map, map, &after),
                        after: *after,
                    }),
                },
            };
            self.rows.push(Row { key, label: row_label(pack, map), change });
        }
        self.note_shared_names(packs);
    }

    /// A rule that fits several maps gives them all one name: say so.
    fn note_shared_names(&mut self, packs: Packs<'_>) {
        let changing: BTreeSet<MapIndex> = self.rows.iter().filter(|r| r.change.is_ok()).map(|r| r.key).collect();
        let mut count: BTreeMap<String, usize> = BTreeMap::new();
        let mut taken: BTreeSet<&str> = BTreeSet::new();
        for (pi, (pack, _)) in packs.iter().enumerate() {
            for (mi, map) in pack.maps.iter().enumerate() {
                if !changing.contains(&(pi, mi)) {
                    taken.insert(&map.name);
                }
            }
        }
        for change in self.rows.iter().filter_map(|r| r.change.as_ref().ok()) {
            *count.entry(change.after.name.clone()).or_default() += 1;
        }
        for change in self.rows.iter_mut().filter_map(|r| r.change.as_mut().ok()) {
            let shared = count[&change.after.name];
            if shared > 1 {
                change.notes.push(format!("{shared} maps here would get this name"));
            }
            if taken.contains(change.after.name.as_str()) {
                change.notes.push("another map already has this name".into());
            }
        }
    }

    fn ticked(&self) -> impl Iterator<Item = (&Row, &Change)> {
        self.rows.iter().filter(|r| !self.omitted.contains(&r.key)).filter_map(|r| Some((r, r.change.as_ref().ok()?)))
    }

    fn changes(&self, packs: Packs<'_>) -> Changes {
        let mut by_pack = BTreeMap::new();
        for (row, change) in self.ticked() {
            let (pi, mi) = row.key;
            by_pack.entry(pi).or_insert_with(|| packs[pi].0.clone()).maps[mi] = change.after.clone();
        }
        by_pack.into_values().map(|p| (p.pack_id.clone(), Some(p))).collect()
    }

    fn show(&mut self, ctx: &egui::Context, open: &mut bool, packs: Packs<'_>, project: &Project, grid: &HexGrid) -> Outcome {
        if self.stamp.as_ref().is_none_or(|s| !s.matches(grid, Some(project))) {
            self.plan(packs, &element_of(project), grid);
            self.stamp = Some(DocumentStamp::capture(grid, Some(project)));
        }
        let (mut apply, mut cancel) = (false, false);
        dialog::window(ctx, "Apply naming rules").open(open).default_width(640.).show(ctx, |ui| {
            match &self.rules {
                Err(e) => {
                    ui.colored_label(ui.visuals().error_fg_color, e);
                }
                Ok(rules) if rules.is_empty() => {
                    ui.label("No rules yet. Right-click a map and choose Create rule from this map…");
                }
                Ok(_) => {
                    ui.weak("Potential maps stay potential: check each one before you rely on its name.");
                    egui::ScrollArea::vertical().max_height(360.).show(ui, |ui| {
                        for row in &self.rows {
                            ui.push_id(row.key, |ui| {
                                let mut on = row.change.is_ok() && !self.omitted.contains(&row.key);
                                if ui.add_enabled(row.change.is_ok(), egui::Checkbox::new(&mut on, &row.label)).changed() {
                                    if on {
                                        self.omitted.remove(&row.key);
                                    } else {
                                        self.omitted.insert(row.key);
                                    }
                                }
                                match &row.change {
                                    Ok(change) => {
                                        ui.label(&change.text);
                                        for note in &change.notes {
                                            ui.colored_label(crate::theme::pal().warning(), note);
                                        }
                                    }
                                    Err(why) => {
                                        ui.weak(why);
                                    }
                                }
                            });
                        }
                    });
                    match self.unfitted {
                        0 => {}
                        1 => {
                            ui.weak("1 map fits no rule and is not listed.");
                        }
                        n => {
                            ui.weak(format!("{n} maps fit no rule and are not listed."));
                        }
                    }
                }
            }
            let n = self.ticked().count();
            dialog::actions(ui, |ui| {
                cancel = dialog::secondary(ui, "Cancel", true).clicked();
                let label = format!("Name {n} {}", if n == 1 { "map" } else { "maps" });
                apply = dialog::primary(ui, &label, n > 0 && project.is_writable()).clicked();
            });
        });
        *open &= !cancel;
        if !apply {
            return Outcome::Stay;
        }
        let n = self.ticked().count();
        let label = format!("name {n} {} from rules", if n == 1 { "map" } else { "maps" });
        Outcome::Apply(label, self.changes(packs))
    }
}

/// The saved rules, to rename, edit, delete, export and import.
pub(super) struct RuleList {
    path: Result<PathBuf, String>,
    rules: Result<Vec<NamingRule>, String>,
    /// The rule being renamed, and the new name as typed.
    renaming: Option<(String, String)>,
    /// The rule waiting for "Delete" to be confirmed.
    deleting: Option<String>,
    message: String,
}

enum Act {
    Rename,
    Edit(Box<NamingRule>),
    Delete(String),
    Export,
    Import,
}

/// Write the rules to `file`, in the layout they are stored in.
fn export(rules: &[NamingRule], file: &Path) -> Result<String, String> {
    let bytes = Labels { rules: rules.to_vec(), axes: Vec::new() }.to_bytes()?;
    le_core::project::fsio::atomic_write(file, &bytes).map_err(|e| format!("Could not export the rules. {e}"))?;
    Ok(format!("Exported to {}.", file.display()))
}

/// Add the rules of `file` to the ones at `store`.
fn import(store: &Path, file: &Path) -> Result<(Vec<NamingRule>, String), String> {
    let from = Labels::read(file)?;
    let (saved, got) = Labels::update(store, |l| Ok(l.import_rules(&from.rules)))?;
    let mut text = format!("Imported {} {}.", got.added, if got.added == 1 { "rule" } else { "rules" });
    if got.renamed > 0 {
        text.push_str(&format!(" {} had a name already in use and got a number.", got.renamed));
    }
    if got.known > 0 {
        text.push_str(&format!(" {} already there.", got.known));
    }
    Ok((saved.rules, text))
}

fn summary(rule: &NamingRule) -> String {
    format!(
        "{}×{} {}{} · stored {} to {} → {}",
        rule.columns,
        rule.rows,
        rule.storage.label(),
        if rule.signed { " signed" } else { "" },
        rule.low,
        rule.high,
        rule.map_name
    )
}

impl RuleList {
    pub fn open(store: &Result<PathBuf, String>, message: String) -> Self {
        let rules = store.as_ref().map_err(Clone::clone).and_then(|p| Labels::read(p)).map(|l| l.rules);
        RuleList { path: store.clone(), rules, renaming: None, deleting: None, message }
    }

    /// Change the file and show it as saved.
    fn change(&mut self, change: impl FnOnce(&mut Labels) -> Result<(), String>) -> bool {
        let saved = self.path.as_ref().map_err(Clone::clone).and_then(|p| Labels::update(p, change));
        match saved {
            Ok((saved, ())) => {
                self.rules = Ok(saved.rules);
                self.message.clear();
                true
            }
            Err(e) => {
                self.message = e;
                false
            }
        }
    }

    fn rows(&mut self, ui: &mut Ui, act: &mut Option<Act>) {
        let Ok(rules) = &self.rules else { return };
        for rule in rules {
            ui.push_id(&rule.name, |ui| {
                ui.horizontal(|ui| match &mut self.renaming {
                    Some((old, typed)) if *old == rule.name => {
                        let l = ui.label("New name");
                        ui.add(egui::TextEdit::singleline(typed).desired_width(220.)).labelled_by(l.id);
                        if ui.button("Save name").clicked() {
                            *act = Some(Act::Rename);
                        }
                        if ui.button("Keep name").clicked() {
                            self.renaming = None;
                        }
                    }
                    _ => {
                        ui.label(&rule.name);
                        if ui.button("Rename").clicked() {
                            self.renaming = Some((rule.name.clone(), rule.name.clone()));
                        }
                        if ui.button("Edit…").clicked() {
                            *act = Some(Act::Edit(Box::new(rule.clone())));
                        }
                        if self.deleting.as_deref() != Some(&rule.name) {
                            if ui.button("Delete").clicked() {
                                self.deleting = Some(rule.name.clone());
                            }
                        } else {
                            if ui.button("Delete this rule").clicked() {
                                *act = Some(Act::Delete(rule.name.clone()));
                            }
                            if ui.button("Keep").clicked() {
                                self.deleting = None;
                            }
                        }
                    }
                });
                ui.weak(summary(rule));
            });
        }
    }

    fn act(&mut self, act: Act) -> Outcome {
        match act {
            Act::Edit(rule) => {
                let replacing = Some(rule.name.clone());
                return Outcome::Show(Box::new(Dialog::Rule(Box::new(RuleForm::new(*rule, replacing)))));
            }
            Act::Rename => {
                let Some((old, typed)) = self.renaming.clone() else { return Outcome::Stay };
                let rule = self.rules.as_ref().ok().and_then(|r| r.iter().find(|r| r.name == old)).cloned();
                if let Some(rule) = rule
                    && self.change(|l| l.put_rule(Some(&old), NamingRule { name: typed, ..rule }))
                {
                    self.renaming = None;
                }
            }
            Act::Delete(name) => {
                self.change(|l| l.remove_rule(&name));
                self.deleting = None;
            }
            Act::Export => {
                let Ok(rules) = &self.rules else { return Outcome::Stay };
                let file = rfd::FileDialog::new().add_filter("Naming rules", &["json"]).set_file_name("naming-rules.json").save_file();
                if let Some(file) = file {
                    self.message = export(rules, &file).unwrap_or_else(|e| e);
                }
            }
            Act::Import => {
                let Ok(store) = &self.path else { return Outcome::Stay };
                if let Some(file) = rfd::FileDialog::new().add_filter("Naming rules", &["json"]).pick_file() {
                    match import(store, &file) {
                        Ok((rules, text)) => (self.rules, self.message) = (Ok(rules), text),
                        Err(e) => self.message = e,
                    }
                }
            }
        }
        Outcome::Stay
    }

    fn show(&mut self, ctx: &egui::Context, open: &mut bool) -> Outcome {
        let (mut act, mut close) = (None, false);
        dialog::window(ctx, "Naming rules").open(open).default_width(560.).show(ctx, |ui| {
            match &self.rules {
                Err(e) => {
                    ui.colored_label(ui.visuals().error_fg_color, e);
                }
                Ok(rules) if rules.is_empty() => {
                    ui.label("No rules yet. Right-click a map and choose Create rule from this map…");
                }
                Ok(_) => {}
            }
            egui::ScrollArea::vertical().max_height(360.).show(ui, |ui| self.rows(ui, &mut act));
            if !self.message.is_empty() {
                ui.label(&self.message);
            }
            dialog::actions(ui, |ui| {
                close = dialog::secondary(ui, "Close", true).clicked();
                if dialog::secondary(ui, "Import…", self.rules.is_ok()).clicked() {
                    act = Some(Act::Import);
                }
                if dialog::secondary(ui, "Export…", self.rules.as_ref().is_ok_and(|r| !r.is_empty())).clicked() {
                    act = Some(Act::Export);
                }
            });
        });
        *open &= !close;
        act.map_or(Outcome::Stay, |act| self.act(act))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exported_rules_are_imported_into_another_library() {
        let dir = tempfile::tempdir().unwrap();
        let (file, store) = (dir.path().join("out.json"), dir.path().join("map-labels.json"));
        let map = MapDef::new("Boost", "e", 0, 2, 1, le_core::DataMode::U8);
        let rule = NamingRule::capture(&map, &le_core::Image::new(vec![1, 2])).unwrap();
        export(std::slice::from_ref(&rule), &file).unwrap();
        let (rules, text) = import(&store, &file).unwrap();
        assert_eq!((rules, text.as_str()), (vec![rule.clone()], "Imported 1 rule."));
        assert_eq!(import(&store, &file).unwrap().1, "Imported 0 rules. 1 already there.");
        let saved = std::fs::read(&store).unwrap();
        std::fs::write(&file, "{\"schemaVersion\":9}").unwrap();
        assert!(import(&store, &file).unwrap_err().contains("newer version"));
        assert_eq!(std::fs::read(&store).unwrap(), saved);
    }
}
