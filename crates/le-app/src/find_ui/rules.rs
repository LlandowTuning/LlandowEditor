//! Named local searches carry the byte interpretation and filters, never
//! hit addresses, write permissions or any data from the current image. They
//! are kept in folders, with notes, in a library ([`library`]) that can be
//! exported and imported.
use super::*;
use le_core::DataMode;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

mod library;
use library::{Clash, Review, Rules, Tree};

#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Rule {
    query: Query,
    replacement: String,
    mode: DataMode,
    signed: bool,
    factor: f64,
    offset: f64,
    ignore_factor: bool,
    unit: String,
    selection: bool,
    range: Option<(String, String)>,
    code: CodeScope,
    elements: ElementScope,
    maps: MapWhere,
    shapes: Shapes,
    changes: ChangeScope,
    only_open: bool,
    // LlandowEditor 0.0.11 leaves these three out when they say nothing.
    #[serde(default)]
    across: Across,
    /// Where the list shows it: names between slashes, or empty.
    #[serde(default)]
    folder: String,
    #[serde(default)]
    note: String,
}

impl Rule {
    fn capture(d: &FindDialog, grid: &HexGrid) -> Result<Self, String> {
        d.range()?;
        // A saved search has no place for the maps, and without them it would reach further.
        if d.by_chosen() {
            return Err("A search in chosen maps cannot be saved: the ticks belong to this file. Choose another \"In maps\" first.".into());
        }
        let query = d.effective_query();
        let compiled = find::compile(&query, &grid.view)?;
        if !d.replace_text.is_empty() && !compiled.finds_runs() {
            find::replacement(&compiled, &d.replace_text)?;
        }
        Ok(Self {
            query,
            replacement: d.replace_text.clone(),
            mode: grid.view.mode,
            signed: grid.view.signed,
            factor: grid.view.factor,
            offset: grid.view.offset,
            ignore_factor: grid.view.ignore_factor,
            unit: grid.view.unit.clone(),
            selection: d.in_selection,
            range: d.range_on.then(|| (d.range_from.clone(), d.range_to.clone())),
            code: d.prefs.code,
            elements: d.element_scope,
            maps: d.map_where,
            shapes: d.map_shapes,
            changes: d.changes,
            only_open: d.only_open,
            across: d.across,
            folder: d.rules.folder.clone(),
            note: d.rules.note.clone(),
        })
    }

    fn load(&self, d: &mut FindDialog, grid: &mut HexGrid) -> Result<(), String> {
        let mut view = grid.view.clone();
        view.mode = self.mode;
        view.signed = self.signed;
        view.factor = self.factor;
        view.offset = self.offset;
        view.ignore_factor = self.ignore_factor;
        view.unit.clone_from(&self.unit);
        if self.mode.width() > 1 {
            view.prefer_hilo = self.mode.is_hilo();
        }
        find::compile(&self.query, &view)?;
        d.clear_results(grid);
        grid.set_view(view);
        d.query = self.query.clone();
        d.tab = match self.query.kind {
            Kind::Hex => Tab::Hex,
            Kind::Decimal => Tab::Decimal,
            Kind::Text => Tab::Ascii,
        };
        d.texts[d.tab as usize].clone_from(&self.query.text);
        d.prefs.aligned = self.query.aligned;
        d.in_original = self.query.original;
        d.runs = self.query.run_min > 0;
        if d.runs {
            d.run_min = self.query.run_min;
        }
        d.replace_text.clone_from(&self.replacement);
        d.in_selection = self.selection;
        d.range_on = self.range.is_some();
        (d.range_from, d.range_to) = self.range.clone().unwrap_or_default();
        d.prefs.code = self.code;
        d.element_scope = self.elements;
        d.map_where = self.maps;
        d.map_shapes = self.shapes;
        d.changes = self.changes;
        d.only_open = self.only_open;
        d.only_chosen = false;
        d.across = self.across;
        Ok(())
    }
}

#[derive(Default)]
pub(super) struct Library {
    /// The library file, once looked up in the settings folder.
    path: Option<PathBuf>,
    name: String,
    folder: String,
    note: String,
    filter: String,
    saved: Option<Rules>,
    /// The file's time and size when `saved` was read, and when that was last compared.
    stamp: Option<(std::time::SystemTime, u64)>,
    looked: Option<Instant>,
    /// The search whose folder and note are in the boxes: loaded from the list or just saved.
    loaded: Option<String>,
    review: Option<Review>,
    /// What the last action did, or why it failed.
    message: String,
}

/// What the list asked for in one frame.
enum Act {
    Load(String),
    Export(Option<String>),
    Import,
}

/// A line that says what a search does, for its tooltip.
fn summary(rule: &Rule) -> String {
    let mut text = if rule.query.run_min > 0 {
        format!("Find runs of at least {} values  {}", rule.query.run_min, rule.query.text)
    } else {
        format!("Find  {}", rule.query.text)
    };
    if !rule.replacement.is_empty() {
        text.push_str(&format!("\nReplace with  {}", rule.replacement));
    }
    if !rule.note.is_empty() {
        text.push_str(&format!("\n{}", rule.note));
    }
    text
}

fn show_tree(ui: &mut egui::Ui, tree: &Tree<'_>, loaded: &str, filtering: bool, act: &mut Option<Act>) {
    for (name, folder) in &tree.folders {
        egui::CollapsingHeader::new(*name)
            .id_salt(("search-folder", name))
            .open(filtering.then_some(true))
            .show(ui, |ui| show_tree(ui, folder, loaded, filtering, act));
    }
    for (name, rule) in &tree.searches {
        ui.horizontal(|ui| {
            if ui.add(egui::Button::selectable(*name == loaded, *name)).on_hover_text(summary(rule)).clicked() {
                *act = Some(Act::Load((*name).to_owned()));
            }
            if !rule.note.is_empty() {
                ui.add(egui::Label::new(RichText::new(rule.note.lines().next().unwrap_or_default()).weak()).truncate());
            }
        });
    }
}

/// How often the library file is looked at for another window's changes.
const LOOK_AGAIN: std::time::Duration = std::time::Duration::from_secs(1);

fn stamp(path: &std::path::Path) -> Option<(std::time::SystemTime, u64)> {
    let meta = std::fs::metadata(path).ok()?;
    Some((meta.modified().ok()?, meta.len()))
}

impl Library {
    /// The list as last read. It is read the first time, and again when the
    /// file has changed: every window of the editor saves to the same file.
    fn ready(&mut self) -> Result<(), String> {
        if self.path.is_none() {
            let dir = crate::app::settings::config_dir().ok_or("Cannot find the editor settings folder.")?;
            self.path = Some(dir.join("saved-searches.json"));
        }
        let path = self.path.as_ref().unwrap();
        if self.saved.is_none() {
            // The stamp first: a save between the two is then seen at the next look.
            self.stamp = stamp(path);
            self.saved = Some(library::read(path)?);
            self.looked = Some(Instant::now());
        } else if self.looked.is_none_or(|at| at.elapsed() >= LOOK_AGAIN) {
            self.looked = Some(Instant::now());
            let now = stamp(path);
            if now != self.stamp {
                self.stamp = now;
                match library::read(path) {
                    Ok(saved) => self.saved = Some(saved),
                    // Keep the list on screen, and say why it is not the newest.
                    Err(e) => self.message = e,
                }
            }
        }
        Ok(())
    }

    /// The saved search the boxes describe, when its folder or note in them is
    /// not what is saved. Only a search that was loaded or just saved counts: a
    /// name typed over empty boxes must not wipe that search's folder and note.
    fn described(&self) -> bool {
        let name = self.name.trim();
        let known = self.saved.as_ref().and_then(|s| s.get(name)).filter(|_| self.loaded.as_deref() == Some(name));
        known.is_some_and(|rule| {
            // Text that cannot be saved keeps the button, which then says why.
            library::clean_folder(&self.folder).map_or(true, |folder| folder != rule.folder)
                || library::clean_note(&self.note).map_or(true, |note| note != rule.note)
        })
    }

    fn done(&mut self, result: Result<Rules, String>, message: &str) {
        self.message = match result {
            Ok(saved) => {
                self.saved = Some(saved);
                message.into()
            }
            Err(e) => e,
        };
    }

    fn export_to_file(&mut self, folder: Option<&str>) {
        let Some(saved) = &self.saved else { return };
        let bytes = match library::export(saved, folder) {
            Ok(bytes) => bytes,
            Err(e) => {
                self.message = e;
                return;
            }
        };
        let safe: String = folder
            .and_then(|f| f.rsplit('/').next())
            .unwrap_or("saved-searches")
            .chars()
            .map(|c| if c.is_alphanumeric() || " -_".contains(c) { c } else { '_' })
            .collect();
        let Some(path) =
            rfd::FileDialog::new().add_filter("Saved searches", &["json"]).set_file_name(format!("{}.json", safe.trim())).save_file()
        else {
            return;
        };
        self.message = match le_core::project::fsio::atomic_write(&path, &bytes) {
            Ok(()) => format!("Exported to {}.", path.display()),
            Err(e) => format!("Could not export the searches. {e}"),
        };
    }

    fn start_import(&mut self, file: &std::path::Path) {
        let Some(path) = &self.path else { return };
        // Compare with the file as it is now: another window can have saved to it.
        match library::read(path).and_then(|saved| Ok((Review::open(file, &saved)?, saved))) {
            Ok((review, saved)) => {
                self.saved = Some(saved);
                self.review = Some(review);
                self.message.clear();
            }
            Err(e) => self.message = e,
        }
    }

    /// The names an imported file shares with the library, before it is saved.
    pub(super) fn review_window(&mut self, ctx: &egui::Context) {
        let Some(review) = &mut self.review else { return };
        let (mut open, mut import, mut cancel) = (true, false, false);
        dialog::window(ctx, "Import saved searches").open(&mut open).collapsible(false).resizable(false).default_width(460.).show(
            ctx,
            |ui| {
                let (new, same, taken) = (review.count(Clash::New), review.count(Clash::Same), review.count(Clash::Taken));
                ui.label(format!("{new} new · {same} already in the library · {taken} with a name that is already used"));
                if taken > 0 {
                    ui.add_space(4.);
                    ui.label("Skip a search, or keep both and give the imported one a new name.");
                    ui.horizontal(|ui| {
                        for (label, keep) in [("Skip all", false), ("Keep all", true)] {
                            if ui.button(label).clicked() {
                                review.items.iter_mut().for_each(|i| i.keep_both = keep);
                            }
                        }
                    });
                    let mut clashes: Vec<_> = review.items.iter_mut().filter(|i| i.clash == Clash::Taken).collect();
                    let height = ui.spacing().interact_size.y;
                    egui::ScrollArea::vertical().max_height(260.).show_rows(ui, height, clashes.len(), |ui, rows| {
                        for item in &mut clashes[rows] {
                            ui.horizontal(|ui| {
                                ui.radio_value(&mut item.keep_both, false, "Skip");
                                ui.radio_value(&mut item.keep_both, true, "Keep both");
                                ui.add(egui::Label::new(&item.name).truncate()).on_hover_text(summary(&item.rule));
                            });
                        }
                    });
                }
                let any = review.items.iter().any(|i| i.clash == Clash::New || i.clash == Clash::Taken && i.keep_both);
                dialog::actions(ui, |ui| {
                    cancel = dialog::secondary(ui, "Cancel", true).clicked();
                    import = dialog::primary(ui, "Import", any).clicked();
                });
            },
        );
        if import && let (Some(review), Some(path)) = (self.review.take(), &self.path) {
            match review.apply(path) {
                Ok((saved, message)) => {
                    self.saved = Some(saved);
                    self.message = message;
                }
                Err(e) => self.message = e,
            }
        } else if cancel || !open {
            self.review = None;
        }
    }
}

impl FindDialog {
    pub(super) fn rule_controls(&mut self, ui: &mut egui::Ui, grid: &mut HexGrid) {
        egui::CollapsingHeader::new("Saved searches").show(ui, |ui| {
            if let Err(e) = self.rules.ready() {
                ui.colored_label(ui.visuals().error_fg_color, e);
                return;
            }
            egui::Grid::new("saved-search").num_columns(2).spacing([10., 4.]).show(ui, |ui| {
                for (label, hint, text) in [
                    ("Search name", "", &mut self.rules.name),
                    ("Folder", "none, or names such as Boost/Limits", &mut self.rules.folder),
                    ("Note", "what it finds, or when to use it", &mut self.rules.note),
                ] {
                    let l = ui.label(label);
                    ui.add(egui::TextEdit::singleline(text).hint_text(hint).desired_width(f32::INFINITY)).labelled_by(l.id);
                    ui.end_row();
                }
            });
            let mut act = None;
            let differs = self.rules.described();
            let mut update = false;
            let mut save = false;
            ui.horizontal_wrapped(|ui| {
                save = ui.button("Save search").clicked();
                update = ui
                    .add_enabled(differs, egui::Button::new("Update folder and note"))
                    .on_disabled_hover_text("Load a saved search, then change its folder or note")
                    .clicked();
                if ui.button("Import…").clicked() {
                    act = Some(Act::Import);
                }
                ui.menu_button("Export", |ui| {
                    let Some(saved) = &self.rules.saved else { return };
                    if ui.add_enabled(!saved.is_empty(), egui::Button::new("Whole library…")).clicked() {
                        act = Some(Act::Export(None));
                        ui.close();
                    }
                    egui::ScrollArea::vertical().max_height(230.).show(ui, |ui| {
                        for folder in library::folders(saved) {
                            if ui.button(format!("{folder}…")).clicked() {
                                act = Some(Act::Export(Some(folder)));
                                ui.close();
                            }
                        }
                    });
                });
            });
            let path = self.rules.path.clone().unwrap_or_default();
            if save {
                let result = Rule::capture(self, grid).and_then(|rule| library::save(&path, &self.rules.name, rule));
                if result.is_ok() {
                    self.rules.loaded = Some(self.rules.name.trim().to_owned());
                }
                self.rules.done(result, "Saved locally.");
            } else if update {
                let result = library::describe(&path, &self.rules.name, &self.rules.folder, &self.rules.note);
                self.rules.done(result, "Folder and note updated.");
            }
            ui.horizontal(|ui| {
                let l = ui.label("Filter saved searches");
                ui.add(egui::TextEdit::singleline(&mut self.rules.filter).desired_width(f32::INFINITY)).labelled_by(l.id);
            });
            if let Some(saved) = &self.rules.saved {
                let tree = library::tree(saved, &self.rules.filter);
                if tree.folders.is_empty() && tree.searches.is_empty() {
                    ui.weak(if saved.is_empty() { "No saved searches yet." } else { "No saved search matches the filter." });
                }
                egui::ScrollArea::vertical().id_salt("saved-searches").max_height(230.).show(ui, |ui| {
                    show_tree(ui, &tree, self.rules.name.trim(), !self.rules.filter.trim().is_empty(), &mut act);
                });
            }
            match act {
                Some(Act::Load(name)) => {
                    if let Some(rule) = self.rules.saved.as_ref().and_then(|s| s.get(&name)).cloned() {
                        self.rules.loaded = Some(name.clone());
                        self.rules.name = name;
                        self.rules.folder.clone_from(&rule.folder);
                        self.rules.note.clone_from(&rule.note);
                        self.rules.message = match rule.load(self, grid) {
                            Ok(()) => "Search and replacement loaded. Review the current hits before replacing.".into(),
                            Err(e) => e,
                        };
                    }
                }
                Some(Act::Export(folder)) => self.rules.export_to_file(folder.as_deref()),
                Some(Act::Import) => {
                    if let Some(file) = rfd::FileDialog::new().add_filter("Saved searches", &["json"]).pick_file() {
                        self.rules.start_import(&file);
                    }
                }
                None => {}
            }
            ui.weak("Stores mode, scope, range, filters and replacement. Selection and open maps use the current window. Chosen maps are not saved.");
            if !self.rules.message.is_empty() {
                ui.label(&self.rules.message);
            }
        });
    }
}

#[cfg(test)]
mod tests;
