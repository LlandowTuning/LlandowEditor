//! The Map manager: the project's map definitions examined and edited on
//! their own, away from the hex view and the map windows.
//!
//! Maps are kept in packs, one file each (`packs/<packId>.json`, listed in
//! order in `packs/packs.json`). The manager lists the packs with their file,
//! origin, language and size; the maps of the chosen pack as a table; each
//! map's names in other languages, with online translation through the Llandow
//! Tuning service; the pack's value tables (numbers named by text, shared by
//! its maps); and the definition itself as the JSON its pack file holds, to
//! read or change directly.
//!
//! Every change is a pack change, as in the map list: one step in the
//! definitions' undo history.

use std::collections::{BTreeSet, HashMap};

use eframe::egui::{self, RichText};
use le_core::languages::{self, MapText};
use le_core::maps::{MapDef, Pack, ValueTable};
use le_core::project::Project;

use super::{ListAction, MapsRequest, MapsUi};
use le_ui::dialog;

pub(super) mod copy;
mod packs;
#[cfg(test)]
mod tests;
use crate::app::background::Background;
use crate::grid::HexGrid;

#[derive(Clone, Copy, PartialEq, Eq, Default)]
pub enum Tab {
    #[default]
    Maps,
    Translations,
    ValueTables,
    Symbols,
    FaultTables,
    Definition,
}

#[derive(Default)]
pub struct ManagerState {
    /// The pack and map chosen in the manager.
    pub(super) pack: Option<String>,
    map: Option<String>,
    tab: Tab,
    filter: String,
    /// The Maps tab's rows, filtered and sorted, kept until the pack, the filter or the sort change.
    order: super::sorting::Order<super::sorting::ManagerKey>,
    /// The language "Show maps in" switches every pack to.
    show_in: Option<String>,
    /// The language the Translations tab writes.
    target: Option<String>,
    /// Translations typed or fetched and not saved yet, by map ID, for (pack, language).
    drafts: HashMap<String, MapText>,
    drafts_for: Option<(String, String)>,
    translating: Option<Translating>,
    /// The Definition tab's text, what it was made from, and whether it was typed in.
    json: String,
    json_for: Option<(String, String, u64)>,
    json_dirty: bool,
    /// The value table chosen on the Value tables tab, and its fields as typed:
    /// name, the text for numbers no entry names, the entries one to a line.
    table: Option<String>,
    table_name: String,
    table_default: String,
    pub(super) table_entries: String,
    table_for: Option<(String, String, u64)>,
    pub(super) table_dirty: bool,
    /// The Symbols and Fault tables tabs.
    pub(super) syms: super::symbols_ui::SymbolsState,
    pub(super) faults: super::symbols_ui::FaultsState,
    /// Show the whole pack file instead of one map.
    whole_pack: bool,
    /// The pack name as typed (pack ID, text).
    rename: (String, String),
    focus_rename: bool,
    overview: packs::Overview,
    copy: Option<copy::Picker>,
    /// What the last action said, and whether it went wrong.
    pub(super) note: Option<(String, bool)>,
}

/// An online translation under way: which text of which map each answer is for.
struct Translating {
    pack: String,
    to: String,
    slots: Vec<(String, bool)>,
    result: Background<Result<Vec<String>, String>>,
}

enum Act {
    List(ListAction),
    Detect,
    CopyMaps,
    Resync,
    PickPack(String),
    PickMap(String),
    OpenMap(String),
    Properties(String),
    ShowInHex(String),
    Delete(String),
    WrittenIn(String, Option<String>),
    Rename(String, String),
    ShowIn(String),
    ShowPackIn(String, String),
    SaveDrafts,
    TranslateOnline,
    NewTable,
    SaveTable,
    RemoveTable(String),
    ApplyJson,
    Export(String, bool),
    Symbols(super::symbols_ui::SymAct),
    Faults(super::symbols_ui::FaultAct),
}

pub(super) const ROW: f32 = 20.0;

/// A table cell `w` wide, its content on the left.
pub(super) fn cell(ui: &mut egui::Ui, w: f32, widget: impl egui::Widget) -> egui::Response {
    ui.allocate_ui_with_layout(egui::vec2(w, ROW), egui::Layout::left_to_right(egui::Align::Center), |ui| {
        ui.set_min_width(w);
        ui.set_max_width(w);
        ui.add(widget)
    })
    .inner
}

fn lang_text(code: Option<&str>) -> String {
    code.map_or_else(|| "not set".to_string(), languages::label)
}

/// A language list: the offered ones, then any other code the packs use.
fn language_choices(project: &Project) -> Vec<String> {
    let mut list: Vec<String> = languages::LANGUAGES.iter().map(|(c, ..)| c.to_string()).collect();
    let used: BTreeSet<String> = project.pack_list().flat_map(|(p, _)| p.languages()).collect();
    list.extend(used.into_iter().filter(|c| !languages::LANGUAGES.iter().any(|(l, ..)| l == c)));
    list
}

/// A language list; `name` is what a screen reader says it is.
fn language_combo(ui: &mut egui::Ui, id: &str, name: &str, value: &mut Option<String>, choices: &[String], none: Option<&str>) -> bool {
    let before = value.clone();
    let combo = egui::ComboBox::from_id_salt(id)
        .selected_text(value.as_deref().map_or_else(|| none.unwrap_or("choose…").to_string(), languages::label))
        .show_ui(ui, |ui| {
            if let Some(none) = none {
                ui.selectable_value(value, None, none);
            }
            for c in choices {
                ui.selectable_value(value, Some(c.clone()), languages::label(c));
            }
        });
    let name = name.to_string();
    combo.response.widget_info(move || egui::WidgetInfo::labeled(egui::Role::ComboBox, true, &name));
    *value != before
}

fn file_size(project: &Project, pack_id: &str) -> String {
    let path = project.root().join(le_core::project::pack_file(pack_id));
    match std::fs::metadata(path) {
        Ok(m) if m.len() >= 1024 * 1024 => format!("{:.1} MiB", m.len() as f64 / (1024.0 * 1024.0)),
        Ok(m) if m.len() >= 1024 => format!("{:.1} KiB", m.len() as f64 / 1024.0),
        Ok(m) => format!("{} bytes", m.len()),
        Err(_) => "not written yet".into(),
    }
}

fn matches(m: &MapDef, filter: &str) -> bool {
    let f = filter.trim().to_lowercase();
    f.is_empty()
        || [&m.name, &m.symbol, &m.folder, &m.description].iter().any(|t| t.to_lowercase().contains(&f))
        || m.translations.values().any(|t| t.name.to_lowercase().contains(&f))
        || format!("{:x}", m.address).contains(f.trim_start_matches("0x"))
}

/// The Scaling column: how a stored number becomes the shown one.
pub(super) fn scaling(m: &MapDef) -> String {
    if m.formula.is_none() && m.factor == 1.0 && m.offset == 0.0 { "raw".to_string() } else { m.formula_text() }
}

impl MapsUi {
    /// Open the manager, on this pack and map when given.
    pub fn open_manager(&mut self, pack_id: Option<&str>, map_id: Option<&str>) {
        self.manager_open = true;
        self.manager.pack = pack_id.map(str::to_string);
        self.manager.map = map_id.map(str::to_string);
    }

    pub(super) fn manager_window(&mut self, ctx: &egui::Context, project: &mut Project, grid: &mut HexGrid) {
        self.poll_translation(project);
        if !self.manager_open {
            if self.manager.copy.is_some() {
                self.copy_window(ctx, project);
                if self.manager.copy.is_none()
                    && let Some((message, _)) = self.manager.note.take()
                {
                    grid.note = Some(message);
                }
            }
            return;
        }
        let mut packs: Vec<_> = project.pack_list().collect();
        let root = super::default_pack(project).map(|p| &p.pack_id);
        // Group personal sets first without rewriting the project pack order.
        packs.sort_by_key(|(p, _)| (p.is_source(), Some(&p.pack_id) != root, p.origin == le_core::maps::Origin::Imported));
        let st = &mut self.manager;
        let default = super::default_pack(project).and_then(|pack| packs.iter().position(|(p, _)| p.pack_id == pack.pack_id));
        let chosen = packs.iter().position(|(p, _)| st.pack.as_ref() == Some(&p.pack_id)).or(default);
        let selected = chosen.map(|i| packs[i]);
        // The empty id denotes a personal pack that will be created by the
        // first manual map definition. Opening this window never writes it.
        let id = selected.map_or("", |(p, _)| p.pack_id.as_str());
        if st.pack.as_deref() != Some(id) {
            st.pack = Some(id.to_string());
            st.map = None;
        }
        if st.map.as_ref().is_some_and(|id| selected.is_none_or(|(p, _)| p.map(id).is_none())) {
            st.map = None;
        }

        let mut overview = std::mem::take(&mut st.overview);
        overview.refresh(project, selected.map(|(p, _)| p));
        let choices = &overview.choices;
        let online = self.hosted.is_some();
        let busy = st.translating.is_some();
        let generation = self.generation;
        let writable = project.is_writable();
        let mut act = None;
        let mut open = true;
        let size = (ctx.content_rect().size() - egui::vec2(38., 72.)).min(egui::vec2(1120., 670.)).max(egui::vec2(340., 320.));
        dialog::window(ctx, "Map manager")
            .id(egui::Id::unique("map-manager"))
            .open(&mut open)
            .default_size(size)
            .min_size([340., 320.])
            .resizable(true)
            .show(ctx, |ui| {
                let compact = ui.available_width() < 790.;
                let scan = self.detect_name.map(|_| "Find maps");
                overview.toolbar(ui, &packs, &mut st.show_in, writable, scan, &mut act);
                ui.separator();
                if compact {
                    packs::Overview::list(ui, &packs, &self.map_providers, chosen, default, writable, true, &mut act);
                } else {
                    egui::Panel::left("mm-packs").resizable(true).default_size(286.).show(ui, |ui| {
                        packs::Overview::list(ui, &packs, &self.map_providers, chosen, default, writable, false, &mut act);
                        if let Some((p, _)) = selected {
                            ui.separator();
                            overview.details(ui, project, p, &mut act);
                        }
                    });
                }
                // A notification can arrive while the next click is in flight.
                // Keep it below the controls so it cannot move tabs under the pointer.
                if let Some((text, bad)) = &st.note {
                    egui::Panel::bottom("mm-status").resizable(false).show(ui, |ui| {
                        let colour = if *bad { ui.visuals().error_fg_color } else { ui.visuals().weak_text_color() };
                        ui.add(egui::Label::new(RichText::new(text).color(colour)).truncate()).on_hover_text(text);
                    });
                }
                egui::CentralPanel::default().show(ui, |ui| {
                    let Some((p, enabled)) = selected else {
                        ui.heading(super::DEFAULT_PACK_NAME);
                        ui.label("Your default pack for new maps. Define a map in the hex view to save it here.");
                        ui.weak("Imported and detected maps stay in their own packs.");
                        return;
                    };
                    packs::header(ui, st, p, &self.map_providers, enabled, default == chosen, writable, &mut act);
                    if compact {
                        ui.collapsing("Pack details", |ui| {
                            ui.set_max_height((ui.available_height() * 0.5).max(110.));
                            overview.details(ui, project, p, &mut act);
                        });
                    }
                    use crate::kit::{TabItem, tabs};
                    let symbols = format!("Symbols ({})", p.symbols.len());
                    let faults = format!("Fault tables ({})", p.fault_tables.len());
                    let pages = [
                        TabItem::new(Tab::Maps, "Maps"),
                        TabItem::new(Tab::Translations, "Languages"),
                        TabItem::new(Tab::ValueTables, "Value tables"),
                        TabItem::new(Tab::Symbols, &symbols),
                        TabItem::new(Tab::FaultTables, &faults),
                        TabItem::new(Tab::Definition, "Definition"),
                    ];
                    if let Some(tab) = tabs(ui, st.tab, &pages) {
                        st.tab = tab;
                    }
                    let editable = writable && !p.is_source();
                    match st.tab {
                        Tab::Maps => {
                            maps_tab(ui, st, p, (generation, project.pack_generation()), writable, &self.hidden_cache.flags, &mut act)
                        }
                        Tab::Translations => translations_tab(ui, st, p, choices, online, busy, editable, &mut act),
                        Tab::ValueTables => value_tables_tab(ui, st, p, generation, editable, &mut act),
                        Tab::Symbols => {
                            let mut sym = None;
                            super::symbols_ui::symbols_tab(ui, &mut st.syms, p, &grid.image, project, generation, &mut sym);
                            act = act.take().or(sym.map(Act::Symbols));
                        }
                        Tab::FaultTables => {
                            let mut fault = None;
                            super::symbols_ui::faults_tab(ui, &mut st.faults, p, &grid.image, project, generation, &mut fault);
                            act = act.take().or(fault.map(Act::Faults));
                        }
                        Tab::Definition => definition_tab(ui, st, p, generation, editable, &mut act),
                    }
                });
            });
        st.overview = overview;
        self.manager_open = open;
        if open {
            self.copy_window(ctx, project);
        } else {
            self.manager.copy = None;
        }
        if let Some(act) = act {
            self.manager_act(ctx, act, project, grid);
        }
    }

    fn manager_act(&mut self, ctx: &egui::Context, act: Act, project: &mut Project, grid: &mut HexGrid) {
        let pack_id = self.manager.pack.clone().unwrap_or_default();
        let note = |ok: bool, text: String| Some((text, !ok));
        // Recheck the actual destination. Actions can be queued before a
        // different pack is selected, or before a provider refresh finishes.
        let target = match &act {
            Act::Rename(id, _) | Act::WrittenIn(id, _) | Act::ShowPackIn(id, _) => Some(id),
            Act::SaveDrafts | Act::TranslateOnline => self.manager.drafts_for.as_ref().map(|(id, _)| id),
            Act::Delete(_) | Act::NewTable | Act::SaveTable | Act::RemoveTable(_) | Act::ApplyJson => Some(&pack_id),
            _ => None,
        };
        if target.is_some_and(|id| !project.is_writable() || project.pack(id).is_none_or(Pack::is_source)) {
            return;
        }
        match act {
            Act::Detect => {
                if project.is_writable() && self.detect_name.is_some() {
                    self.requests.request(MapsRequest::Detect);
                } else {
                    self.requests.cancel(&MapsRequest::Detect);
                }
            }
            Act::CopyMaps => {
                let map_id = self.manager.map.clone();
                self.copy_to(project, &pack_id, map_id.as_deref());
            }
            Act::Resync => {
                if project.is_writable()
                    && let Some(p) = project.pack(&pack_id).filter(|p| p.origin == le_core::maps::Origin::Scan)
                {
                    match p.owner.clone() {
                        Some(owner) => self.requests.request(MapsRequest::Resync(owner)),
                        None => self.requests.cancel(&MapsRequest::Resync(String::new())),
                    }
                }
            }
            Act::List(action) => {
                if !project.is_writable() {
                    return;
                }
                let new = matches!(action, ListAction::NewPack);
                let creates = new || matches!(action, ListAction::DuplicatePack(_));
                let count = project.packs().packs.len();
                self.list_action(action, project, grid);
                self.manager.note = self.problem.clone().map(|text| (text, true));
                if creates && let Some((p, _)) = project.pack_list().nth(count) {
                    // A new pack is named in this window instead of in the sidebar.
                    if new {
                        self.renaming = None;
                    }
                    self.manager.pack = Some(p.pack_id.clone());
                    self.manager.map = None;
                    self.manager.json_dirty = false;
                    self.manager.tab = Tab::Maps;
                    self.manager.focus_rename = true;
                }
            }
            Act::PickPack(id) => {
                if self.manager.pack.as_ref() != Some(&id) {
                    self.manager.note = None;
                    self.manager.pack = Some(id);
                    self.manager.map = None;
                    self.manager.json_dirty = false;
                }
            }
            Act::PickMap(id) => {
                if self.manager.map.as_ref() != Some(&id) {
                    self.manager.json_dirty = false;
                }
                self.manager.map = Some(id);
            }
            Act::OpenMap(id) => {
                self.manager.map = Some(id.clone());
                self.open_window(&pack_id, &id);
            }
            Act::Properties(id) => self.properties(project, &pack_id, &id),
            Act::ShowInHex(id) => {
                self.pick(project, &pack_id, &id);
                self.reveal_map(project, &pack_id, &id, grid);
            }
            Act::Delete(id) => self.confirm_delete = Some((pack_id, id)),
            Act::Rename(id, name) => {
                let Some(mut p) = project.pack(&id).cloned() else { return };
                p.name = name.clone();
                let ok = self.change_packs(project, &format!("rename pack {name}"), vec![(id, Some(p))]);
                self.manager.note = note(ok, format!("renamed to {name}"));
            }
            Act::WrittenIn(id, lang) => {
                let Some(p) = project.pack(&id) else { return };
                match p.written_in(lang.as_deref()) {
                    Ok(after) => {
                        let text = format!("{} is written in {}", after.name, lang_text(lang.as_deref()));
                        let ok = self.change_packs(project, &format!("set language of {}", after.name), vec![(id, Some(after))]);
                        self.manager.note = note(ok, text);
                    }
                    Err(e) => self.manager.note = note(false, e),
                }
            }
            Act::ShowPackIn(id, lang) => self.show_in(project, Some(&id), &lang),
            Act::ShowIn(lang) => self.show_in(project, None, &lang),
            Act::SaveDrafts => {
                let Some((pid, lang)) = self.manager.drafts_for.clone() else { return };
                let Some(mut p) = project.pack(&pid).cloned() else { return };
                let own = p.language.clone();
                let mut errors = Vec::new();
                let drafts = std::mem::take(&mut self.manager.drafts);
                let count = drafts.len();
                for (map_id, text) in &drafts {
                    if let Some(m) = p.maps.iter_mut().find(|m| &m.map_id == map_id)
                        && let Err(e) = m.set_text(&lang, own.as_deref(), text.clone())
                    {
                        errors.push(e);
                    }
                }
                if !errors.is_empty() {
                    self.manager.drafts = drafts;
                    self.manager.note = note(false, errors.join("; "));
                    return;
                }
                let label = format!("{} names in {}", p.name, languages::label(&lang));
                let ok = self.change_packs(project, &format!("edit {label}"), vec![(pid, Some(p))]);
                if !ok {
                    self.manager.drafts = drafts;
                }
                self.manager.note = note(ok, format!("saved {count} {label}"));
            }
            Act::TranslateOnline => self.start_translation(ctx, project),
            Act::NewTable => {
                let Some(mut p) = project.pack(&pack_id).cloned() else { return };
                let id = (1..).map(|n| format!("table-{n}")).find(|id| p.table(id).is_none()).unwrap_or_default();
                p.value_tables.push(ValueTable::new(&id, "New table"));
                let ok = self.change_packs(project, "add value table", vec![(pack_id, Some(p))]);
                if ok {
                    self.manager.table = Some(id);
                    self.manager.table_for = None;
                }
                self.manager.note = note(ok, "value table added".into());
            }
            Act::SaveTable => {
                let Some(id) = self.manager.table.clone() else { return };
                let result = (|| -> Result<(Pack, String), String> {
                    let mut p = project.pack(&pack_id).cloned().ok_or("the pack is gone")?;
                    let entries = le_core::valuetable::parse_entries(&self.manager.table_entries)?;
                    let default = Some(self.manager.table_default.trim().to_string()).filter(|d| !d.is_empty());
                    let name = self.manager.table_name.trim().to_string();
                    let slot = p.value_tables.iter_mut().find(|t| t.id == id).ok_or("the table is gone")?;
                    *slot = ValueTable { id: id.clone(), name: name.clone(), entries, default };
                    p.validate()?;
                    Ok((p, if name.is_empty() { id.clone() } else { name }))
                })();
                match result {
                    Ok((p, name)) => {
                        let ok = self.change_packs(project, &format!("edit value table {name}"), vec![(pack_id, Some(p))]);
                        if ok {
                            self.manager.table_dirty = false;
                            self.manager.table_for = None;
                        }
                        self.manager.note = note(ok, format!("value table {name} saved"));
                    }
                    Err(e) => self.manager.note = note(false, e),
                }
            }
            Act::RemoveTable(id) => {
                let Some(mut p) = project.pack(&pack_id).cloned() else { return };
                let users = p.maps.iter().filter(|m| m.value_table.as_deref() == Some(id.as_str())).count();
                if users > 0 {
                    self.manager.note = note(false, format!("{users} map(s) use this table; choose another table or none for them first"));
                    return;
                }
                p.value_tables.retain(|t| t.id != id);
                let ok = self.change_packs(project, "remove value table", vec![(pack_id, Some(p))]);
                if ok {
                    self.manager.table = None;
                    self.manager.table_for = None;
                }
                self.manager.note = note(ok, "value table removed".into());
            }
            Act::ApplyJson => {
                let Some(map_id) = self.manager.map.clone() else { return };
                let result = (|| -> Result<(Pack, String), String> {
                    let mut p = project.pack(&pack_id).cloned().ok_or("the pack is gone")?;
                    let m: MapDef = serde_json::from_str(&self.manager.json).map_err(|e| format!("not a map definition: {e}"))?;
                    if m.map_id != map_id {
                        return Err("the mapId cannot be changed here".into());
                    }
                    let len = project
                        .manifest()
                        .elements
                        .iter()
                        .find(|e| e.element_id == m.element_id)
                        .map(|e| e.length)
                        .ok_or_else(|| format!("the project has no element \"{}\"", m.element_id))?;
                    m.validate(usize::try_from(len).unwrap_or(usize::MAX))?;
                    let name = m.name.clone();
                    if let Some(slot) = p.maps.iter_mut().find(|x| x.map_id == map_id) {
                        *slot = m;
                    }
                    p.validate()?;
                    Ok((p, name))
                })();
                match result {
                    Ok((p, name)) => {
                        let ok = self.change_packs(project, &format!("edit definition of {name}"), vec![(pack_id, Some(p))]);
                        if ok {
                            self.manager.json_dirty = false;
                            self.manager.json_for = None;
                        }
                        self.manager.note = note(ok, format!("{name}: definition saved"));
                    }
                    Err(e) => self.manager.note = note(false, e),
                }
            }
            Act::Symbols(a) => self.symbols_act(a, project, grid),
            Act::Faults(a) => self.faults_act(a, project, grid),
            Act::Export(id, csv) => {
                let Some(p) = project.pack(&id) else { return };
                if let Err(e) = super::export_pack(p, project, &grid.image, csv) {
                    self.manager.note = note(false, e);
                }
            }
        }
    }

    /// Switch one pack, or every pack whose language is set, to `lang`.
    pub(super) fn show_in(&mut self, project: &mut Project, only: Option<&str>, lang: &str) {
        let mut changes = Vec::new();
        let (mut missing, mut unset, mut same) = (0, 0, 0);
        if !project.is_writable() {
            return;
        }
        for (p, _) in project.pack_list().filter(|(p, _)| !p.is_source() && only.is_none_or(|id| id == p.pack_id)) {
            if p.language.is_none() {
                unset += 1;
                continue;
            }
            if p.language.as_deref() == Some(lang) {
                same += 1;
                continue;
            }
            match p.with_language(lang) {
                Ok((after, m)) => {
                    missing += m;
                    changes.push((p.pack_id.clone(), Some(after)));
                }
                Err(e) => {
                    self.manager.note = Some((e, true));
                    return;
                }
            }
        }
        let name = languages::label(lang);
        if changes.is_empty() {
            self.manager.note = Some((
                if unset > 0 && same == 0 { "set each pack's \"Written in\" language first".into() } else { format!("already in {name}") },
                unset > 0 && same == 0,
            ));
            return;
        }
        let n = changes.len();
        let ok = self.change_packs(project, &format!("show maps in {name}"), changes);
        let mut text = format!("{n} pack{} now in {name}", if n == 1 { "" } else { "s" });
        if missing > 0 {
            text.push_str(&format!(
                "; {missing} map{} with no {name} name keep{} theirs",
                if missing == 1 { "" } else { "s" },
                if missing == 1 { "s" } else { "" }
            ));
        }
        if unset > 0 {
            text.push_str(&format!("; {unset} pack{} with no language left as they are", if unset == 1 { "" } else { "s" }));
        }
        self.manager.note = Some((text, !ok));
    }

    /// Send the chosen pack's maps that have no name (or description) in the
    /// target language to the translator, grouped by the language they are in.
    fn start_translation(&mut self, ctx: &egui::Context, project: &Project) {
        let st = &mut self.manager;
        let (Some(hosted), Some((pid, to))) = (self.hosted.clone(), st.drafts_for.clone()) else {
            st.note = Some(("sign in to translate online".into(), true));
            return;
        };
        let Some(p) = project.pack(&pid) else { return };
        let mut groups: HashMap<String, Vec<(String, bool, String)>> = HashMap::new();
        for m in &p.maps {
            let Some(from) = m.language_in(p.language.as_deref()).filter(|f| *f != to) else { continue };
            let have = st.drafts.get(&m.map_id).cloned().or_else(|| m.text_in(&to, p.language.as_deref())).unwrap_or_default();
            let g = groups.entry(from.to_string()).or_default();
            if have.name.trim().is_empty() && !m.name.trim().is_empty() {
                g.push((m.map_id.clone(), true, m.name.clone()));
            }
            if have.description.trim().is_empty() && !m.description.trim().is_empty() {
                g.push((m.map_id.clone(), false, m.description.clone()));
            }
        }
        groups.retain(|_, g| !g.is_empty());
        if groups.is_empty() {
            st.note = Some((format!("every map already has text in {}", languages::label(&to)), false));
            return;
        }
        let total: usize = groups.values().map(Vec::len).sum();
        let mut slots = Vec::new();
        let mut jobs = Vec::new();
        for (from, g) in groups {
            slots.extend(g.iter().map(|(id, name, _)| (id.clone(), *name)));
            jobs.push((from, g.into_iter().map(|(.., t)| t).collect::<Vec<_>>()));
        }
        let target = to.clone();
        let result = Background::spawn(ctx, "lt-translation", move || -> Result<Vec<String>, String> {
            let mut out = Vec::new();
            for (from, texts) in jobs {
                out.extend(hosted.translate(&from, &target, &texts)?);
            }
            Ok(out)
        });
        st.translating = Some(Translating { pack: pid, to, slots, result });
        st.note = Some((format!("translating {total} text{} online…", if total == 1 { "" } else { "s" }), false));
    }

    /// Take a finished translation into the drafts, for the user to check and save.
    fn poll_translation(&mut self, project: &Project) {
        let st = &mut self.manager;
        let Some(t) = &st.translating else { return };
        let Some(got) = t.result.answer("The translation stopped without an answer.") else { return };
        let t = st.translating.take().unwrap();
        match got {
            Err(e) => st.note = Some((e, true)),
            Ok(texts) => {
                if st.drafts_for.as_ref() != Some(&(t.pack.clone(), t.to.clone())) {
                    st.drafts.clear();
                    st.drafts_for = Some((t.pack.clone(), t.to.clone()));
                }
                let Some(p) = project.pack(&t.pack) else { return };
                let mut filled = 0;
                for ((map_id, is_name), text) in t.slots.into_iter().zip(texts) {
                    if text.is_empty() {
                        continue;
                    }
                    let Some(m) = p.map(&map_id) else { continue };
                    let entry = st.drafts.entry(map_id).or_insert_with(|| m.text_in(&t.to, p.language.as_deref()).unwrap_or_default());
                    if is_name {
                        entry.name = text
                    } else {
                        entry.description = text
                    }
                    filled += 1;
                }
                st.note =
                    Some((format!("{filled} translation{} filled in: check them, then Save", if filled == 1 { "" } else { "s" }), false));
            }
        }
    }
}

fn maps_tab(
    ui: &mut egui::Ui,
    st: &mut ManagerState,
    p: &Pack,
    state: (u64, u64),
    writable: bool,
    flags: &super::flags::Flags,
    act: &mut Option<Act>,
) {
    ui.horizontal_wrapped(|ui| {
        ui.add(egui::TextEdit::singleline(&mut st.filter).hint_text("Filter by name, ID, folder or address").desired_width(260.0));
        let selected = st.map.is_some();
        if ui.add_enabled(selected, egui::Button::new("Open")).on_hover_text("Open the map window").clicked() {
            *act = st.map.clone().map(Act::OpenMap);
        }
        if ui.add_enabled(selected, egui::Button::new("Properties…")).clicked() {
            *act = st.map.clone().map(Act::Properties);
        }
        if ui.add_enabled(selected, egui::Button::new("Show in hex")).clicked() {
            *act = st.map.clone().map(Act::ShowInHex);
        }
        if ui.add_enabled(selected, egui::Button::new("Definition")).on_hover_text("View the map definition").clicked() {
            st.tab = Tab::Definition;
        }
        if writable && p.is_source() {
            if ui.add_enabled(selected, egui::Button::new("Hide map")).on_hover_text(super::HIDE_MAP_TIP).clicked() {
                *act = st.map.clone().map(|id| Act::List(ListAction::Dismiss(p.pack_id.clone(), vec![id])));
            }
            let mut actions = Vec::new();
            super::list_panel::hidden_maps_menu(ui, p, &mut actions);
            if let Some(action) = actions.pop() {
                *act = Some(Act::List(action));
            }
        } else if writable && ui.add_enabled(selected, egui::Button::new("Delete…")).clicked() {
            *act = st.map.clone().map(Act::Delete);
        }
    });
    // Filtering and sorting thousands of maps is done when something changes, not every frame.
    let sort = super::sorting::current(ui.ctx(), super::sorting::MANAGER);
    let key = (p.pack_id.clone(), state, st.filter.clone(), sort);
    let rows = st.order.rows(key, || super::sorting::manager_rows(p, |m| matches(m, &st.filter), sort));
    let flagged = flags.pack_counts(p);
    ui.label(RichText::new(format!("{} of {}{flagged}", rows.len(), packs::map_count(p.maps.len()))).weak().small());
    let widths = if ui.available_width() < 880.0 {
        [182.0, 74.0, 90.0, 76.0, 58.0, 72.0, 96.0, 60.0]
    } else {
        [220.0, 90.0, 120.0, 80.0, 60.0, 90.0, 110.0, 60.0]
    };
    let header = ["Name", "ID", "Folder", "Address", "Size", "Storage", "Scaling", "Unit"];
    egui::ScrollArea::horizontal().id_salt("mm-map-columns").auto_shrink([false, false]).show(ui, |ui| {
        ui.horizontal(|ui| {
            for (column, (w, h)) in widths.iter().zip(header).enumerate() {
                super::sorting::heading(ui, super::sorting::MANAGER, h, column, |ui, button| cell(ui, *w, button));
            }
        });
        egui::ScrollArea::vertical().id_salt("mm-maps").auto_shrink([false, false]).show_rows(ui, ROW, rows.len(), |ui, range| {
            for m in rows[range].iter().filter_map(|&i| p.maps.get(i)) {
                ui.horizontal(|ui| {
                    let chosen = st.map.as_deref() == Some(&m.map_id);
                    let mut name = m.name.clone();
                    if let Some(l) = &m.text_language {
                        name.push_str(&format!("  ({l})"));
                    }
                    let r = cell(ui, widths[0], |ui: &mut egui::Ui| {
                        flags.mark_before(ui, !flagged.is_empty(), &p.pack_id, &m.map_id);
                        ui.add(egui::Button::selectable(chosen, name).truncate())
                    });
                    let mut tip = m.description.clone();
                    if m.text_language.is_some() {
                        tip.push_str(&format!(
                            "\n\nNo {} name yet: shown in {}.",
                            lang_text(p.language.as_deref()),
                            lang_text(m.text_language.as_deref())
                        ));
                    }
                    let r = if tip.trim().is_empty() { r } else { r.on_hover_text(tip.trim()) };
                    if r.clicked() {
                        *act = Some(Act::PickMap(m.map_id.clone()));
                    }
                    if r.double_clicked() {
                        *act = Some(Act::OpenMap(m.map_id.clone()));
                    }
                    let cells = [
                        m.symbol.clone(),
                        m.folder.clone(),
                        format!("{:08X}", m.address),
                        m.size_text(),
                        m.storage.label().to_string(),
                        scaling(m),
                        m.unit.clone(),
                    ];
                    for (i, (w, text)) in widths[1..].iter().zip(cells).enumerate() {
                        let label = RichText::new(&text);
                        let label = if i == 2 { label.monospace() } else { label };
                        cell(ui, *w, egui::Label::new(label).truncate()).on_hover_text(text);
                    }
                });
            }
        });
    });
}

fn translations_tab(
    ui: &mut egui::Ui,
    st: &mut ManagerState,
    p: &Pack,
    choices: &[String],
    online: bool,
    busy: bool,
    editable: bool,
    act: &mut Option<Act>,
) {
    let Some(from) = p.language.clone() else {
        if !editable {
            ui.weak("This pack has no language set.");
            return;
        }
        ui.label(
            "Say which language this pack is written in (\"Written in\" under Pack details) to give its maps names in other languages.",
        );
        return;
    };
    if st.target.as_ref().is_none_or(|t| *t == from) {
        st.target =
            choices.iter().find(|c| **c != from && p.languages().contains(c)).or_else(|| choices.iter().find(|c| **c != from)).cloned();
    }
    let Some(to) = st.target.clone() else { return };
    let key = (p.pack_id.clone(), to.clone());
    if st.drafts_for.as_ref() != Some(&key) {
        st.drafts.clear();
        st.drafts_for = Some(key);
    }
    ui.horizontal_wrapped(|ui| {
        ui.label(format!("{} into", languages::label(&from)));
        let others: Vec<String> = choices.iter().filter(|c| **c != from).cloned().collect();
        language_combo(ui, "mm-target", "Language to translate into", &mut st.target, &others, None);
        ui.label(RichText::new(format!("{} of {} named", p.coverage(&to), p.maps.len())).weak());
        if !editable {
            return;
        }
        ui.separator();
        let tip = if online {
            "Fill in the missing names and descriptions with the online translator. Nothing is saved until you press Save."
        } else {
            "Sign in to translate online"
        };
        if ui
            .add_enabled(online && !busy, egui::Button::new(if busy { "Translating…" } else { "Translate missing online" }))
            .on_hover_text(tip)
            .on_disabled_hover_text(tip)
            .clicked()
        {
            *act = Some(Act::TranslateOnline);
        }
        let dirty = !st.drafts.is_empty();
        if dialog::primary(ui, &format!("Save {}", st.drafts.len()), dirty)
            .on_hover_text("Write these names into the pack (one undo step)")
            .clicked()
        {
            *act = Some(Act::SaveDrafts);
        }
        if ui.add_enabled(dirty, egui::Button::new("Discard")).clicked() {
            st.drafts.clear();
        }
        if ui.button("Show in this language").on_hover_text("Show this pack's maps in this language everywhere").clicked() {
            *act = Some(Act::ShowPackIn(p.pack_id.clone(), to.clone()));
        }
    });
    let rows: Vec<&MapDef> = p.maps.iter().filter(|m| matches(m, &st.filter)).collect();
    let w = ((ui.available_width() - 24.0) / 4.0).max(120.0);
    ui.horizontal(|ui| {
        cell(ui, w, egui::Label::new(RichText::new(format!("Name ({from})")).strong()));
        cell(ui, w, egui::Label::new(RichText::new(format!("Name ({to})")).strong()));
        cell(ui, w * 2.0, egui::Label::new(RichText::new(format!("Description ({to})")).strong()));
    });
    egui::ScrollArea::vertical().id_salt("mm-translations").auto_shrink([false, false]).show_rows(
        ui,
        ROW + 4.0,
        rows.len(),
        |ui, range| {
            for m in &rows[range] {
                ui.horizontal(|ui| {
                    let source = m
                        .text_in(&from, Some(&from))
                        .map_or_else(|| format!("{}  ({})", m.name, lang_text(m.text_language.as_deref())), |t| t.name);
                    cell(ui, w, egui::Label::new(RichText::new(source).weak()).truncate()).on_hover_text(&m.description);
                    let saved = m.text_in(&to, Some(&from)).unwrap_or_default();
                    let mut text = st.drafts.get(&m.map_id).cloned().unwrap_or_else(|| saved.clone());
                    let a = ui.add_sized([w, ROW], egui::TextEdit::singleline(&mut text.name).interactive(editable).hint_text("no name"));
                    let b = ui.add_sized(
                        [w * 2.0, ROW],
                        egui::TextEdit::singleline(&mut text.description).interactive(editable).hint_text("no description"),
                    );
                    if a.changed() || b.changed() {
                        if text == saved {
                            st.drafts.remove(&m.map_id);
                        } else {
                            st.drafts.insert(m.map_id.clone(), text);
                        }
                    }
                });
            }
        },
    );
}

/// The pack's value tables: the list, and the chosen one's name, default text
/// and entries (`0 = Neutral`, `1..6 = Gear {value}`; the first line that
/// matches wins).
fn value_tables_tab(ui: &mut egui::Ui, st: &mut ManagerState, p: &Pack, generation: u64, editable: bool, act: &mut Option<Act>) {
    ui.horizontal_wrapped(|ui| {
        ui.label(RichText::new("Numbers named by text, shared by the maps that choose a table in their Properties.").weak());
        if editable && ui.button("New table").clicked() {
            *act = Some(Act::NewTable);
        }
    });
    if p.value_tables.is_empty() {
        ui.label(RichText::new("This pack has no value tables.").weak());
        return;
    }
    ui.horizontal_wrapped(|ui| {
        for t in &p.value_tables {
            let uses = p.maps.iter().filter(|m| m.value_table.as_deref() == Some(t.id.as_str())).count();
            let name = if t.name.trim().is_empty() { t.id.clone() } else { t.name.trim().to_string() };
            if ui
                .selectable_label(st.table.as_deref() == Some(t.id.as_str()), format!("{name} ({uses})"))
                .on_hover_text(format!("{} maps use it", uses))
                .clicked()
            {
                st.table = Some(t.id.clone());
            }
        }
    });
    ui.separator();
    let Some(table) = st.table.as_ref().and_then(|id| p.table(id)) else {
        ui.label(RichText::new("Choose a table.").weak());
        return;
    };
    if !editable {
        ui.strong(&table.name);
        if let Some(other) = &table.default {
            ui.label(format!("Other numbers · {other}"));
        }
        egui::ScrollArea::both().id_salt("mm-table-read-only").show(ui, |ui| {
            ui.monospace(le_core::valuetable::entries_text(&table.entries));
        });
        return;
    }
    let key = (p.pack_id.clone(), table.id.clone(), generation);
    if st.table_for.as_ref() != Some(&key) {
        let same = st.table_for.as_ref().is_some_and(|(a, b, _)| *a == key.0 && *b == key.1);
        if !(st.table_dirty && same) {
            st.table_name = table.name.clone();
            st.table_default = table.default.clone().unwrap_or_default();
            st.table_entries = le_core::valuetable::entries_text(&table.entries);
            st.table_dirty = false;
        }
        st.table_for = Some(key);
    }
    let uses = p.maps.iter().filter(|m| m.value_table.as_deref() == Some(table.id.as_str())).count();
    let mut changed = false;
    egui::Grid::new("mm-table-fields").num_columns(2).spacing([8.0, 4.0]).show(ui, |ui| {
        let l = ui.label("Name");
        changed |= ui.add(egui::TextEdit::singleline(&mut st.table_name).desired_width(260.0)).labelled_by(l.id).changed();
        ui.end_row();
        let l = ui.label("Other numbers");
        changed |= ui
            .add(
                egui::TextEdit::singleline(&mut st.table_default)
                    .hint_text("shown for a number no line names (empty: the number)")
                    .desired_width(260.0),
            )
            .labelled_by(l.id)
            .on_hover_text("{value} stands for the stored number")
            .changed();
        ui.end_row();
    });
    ui.label(
        RichText::new("One a line: number = text, or from..to = text for a range (ends included). {value} stands for the stored number.")
            .weak(),
    );
    ui.label(RichText::new("Before the = you can add a colour and a tooltip: 7 #FF8800 \"Stays in third\" = Limp home").weak());
    egui::ScrollArea::vertical().id_salt("mm-table-entries").max_height(ui.available_height() - 40.0).show(ui, |ui| {
        let r = ui.add(
            egui::TextEdit::multiline(&mut st.table_entries)
                .hint_text("0 = Neutral\n1..6 = Gear {value}")
                .code_editor()
                .desired_width(f32::INFINITY)
                .desired_rows(12),
        );
        changed |= r.changed();
    });
    if changed {
        st.table_dirty = true;
    }
    let problem = le_core::valuetable::parse_entries(&st.table_entries).err();
    if let Some(e) = &problem {
        ui.colored_label(crate::theme::pal().warning(), e);
    }
    ui.horizontal_wrapped(|ui| {
        if dialog::primary(ui, "Apply", st.table_dirty && problem.is_none())
            .on_hover_text("Check and save the table (one undo step)")
            .clicked()
        {
            *act = Some(Act::SaveTable);
        }
        if dialog::secondary(ui, "Revert", st.table_dirty).clicked() {
            st.table_for = None;
            st.table_dirty = false;
        }
        let remove = dialog::danger(ui, "Remove table", uses == 0);
        if uses > 0 {
            remove.on_disabled_hover_text(format!("{uses} map(s) use it"));
        } else if remove.clicked() {
            *act = Some(Act::RemoveTable(table.id.clone()));
        }
    });
}

fn definition_tab(ui: &mut egui::Ui, st: &mut ManagerState, p: &Pack, generation: u64, editable: bool, act: &mut Option<Act>) {
    ui.horizontal_wrapped(|ui| {
        ui.selectable_value(&mut st.whole_pack, false, "Chosen map");
        ui.selectable_value(&mut st.whole_pack, true, "Whole pack file (read only)");
    });
    if st.whole_pack {
        let mut text = serde_json::to_string_pretty(p).unwrap_or_default();
        ui.horizontal(|ui| {
            ui.label(RichText::new(format!("{}  ·  {} lines", le_core::project::pack_file(&p.pack_id), text.lines().count())).weak());
            if ui.button("Copy").clicked() {
                ui.ctx().copy_text(text.clone());
            }
        });
        egui::ScrollArea::both().id_salt("mm-pack-json").auto_shrink([false, false]).show(ui, |ui| {
            ui.add(
                egui::TextEdit::multiline(&mut text).hint_text("pack file").code_editor().interactive(false).desired_width(f32::INFINITY),
            );
        });
        return;
    }
    let Some(map) = st.map.as_ref().and_then(|id| p.map(id)) else {
        ui.label(RichText::new("Choose a map on the Maps tab.").weak());
        return;
    };
    let key = (p.pack_id.clone(), map.map_id.clone(), generation);
    if st.json_for.as_ref() != Some(&key) {
        let same_map = st.json_for.as_ref().is_some_and(|(a, b, _)| *a == key.0 && *b == key.1);
        if !(st.json_dirty && same_map) {
            st.json = serde_json::to_string_pretty(map).unwrap_or_default();
            st.json_dirty = false;
        }
        st.json_for = Some(key);
    }
    ui.horizontal_wrapped(|ui| {
        ui.label(RichText::new(&map.name).strong());
        if editable {
            ui.label(RichText::new("Changes are checked against the file before saving.").weak());
        }
    });
    ui.horizontal_wrapped(|ui| {
        if editable && dialog::primary(ui, "Apply", st.json_dirty).on_hover_text("Check and save the definition (one undo step)").clicked()
        {
            *act = Some(Act::ApplyJson);
        }
        if editable && dialog::secondary(ui, "Revert", st.json_dirty).clicked() {
            st.json = serde_json::to_string_pretty(map).unwrap_or_default();
            st.json_dirty = false;
        }
        if ui.button("Copy").clicked() {
            ui.ctx().copy_text(st.json.clone());
        }
    });
    egui::ScrollArea::both().id_salt("mm-map-json").auto_shrink([false, false]).show(ui, |ui| {
        if ui
            .add(
                egui::TextEdit::multiline(&mut st.json)
                    .hint_text("map definition")
                    .interactive(editable)
                    .code_editor()
                    .desired_width(f32::INFINITY)
                    .desired_rows(24),
            )
            .changed()
        {
            st.json_dirty = true;
        }
    });
}
