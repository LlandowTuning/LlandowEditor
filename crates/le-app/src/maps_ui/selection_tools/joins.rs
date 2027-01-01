//! "Join as one table…" and "Joined maps…": how a user says which maps are
//! one table, and the joins saved with the project.
//!
//! A join is a view. Making one writes `map-joins.json` and nothing else: no
//! pack and no byte of the file changes. Whether maps fit together is decided
//! by `le_core::maps::join` alone, and its words are shown as they are; this
//! file has no rule of its own about what may be joined.
//!
//! The list is read when a dialog opens and kept as what a save started from,
//! so a save over a file that was changed elsewhere is refused by the core.
//! The check of the parts is worked out again only when the order, the kind,
//! the value fields, the name or the bytes change.

use std::time::{Duration, Instant};

use le_core::maps::join::file::{self, Joins};
use le_core::maps::join::{self, Joined, Kind, Record, ValueSpec};
use le_core::view::Show;

use super::*;

const VIEW_NOTE: &str = "A joined table is a view. Its parts stay separate maps in lists, comparison and export.";
const READ_AGAIN: &str = "The joined maps were changed elsewhere and have been read again. Check the list, then try again.";
/// How many values of the first row the preview shows.
const FIRST_VALUES: usize = 6;

/// Whether the project has saved joins, for the toolbar. Read again when the
/// project changes or a few seconds have passed, as the bank groups are.
#[derive(Default)]
pub(super) struct Known {
    project: String,
    last: Option<Instant>,
    any: bool,
}

impl Known {
    pub fn any(&mut self, p: &Project) -> bool {
        let switched = self.project != p.manifest().project_id;
        if switched || self.last.is_none_or(|at| at.elapsed() > Duration::from_secs(3)) {
            self.project.clone_from(&p.manifest().project_id);
            // A file that cannot be read counts: the list is where its error is shown.
            self.any = Joins::read(p).map_or(true, |file| !file.joins.is_empty());
            self.last = Some(Instant::now());
        }
        self.any
    }

    /// The file was written: look again at the next frame.
    pub fn forget(&mut self) {
        self.last = None;
    }
}

/// After a refused save the file is read again, so that what is shown and what
/// the next save starts from is what the folder holds. The words are the
/// core's, but for a file changed elsewhere, where the user is told what was done.
fn refused(prior: &mut Result<Joins, String>, why: String, project: &Project) -> String {
    *prior = Joins::read(project);
    if why == file::CHANGED { READ_AGAIN.into() } else { why }
}

fn count(n: usize, one: &str) -> String {
    if n == 1 { format!("1 {one}") } else { format!("{n} {one}s") }
}

fn summary(record: &Record) -> String {
    match record.kind {
        Kind::Rows => format!("{} below each other", count(record.members.len(), "map")),
        Kind::Columns => format!("{} side by side", count(record.members.len(), "map")),
        Kind::Bytes => "high and low bytes of one number".into(),
    }
}

/// The joined size and the first values, read through the joined definition.
fn preview(joined: &Joined, real: &le_core::Image) -> Result<String, String> {
    let def = joined.def();
    let image = joined.image(real).ok_or(join::EXPIRED)?;
    let columns = def.columns as usize;
    let mut text = String::new();
    let mut first = Vec::new();
    for col in 0..columns.min(FIRST_VALUES) {
        let Some(raw) = def.raw_at(&image, 0, col) else { break };
        def.shown_cell(Show::Current, raw, raw, &mut text);
        first.push(text.clone());
    }
    let unit = if def.unit.trim().is_empty() { String::new() } else { format!(" {}", def.unit.trim()) };
    let more = if columns > first.len() { " …" } else { "" };
    Ok(format!("{} × {}. First values: {}{more}{unit}", count(def.rows as usize, "row"), count(columns, "column"), first.join("  ")))
}

/// What the check was worked out for.
type CheckKey = (Vec<MapIndex>, Kind, ValueSpec, String, DocumentStamp, usize, bool);

struct Verdict {
    /// The joined size with its first values, or why the parts do not fit together.
    fits: Result<String, String>,
    /// Why a join that fits cannot be saved.
    blocked: Option<String>,
}

/// "Join as one table…": the selected maps in an order, a kind and a name.
pub(in crate::maps_ui) struct Maker {
    /// The parts in join order.
    keys: Vec<MapIndex>,
    kind: Kind,
    /// For high and low bytes.
    value: ValueSpec,
    pub(in crate::maps_ui) name: String,
    /// The saved joins as they were read, which a save must still find.
    prior: Result<Joins, String>,
    checked: Option<(CheckKey, Verdict)>,
    error: Option<String>,
}

impl Maker {
    /// The selection is a set, so the order the maps were clicked in is not
    /// known: they start by address and the user puts them in order here.
    pub fn new(mut keys: Vec<MapIndex>, project: &Project, packs: Packs<'_>) -> Self {
        keys.sort_by_key(|&(pi, mi)| (packs[pi].0.maps[mi].address, pi, mi));
        Self {
            keys,
            kind: Kind::Rows,
            value: ValueSpec::default(),
            name: String::new(),
            prior: Joins::read(project),
            checked: None,
            error: None,
        }
    }

    fn record(&self, packs: Packs<'_>) -> Record {
        Record {
            name: self.name.trim().to_string(),
            kind: self.kind,
            members: self.keys.iter().map(|&(pi, mi)| (packs[pi].0.pack_id.clone(), packs[pi].0.maps[mi].map_id.clone())).collect(),
            value: (self.kind == Kind::Bytes).then(|| self.value.clone()),
        }
    }

    fn judge(&self, record: &Record, packs: Packs<'_>, project: &Project, grid: &HexGrid) -> Verdict {
        let defs: Vec<MapDef> = self.keys.iter().map(|&key| map(packs, key)).collect();
        let parts: Vec<&MapDef> = defs.iter().collect();
        let fits = Joined::build(&record.name, record.kind, record.value.as_ref(), &parts, &element_of(project), &grid.image)
            .and_then(|joined| preview(&joined, &grid.image));
        let blocked = match &self.prior {
            Err(why) => Some(why.clone()),
            Ok(_) if !project.is_writable() => Some("This project is open read-only: the join can be opened, not saved.".into()),
            Ok(prior) => {
                let mut next = prior.clone();
                next.joins.push(record.clone());
                next.check().err()
            }
        };
        Verdict { fits, blocked }
    }

    /// Save the join. False, with the reason kept for the dialog, when the core refuses.
    fn save(&mut self, record: &Record, project: &Project) -> bool {
        let Ok(prior) = &self.prior else { return false };
        let mut next = prior.clone();
        next.joins.push(record.clone());
        match next.save(project, prior) {
            Ok(()) => true,
            Err(why) => {
                self.error = Some(refused(&mut self.prior, why, project));
                self.checked = None;
                false
            }
        }
    }

    /// The record to open as a joined table, once the user asked for it.
    pub fn show(&mut self, ctx: &egui::Context, open: &mut bool, packs: Packs<'_>, project: &Project, grid: &HexGrid) -> Option<Record> {
        let record = self.record(packs);
        let key: CheckKey = (
            self.keys.clone(),
            self.kind,
            self.value.clone(),
            record.name.clone(),
            DocumentStamp::capture(grid, Some(project)),
            grid.element_index,
            project.is_writable(),
        );
        if self.checked.as_ref().is_none_or(|(k, _)| *k != key) {
            self.checked = Some((key, self.judge(&record, packs, project, grid)));
        }
        let (mut save, mut view) = (false, false);
        dialog::window(ctx, "Join as one table").default_width(540.).open(open).show(ctx, |ui| {
            ui.weak(VIEW_NOTE);
            ui.horizontal_wrapped(|ui| {
                ui.selectable_value(&mut self.kind, Kind::Rows, "Below each other");
                ui.selectable_value(&mut self.kind, Kind::Columns, "Side by side");
                ui.selectable_value(&mut self.kind, Kind::Bytes, "High and low bytes");
            });
            ui.weak(match self.kind {
                Kind::Rows => "Each map adds its rows, in this order.",
                Kind::Columns => "Each map adds its columns, in this order.",
                Kind::Bytes => "Two 8-bit maps are read as one 16-bit number: the first holds the high bytes.",
            });
            let mut swap = None;
            egui::ScrollArea::vertical().max_height(260.).show(ui, |ui| {
                for (i, &key) in self.keys.iter().enumerate() {
                    let m = &packs[key.0].0.maps[key.1];
                    ui.push_id(key, |ui| {
                        ui.horizontal(|ui| {
                            let up = ui.add_enabled(i > 0, egui::Button::new("Up").small());
                            if up.on_hover_text(format!("Move {} up", m.name)).clicked() {
                                swap = Some((i, i - 1));
                            }
                            let down = ui.add_enabled(i + 1 < self.keys.len(), egui::Button::new("Down").small());
                            if down.on_hover_text(format!("Move {} down", m.name)).clicked() {
                                swap = Some((i, i + 1));
                            }
                            let place = match (self.kind, i) {
                                (Kind::Bytes, 0) => "High bytes".to_string(),
                                (Kind::Bytes, 1) => "Low bytes".to_string(),
                                _ => format!("{}.", i + 1),
                            };
                            ui.label(format!("{place} {} ({:X}h) · {} × {}", m.name, m.address, m.rows, m.columns));
                        });
                    });
                }
            });
            if self.kind == Kind::Bytes {
                ui.horizontal_wrapped(|ui| {
                    if ui.add_enabled(self.keys.len() == 2, egui::Button::new("Swap high and low")).clicked() {
                        swap = Some((0, 1));
                    }
                    ui.checkbox(&mut self.value.signed, "Signed");
                    let label = ui.label("Factor");
                    ui.add(egui::DragValue::new(&mut self.value.factor).speed(0.01).max_decimals(9)).labelled_by(label.id);
                    let label = ui.label("Offset");
                    ui.add(egui::DragValue::new(&mut self.value.offset).speed(0.1).max_decimals(9)).labelled_by(label.id);
                    let label = ui.label("Unit");
                    ui.add(egui::TextEdit::singleline(&mut self.value.unit).char_limit(file::MAX_UNIT_CHARS).desired_width(70.))
                        .labelled_by(label.id);
                    let mut fixed = self.value.precision.is_some();
                    if ui.checkbox(&mut fixed, "Decimals").on_hover_text("Unticked, the factor decides how many are shown").changed() {
                        self.value.precision = fixed.then_some(1);
                    }
                    if let Some(digits) = &mut self.value.precision {
                        ui.add(egui::DragValue::new(digits).range(0..=file::MAX_PRECISION));
                    }
                });
            }
            if let Some((a, b)) = swap {
                self.keys.swap(a, b);
            }
            ui.separator();
            ui.horizontal(|ui| {
                let label = ui.label("Join name");
                ui.add(egui::TextEdit::singleline(&mut self.name).char_limit(file::MAX_NAME_CHARS)).labelled_by(label.id);
            });
            let Some((_, verdict)) = &self.checked else { return };
            match &verdict.fits {
                Ok(size) => ui.label(size),
                Err(why) => ui.label(why),
            };
            let fits = verdict.fits.is_ok();
            if let (true, Some(why)) = (fits, &verdict.blocked) {
                ui.weak(why);
            }
            ui.horizontal(|ui| {
                save = ui.add_enabled(fits && verdict.blocked.is_none(), egui::Button::new("Save and open")).clicked();
                let tip = "Show the table now. Nothing is saved, so it is gone when its window is closed.";
                view = ui.add_enabled(fits, egui::Button::new("Open without saving")).on_hover_text(tip).clicked();
            });
            if let Some(why) = &self.error {
                ui.label(why);
            }
        });
        // The record the buttons were drawn for: the order and the fields as they were checked.
        if view || (save && self.save(&record, project)) {
            return Some(record);
        }
        None
    }
}

/// "Joined maps…": the saved joins of the project.
pub(in crate::maps_ui) struct List {
    prior: Result<Joins, String>,
    /// For each join, why it needs review, worked out for a state of the document.
    states: Option<((DocumentStamp, usize), Vec<Option<String>>)>,
    /// The join being renamed and the name typed so far.
    renaming: Option<(usize, String)>,
    /// The join the user asked to forget, until the answer.
    forgetting: Option<usize>,
    error: Option<String>,
    /// The file was written since the caller last looked.
    pub changed: bool,
}

impl List {
    pub fn new(project: &Project) -> Self {
        Self { prior: Joins::read(project), states: None, renaming: None, forgetting: None, error: None, changed: false }
    }

    fn write(&mut self, next: Joins, project: &Project) {
        let Ok(prior) = &self.prior else { return };
        match next.save(project, prior) {
            Ok(()) => {
                self.prior = Ok(next);
                self.error = None;
            }
            Err(why) => self.error = Some(refused(&mut self.prior, why, project)),
        }
        // The places in the list may be other ones now.
        (self.states, self.renaming, self.forgetting) = (None, None, None);
        self.changed = true;
    }

    /// The join to open as a table, once the user asked for one.
    pub fn show(&mut self, ctx: &egui::Context, open: &mut bool, packs: Packs<'_>, project: &Project, grid: &HexGrid) -> Option<Record> {
        let key = (DocumentStamp::capture(grid, Some(project)), grid.element_index);
        if let Ok(file) = &self.prior
            && self.states.as_ref().is_none_or(|(k, _)| *k != key)
        {
            let element = element_of(project);
            let states = file.joins.iter().map(|record| Joined::from_record(record, packs, &element, &grid.image).err()).collect();
            self.states = Some((key, states));
        }
        let writable = project.is_writable();
        let (mut opened, mut next) = (None, None);
        dialog::window(ctx, "Joined maps").default_width(540.).open(open).show(ctx, |ui| {
            let file = match &self.prior {
                Ok(file) => file,
                Err(why) => {
                    ui.label(why);
                    return;
                }
            };
            ui.weak(VIEW_NOTE);
            if file.joins.is_empty() {
                ui.label("This project has no joined maps. Select two or more maps and choose Join as one table…");
            }
            let states = self.states.as_ref().map(|(_, states)| states.as_slice()).unwrap_or_default();
            egui::ScrollArea::vertical().max_height(420.).show(ui, |ui| {
                for (i, record) in file.joins.iter().enumerate() {
                    ui.push_id(i, |ui| {
                        ui.separator();
                        ui.horizontal_wrapped(|ui| {
                            ui.strong(&record.name);
                            ui.label(summary(record));
                        });
                        let review = states.get(i).and_then(Option::as_ref);
                        if let Some(why) = review {
                            ui.label(format!("Needs review · {why}"));
                        }
                        if let Some((_, name)) = self.renaming.as_mut().filter(|(at, _)| *at == i) {
                            let mut renamed = file.clone();
                            renamed.joins[i].name = name.trim().to_string();
                            let refused = renamed.check().err();
                            let mut stop = false;
                            ui.horizontal(|ui| {
                                let label = ui.label("New name");
                                ui.add(egui::TextEdit::singleline(name).char_limit(file::MAX_NAME_CHARS)).labelled_by(label.id);
                                let differs = renamed.joins[i].name != record.name;
                                if ui.add_enabled(refused.is_none() && differs, egui::Button::new("Save name")).clicked() {
                                    next = Some(renamed);
                                }
                                stop = ui.button("Cancel").clicked();
                            });
                            if let Some(why) = refused {
                                ui.weak(why);
                            }
                            if stop {
                                self.renaming = None;
                            }
                        } else if self.forgetting == Some(i) {
                            ui.horizontal_wrapped(|ui| {
                                ui.label("Forget this join? Its maps stay as they are.");
                                if ui.button("Forget join").clicked() {
                                    let mut fewer = file.clone();
                                    fewer.joins.remove(i);
                                    next = Some(fewer);
                                }
                                if ui.button("Keep").clicked() {
                                    self.forgetting = None;
                                }
                            });
                        } else {
                            ui.horizontal(|ui| {
                                if ui.add_enabled(review.is_none(), egui::Button::new("Open")).clicked() {
                                    opened = Some(record.clone());
                                }
                                if ui.add_enabled(writable, egui::Button::new("Rename…")).clicked() {
                                    (self.renaming, self.forgetting) = (Some((i, record.name.clone())), None);
                                }
                                if ui.add_enabled(writable, egui::Button::new("Forget…")).clicked() {
                                    (self.renaming, self.forgetting) = (None, Some(i));
                                }
                            });
                        }
                    });
                }
            });
            if !writable && !file.joins.is_empty() {
                ui.weak("This project is open read-only: joins can be opened, not renamed or forgotten.");
            }
            if let Some(why) = &self.error {
                ui.separator();
                ui.label(why);
            }
        });
        if let Some(next) = next {
            self.write(next, project);
        }
        opened
    }
}
