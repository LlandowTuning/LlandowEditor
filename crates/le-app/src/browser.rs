//! The Open-project browser (SPEC3 UX-10…12): a
//! sortable list of every project under the projects folder, filter tabs, an
//! instant search box, and a details pane with the version tree.
//!
//! The cached list is usable while the index refreshes. The selected row's
//! additional metadata loads independently so opening a version never has
//! to wait for its preview.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use eframe::egui;
use egui_extras::{Column as Width, TableBuilder};
use le_core::index::own::{OwnFields, OwnKey};
use le_core::index::{self, COLUMN_GROUPS, Column, ColumnFilter, Entry, Index, OWN_GROUP, Tab};
use le_ui::dialog;

use serde::{Deserialize, Serialize};

use crate::chrome::{icon, semibold};
use crate::kit::{command, glyph};
use crate::selection_look::{ink_on, mark_on};
use crate::theme::pal;

mod deleted;
mod details;
mod fingerprints;
mod library;
pub use library::SavedMatches;
pub(crate) use library::show_job;
#[cfg(test)]
pub(crate) use library::two_memories_for_test;
mod listing;
mod preview;
use preview::Location;
mod toolbar;

pub(crate) use listing::{IndexUpdate, Refresh};

/// Workspace actions are independent of the projects folder and its index.
pub(crate) struct WorkspaceActions<'a> {
    pub recent: &'a [PathBuf],
    pub online_services: Option<&'a str>,
}

pub enum Action {
    Nothing,
    ManageWindows,
    CloseProject(PathBuf),
    Open(PathBuf),
    OpenRecent(PathBuf),
    OpenContainer,
    /// Open the project in an editor window of its own, beside this one.
    OpenNewWindow(PathBuf),
    /// Bring the window that has this project open to the front.
    ShowWindow(PathBuf),
    /// Open the project with its working copy on this version.
    OpenAt(PathBuf, String),
    /// Open a version beside the current editor, or focus its existing window.
    OpenVersionWindow(PathBuf, String),
    OpenVersionElement(PathBuf, String, String, Option<Box<SavedMatches>>),
    /// Compare a version found in the library, or import changes from it.
    PairVersions(Box<crate::windows::pairing::Request>),
    ChooseRoot,
    /// Show the Backup page of the settings.
    Backup,
    NewProject,
    NewChips,
    ImportOls,
    ImportOlsFolder,
    /// Copy a project from elsewhere into the projects folder.
    Import,
    /// Choose a project saved as one file (`.ltpack`) and import it.
    ImportPack,
    /// Save this project as one file (`.ltpack`).
    SaveAsOneFile(PathBuf),
    /// Go back to the editor (only offered when a project is open).
    Close,
    /// Move the project to `Deleted projects` (confirmed already).
    Delete(PathBuf),
    ProjectLog(Box<crate::project::logs::Request>),
    /// Save these properties to the project without opening it in the editor.
    SaveProperties(PathBuf, std::collections::BTreeMap<String, String>),
}

/// The Properties window: the same tabs as New project, one size.
struct Editing {
    rel: String,
    initial: std::collections::BTreeMap<&'static str, String>,
    details: crate::project::details::Details,
}

/// How the project list shows its cells, set in the Columns window.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, Default, PartialEq, Eq)]
#[serde(rename_all = "camelCase", default)]
pub struct ListOptions {
    /// Sizes in decimal; otherwise in hex.
    pub decimal_sizes: bool,
    /// Tint each column header by its group (Vehicle, Engine, ECU…).
    pub coloured_headers: bool,
    /// Show a dash in empty cells rather than leaving them blank.
    pub empty_dash: bool,
}

/// The filter window opened from a column header.
struct FilterEditor {
    column: Column,
    /// Where it opens: under the header's filter button.
    pos: egui::Pos2,
    /// The column's values with their counts, among the rows the other
    /// filters, the tab and the search leave. `None` until worked out.
    values: Option<Vec<(String, usize)>>,
    /// Narrows the list of values (not the projects).
    find: String,
}

/// The Columns window: a copy of the layout, applied on OK.
struct ColumnsDialog {
    columns: Vec<(Column, bool)>,
    options: ListOptions,
    /// The column chosen in the order list, for Move up / Move down.
    selected: Option<Column>,
    /// The own fields offered: the user's, and those the listed projects hold.
    own: Vec<OwnKey>,
}

/// What a click on a column header asked for.
enum HeaderAction {
    Sort(Column),
    SortWay(Column, bool),
    Filter(Column, egui::Pos2),
    ClearFilter(Column),
    Hide(Column),
    Columns,
}

struct ImportResult {
    summary: String,
    problem: Option<String>,
    reveal: bool,
    previous_filters: Option<(Tab, String, Vec<ColumnFilter>)>,
}

pub struct Browser {
    /// Live rows are paired with the actual project paths in open_elsewhere.
    /// Their display labels never become paths or enter a folder's disk cache.
    live: bool,
    library: Option<library::Library>,
    /// The Deleted projects window.
    deleted: Option<deleted::Deleted>,
    /// Import a folder of binaries: its window, and its run.
    binaries: library::Binaries,
    root: Option<PathBuf>,
    /// Where the index is cached; `None` keeps it in memory only.
    index_file: Option<PathBuf>,
    index: Arc<Index>,
    refreshing: Option<Refresh>,
    /// The pass that fingerprints the saved images of the projects in the index.
    fingerprints: Option<fingerprints::Handle>,
    status: String,
    scan_problem: Option<String>,
    /// Each project opens once, but several windows can edit different versions.
    pub open_here: Option<PathBuf>,
    pub open_elsewhere: Vec<PathBuf>,
    pub(crate) open_editors: Vec<crate::workspace::OpenEditor>,
    /// Of those, the editor a search result is put beside when no reference is chosen.
    pub(crate) pair_target: Option<u64>,
    /// The workspace always opens a version in its own editor.
    pub(crate) workspace: bool,
    pub tab: Tab,
    pub query: String,
    pub sort: Column,
    pub descending: bool,
    /// Display order and visibility.
    pub columns: Vec<(Column, bool)>,
    /// Column filters, each on a different column; all must pass.
    pub filters: Vec<ColumnFilter>,
    pub options: ListOptions,
    /// The fields the user defined, as of the last frame drawn.
    own: Arc<OwnFields>,
    filter_editor: Option<FilterEditor>,
    columns_dialog: Option<ColumnsDialog>,
    rows: Vec<usize>,
    rows_stale: bool,
    /// How many projects each tab holds under the search and the filters.
    tab_counts: [usize; 5],
    selected: Option<String>,
    /// The version chosen in the selected project's Versions preview.
    at_version: Option<String>,
    /// The selected project's linked files, checksums and identification,
    /// read when it is selected.
    preview: preview::Preview,
    /// Asking before a project is moved to Deleted projects.
    confirm_delete: Option<String>,
    /// The actual renamed folder and the original path, kept across rescans.
    restore_hint: Option<String>,
    editing: Option<Editing>,
    focus_search: bool,
    /// Set when columns, sorting, filters or options changed, so the owner
    /// can save settings.
    pub layout_changed: bool,
    /// Shown in red under the search box, e.g. why a project did not open.
    pub problem: Option<String>,
    /// Independent of project opening errors and asynchronous index updates.
    import_result: Option<ImportResult>,
}

/// The columns shown at first, in order; every other column follows, hidden.
const DEFAULT_SHOWN: [Column; 11] = [
    Column::Name,
    Column::LicencePlate,
    Column::Make,
    Column::Model,
    Column::BuildYear,
    Column::EngineCode,
    Column::Output,
    Column::Torque,
    Column::Ecu,
    Column::Software,
    Column::Modified,
];

pub fn default_columns() -> Vec<(Column, bool)> {
    let mut out: Vec<(Column, bool)> = DEFAULT_SHOWN.iter().map(|&c| (c, true)).collect();
    out.extend(Column::ALL.iter().filter(|c| !DEFAULT_SHOWN.contains(c)).map(|&c| (c, false)));
    out
}

/// Saved columns made whole: each column once, in the saved order, any
/// column a newer build introduced added hidden, and the name always shown.
pub fn tidy_columns(saved: Vec<(Column, bool)>) -> Vec<(Column, bool)> {
    let mut columns: Vec<(Column, bool)> = Vec::new();
    for (c, shown) in saved {
        // A hidden own field is not kept: the Columns window offers it again while it is in use.
        if !columns.iter().any(|(k, _)| *k == c) && (shown || !matches!(c, Column::Own(_))) {
            columns.push((c, shown || c == Column::Name));
        }
    }
    // A column new in this build starts hidden unless nothing was saved.
    let fresh = columns.is_empty();
    for (c, shown) in default_columns() {
        if !columns.iter().any(|(k, _)| *k == c) {
            columns.push((c, shown && fresh));
        }
    }
    if !columns.iter().any(|(c, s)| *c == Column::Name && *s) {
        return default_columns();
    }
    columns
}

/// Show `column`, after the columns already shown so it appears at the right.
fn show_column(columns: &mut Vec<(Column, bool)>, column: Column) {
    let mut item = match columns.iter().position(|(c, _)| *c == column) {
        Some(at) => columns.remove(at),
        // An own field is not among the columns until it is first shown.
        None if matches!(column, Column::Own(_)) => (column, true),
        None => return,
    };
    item.1 = true;
    let end = columns.iter().rposition(|(_, s)| *s).map_or(0, |i| i + 1);
    columns.insert(end, item);
}

/// Swap a shown column with the shown column before (`up`) or after it.
fn move_column(columns: &mut [(Column, bool)], column: Column, up: bool) -> bool {
    let shown: Vec<usize> = columns.iter().enumerate().filter(|(_, (_, s))| *s).map(|(i, _)| i).collect();
    let Some(k) = shown.iter().position(|&i| columns[i].0 == column) else { return false };
    let other = if up { k.checked_sub(1) } else { (k + 1 < shown.len()).then_some(k + 1) };
    match other {
        Some(o) => {
            columns.swap(shown[k], shown[o]);
            true
        }
        None => false,
    }
}

/// A light tint per column group, for coloured headers.
fn group_tint(group: &str) -> egui::Color32 {
    let (r, g, b) = match group {
        "Vehicle" => (70, 130, 220),
        "Engine" => (230, 140, 40),
        "ECU" => (60, 170, 90),
        "Client" => (160, 90, 200),
        _ => (128, 128, 128),
    };
    egui::Color32::from_rgba_unmultiplied(r, g, b, 48)
}

fn now_secs() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64)
}

/// A value from a filter as the user reads it.
fn value_label(column: Column, value: &str, options: ListOptions) -> String {
    if value.is_empty() { "(empty)".to_string() } else { column.display_value(value, options.decimal_sizes) }
}

/// One group of the Columns window's tick boxes.
fn column_group(ui: &mut egui::Ui, group: &str, d: &mut ColumnsDialog) {
    ui.add_space(4.0);
    let heading = egui::RichText::new(group).strong();
    if d.options.coloured_headers {
        let (rect, _) = ui.allocate_exact_size(
            egui::vec2(ui.available_width(), ui.text_style_height(&egui::TextStyle::Body) + 2.0),
            egui::Sense::hover(),
        );
        ui.painter().rect_filled(rect, 2.0, group_tint(group));
        ui.put(rect.shrink2(egui::vec2(4.0, 0.0)), egui::Label::new(heading));
    } else {
        ui.label(heading);
    }
    let listed: Vec<Column> = if group == OWN_GROUP {
        d.own.iter().map(|k| Column::Own(*k)).collect()
    } else {
        Column::ALL.iter().copied().filter(|c| c.group() == group).collect()
    };
    if listed.is_empty() {
        ui.weak("Fields of your own are added in Preferences, on the Project fields page.");
    }
    for c in listed {
        let mut shown = d.columns.iter().any(|(k, s)| *k == c && *s);
        let r = ui.add_enabled(c != Column::Name, egui::Checkbox::new(&mut shown, c.label()));
        let r = if c.hint().is_empty() { r } else { r.on_hover_text(c.hint()) };
        if r.changed() {
            if shown {
                show_column(&mut d.columns, c);
                d.selected = Some(c);
            } else if let Some(col) = d.columns.iter_mut().find(|(k, _)| *k == c) {
                col.1 = false;
            }
        }
    }
}

/// The small funnel button in a column header.
fn funnel(ui: &mut egui::Ui, active: bool, name: &str) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(12.0, 12.0), egui::Sense::click());
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, name));
    let colour = if active {
        pal().accent
    } else if resp.hovered() {
        ui.visuals().strong_text_color()
    } else {
        ui.visuals().weak_text_color()
    };
    let r = rect.shrink(1.5);
    let mid = r.center().x;
    let neck = r.top() + r.height() * 0.5;
    let top = vec![egui::pos2(r.left(), r.top()), egui::pos2(r.right(), r.top()), egui::pos2(mid + 1.5, neck), egui::pos2(mid - 1.5, neck)];
    if active {
        ui.painter().add(egui::Shape::convex_polygon(top, colour, egui::Stroke::NONE));
        ui.painter().rect_filled(egui::Rect::from_min_max(egui::pos2(mid - 1.5, neck), egui::pos2(mid + 1.5, r.bottom())), 0.0, colour);
    } else {
        ui.painter().add(egui::Shape::closed_line(top, egui::Stroke::new(1.0, colour)));
        ui.painter().line_segment([egui::pos2(mid, neck), egui::pos2(mid, r.bottom())], egui::Stroke::new(1.5, colour));
    }
    resp
}

/// What to say where the list or the details have nothing to show.
fn empty_state(ui: &mut egui::Ui, icon: char, title: &str, text: &str) {
    let p = pal();
    ui.vertical_centered(|ui| {
        let (r, _) = ui.allocate_exact_size(egui::vec2(56.0, 56.0), egui::Sense::hover());
        ui.painter().circle_filled(r.center(), 28.0, p.line.gamma_multiply(0.6));
        glyph(ui, r.center(), icon, 24.0, p.muted);
        ui.add_space(6.0);
        ui.label(egui::RichText::new(title).font(semibold(15.0)).color(p.ink));
        ui.label(egui::RichText::new(text).color(p.muted));
    });
}

impl Browser {
    pub fn new(
        root: Option<PathBuf>,
        index_file: Option<PathBuf>,
        columns: Vec<(Column, bool)>,
        sort: Option<Column>,
        descending: bool,
    ) -> Self {
        // Keep the saved order, add any column a newer build introduced.
        let columns = tidy_columns(columns);
        let mut b = Self {
            live: false,
            library: None,
            deleted: None,
            binaries: Default::default(),
            index: Arc::new(Index::empty(Path::new(""))),
            root: None,
            index_file: None,
            refreshing: None,
            fingerprints: None,
            status: String::new(),
            scan_problem: None,
            open_here: None,
            open_elsewhere: Vec::new(),
            open_editors: Vec::new(),
            pair_target: None,
            workspace: false,
            tab: Tab::All,
            query: String::new(),
            sort: sort.unwrap_or(Column::Modified),
            descending: sort.is_none() || descending,
            columns,
            filters: Vec::new(),
            options: ListOptions::default(),
            own: Arc::default(),
            filter_editor: None,
            columns_dialog: None,
            rows: Vec::new(),
            rows_stale: true,
            tab_counts: [0; 5],
            selected: None,
            at_version: None,
            preview: Default::default(),
            confirm_delete: None,
            restore_hint: None,
            editing: None,
            focus_search: true,
            layout_changed: false,
            problem: None,
            import_result: None,
        };
        b.set_root(root, index_file);
        b
    }

    /// Another window may have changed the shared projects folder.
    pub(super) fn root(&self) -> Option<&Path> {
        self.root.as_deref()
    }

    pub(crate) fn for_open_projects() -> Self {
        let mut list = Self::new(None, None, Vec::new(), None, false);
        list.live = true;
        list.workspace = true;
        list
    }

    pub(crate) fn update_open(&mut self, root: &Path, summary: le_core::project::Summary) {
        debug_assert!(self.live);
        let entries = &mut Arc::make_mut(&mut self.index).entries;
        if let Some(i) = self.open_elsewhere.iter().position(|path| path == root) {
            let label = entries[i].rel_path.clone();
            entries[i] = Entry::for_open_project(label, summary);
            self.forget_facts();
        } else {
            let mut label = root.display().to_string();
            let mut duplicate = 1;
            while entries.iter().any(|e| e.rel_path == label) {
                duplicate += 1;
                label = format!("{} ({duplicate})", root.display());
            }
            self.open_elsewhere.push(root.to_owned());
            entries.push(Entry::for_open_project(label, summary));
        }
        self.rows_stale = true;
        self.status = listing::project_count(&self.index);
    }

    pub(crate) fn remove_open(&mut self, root: &Path) {
        let Some(i) = self.open_elsewhere.iter().position(|p| p == root) else { return };
        self.open_elsewhere.remove(i);
        let removed = Arc::make_mut(&mut self.index).entries.remove(i);
        if self.editing.as_ref().is_some_and(|edit| edit.rel == removed.rel_path) {
            self.editing = None;
        }
        if self.selected.as_ref() == Some(&removed.rel_path) {
            self.selected = None;
            self.at_version = None;
            self.forget_facts();
        }
        self.rows_stale = true;
        self.status = listing::project_count(&self.index);
    }

    fn entry_path(&self, entry: &Entry) -> Option<PathBuf> {
        if self.live {
            let i = self.index.entries.iter().position(|e| e.rel_path == entry.rel_path)?;
            self.open_elsewhere.get(i).cloned()
        } else {
            Some(self.index.path_of(self.root.as_deref()?, entry))
        }
    }

    pub(crate) fn clear_import_result(&mut self) {
        self.import_result = None;
    }

    pub(crate) fn import_finished(&mut self, saved: &[PathBuf], problem: Option<String>) {
        let summary = match saved.last().and_then(|path| path.parent()) {
            Some(folder) => {
                let noun = if saved.len() == 1 { "project" } else { "projects" };
                format!("Imported {} {noun} into {}", saved.len(), folder.display())
            }
            None => "No projects imported".to_owned(),
        };
        let mut result = ImportResult { summary, problem, reveal: false, previous_filters: None };
        for path in saved {
            self.project_changed(path);
        }
        if let Some(root) = self.root.as_deref()
            && let Some(relative) = saved.iter().rev().find_map(|path| path.strip_prefix(root).ok())
            && !relative.as_os_str().is_empty()
        {
            // Match the index's slash-separated relative names even on Windows.
            let rel = relative.iter().map(|part| part.to_string_lossy()).collect::<Vec<_>>().join("/");
            if self.tab != Tab::All || !self.query.is_empty() || !self.filters.is_empty() {
                // Temporarily reveal the imports without rewriting the saved filters.
                result.previous_filters = Some((self.tab, std::mem::take(&mut self.query), std::mem::take(&mut self.filters)));
                self.tab = Tab::All;
                self.rows_stale = true;
            }
            self.selected = Some(rel);
            self.at_version = None;
            self.forget_facts();
            result.reveal = true;
        }
        self.import_result = Some(result);
    }

    /// A folder run files its projects in subfolders: name the run's own folder.
    pub(crate) fn import_went_to(&mut self, folder: &Path, count: usize) {
        if count > 0
            && let Some(result) = &mut self.import_result
        {
            let noun = if count == 1 { "project" } else { "projects" };
            result.summary = format!("Imported {count} {noun} into {}", folder.display());
        }
    }

    pub fn focus_search(&mut self) {
        self.focus_search = true;
    }

    /// Positions of the rows shown, in display order.
    pub fn rows(&mut self) -> &[usize] {
        if self.rows_stale {
            (self.rows, self.tab_counts) =
                index::view_with_counts(&self.index.entries, self.tab, &self.query, &self.filters, self.sort, self.descending, now_secs());
            self.rows_stale = false;
            if let Some(rel) = &self.selected
                && self.selected_entry().is_none()
            {
                // A newly imported project can still be waiting for its first index entry.
                let pending_import = self.refreshing.is_some()
                    && self.import_result.as_ref().is_some_and(|r| r.reveal)
                    && !self.index.entries.iter().any(|e| &e.rel_path == rel);
                if !pending_import {
                    self.selected = None;
                    self.at_version = None;
                    self.forget_facts();
                }
            }
            // The filter window's values depend on the same things.
            if let Some(ed) = &mut self.filter_editor {
                ed.values = None;
            }
        }
        &self.rows
    }

    /// Put back saved column filters; inactive ones and repeats are dropped.
    pub fn set_filters(&mut self, filters: Vec<ColumnFilter>) {
        self.filters.clear();
        for f in filters {
            if f.is_active() && !self.filters.iter().any(|g| g.column == f.column) {
                self.filters.push(f);
            }
        }
        self.rows_stale = true;
    }

    /// The filter on `column`, or an empty one.
    fn filter_on(&self, column: Column) -> ColumnFilter {
        self.filters.iter().find(|f| f.column == column).cloned().unwrap_or_else(|| ColumnFilter::new(column))
    }

    /// Replace the filter on its column; an inactive filter is removed.
    fn put_filter(&mut self, f: ColumnFilter) {
        let old = self.filter_on(f.column);
        if old == f {
            return;
        }
        match self.filters.iter().position(|g| g.column == f.column) {
            Some(i) if f.is_active() => self.filters[i] = f,
            Some(i) => {
                self.filters.remove(i);
            }
            None if f.is_active() => self.filters.push(f),
            None => {}
        }
        self.rows_stale = true;
        self.layout_changed = true;
    }

    fn clear_filters(&mut self) {
        if !self.filters.is_empty() {
            self.filters.clear();
            self.rows_stale = true;
            self.layout_changed = true;
        }
    }

    fn open_filter(&mut self, column: Column, pos: egui::Pos2) {
        self.filter_editor = Some(FilterEditor { column, pos, values: None, find: String::new() });
    }

    fn open_columns_dialog(&mut self) {
        let shown = self.columns.iter().filter_map(|(c, _)| if let Column::Own(key) = c { Some(*key) } else { None });
        let own = self.own_keys(shown.collect(), self.index.entries.iter());
        self.columns_dialog = Some(ColumnsDialog { columns: self.columns.clone(), options: self.options, selected: None, own });
    }

    /// The user's own fields in their order, then `more` and whatever other
    /// own fields `entries` hold, by name. Walks every entry: not for every frame.
    fn own_keys<'a>(&self, more: Vec<OwnKey>, entries: impl Iterator<Item = &'a Entry>) -> Vec<OwnKey> {
        let mut keys = self.own.keys();
        let mut others: std::collections::BTreeSet<OwnKey> = more.into_iter().collect();
        for summary in entries.filter_map(|e| e.summary.as_ref()) {
            others.extend(summary.properties.keys().filter_map(|k| OwnKey::of_property(k)));
        }
        let mut others: Vec<OwnKey> = others.into_iter().filter(|k| !keys.contains(k)).collect();
        others.sort_by_key(|k| k.name().to_lowercase());
        keys.extend(others);
        keys
    }

    #[cfg(test)]
    pub fn entries(&self) -> &[Entry] {
        &self.index.entries
    }

    pub fn show(&mut self, ui: &mut egui::Ui, can_close: bool) -> Action {
        self.show_with_actions(ui, can_close, None)
    }

    pub(crate) fn show_with_actions(&mut self, ui: &mut egui::Ui, can_close: bool, workspace: Option<WorkspaceActions<'_>>) -> Action {
        self.poll_refresh(ui.ctx());
        self.own = crate::project::own_fields::get(ui.ctx());
        let mut action = self.toolbar(ui, can_close, workspace);
        let p = pal();
        // Windows float above the panels, so their order here does not matter.
        self.filter_window(ui.ctx());
        self.columns_window(ui.ctx());

        // A filter can change in this frame. Reconcile before drawing the
        // details and its actions, which are shown before the table.
        self.rows();
        if self.live {
            if self.selected.is_none() {
                self.selected = self.rows.first().map(|&i| self.index.entries[i].rel_path.clone());
                self.at_version = None;
                self.forget_facts();
            }
        } else if self.root.is_none() {
            egui::CentralPanel::default().show(ui, |ui| {
                ui.add_space(40.0);
                ui.vertical_centered(|ui| {
                    ui.label("Choose the folder that holds your projects. Every .ltproj folder under it is listed.");
                    ui.add_space(10.0);
                    if ui.button("Choose projects folder…").clicked() {
                        action = Action::ChooseRoot;
                    }
                });
            });
            return action;
        }

        egui::Panel::right("browser-side")
            .resizable(true)
            .default_size((ui.available_width() * 0.45).clamp(300.0, 440.0))
            .min_size(300.0)
            .max_size((ui.available_width() - 280.0).max(300.0))
            .frame(egui::Frame::new().fill(p.face).inner_margin(egui::Margin { left: 12, right: 4, top: 12, bottom: 0 }))
            .show(ui, |ui| {
                if let Some(a) = self.details(ui) {
                    action = a;
                }
            });

        egui::CentralPanel::default()
            .frame(egui::Frame::new().fill(p.surface).inner_margin(egui::Margin { left: 8, right: 0, top: 2, bottom: 0 }))
            .show(ui, |ui| {
                if self.index.entries.is_empty() {
                    ui.add_space(ui.available_height() * 0.25);
                    if self.refreshing.is_some() {
                        empty_state(ui, icon::REFRESH, "Looking for projects…", "Reading the projects folder.");
                    } else {
                        empty_state(
                            ui,
                            icon::PROJECT,
                            "No projects here yet",
                            "Make one from an ECU file, or bring one in from another folder.",
                        );
                        ui.add_space(8.0);
                        ui.vertical_centered(|ui| {
                            if command(ui, icon::NEW_PROJECT, "New project from a file…", true, true).clicked() {
                                action = Action::NewProject;
                            }
                        });
                    }
                } else if let Some(chosen) = self.table(ui) {
                    action = chosen;
                }
            });

        if let Some(a) = self.delete_window(ui.ctx()) {
            action = a;
        }
        if let Some(a) = self.properties_window(ui.ctx()) {
            action = a;
        }
        if let Some(a) = self.show_library(ui.ctx()) {
            action = a;
        }
        self.show_deleted(ui.ctx());
        self.show_binaries(ui.ctx());
        self.route_action(ui.ctx(), action)
    }

    fn route_action(&self, ctx: &egui::Context, mut action: Action) -> Action {
        let dialog_open = self.library.is_some()
            || self.deleted.is_some()
            || self.binaries.is_open()
            || self.confirm_delete.is_some()
            || self.editing.is_some()
            || self.filter_editor.is_some()
            || self.columns_dialog.is_some();
        // Enter, Open and a double-click on the project row share one route.
        if !dialog_open
            && matches!(action, Action::Nothing)
            && ctx.input(|i| i.key_pressed(egui::Key::Enter))
            && !egui::Popup::is_any_open(ctx)
            && let Some(path) = self.selected_path()
        {
            action = Action::Open(path);
        }
        if let Action::Open(path) = &action
            && let Some(version) = &self.at_version
            && self.selected_path().as_ref() == Some(path)
        {
            action = Action::OpenAt(path.clone(), version.clone());
        }
        let path = match &action {
            Action::Open(p) | Action::OpenAt(p, _) | Action::OpenNewWindow(p) => p,
            _ => return action,
        };
        let location = self
            .indexed_location(path)
            .unwrap_or_else(|| Location::resolve(path, self.open_here.as_deref(), &self.open_elsewhere, || true));
        match (location, action) {
            (where_open, Action::OpenAt(path, id)) if self.workspace || where_open != Location::Closed => {
                Action::OpenVersionWindow(path, id)
            }
            (Location::Elsewhere(_), Action::Open(path) | Action::OpenNewWindow(path)) => Action::ShowWindow(path),
            (Location::Here, Action::OpenNewWindow(_)) => Action::Close,
            (_, action) => action,
        }
    }

    /// Discovery does not follow folder links. Distinct paths listed under
    /// the very same root spelling need no SMB lookups. Resolve other paths
    /// (mapped drives, aliases, or different case) before routing an open.
    fn indexed_location(&self, project: &Path) -> Option<Location> {
        if self.open_here.as_deref() == Some(project) {
            return Some(Location::Here);
        }
        if let Some(i) = self.open_elsewhere.iter().position(|p| p == project) {
            return Some(Location::Elsewhere(i));
        }
        if self.open_elsewhere.is_empty() && self.open_here.is_none() {
            return Some(Location::Closed);
        }
        let root = self.root.as_deref()?;
        let listed = |path: &Path| {
            let Ok(rel) = path.strip_prefix(root) else { return false };
            let Some(rel) = rel.to_str() else { return false };
            #[cfg(windows)]
            let normalized = rel.replace('\\', "/");
            #[cfg(windows)]
            let rel = normalized.as_str();
            self.index.entries.binary_search_by(|entry| entry.rel_path.as_str().cmp(rel)).is_ok()
        };
        (listed(project) && self.open_here.iter().chain(&self.open_elsewhere).all(|p| listed(p))).then_some(Location::Closed)
    }

    fn selected_entry(&self) -> Option<&Entry> {
        let rel = self.selected.as_deref()?;
        if self.rows_stale {
            // Recording requests can arrive between a filter/index change
            // and the next paint. Check this entry against the new view.
            let entry = self.index.entries.iter().find(|e| e.rel_path == rel)?;
            return (!index::matching(std::slice::from_ref(entry), self.tab, &self.query, &self.filters, now_secs()).is_empty())
                .then_some(entry);
        }
        self.rows.iter().map(|&i| &self.index.entries[i]).find(|e| e.rel_path == rel)
    }

    pub(crate) fn recording_target(&self) -> Option<(PathBuf, Option<&str>)> {
        let entry = self.selected_entry()?;
        entry.summary.as_ref()?;
        Some((self.entry_path(entry)?, self.at_version.as_deref()))
    }

    fn selected_path(&self) -> Option<PathBuf> {
        let e = self.selected_entry()?;
        self.entry_path(e)
    }

    /// The list. Returns what a row asked for: to open, or its right-click menu.
    fn table(&mut self, ui: &mut egui::Ui) -> Option<Action> {
        let visible: Vec<Column> = self.columns.iter().filter(|(_, s)| *s).map(|(c, _)| *c).collect();
        self.rows();
        let mut open = None;
        let mut save_as_file = None;
        let mut header_action = None;
        let mut clicked_row = None;
        let row_h = ui.text_style_height(&egui::TextStyle::Body) + 10.0;
        let area = ui.available_rect_before_wrap();
        // The projects open in a window, as the index names them.
        let open_now: Vec<PathBuf> = match self.root.as_deref() {
            Some(root) => {
                self.open_here.iter().chain(&self.open_elsewhere).filter_map(|o| o.strip_prefix(root).ok().map(Path::to_path_buf)).collect()
            }
            None => Vec::new(),
        };
        let p = pal();
        let mut builder = TableBuilder::new(ui).striped(true).resizable(true).sense(egui::Sense::click()).auto_shrink([false, false]);
        // The saved row may land after a cached snapshot. Scroll only once.
        if let Some(result) = &mut self.import_result
            && result.reveal
            && let Some(i) = self.rows.iter().position(|&i| self.selected.as_deref() == Some(self.index.entries[i].rel_path.as_str()))
        {
            builder = builder.scroll_to_row(i, Some(egui::Align::Center));
            result.reveal = false;
        }
        for (i, c) in visible.iter().enumerate() {
            let width = match c {
                Column::Name => 220.0,
                Column::Modified | Column::Created => 140.0,
                Column::BuildYear => 60.0,
                Column::Versions | Column::Elements => 70.0,
                Column::FlashSize => 90.0,
                Column::Vin => 160.0,
                Column::Folder | Column::Notes => 260.0,
                _ => 110.0,
            };
            builder = builder.column(if i + 1 == visible.len() {
                Width::remainder().at_least(60.0)
            } else {
                Width::initial(width).at_least(40.0).clip(true)
            });
        }
        let entries = &self.index.entries;
        let rows = &self.rows;
        let options = self.options;
        let filters = &self.filters;
        let (sort, descending) = (self.sort, self.descending);
        builder
            .header(row_h, |mut header| {
                for c in &visible {
                    header.col(|ui| {
                        let cell = ui.max_rect();
                        if options.coloured_headers {
                            ui.painter().rect_filled(cell, 0.0, group_tint(c.group()));
                        }
                        let filtered = filters.iter().any(|f| f.column == *c);
                        // The filter button sits at the cell's right edge.
                        let button = egui::Rect::from_center_size(egui::pos2(cell.right() - 9.0, cell.center().y), egui::vec2(12.0, 12.0));
                        let f = ui.put(button, |ui: &mut egui::Ui| funnel(ui, filtered, &format!("Filter {}", c.label())));
                        let f = f.on_hover_text(if filtered { "Filtered: click to change" } else { "Filter by this column" });
                        if f.clicked() {
                            header_action = Some(HeaderAction::Filter(*c, f.rect.left_bottom()));
                        }
                        let text_rect =
                            egui::Rect::from_min_max(cell.min, egui::pos2((cell.right() - 18.0).max(cell.left()), cell.bottom()));
                        let label = ui
                            .scope_builder(
                                egui::UiBuilder::new().max_rect(text_rect).layout(egui::Layout::left_to_right(egui::Align::Center)),
                                |ui| {
                                    let mut text = egui::RichText::new(c.label()).strong();
                                    if filtered {
                                        text = text.color(pal().accent);
                                    }
                                    let r = ui.add(egui::Button::new(text).frame(false).truncate());
                                    if *c == sort {
                                        sort_arrow(ui, descending);
                                    }
                                    r
                                },
                            )
                            .inner;
                        let hint = c.hint();
                        let label = if hint.is_empty() { label } else { label.on_hover_text(hint) };
                        if label.clicked() {
                            header_action = Some(HeaderAction::Sort(*c));
                        }
                        label.context_menu(|ui| {
                            if ui.button("Sort A to Z (low to high)").clicked() {
                                header_action = Some(HeaderAction::SortWay(*c, false));
                            }
                            if ui.button("Sort Z to A (high to low)").clicked() {
                                header_action = Some(HeaderAction::SortWay(*c, true));
                            }
                            ui.separator();
                            if ui.button("Filter…").clicked() {
                                header_action = Some(HeaderAction::Filter(*c, label.rect.left_bottom()));
                            }
                            if ui.add_enabled(filtered, egui::Button::new("Clear this filter")).clicked() {
                                header_action = Some(HeaderAction::ClearFilter(*c));
                            }
                            ui.separator();
                            if ui.add_enabled(*c != Column::Name, egui::Button::new("Hide this column")).clicked() {
                                header_action = Some(HeaderAction::Hide(*c));
                            }
                            if ui.button("Columns…").clicked() {
                                header_action = Some(HeaderAction::Columns);
                            }
                        });
                    });
                }
            })
            .body(|body| {
                body.rows(row_h, rows.len(), |mut row| {
                    let e = &entries[rows[row.index()]];
                    let selected = self.selected.as_deref() == Some(e.rel_path.as_str());
                    row.set_selected(selected);
                    // In high contrast the selected row is bright, where the usual colours would not show.
                    let on_row = |colour| if selected { mark_on(colour, p.select) } else { colour };
                    let warning = if selected { ink_on(p.warning(), p.select) } else { p.warning() };
                    for c in &visible {
                        row.col(|ui| {
                            // Side by side and centred in the row, whatever its height.
                            ui.horizontal_centered(|ui| {
                                let text = c.display(e, options.decimal_sizes);
                                if *c == Column::Name {
                                    // What kind of row it is, at a glance: needs attention, open in a window, or neither.
                                    let (r, mark) = ui.allocate_exact_size(egui::vec2(18.0, 14.0), egui::Sense::hover());
                                    if e.problem.is_some() {
                                        glyph(ui, r.center(), icon::WARNING, 12.0, warning);
                                    } else if self.live || open_now.iter().any(|o| o.as_path() == Path::new(&e.rel_path)) {
                                        glyph(ui, r.center(), icon::WINDOWS, 14.0, on_row(p.accent));
                                        mark.on_hover_text("Open in a window");
                                    } else {
                                        glyph(ui, r.center(), icon::PROJECT, 14.0, on_row(p.muted));
                                    }
                                }
                                if *c == Column::Name && e.problem.is_some() {
                                    ui.add(egui::Label::new(egui::RichText::new(text).color(warning)).truncate().selectable(false))
                                        .on_hover_text(e.problem.as_deref().unwrap_or_default());
                                } else if text.is_empty() {
                                    if options.empty_dash {
                                        ui.add(egui::Label::new(egui::RichText::new("—").color(on_row(p.muted))).selectable(false));
                                    }
                                } else {
                                    let ink = if selected { p.selection_ink() } else { p.text };
                                    ui.add(egui::Label::new(egui::RichText::new(text).color(ink)).truncate().selectable(false));
                                }
                            });
                        });
                    }
                    let r = row.response();
                    if r.clicked() {
                        clicked_row = Some(e.rel_path.clone());
                    }
                    if r.double_clicked() {
                        clicked_row = Some(e.rel_path.clone());
                        open = Some(e.rel_path.clone());
                    }
                    if r.secondary_clicked() {
                        clicked_row = Some(e.rel_path.clone());
                    }
                    r.context_menu(|ui| {
                        if ui.button("Save project as one file…").clicked() {
                            save_as_file = Some(e.rel_path.clone());
                            ui.close();
                        }
                    });
                });
            });
        if self.rows.is_empty() {
            // The header stays, so a filter can still be changed from it.
            let mut ui =
                ui.new_child(egui::UiBuilder::new().max_rect(egui::Rect::from_min_max(area.min + egui::vec2(0.0, row_h + 60.0), area.max)));
            empty_state(
                &mut ui,
                icon::FIND,
                "No projects match",
                "Try another tab, fewer words in the search, or clear the column filters.",
            );
        }
        match header_action {
            Some(HeaderAction::Sort(c)) => {
                if c == self.sort {
                    self.descending = !self.descending;
                } else {
                    self.sort = c;
                    self.descending = matches!(c, Column::Modified | Column::Created);
                }
                self.rows_stale = true;
                self.layout_changed = true;
            }
            Some(HeaderAction::SortWay(c, descending)) => {
                self.sort = c;
                self.descending = descending;
                self.rows_stale = true;
                self.layout_changed = true;
            }
            Some(HeaderAction::Filter(c, pos)) => self.open_filter(c, pos),
            Some(HeaderAction::ClearFilter(c)) => self.put_filter(ColumnFilter::new(c)),
            Some(HeaderAction::Hide(c)) => {
                if let Some(col) = self.columns.iter_mut().find(|(k, _)| *k == c) {
                    col.1 = false;
                    self.layout_changed = true;
                }
            }
            Some(HeaderAction::Columns) => self.open_columns_dialog(),
            None => {}
        }
        if let Some(rel) = clicked_row {
            if self.selected.as_deref() != Some(rel.as_str()) {
                self.at_version = None;
                self.forget_facts();
            }
            self.selected = Some(rel);
        }
        let path = |rel: String| self.index.entries.iter().find(|e| e.rel_path == rel).and_then(|e| self.entry_path(e));
        match save_as_file {
            Some(rel) => path(rel).map(Action::SaveAsOneFile),
            None => open.and_then(path).map(Action::Open),
        }
    }

    /// The filter window for one column: a "contains" box and the column's
    /// values as tick boxes, with how many projects hold each.
    fn filter_window(&mut self, ctx: &egui::Context) {
        let Some(ed) = &self.filter_editor else { return };
        let column = ed.column;
        if ed.values.is_none() {
            let others: Vec<ColumnFilter> = self.filters.iter().filter(|f| f.column != column).cloned().collect();
            let rows = index::matching(&self.index.entries, self.tab, &self.query, &others, now_secs());
            let values = index::distinct(&self.index.entries, &rows, column);
            if let Some(ed) = &mut self.filter_editor {
                ed.values = Some(values);
            }
        }
        let mut filter = self.filter_on(column);
        let options = self.options;
        let Some(ed) = &mut self.filter_editor else { return };
        let values = ed.values.clone().unwrap_or_default();
        let mut open = true;
        let mut close = false;
        dialog::window(ctx, format!("Filter: {}", column.label()))
            .id(egui::Id::unique("browser-column-filter"))
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .default_width(320.0)
            .fixed_pos(ed.pos)
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    let l = ui.label("Contains");
                    ui.add(egui::TextEdit::singleline(&mut filter.contains).hint_text("any text").desired_width(f32::INFINITY))
                        .labelled_by(l.id);
                });
                ui.add_space(4.0);
                ui.weak("Select values to filter projects. Leave all unticked to show everything.");
                if values.len() > 12 {
                    ui.horizontal(|ui| {
                        let l = ui.label("Find in list");
                        ui.add(egui::TextEdit::singleline(&mut ed.find).desired_width(f32::INFINITY)).labelled_by(l.id);
                    });
                }
                let find = ed.find.trim().to_lowercase();
                let height = (ctx.content_rect().height() - 300.0).clamp(64.0, 280.0);
                egui::ScrollArea::vertical().id_salt("browser-filter-values").max_height(height).auto_shrink([false, true]).show(
                    ui,
                    |ui| {
                        let mut matched = false;
                        // A ticked value no project holds any more still shows, so it can be unticked.
                        let gone: Vec<(String, usize)> =
                            filter.values.iter().filter(|v| !values.iter().any(|(x, _)| x == *v)).map(|v| (v.clone(), 0)).collect();
                        for (value, count) in values.iter().chain(gone.iter()) {
                            let label = value_label(column, value, options);
                            if !find.is_empty() && !label.to_lowercase().contains(&find) {
                                continue;
                            }
                            matched = true;
                            let mut ticked = filter.values.contains(value);
                            if ui.checkbox(&mut ticked, format!("{label} ({count})")).changed() {
                                if ticked {
                                    filter.values.insert(value.clone());
                                } else {
                                    filter.values.remove(value);
                                }
                            }
                        }
                        if !matched {
                            ui.weak(if find.is_empty() { "No projects to list." } else { "No matching values. Try a shorter search." });
                        }
                    },
                );
                dialog::actions(ui, |ui| {
                    close = dialog::secondary(ui, "Close", true).clicked();
                    if dialog::secondary(ui, "Clear", true).on_hover_text("Remove this column's filter").clicked() {
                        filter = ColumnFilter::new(column);
                    }
                });
            });
        if !open || close || ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
            self.filter_editor = None;
        }
        self.put_filter(filter);
    }

    /// The Columns window: every column grouped as WinOLS does, tick boxes
    /// to show them, their order, and how the list looks.
    fn columns_window(&mut self, ctx: &egui::Context) {
        let Some(d) = &mut self.columns_dialog else { return };
        let mut answer = None;
        let mut open = true;
        dialog::window(ctx, "Columns")
            .id(egui::Id::unique("browser-columns"))
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .fixed_size(egui::vec2(760.0, 640.0).min(ctx.content_rect().size() - egui::vec2(24.0, 24.0)))
            .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
            .show(ctx, |ui| {
                ui.horizontal_top(|ui| {
                    let width = ui.available_width() * 0.6;
                    let rows_height = (ui.available_height() - ui.spacing().interact_size.y * 7.0 - 70.0).max(104.0);
                    ui.vertical(|ui| {
                        ui.set_width(width);
                        dialog::heading(ui, "Available columns");
                        ui.weak("Tick a column to show it.");
                        egui::ScrollArea::vertical()
                            .id_salt("browser-columns-available")
                            .max_height(rows_height)
                            .auto_shrink([false, false])
                            .show(ui, |ui| {
                                // Use one list on narrow screens, or when larger type needs more room.
                                if ui.available_width() < egui::TextStyle::Body.resolve(ui.style()).size * 30.0 {
                                    for &group in COLUMN_GROUPS.iter().chain([&OWN_GROUP]) {
                                        column_group(ui, group, d);
                                    }
                                } else {
                                    ui.columns(2, |columns| {
                                        for (column, groups) in columns.iter_mut().zip([&COLUMN_GROUPS[..2], &COLUMN_GROUPS[2..]]) {
                                            for &group in groups {
                                                column_group(column, group, d);
                                            }
                                        }
                                        column_group(&mut columns[1], OWN_GROUP, d);
                                    });
                                }
                            });
                    });
                    ui.add_space(12.0);
                    ui.vertical(|ui| {
                        dialog::heading(ui, "Shown, left to right");
                        ui.weak("Choose one to move it.");
                        egui::ScrollArea::vertical()
                            .id_salt("browser-columns-order")
                            .max_height(rows_height - 40.0)
                            .auto_shrink([false, false])
                            .show(ui, |ui| {
                                for (c, _) in d.columns.iter().filter(|(_, s)| *s) {
                                    if ui.selectable_label(d.selected == Some(*c), format!("{}  ({})", c.label(), c.group())).clicked() {
                                        d.selected = Some(*c);
                                    }
                                }
                            });
                        ui.horizontal_wrapped(|ui| {
                            let chosen = d.selected.filter(|c| d.columns.iter().any(|(k, s)| k == c && *s));
                            if ui
                                .add_enabled(chosen.is_some(), egui::Button::new("Move up"))
                                .on_hover_text("Move the chosen column left")
                                .clicked()
                                && let Some(c) = chosen
                            {
                                move_column(&mut d.columns, c, true);
                            }
                            if ui
                                .add_enabled(chosen.is_some(), egui::Button::new("Move down"))
                                .on_hover_text("Move the chosen column right")
                                .clicked()
                                && let Some(c) = chosen
                            {
                                move_column(&mut d.columns, c, false);
                            }
                        });
                    });
                });
                ui.separator();
                dialog::heading(ui, "Options");
                ui.checkbox(&mut d.options.decimal_sizes, "Show sizes as decimal (otherwise hex)");
                ui.checkbox(&mut d.options.coloured_headers, "Coloured column headers (by group)");
                ui.checkbox(&mut d.options.empty_dash, "Show empty values as —");
                dialog::actions(ui, |ui| {
                    let cancel = dialog::secondary(ui, "Cancel", true).clicked() || ui.input(|i| i.key_pressed(egui::Key::Escape));
                    if dialog::primary(ui, "OK", true).clicked() {
                        answer = Some(true);
                    }
                    if cancel {
                        answer = Some(false);
                    }
                    if dialog::secondary(ui, "Default", true).on_hover_text("The standard columns, order and options").clicked() {
                        d.columns = default_columns();
                        d.options = ListOptions::default();
                        d.selected = None;
                    }
                });
            });
        if !open {
            answer = Some(false);
        }
        match answer {
            Some(true) => {
                let d = self.columns_dialog.take().expect("open");
                if d.columns != self.columns || d.options != self.options {
                    self.columns = tidy_columns(d.columns);
                    self.options = d.options;
                    self.layout_changed = true;
                }
            }
            Some(false) => self.columns_dialog = None,
            None => {}
        }
    }

    /// Forget what was read from a project folder, after it changed.
    fn forget_facts(&mut self) {
        self.preview.clear();
    }

    pub(crate) fn project_deleted(&mut self, original: &Path, moved: &Path) {
        self.problem = None;
        // A restored project goes to the top of the projects folder, whatever folder it was in.
        let nested = original.parent().is_some_and(|folder| self.root.as_deref().is_some_and(|root| folder != root));
        self.restore_hint = Some(format!(
            "Project moved to “{}”.\nIt was at “{}”. To bring it back, choose Deleted projects (the bin beside Refresh).{}",
            moved.display(),
            original.display(),
            if nested { " It comes back at the top of the projects folder, not in its subfolder." } else { "" }
        ));
        if let Some(window) = &mut self.deleted {
            window.list_changed();
        }
        if self.selected_path().as_deref() == Some(original) {
            self.selected = None;
            self.at_version = None;
            self.forget_facts();
        }
        self.refresh();
    }

    /// Ask before moving the selected project to Deleted projects.
    fn delete_window(&mut self, ctx: &egui::Context) -> Option<Action> {
        let rel = self.confirm_delete.clone()?;
        let Some(e) = self.index.entries.iter().find(|e| e.rel_path == rel) else {
            self.confirm_delete = None;
            return None;
        };
        let name = e.name().to_string();
        let versions = e.summary.as_ref().map_or(0, |s| s.versions.len());
        let mut answer = None;
        dialog::window(ctx, "Delete project")
            .collapsible(false)
            .resizable(false)
            .default_width(480.0)
            .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
            .show(ctx, |ui| {
                let prompt = format!("Delete \"{name}\" and its {versions} version{}?", if versions == 1 { "" } else { "s" });
                crate::kit::notice(ui, icon::WARNING, pal().warning(), &prompt);
                ui.add_space(4.0);
                ui.label(format!(
                    "The folder moves to “{}”. You can restore it from there: choose Deleted projects, the bin beside Refresh.",
                    le_core::project::DELETED_DIR
                ));
                dialog::actions(ui, |ui| {
                    let cancel = dialog::secondary(ui, "Keep it", true).clicked() || ui.input(|i| i.key_pressed(egui::Key::Escape));
                    if dialog::danger(ui, "Delete it", true).clicked() {
                        answer = Some(true);
                    }
                    if cancel {
                        answer = Some(false);
                    }
                });
            });
        match answer {
            Some(true) => {
                self.confirm_delete = None;
                let path = self.root.as_ref()?.join(&rel);
                Some(Action::Delete(path))
            }
            Some(false) => {
                self.confirm_delete = None;
                None
            }
            None => None,
        }
    }

    /// Edit the selected project's properties without opening it.
    fn properties_window(&mut self, ctx: &egui::Context) -> Option<Action> {
        let editing = self.editing.as_mut()?;
        let name =
            self.index.entries.iter().find(|e| e.rel_path == editing.rel).map_or_else(|| editing.rel.clone(), |e| e.name().to_string());
        let mut answer = None;
        let mut open = true;
        dialog::window(ctx, format!("Properties: {name}"))
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .fixed_size(egui::vec2(640.0, 420.0).min(ctx.content_rect().size() - egui::vec2(24.0, 24.0)))
            .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
            .show(ctx, |ui| {
                let height = (ui.available_height() - ui.spacing().interact_size.y - 34.0).max(64.0);
                egui::ScrollArea::vertical()
                    .id_salt("browser-properties-body")
                    .min_scrolled_height(height)
                    .max_height(height)
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        editing.details.show(ui, "browser-props", true);
                    });
                dialog::actions(ui, |ui| {
                    let cancel = dialog::secondary(ui, "Cancel", true).clicked() || ui.input(|i| i.key_pressed(egui::Key::Escape));
                    // A value an own field does not take is named under the fields.
                    if dialog::primary(ui, "Save", editing.details.problem().is_none()).clicked() {
                        answer = Some(true);
                    }
                    if cancel {
                        answer = Some(false);
                    }
                });
            });
        if !open {
            answer = Some(false);
        }
        match answer {
            Some(true) => {
                let editing = self.editing.take()?;
                let path = self.entry_path(self.index.entries.iter().find(|e| e.rel_path == editing.rel)?)?;
                let values = if self.workspace {
                    editing
                        .details
                        .values
                        .into_iter()
                        .filter(|(key, value)| editing.initial.get(key) != Some(value))
                        .map(|(key, value)| (key.to_owned(), value))
                        .collect()
                } else {
                    editing.details.properties()
                };
                Some(Action::SaveProperties(path, values))
            }
            Some(false) => {
                self.editing = None;
                None
            }
            None => None,
        }
    }
}

/// A small triangle beside the sorted column's name: down for descending.
fn sort_arrow(ui: &mut egui::Ui, descending: bool) {
    let (rect, _) = ui.allocate_exact_size(egui::vec2(9.0, 9.0), egui::Sense::hover());
    let c = rect.center();
    let (tip, base) = if descending { (rect.bottom(), rect.top() + 1.0) } else { (rect.top(), rect.bottom() - 1.0) };
    let points = vec![egui::pos2(c.x, tip), egui::pos2(rect.left(), base), egui::pos2(rect.right(), base)];
    ui.painter().add(egui::Shape::convex_polygon(points, ui.visuals().strong_text_color(), egui::Stroke::NONE));
}

#[cfg(test)]
mod tests;
