//! Maps in the editor (SPEC3 §6):
//!
//! - the **map list** on the left, grouped by pack, with a filter (MAP-1);
//! - **define a map from the hex selection** (`K`) with a live preview, whether
//!   or not anything is known about that address (MAP-2);
//! - a **map window** per open map with its value table: current, original,
//!   difference or percent (MAP-4); set, add, multiply, percent, step, round,
//!   limit and restore edits with the stored value previewed before Enter and
//!   clipping reported before anything is written (MAP-5, MAP-6). Edits go
//!   through the hex view's one undo history and touch only the cells they
//!   change (MAP-7); a map's bounds refuse values past them (DEF-6).
//! - resampling onto new breakpoints with a preview (MAP-9), and an overlay of
//!   chosen rows or columns in the 2D view (MAP-3);
//! - "copy to next address" in the list (MAP-2), and markers there for maps
//!   that are open, changed from the original or commented.
//!
//! Maps are kept in the project, so without a project the list says so.

use std::collections::HashSet;

use eframe::egui::{self, Align2, Color32, FontId, Key, Pos2, Rect, Sense, Stroke, StrokeKind, Ui, Vec2};
use le_core::edit::{Op, PackChange, Proposal};
use le_core::maps::{self, Along, MapDef, Origin, Pack, Shape};
use le_core::project::Project;
use le_core::view::Show;

use self::import_ui::export_pack;
use self::list_panel::section_counts;
use self::table_edit::{
    apply_entry, axis_edit_box, open_resample, resample_box, restore_map, run, shown_number, start_axis_edit, table_keys,
};
use crate::grid::HexGrid;
use props::MapForm;

pub(crate) mod analysis;
mod batch;
mod flow;
mod selection_tools;
/// Maps of one shape side by side, with one cursor.
mod side_by_side;

pub(crate) struct SavedSequence {
    pub name: String,
    pub digest: String,
    pub unavailable: Option<String>,
}

/// "Confirm and next" and "Dismiss and next" in a potential map's window.
mod check_next;
mod checkpoint;
mod controls;
/// The map window's description strip.
mod description;
mod favourites;
/// Flags on maps: to check, done.
mod flags;
mod follow;
/// The Map manager window.
mod manager;
mod native;
pub(crate) use native::SiblingDialog;
/// The Patches window.
mod patches;
mod symbols_ui;
/// The map window's layout and drawing; its edits and keys are below.
mod window;
pub(crate) use favourites::{AdvancedGuard, MapPreferences};
mod list_controls;
mod map_tree;
pub(crate) use list_controls::{MapFilterCache, MapListControls};
/// The map list panel, its tree, actions and summary.
mod list_panel;
pub(crate) use list_panel::{BrowseRow, LIST_ROW_H, address_width};
pub(crate) mod filter;
/// Changes to packs as steps of the definitions' history.
mod history;
pub(crate) mod icons;
/// Importing and exporting map definitions: the import window and its glue.
mod import_ui;
/// Several maps shown and edited as one table.
mod joined;
pub(crate) mod list;
/// The merge and delete windows for packs and maps.
mod pack_dialogs;
pub(crate) mod preview;
pub(crate) mod props;
mod requests;
/// Click a heading to sort: the Map manager's map table and the Item summary.
mod sorting;
/// Keys, typed entry, paste, resample and axis edits in a map window's table.
mod table_edit;
pub(crate) use table_edit::TableCommand;
/// Transpose in one click: a map window's rows become its columns.
mod transpose;
mod units;
mod values_csv;
pub(crate) use requests::{MapsRequest, Requests, WindowRequest};
pub(crate) mod views;

pub(crate) const DETECT_TIP: &str = "Find maps with all enabled providers. Online providers receive the full working image.";
pub(crate) const HIDE_MAP_TIP: &str =
    "Hide this map in the project, including after a rescan. Restore it from the source pack’s Hidden maps menu.";
pub(crate) const DEFAULT_PACK_NAME: &str = "Project maps";
const MY_MAPS: &str = "My maps";
const NEW_PACK_NAME: &str = DEFAULT_PACK_NAME;

fn personal_packs(project: &Project) -> impl Iterator<Item = &Pack> {
    project.pack_list().filter_map(|(pack, enabled)| (enabled && !pack.is_source()).then_some(pack))
}

/// An empty personal pack is virtual until the user saves a definition.
/// Other personal packs are explicit destinations, even if ordered first.
pub(crate) fn default_pack(project: &Project) -> Option<&Pack> {
    // Preserve the old default's ID, links and undo history. Opening a
    // project never renames or writes a pack on disk.
    personal_packs(project)
        .find(|pack| pack.name == DEFAULT_PACK_NAME)
        .or_else(|| personal_packs(project).find(|pack| pack.name == MY_MAPS))
}

/// Reuse the default personal pack, preferring an explicitly named My maps
/// set when a project already has both names.
fn save_destination(project: &Project) -> Option<&Pack> {
    personal_packs(project).find(|pack| pack.name == MY_MAPS).or_else(|| default_pack(project))
}

/// The bytes a dragged edge of `map` moves by: from the start of one stored line
/// to the next, or from one value to the next of a curve stored as one line.
fn edge_step(map: &MapDef) -> usize {
    let (rows, columns) = map.stored_size();
    let lines = if map.column_major { columns } else { rows };
    if (map.rows <= 1 || map.columns <= 1) && lines <= 1 { map.cell_step() } else { map.line_step() }
}

/// Share the same overlays and hit targets across the editor and linked views.
pub(crate) fn set_map_bands(project: Option<&Project>, grid: &mut HexGrid, show_ids: bool) {
    visible_map_bands(project, grid, show_ids, |_| true);
}

fn visible_map_bands(project: Option<&Project>, grid: &mut HexGrid, show_ids: bool, visible: impl Fn(&Pack) -> bool) {
    let mut bands = Vec::new();
    let mut potential = Vec::new();
    let mut labels = Vec::new();
    grid.source_packs.clear();
    if let Some(p) = project {
        // A reviewed copy wins in both viewers. Keep its original in the
        // detector pack so disabling the personal pack reveals it again.
        let reviewed: std::collections::HashSet<_> = personal_packs(p)
            .filter(|pack| visible(pack))
            .flat_map(|pack| &pack.maps)
            .filter(|m| !m.potential)
            .map(MapDef::find_key)
            .collect();
        for (pack, enabled) in p.pack_list() {
            if !enabled || !visible(pack) {
                continue;
            }
            if pack.is_source() {
                grid.source_packs.insert(pack.pack_id.clone());
            }
            for m in
                pack.maps.iter().filter(|m| p.manifest().elements.get(grid.element_index).is_some_and(|e| m.element_id == e.element_id))
            {
                if (pack.is_source() || m.potential) && !reviewed.is_empty() && reviewed.contains(&m.find_key()) {
                    continue;
                }
                bands.push((m.extent(), false));
                let name = label_of(m, show_ids);
                let line = edge_step(m);
                let mut axes = Vec::new();
                if m.potential {
                    potential.push(m.extent());
                }
                for (direction, name) in [(maps::AxisDir::X, "X"), (maps::AxisDir::Y, "Y")] {
                    for range in m.axis_ranges(direction) {
                        if m.potential {
                            potential.push(range.clone());
                        }
                        axes.push((range.clone(), name));
                        bands.push((range, true));
                    }
                }
                axes.sort_by_key(|(r, name)| (r.start, r.end, *name));
                labels.push(crate::grid::MapLabel {
                    step: line,
                    layout: (!m.is_contiguous()).then(|| m.cell_layout()),
                    axes,
                    range: m.extent(),
                    text: format!("{name}  {}{}", m.size_text(), if m.potential { "  · potential, not yet checked" } else { "" }),
                    pack_id: pack.pack_id.clone(),
                    map_id: m.map_id.clone(),
                    potential: m.potential,
                });
            }
        }
    }
    bands.sort_by_key(|(r, _)| (r.start, r.end));
    grid.map_bands = bands;
    potential.sort_by_key(|r| (r.start, r.end));
    grid.potential_bands = potential;
    labels.sort_by_key(|l| (l.range.start, l.range.end));
    grid.map_labels = labels;
}

#[derive(Default)]
pub struct MapsUi {
    pub show_list: bool,
    pub(crate) controls: MapListControls,
    hidden_cache: MapFilterCache,
    row_cache: Option<list_controls::CachedRows>,
    /// Scroll the list to the picked map on the next frame.
    scroll_to_pick: bool,
    /// The Item summary window is open.
    pub summary_open: bool,
    /// Its rows in the order a click on a heading asked for.
    summary_order: sorting::Order<sorting::SummaryKey>,
    /// The Patches window is open.
    pub patches_open: bool,
    patches: patches::PatchesState,
    /// The Map manager window is open.
    pub manager_open: bool,
    pub(super) manager: manager::ManagerState,
    /// The account’s online services while signed in (map-name
    /// translation); set by the app every frame.
    pub hosted: Option<le_services::Services>,
    map_providers: Vec<le_services::ui::MapProvider>,
    /// Packs folded shut in the list.
    folded: HashSet<String>,
    /// The map last clicked in the list (pack ID, map ID).
    picked: Option<(String, String)>,
    /// The properties dialog (defining a new map, or changing one).
    form: Option<MapForm>,
    /// The "Preview selection" window.
    preview: Option<Box<preview::Preview>>,
    /// The open joined tables: several maps shown and edited as one.
    joined: joined::JoinedWindows,
    pub(crate) window_colour: crate::chrome::WindowColour,
    /// The "Print map" window, while it is open.
    print: Option<window::PrintAsk>,
    windows: Vec<MapWindow>,
    follow: follow::Follow,
    side_by_side: side_by_side::SideBySide,
    /// Read-only handles for open maps on other versions of this project.
    pub(crate) sibling_dialogs: Vec<SiblingDialog>,
    analyser: analysis::Session,
    /// Keyed by pack and map, independent of which windows are open.
    /// Reset along with the rest of the image state on a version switch.
    checkpoints: checkpoint::Checkpoints,
    batch: batch::Batch,
    pub(crate) checksum_registry: le_core::checksum::Registry,
    selection_tools: selection_tools::Tools,
    /// The map window that has the keyboard.
    focus: Option<u64>,
    /// A click on the agent review window takes keyboard focus, but leaves
    /// the last active table and its selection unchanged.
    last_table: Option<u64>,
    confirm_delete: Option<(String, String)>,
    /// List actions asked for where the project could not be changed (the hex
    /// view's menu, a map window); carried out with the map windows.
    pending: Vec<ListAction>,
    /// The name of the running extension's map detector, when a project is
    /// open and there is one: the list then offers "Find maps". Set by the app.
    pub detect_name: Option<&'static str>,
    /// Asked of the app by the sidebar, the manager and the forms; handled in the frame.
    pub(crate) requests: Requests<MapsRequest>,
    pub problem: Option<String>,
    /// Bumped whenever the maps change; the grid's bands follow it.
    generation: u64,
    bands_for: Option<(u64, u64, usize, crate::app::document::ImageSession)>,
    source_project: Option<String>,
    /// Window rectangles from the last frame, to tell a click outside them.
    rects: Vec<Rect>,
    /// Definition changes saved this frame, for the undo history (MAP-10).
    pub undo_steps: Vec<UndoStep>,
    /// A pack or folder being renamed in the list.
    renaming: Option<Renaming>,
    /// A pack waiting for "Delete" to be confirmed.
    confirm_pack_delete: Option<String>,
    /// The merge preview, while it is open.
    merging: Option<Merging>,
    /// A map list being imported.
    importing: Option<Importing>,
    /// Packs that were switched off when deleted: undo brings them back off.
    pub(crate) deleted_off: std::rc::Rc<std::cell::RefCell<std::collections::HashSet<String>>>,
    pub(crate) map_registry: le_services::ServiceRegistry,
    pub(crate) definition_job: crate::services::hosted_import::Import,
    /// Whether each map differs from the original, for (image revision, pack generation).
    changed_cache: ((u64, u64), std::collections::HashMap<crate::maps_ui::list::MapIndex, bool>),
    /// How the map window last used was laid out (table shown, graph, text
    /// size), for the next one opened; `None` until one was: the table with
    /// the 2D graph at the normal size.
    layout: Option<(bool, MapView, f32)>,
    /// Where each map's window last stood, to open it there again at that size.
    places: std::collections::HashMap<(String, String), Rect>,
    /// How each map's 3D view was left, once it was turned, zoomed or made
    /// taller by hand, to show the map that way again. Kept through a change
    /// of version or project: it is about the look alone.
    cameras: views::Cameras,
    /// Where the map window last used stands (left, top): a map that was not
    /// open before opens there. Kept between runs.
    pub window_pos: Option<[f32; 2]>,
    /// After defining a map, select the cells behind it for the next one.
    pub define_next: bool,
    /// The layout expected on the cells selected that way.
    next_map: Option<MapDef>,
    /// How the map window last used coloured its cells, for the next one opened.
    colours: window::CellColours,
    /// The map window last used had its description strip switched off, for
    /// the next one opened. Kept when another project or version is opened.
    description_hidden: bool,
    /// Counts the map windows opened, to key each one's place and size.
    serial: u64,
}

/// Merging one pack into another: the preview and its choices (DEF-4).
struct Merging {
    target: String,
    source: String,
    plan: Vec<crate::maps_ui::list::Incoming>,
    keep_source: bool,
}

/// A definition list waiting for whole-pack import or refresh.
struct Importing {
    file: String,
    /// The file on disk, kept in the project when its maps are imported.
    source: crate::services::hosted_import::Source,
    reviewed: bool,
    format: Option<String>,
    got: le_core::ltdef::Imported,
    /// Update this pack; `None` makes a new pack.
    update: Option<String>,
    name: String,
    /// For a definition file: how its target compares with this project's file.
    definition: Option<DefinitionRead>,
}

/// What reading a definition file (`.ltdef`) found out beyond its maps.
struct DefinitionRead {
    placement: le_core::ltdef::Placement,
    /// Things to tell the user (a file from a newer build).
    notes: Vec<String>,
    /// The target hash was verified against the chosen element.
    accepted: bool,
    /// How many byte checks the definition names; with none, a file that fits
    /// was matched by its length alone.
    checks: usize,
}

/// A definition change for the undo history: its label, the packs, and the pack
/// order before and after when it changed.
pub type UndoStep = (String, Vec<PackChange>, Option<(Vec<String>, Vec<String>)>);

/// A map's label: its name, with its ID after it when IDs are shown. A map
/// with no name shows its ID either way.
fn label_of(m: &MapDef, show_ids: bool) -> String {
    let (name, id) = (m.name.trim(), m.symbol.trim());
    if name.is_empty() {
        id.to_string()
    } else if show_ids && !id.is_empty() && id != name {
        format!("{name}  ({id})")
    } else {
        name.to_string()
    }
}

fn pack_order(project: &Project) -> Vec<String> {
    project.pack_list().map(|(p, _)| p.pack_id.clone()).collect()
}

/// What the list asks for; carried out after drawing, when nothing is borrowed.
enum ListAction {
    Define,
    Pick(String, String),
    Open(String, String),
    Delete(String, String),
    Props(String, String),
    Toggle(String, bool),
    Fold(String),
    NewPack,
    NewFolder(String, String),
    /// A folder beside the picked map, or in the first pack (made if there is none).
    NewFolderHere,
    StartRename(RenameTarget, String),
    CommitRename,
    CancelRename,
    DuplicatePack(String),
    /// Save a pack to a file: as CSV if true, else as a definition file (`.ltdef`).
    Export(String, bool),
    /// Open the pack in the Map manager.
    Manage(String),
    /// Save a copy of a map list file kept in the project.
    ExportKept(le_core::project::attachments::Attachment),
    /// Save these maps' values as CSV, as (pack, map).
    ExportValues(Vec<(String, String)>),
    DeletePack(String),
    /// Merge the first pack into the second.
    Merge(String, String),
    DeleteFolder(String, String),
    DuplicateMap(String, String),
    /// The same layout again right after this map (MAP-2).
    CopyNext(String, String),
    /// Open "Create several maps…" on this map.
    CreateRun(String, String),
    /// A command about naming rules, chosen on this pack.
    Labels(String, selection_tools::LabelCommand),
    Move {
        from: String,
        map: String,
        to: String,
        folder: String,
    },
    Copy {
        from: String,
        map: String,
        to: String,
        folder: String,
    },
    /// Put a pack at this place in the order.
    MovePack(String, usize),
    /// Confirm these potential maps of a pack.
    Confirm(String, Vec<String>),
    /// Hide source maps or dismiss potential maps until restored.
    Dismiss(String, Vec<String>),
    /// Bring these dismissed maps of a pack back.
    Restore(String, Vec<String>),
}

#[derive(Clone, PartialEq, Debug)]
enum RenameTarget {
    Pack(String),
    /// Pack ID and folder path.
    Folder(String, String),
}

struct Renaming {
    target: RenameTarget,
    text: String,
    /// Focus has been given to the field once.
    focused: bool,
}

/// What is carried while a map is dragged in the list.
struct DragMap {
    pack_id: String,
    map_id: String,
}

/// What is carried while a pack is dragged in the list.
struct DragPack(String);

/// Windows' icon font, for the list.
mod glyph {
    pub const PACK: char = '\u{E7B8}';
    pub const FOLDER: char = '\u{E8B7}';
    pub const FOLDER_OPEN: char = '\u{E838}';
    pub const NEW_FOLDER: char = '\u{E8F4}';
    pub const ADD: char = '\u{E710}';
    pub const TABLE: char = '\u{E80A}';
    pub const CURVE: char = '\u{E9D2}';
    pub const VALUE: char = '\u{E8EF}';
    pub const CHEVRON_RIGHT: char = '\u{E970}';
    pub const CHEVRON_DOWN: char = '\u{E96E}';
    pub const CHECK: char = '\u{E73E}';
    pub const SEARCH: char = '\u{E721}';
    pub const FILTER: char = '\u{E71C}';
    pub const CLEAR: char = '\u{E8BB}';
    /// "View by item type": a list.
    pub const BY_TYPE: char = '\u{EA37}';
    /// "Show IDs": the document glyph, as a label on each map.
    pub const ID: char = '\u{E8A5}';
    pub const DETECT: char = crate::chrome::icon::FIND_MAPS;
}

/// One open map.
struct MapWindow {
    window_colour: crate::chrome::WindowColour,
    /// Display-only measurement state. It never moves the editing cursor.
    analysis: analysis::MapAnalysis,
    flow: Option<flow::Flow>,
    units: units::Display,
    pack_id: String,
    map_id: String,
    open: bool,
    /// Manual display choices last for this window and this map only.
    show_override: Option<Show>,
    /// What a held peek key shows instead, for this frame only.
    peek: Option<Show>,
    /// (row, column) of the cursor cell, and of the other corner of the selection.
    cursor: (usize, usize),
    anchor: Option<(usize, usize)>,
    reveal_search_cursor: bool,
    /// Independent copy marks never expand the edit selection.
    copy_marks: std::collections::BTreeSet<(usize, usize)>,
    /// Cells picked one by one by the selection tools, and the form that picks them.
    select: table_edit::SelectState,
    op: EntryOp,
    entry: String,
    /// Bound while typing, before there is an edit proposal to validate.
    entry_target: Option<Box<table_edit::EntryTarget>>,
    /// A step by a lone sign, until the next key shows whether a number follows.
    sign: Option<table_edit::SignStep>,
    /// The entry was refused, or would clip and waits for a second Enter.
    note: Option<String>,
    confirm: Option<table_edit::HeldEdit>,
    /// Current project definitions and permissions, refreshed before the controls run.
    edit_generation: u64,
    axis_guard: Option<table_edit::AxisGuard>,
    writable: bool,
    focus_entry: bool,
    /// Properties or a potential map's Confirm or Dismiss was pressed.
    pub(super) requests: Requests<WindowRequest>,
    /// The graph shown: none (`Table`), 2D or 3D.
    view: MapView,
    /// The table is shown beside the graph (it always is when there is no graph).
    table: bool,
    /// The share of the room the table takes beside (or above) the graph, once
    /// the bar between them was dragged; `None`: what the table needs.
    split: Option<f32>,
    colours: window::CellColours,
    /// The description strip under the header.
    description: description::Strip,
    /// Keys the egui window. A new one when the window moves on to another
    /// map, so that it is sized for that map.
    serial: u64,
    /// A desktop map window keeps its identity and position through Previous/Next.
    native: Option<egui::ViewportId>,
    raise: bool,
    /// Where the window was last drawn.
    rect: Option<Rect>,
    /// Where to open, and at what size: where this map's window last stood, or
    /// where the window stood that moved on to this map.
    place: Option<Pos2>,
    size: Option<Vec2>,
    /// The table's text size, 1.0 = normal. Alt+wheel changes it.
    zoom: f32,
    /// Shift+wheel turned less than a notch so far (touchpads send small steps).
    wheel_part: f32,
    /// Until this time the wheel is the window's own, not the table's to scroll by.
    wheel_until: f64,
    /// Asked to show the previous (-1) or next (+1) map of the pack.
    step: i8,
    /// The 2D view draws rows over the X axis, or columns over the Y axis.
    along: Along,
    /// How the 3D view is turned, tilted, zoomed and how tall it is drawn.
    camera: views::Camera,
    /// The camera as last compared with `MapsUi::cameras`: a change since is
    /// the user's, and is kept for the map.
    camera_kept: views::Camera,
    surface: views::Surface,
    /// The point being dragged in the 2D view.
    dragging: Option<(usize, usize)>,
    /// A change that would clip some cells, waiting for "Apply anyway".
    pending: Option<table_edit::HeldEdit>,
    paste_review: Option<table_edit::PasteReview>,
    /// The next paste opens the paste special preview, if it arrives by this time.
    paste_special: Option<f64>,
    fill: Option<table_edit::FillPanel>,
    /// Value range for the cell colours, for (image revision, show).
    scale: Option<window::Scale>,
    /// A breakpoint being edited (MAP-8).
    axis_edit: Option<AxisEdit>,
    /// The 2D view shows only the selected rows (or columns), overlaid (MAP-3).
    overlay: bool,
    /// The row (or column) drawn dashed over the overlay to compare with.
    reference: Option<usize>,
    /// The resampling panel, while it is open (MAP-9).
    resample: Option<ResampleForm>,
    /// The bank group that keeps this map in step, if one does.
    in_step: table_edit::InStep,
    /// Whether a bank group holds this map, for "Group side by side".
    group_side: side_by_side::GroupAsk,
}

/// New breakpoints typed for resampling, and what they would give.
struct ResampleForm {
    move_point: Option<(maps::AxisDir, usize, String)>,
    /// A breakpoint giving up its slot to a new one. Takes the place of `x` and `y`.
    replace: Option<table_edit::ReplaceForm>,
    x: String,
    y: String,
    note: Option<String>,
}

/// Editing one breakpoint of a map's axis read from memory. The maps that read
/// the same bytes are listed before anything is written (MAP-8).
struct AxisEdit {
    dir: maps::AxisDir,
    index: usize,
    text: String,
    /// "Pack: map (X)" for every axis that reads this breakpoint's bytes.
    users: Vec<String>,
    document: crate::app::document::DocumentStamp,
    allow_unordered: bool,
    note: Option<String>,
    focus: bool,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum MapView {
    Table,
    Curve,
    Surface,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum EntryOp {
    Set,
    Add,
    Multiply,
    Percent,
    /// Round to this many decimals.
    Round,
    /// Clamp to a range typed as `min..max` (either side may be left out).
    Limit,
    /// Move the values along each stored run of the selection, typed as a
    /// number of cells (negative for back), with `w` to wrap round.
    Shift,
}

impl EntryOp {
    fn label(self) -> &'static str {
        match self {
            EntryOp::Set => "Set",
            EntryOp::Add => "Add",
            EntryOp::Multiply => "×",
            EntryOp::Percent => "%",
            EntryOp::Round => "Round",
            EntryOp::Limit => "Limit",
            EntryOp::Shift => "Shift",
        }
    }

    fn hint(self) -> &'static str {
        match self {
            EntryOp::Round => "decimals, Enter",
            EntryOp::Limit => "min..max, Enter",
            EntryOp::Shift => "cells, w wraps",
            _ => "value, Enter",
        }
    }

    fn tip(self) -> &'static str {
        match self {
            EntryOp::Set => "Set the selected cells to a value  (=, or type a number)",
            EntryOp::Add => "Add to the selected cells (a minus subtracts)",
            EntryOp::Multiply => "Multiply the selected cells  (*)",
            EntryOp::Percent => "Change the selected cells by a percentage  (%)",
            EntryOp::Round => "Round the selected cells to so many decimals  (R)",
            EntryOp::Limit => "Clamp the selected cells to a range, typed as 10..90, 10.. or ..90  (L)",
            EntryOp::Shift => {
                "Move the selected values along each row as stored, typed as 2 (on) or -2 (back); add w to wrap the ones pushed off round to the other end, else the end value repeats"
            }
        }
    }
}

impl MapWindow {
    fn new(pack_id: &str, map_id: &str) -> MapWindow {
        MapWindow {
            analysis: Default::default(),
            flow: None,
            units: Default::default(),
            pack_id: pack_id.into(),
            map_id: map_id.into(),
            open: true,
            show_override: None,
            peek: None,
            cursor: (0, 0),
            anchor: None,
            reveal_search_cursor: false,
            copy_marks: Default::default(),
            select: Default::default(),
            op: EntryOp::Set,
            entry: String::new(),
            entry_target: None,
            sign: None,
            note: None,
            confirm: None,
            edit_generation: 0,
            axis_guard: None,
            writable: true,
            focus_entry: false,
            requests: Requests::default(),
            view: MapView::Curve,
            table: true,
            split: None,
            colours: window::CellColours::default(),
            description: Default::default(),
            window_colour: Default::default(),
            serial: 0,
            native: None,
            raise: false,
            rect: None,
            place: None,
            size: None,
            zoom: 1.0,
            wheel_part: 0.0,
            wheel_until: 0.0,
            step: 0,
            along: Along::Rows,
            camera: views::Camera::default(),
            camera_kept: views::Camera::default(),
            surface: views::Surface::default(),
            dragging: None,
            pending: None,
            paste_review: None,
            paste_special: None,
            fill: None,
            scale: None,
            axis_edit: None,
            overlay: false,
            reference: None,
            resample: None,
            in_step: Default::default(),
            group_side: Default::default(),
        }
    }

    fn show(&self, map: &MapDef) -> Show {
        self.peek.or(self.show_override).unwrap_or(map.initial_show)
    }

    /// The selected cells, as (row, column) corners inclusive.
    fn corners(&self) -> maps::Corners {
        let a = self.anchor.unwrap_or(self.cursor);
        maps::Corners::new(maps::CellPos::new(a.0, a.1), maps::CellPos::new(self.cursor.0, self.cursor.1)).edges().corners()
    }

    /// The selected cells: those picked one by one when there are any, otherwise the block.
    fn selected(&self) -> impl Iterator<Item = (usize, usize)> + use<> {
        let picked: Vec<_> = self.picked().into_iter().flatten().copied().collect();
        let block = picked.is_empty().then(|| self.corners().edges());
        let block = block.into_iter().flat_map(|e| (e.top..=e.bottom).flat_map(move |r| (e.left..=e.right).map(move |c| (r, c))));
        block.chain(picked)
    }

    fn is_selected(&self, r: usize, c: usize) -> bool {
        if let Some(picked) = self.picked() {
            return picked.contains(&(r, c));
        }
        let maps::Edges { top: r0, left: c0, bottom: r1, right: c1 } = self.corners().edges();
        (r0..=r1).contains(&r) && (c0..=c1).contains(&c)
    }

    /// Show another map in this window: where it stands, laid out as it was,
    /// with nothing of the last map's selection, entry or notes. Its 3D view
    /// is as that map's was left; a map not set up yet is turned, tilted and
    /// as tall as this one.
    fn move_to(&mut self, map_id: &str, serial: u64, cameras: &views::Cameras) {
        let mut next = MapWindow::new(&self.pack_id, map_id);
        next.view = self.view;
        next.table = self.table;
        next.colours = self.colours;
        next.description.hidden = self.description.hidden;
        next.zoom = self.zoom;
        next.along = self.along;
        next.camera = cameras.of(&self.pack_id, map_id).unwrap_or_else(|| self.camera.carried());
        next.camera_kept = next.camera;
        next.surface.physical = self.surface.physical;
        next.serial = serial;
        next.native = self.native;
        next.place = self.rect.map(|r| r.min);
        *self = next;
    }
}

/// What the entry line asks for, as an edit op on the map's shown values.
pub fn entry_op(op: EntryOp, text: &str) -> Result<Op, String> {
    let t = text.trim().replace(',', ".");
    if t.is_empty() {
        return Err("type a value".into());
    }
    if op == EntryOp::Limit {
        let (a, b) = t
            .split_once("..")
            .or_else(|| t.split_once('…'))
            .or_else(|| t.split_once(';'))
            .or_else(|| t.trim().split_once(' '))
            .ok_or("type the range as min..max, min.. or ..max")?;
        let side = |s: &str| -> Result<Option<f64>, String> {
            let s = s.trim();
            if s.is_empty() {
                return Ok(None);
            }
            s.parse::<f64>().ok().filter(|v| v.is_finite()).map(Some).ok_or(format!("\"{s}\" is not a number"))
        };
        let (min, max) = (side(a)?, side(b)?);
        if min.is_none() && max.is_none() {
            return Err("give a lowest or a highest value".into());
        }
        if let (Some(a), Some(b)) = (min, max)
            && a > b
        {
            return Err(format!("{a} is above {b}"));
        }
        return Ok(Op::Limit { min, max });
    }
    if op == EntryOp::Shift {
        let (n, wrap) = match t.strip_suffix(['w', 'W']) {
            Some(n) => (n.trim(), true),
            None => (t.as_str(), false),
        };
        let by = n
            .strip_prefix('+')
            .unwrap_or(n)
            .parse::<i64>()
            .ok()
            .filter(|b| *b != 0)
            .ok_or_else(|| format!("\"{t}\": type how many cells to move, as 2 or -2, with w to wrap"))?;
        return Ok(Op::Shift { by, wrap });
    }
    if op == EntryOp::Round {
        return t
            .parse::<u8>()
            .ok()
            .filter(|d| *d <= 8)
            .map(Op::Round)
            .ok_or_else(|| format!("\"{t}\": type how many decimals to keep, 0 to 8"));
    }
    let v: f64 = t.parse().map_err(|_| format!("\"{t}\" is not a number"))?;
    if !v.is_finite() {
        return Err("not a number".into());
    }
    Ok(match op {
        EntryOp::Set => Op::Set(v),
        EntryOp::Add => Op::Add(v),
        EntryOp::Multiply => Op::Percent((v - 1.0) * 100.0),
        EntryOp::Percent => Op::Percent(v),
        EntryOp::Round | EntryOp::Limit | EntryOp::Shift => unreachable!(),
    })
}

/// Whether `map` passes the list's filter. Words are all required; a leading
/// `-` negates one. `16x12` matches a size, `0x1A2B` or `$1A2B` an address
/// inside the map, `value` / `curve` / `table` a shape, `folder:name` a folder,
/// `id:text` the ID alone and `name:text` the name alone;
/// plain words match the name, ID, description, unit, folder or a hex address fragment.
pub fn matches_filter(map: &MapDef, filter: &str) -> bool {
    filter.split_whitespace().all(|word| {
        let (negate, word) = match word.strip_prefix('-') {
            Some(w) if !w.is_empty() => (true, w),
            _ => (false, word),
        };
        let w = word.to_lowercase();
        let hex =
            w.strip_prefix("0x").or_else(|| w.strip_prefix('$')).filter(|h| !h.is_empty() && h.chars().all(|c| c.is_ascii_hexdigit()));
        let hit = if let Some(hex) = hex {
            u64::from_str_radix(hex, 16).is_ok_and(|a| map.contains_cell_byte(a as usize))
        } else if let Some((a, b)) = w.split_once(['x', '×']).filter(|(a, b)| a.parse::<u32>().is_ok() && b.parse::<u32>().is_ok()) {
            (a.parse::<u32>().ok(), b.parse::<u32>().ok()) == (Some(map.columns), Some(map.rows))
        } else if let Some(f) = w.strip_prefix("folder:") {
            map.folder.to_lowercase().contains(f)
        } else if let Some(id) = w.strip_prefix("id:") {
            map.symbol.to_lowercase().contains(id)
        } else if let Some(name) = w.strip_prefix("name:") {
            map.name.to_lowercase().contains(name)
        } else if w == "value" || w == "curve" || w == "table" {
            let shape = match map.shape() {
                Shape::Value => "value",
                Shape::Curve => "curve",
                Shape::Table => "table",
            };
            w == shape
        } else {
            map.name.to_lowercase().contains(&w)
                || map.symbol.to_lowercase().contains(&w)
                || map.description.to_lowercase().contains(&w)
                || map.unit.to_lowercase().contains(&w)
                || map.folder.to_lowercase().contains(&w)
                || (w.bytes().all(|b| b.is_ascii_hexdigit()) && format!("{:06x}", map.address).contains(&w))
        };
        hit != negate
    })
}

/// A pack can cover several memories. Arrows and keyboard navigation use the same subset.
fn neighbour(maps: &[MapDef], at: usize, step: i64) -> Option<&MapDef> {
    let here = maps.get(at)?;
    let same = |m: &&MapDef| m.element_id == here.element_id;
    if step < 0 { maps[..at].iter().rev().find(same) } else { maps[at + 1..].iter().find(same) }
}

impl MapsUi {
    pub(crate) fn has_pending_map_operation(&self) -> bool {
        self.batch.open()
            || self.selection_tools.open()
            || self.windows.iter().any(|win| {
                win.pending.is_some()
                    || win.confirm.is_some()
                    || win.axis_edit.is_some()
                    || win.paste_review.is_some()
                    || win.fill.is_some()
                    || win.resample.is_some()
            })
    }

    /// Drop only hosted work. Local forms and manually selected groups remain available.
    pub(crate) fn cancel_hosted(&mut self) {
        self.hosted = None;
        self.definition_job.cancel_hosted();
        if self.importing.as_ref().is_some_and(|i| i.source.account()) {
            self.importing = None;
        }
        self.batch.cancel_search();
    }

    pub(crate) fn has_pending_form(&self) -> bool {
        self.form.is_some() || self.renaming.is_some()
    }

    pub(crate) fn open_window_count(&self) -> usize {
        self.windows.iter().filter(|w| w.open).count()
    }

    pub fn with_ids(show_ids: bool, list_filter: crate::maps_ui::filter::Filter, view_by: crate::maps_ui::list::ViewBy) -> MapsUi {
        MapsUi { controls: MapListControls { show_ids, filters: list_filter, view_by, ..Default::default() }, ..MapsUi::new() }
    }

    pub fn new() -> MapsUi {
        MapsUi { show_list: true, ..MapsUi::default() }
    }

    /// A different project was opened: close its maps' windows.
    pub fn reset(&mut self) {
        // An open form, a worker result or a pending list action refers to
        // exactly one document. Preserve layout and the analyser window but
        // release every published snapshot before sharing a different image.
        self.analyser.close_maps();
        *self = Self {
            analyser: std::mem::take(&mut self.analyser),
            cameras: std::mem::take(&mut self.cameras),
            show_list: self.show_list,
            window_pos: self.window_pos,
            define_next: self.define_next,
            description_hidden: self.description_hidden,
            generation: self.generation.wrapping_add(1),
            ..Self::with_ids(self.controls.show_ids, self.controls.filters.clone(), self.controls.view_by)
        };
    }

    /// Open the define dialog on the hex view's selection.
    pub fn define_from(&mut self, grid: &HexGrid, project: Option<&Project>) {
        let Some(project) = project else {
            self.problem = Some("Maps are kept in a project: open or create one to define maps.".into());
            return;
        };
        let mut f = MapForm::from_grid(grid, &element_of(project));
        f.pack = default_pack(project).map(|p| p.pack_id.clone());
        f.select_next = self.define_next;
        if let Some(next) = &self.next_map
            && next.element_id == element_of(project)
            && next.cell_ranges() == grid.sel.cells
        {
            f.lay_out_as(next);
        }
        self.form = Some(f);
        self.focus = None;
    }

    /// Carry out a map command from the hex view's right-click menu.
    pub fn map_command(&mut self, cmd: crate::grid::MapCmd, project: &Project, pack_id: &str, map_id: &str) {
        if project.pack(pack_id).is_some_and(Pack::is_source) && matches!(cmd, crate::grid::MapCmd::Delete) {
            return;
        }
        match cmd {
            crate::grid::MapCmd::Open => self.open_window(pack_id, map_id),
            // The app lays the hex view out; the list picks the map.
            crate::grid::MapCmd::ShowAsMap => self.pick(project, pack_id, map_id),
            crate::grid::MapCmd::Properties => self.properties(project, pack_id, map_id),
            crate::grid::MapCmd::Delete => self.confirm_delete = Some((pack_id.to_string(), map_id.to_string())),
            crate::grid::MapCmd::Confirm => self.pending.push(ListAction::Confirm(pack_id.to_string(), vec![map_id.to_string()])),
            crate::grid::MapCmd::Dismiss => self.pending.push(ListAction::Dismiss(pack_id.to_string(), vec![map_id.to_string()])),
        }
    }

    /// Move a map's start or end ("Drag start", "Drag end" in the hex view): its values
    /// are now `start..end`. A curve changes its length; a table, its rows (or columns
    /// when stored by columns). The axes are left as they are.
    pub fn resize_map(&mut self, project: &mut Project, pack_id: &str, map_id: &str, start: usize, end: usize) {
        if self.shown_map(project, pack_id, map_id).is_none() {
            return;
        }
        let Some(mut pack) = project.pack(pack_id).filter(|p| !p.is_source()).cloned() else { return };
        let before = pack.clone();
        let Some(m) = pack.maps.iter_mut().find(|m| m.map_id == map_id) else { return };
        // Spare bytes follow every line but the last, so they are not values.
        let step = edge_step(m);
        let gap = step - (m.extent().len().saturating_sub(1) % step + 1);
        let lines = ((end - start + gap) / step) as u32;
        // A curve has one length to change; a table, the side its lines run down.
        if m.rows > 1 && (m.columns <= 1 || m.column_major == m.transpose) {
            m.rows = lines;
        } else {
            m.columns = lines;
        }
        m.address = start as u64;
        let text = format!("{} is now {} at {:X}", m.name, m.size_text(), start);
        let label = format!("resize {}", m.name);
        let after = pack.clone();
        match project.save_pack(pack) {
            Ok(()) => {
                self.generation += 1;
                self.problem = Some(text);
                self.record(label, Some(before), &after);
            }
            Err(e) => self.problem = Some(format!("map not changed: {e}")),
        }
    }

    /// Carry out a map dropped somewhere else in the hex view: move its
    /// definition there, or a copy of it. One undo step; no byte changes.
    pub(crate) fn move_map(&mut self, project: &mut Project, grid: &mut HexGrid, to: &crate::grid::map_drag::MapMove) {
        if !project.is_writable() || self.shown_map(project, &to.pack_id, &to.map_id).is_none() {
            return;
        }
        let Some(mut pack) = project.pack(&to.pack_id).filter(|p| !p.is_source()).cloned() else { return };
        let Some(i) = pack.maps.iter().position(|m| m.map_id == to.map_id) else { return };
        let old = &pack.maps[i];
        let len = grid.image.len();
        let new = match if to.copy { old.copied_by(to.by, len) } else { old.moved_by(to.by, len) } {
            Ok(new) => new,
            Err(e) => {
                self.problem = Some(format!("{} was left as it was: {e}", old.name));
                return;
            }
        };
        let label = format!("{} {} to {:X}", if to.copy { "duplicate" } else { "move" }, old.name, new.address);
        let mut done = format!("{} {} {:X}", new.name, if to.copy { "duplicated at" } else { "moved to" }, new.address);
        // Said, not refused: maps may share bytes on purpose, as the other map tools allow.
        {
            let others = || project.pack_list().filter(|(_, on)| *on).flat_map(|(p, _)| p.maps.iter());
            let found = le_core::maps::properties::Overlaps::new(others()).with(&new);
            if let Some((other, range)) = found.first() {
                let more = if found.len() > 1 { format!(" and {} more", found.len() - 1) } else { String::new() };
                done.push_str(&format!(". It now overlaps {}{more} at {:X}–{:X}", other.name, range.start, range.end - 1));
            }
            // Maps made as a run read one axis between them. Only this map's reading of it has moved.
            let dirs = [maps::AxisDir::X, maps::AxisDir::Y];
            let read_at = |m: &MapDef, dir: maps::AxisDir| match &(if dir == maps::AxisDir::X { &m.x_axis } else { &m.y_axis }).source {
                maps::AxisSource::Memory { address, .. } => Some(*address),
                _ => None,
            };
            let shared = dirs.into_iter().find_map(|dir| {
                let at = read_at(old, dir)?;
                let other = |m: &&MapDef| m.map_id != old.map_id && m.element_id == old.element_id;
                others().filter(other).find(|m| dirs.iter().any(|d| read_at(m, *d) == Some(at))).map(|m| (dir, m.name.clone()))
            });
            if let Some((dir, other)) = shared.filter(|_| !to.copy) {
                done.push_str(&format!(". Its {} axis was shared with {other}, which still reads it at the old place", dir.label()));
            }
        }
        let (cells, id) = (new.cell_ranges(), new.map_id.clone());
        if to.copy {
            pack.maps.insert(i + 1, new);
        } else {
            pack.maps[i] = new;
        }
        if self.change_packs(project, &label, vec![(to.pack_id.clone(), Some(pack))]) {
            grid.select_ranges(cells);
            self.pick(project, &to.pack_id, &id);
            grid.note = Some(done);
        } else {
            grid.note = Some("the map was left as it was: the change could not be saved".into());
        }
    }

    /// A map from a different memory can share the same offsets. Refuse
    /// before changing the grid selection, focus or properties preview.
    fn shown_map<'a>(&mut self, project: &'a Project, pack_id: &str, map_id: &str) -> Option<&'a MapDef> {
        let map = project.pack(pack_id)?.map(map_id)?;
        if map.element_id != project.active_element().element_id {
            self.problem = Some(format!("{} belongs to another element and cannot be edited in this view.", map.name));
            return None;
        }
        Some(map)
    }

    /// Open the properties of a map.
    fn properties(&mut self, project: &Project, pack_id: &str, map_id: &str) {
        if let Some(m) = self.shown_map(project, pack_id, map_id) {
            let mut f = MapForm::edit(m);
            f.pack = Some(pack_id.to_string());
            if project.pack(pack_id).is_some_and(Pack::is_source) {
                f.source = Some(props::SourceEdit::new(project, m));
            }
            f.tables =
                project.pack(pack_id).map(|p| p.value_tables.iter().map(|t| (t.id.clone(), t.name.clone())).collect()).unwrap_or_default();
            f.symbols = project
                .pack(pack_id)
                .map(|p| {
                    p.symbols.iter().map(|s| (s.id.clone(), format!("{} ({} {})", s.name, s.kind.label(), s.address_text()))).collect()
                })
                .unwrap_or_default();
            self.form = Some(f);
            self.focus = None;
        }
    }

    /// Keep the hex view's map bands in step with the enabled packs (and the
    /// map being defined, as a preview).
    pub(crate) fn sync_bands(&mut self, project: Option<&Project>, grid: &mut HexGrid) {
        // The map in the dialog is drawn on its own, over the selection (not as a band).
        // While a map edge is dragged in the hex view, that drag owns the preview.
        if grid.edge_drag.is_none() && grid.map_drag.is_none() {
            grid.map_preview = self.form.as_ref().and_then(|f| f.map().ok()).filter(|m| m.cells() > 0).map(|m| (m.extent(), m.line_step()));
        }
        let id = project.map(|p| p.manifest().project_id.as_str());
        if self.source_project.as_deref() != id {
            self.source_project = id.map(str::to_owned);
            self.controls.hidden_sources.clear();
            self.bands_for = None;
        }
        let key = (self.generation, project.map_or(0, Project::pack_generation), grid.element_index, grid.session);
        if self.bands_for.as_ref() == Some(&key) {
            return;
        }
        visible_map_bands(project, grid, self.controls.show_ids, |pack| {
            map_tree::visible(pack, &self.map_providers, &self.controls.hidden_sources)
        });
        self.checkpoints.retain(|(pack, id), point| project.and_then(|p| p.pack(pack)?.map(id)).is_some_and(|map| point.fits(map)));
        self.bands_for = Some(key);
    }

    /// Show a map found elsewhere (the find dialog): unfold its pack and
    /// folders in the list, pick it, select its values and open its window.
    pub fn reveal_map(&mut self, project: &Project, pack_id: &str, map_id: &str, grid: &mut HexGrid) {
        let Some(map) = self.shown_map(project, pack_id, map_id) else { return };
        self.show_list = true;
        self.unfold_pack(project, pack_id);
        let mut f = map.folder.trim_matches('/');
        while !f.is_empty() {
            self.folded.remove(&crate::maps_ui::list::folder_key(pack_id, f));
            f = crate::maps_ui::list::parent(f);
        }
        grid.select_ranges(map.cell_ranges());
        self.picked = Some((pack_id.to_string(), map_id.to_string()));
        self.open_window(pack_id, map_id);
    }

    /// Restoring one saved map supersedes any newer batch, even on a repeated pick.
    pub(crate) fn restore_pick(&mut self, project: &Project, pack_id: &str, map_id: &str) {
        self.batch.clear_selection();
        self.pick(project, pack_id, map_id);
    }

    /// Pick a map in the list (a click on its bytes in the hex view): unfold
    /// its pack and folders and scroll the list to it. Selects nothing.
    pub fn pick(&mut self, project: &Project, pack_id: &str, map_id: &str) {
        let Some(map) = self.shown_map(project, pack_id, map_id) else { return };
        if self.picked.as_ref().is_some_and(|(p, m)| p == pack_id && m == map_id) {
            return;
        }
        self.unfold_pack(project, pack_id);
        let mut f = map.folder.trim_matches('/');
        while !f.is_empty() {
            self.folded.remove(&crate::maps_ui::list::folder_key(pack_id, f));
            f = crate::maps_ui::list::parent(f);
        }
        self.picked = Some((pack_id.to_string(), map_id.to_string()));
        self.scroll_to_pick = true;
    }

    /// Report the actual table selection in logical, zero-based coordinates.
    /// A list pick alone does not imply that the whole map is selected.
    pub(crate) fn agent_selection(&self) -> Option<serde_json::Value> {
        let active = self.focus.or(self.last_table);
        if let Some(win) = self.windows.iter().find(|w| w.open && active == Some(w.serial)) {
            let maps::Edges { top: r0, left: c0, bottom: r1, right: c1 } = win.corners().edges();
            return Some(serde_json::json!({
                "pack": win.pack_id, "map": win.map_id,
                "rowStart": r0, "rowEnd": r1, "columnStart": c0, "columnEnd": c1,
            }));
        }
        self.picked.as_ref().map(|(pack, map)| serde_json::json!({"pack": pack, "map": map}))
    }

    pub(crate) fn open_map_ids(&self) -> Vec<(String, String)> {
        self.windows.iter().filter(|w| w.open).map(|w| (w.pack_id.clone(), w.map_id.clone())).collect()
    }

    /// The map picked in the list: (pack ID, map ID).
    pub fn picked(&self) -> Option<(&str, &str)> {
        self.picked.as_ref().map(|(p, m)| (p.as_str(), m.as_str()))
    }

    /// The packs and folders folded shut in the list (keys as [`crate::maps_ui::list::folder_key`]).
    pub fn folded(&self) -> &HashSet<String> {
        &self.folded
    }

    /// `p`, moved down and right until no open map window has its corner there.
    fn free_place(&self, mut p: Pos2) -> Pos2 {
        while self.windows.iter().any(|w| w.rect.map(|r| r.min).or(w.place).is_some_and(|at| (at - p).length() < 8.0)) {
            p += Vec2::splat(26.0);
        }
        p
    }

    pub fn open_window(&mut self, pack_id: &str, map_id: &str) {
        if let Some(win) = self.windows.iter_mut().find(|w| w.pack_id == pack_id && w.map_id == map_id) {
            win.raise = true;
            self.focus = Some(win.serial);
        } else {
            // Laid out as the last window used was.
            let mut win = MapWindow::new(pack_id, map_id);
            if let Some((table, view, zoom)) = self.layout {
                (win.table, win.view, win.zoom) = (table, view, zoom);
            }
            win.colours = self.colours;
            win.description.hidden = self.description_hidden;
            if let Some(camera) = self.cameras.of(pack_id, map_id) {
                (win.camera, win.camera_kept) = (camera, camera);
            }
            // Where this map's window last stood, at that size; a map not open
            // before, where the window last used stands, clear of the others.
            let known = self.places.get(&(win.pack_id.clone(), win.map_id.clone())).copied();
            win.size = known.map(|r| r.size());
            win.place = known.map(|r| r.min).or(self.window_pos.map(|[x, y]| Pos2::new(x, y))).map(|p| self.free_place(p));
            self.serial += 1;
            win.serial = self.serial;
            self.focus = Some(win.serial);
            self.windows.push(win);
        }
    }

    pub(crate) fn reveal_search_cell(&mut self, project: &Project, pack: &str, id: &str, cell: (usize, usize)) {
        self.show_list = true;
        self.pick(project, pack, id);
        self.open_window(pack, id);
        if let Some(win) = self.windows.iter_mut().find(|w| w.pack_id == pack && w.map_id == id) {
            win.open = true;
            win.table = true;
            win.cursor = cell;
            win.anchor = None;
            win.analysis.follow = false;
            win.reveal_search_cursor = true;
        }
    }

    /// The define dialog, the delete confirmation and the map windows.
    pub fn windows(&mut self, ctx: &egui::Context, project: Option<&mut Project>, grid: &mut HexGrid) {
        if let Some(p) = project.as_deref() {
            self.summary_window(ctx, p, grid);
        }
        self.preview_window(ctx, project.as_deref(), grid);
        let Some(project) = project else {
            self.definition_job = Default::default();
            self.importing = None;
            self.windows.clear();
            self.joined = Default::default();
            self.checkpoints.clear();
            self.batch = batch::Batch::default();
            self.form = None;
            grid.keys_elsewhere = false;
            return;
        };
        // Native windows receive their own input. Embedded windows share the hex view's keyboard.
        let native = !ctx.embed_viewports();
        if native {
            self.focus = None;
        } else if ctx.input(|i| i.pointer.primary_pressed()) {
            let pos = ctx.input(|i| i.pointer.interact_pos());
            if pos.is_some_and(|p| !self.rects.iter().any(|r| r.contains(p))) {
                self.focus = None;
            }
        }
        self.rects.clear();
        if grid.picked_map != self.picked {
            grid.picked_map.clone_from(&self.picked);
        }
        if let Some(to) = grid.moved_map.take() {
            self.move_map(project, grid, &to);
        }
        self.hidden_cache.flags.load(project);
        self.patches_window(ctx, project, grid);
        self.manager_window(ctx, project, grid);
        self.form_window(ctx, project, grid);
        self.delete_window(ctx, project);
        self.pack_delete_window(ctx, project);
        self.poll_conversion(ctx, project);
        self.import_window(ctx, project);
        self.merge_window(ctx, project);

        self.follow_cursor(project, grid);
        self.sync_analyser(project, &grid.image);
        let mut windows = std::mem::take(&mut self.windows);
        if !windows.is_empty() {
            self.selection_tools.reload_groups(project);
        }
        // Borrow the project while drawing. Only a breakpoint editor needs
        // to enumerate the other maps that share its axis.
        let element = &project.active_element().element_id;
        // The window draws its own header, so its frame has no margin.
        let frame = egui::Frame::window(&ctx.global_style()).inner_margin(0);
        for win in &mut windows {
            if !win.open {
                continue;
            }
            let Some(pack) = project.pack(&win.pack_id) else {
                win.open = false;
                continue;
            };
            let Some(at) = pack.maps.iter().position(|m| m.map_id == win.map_id) else {
                win.open = false;
                continue;
            };
            let map = &pack.maps[at];
            if &map.element_id != element {
                self.problem = Some(format!("{} belongs to another element and cannot be edited in this view.", map.name));
                win.open = false;
                continue;
            }
            let name = |step| neighbour(&pack.maps, at, step).map(|m| m.name.clone());
            let flag = self.hidden_cache.flags.of(&win.pack_id, &win.map_id);
            let near = window::Neighbours { previous: name(-1), next: name(1), inputs: pack.input_lines(map), flag };
            win.in_step.refresh(&self.selection_tools, project, pack, map);
            win.group_side.member = self.selection_tools.in_group(&win.pack_id, &win.map_id);
            win.window_colour = self.window_colour;
            if native {
                let following = self.follow.serial == Some(win.serial);
                if native::show(ctx, map, win, grid, project, &near, &mut self.checkpoints, following) {
                    self.focus = Some(win.serial);
                }
                continue;
            }
            let focused = self.focus == Some(win.serial);
            let single = map.cells() == 1;
            let mut w =
                egui::Window::new(&map.name).id(egui::Id::unique(("map", win.serial))).title_bar(false).frame(frame).resizable(!single);
            w = if single {
                w.default_width(window::single_width(ctx, map))
            } else {
                w.default_size(win.size.unwrap_or_else(|| window::default_size(ctx, map, win, &grid.image))).min_size([420.0, 250.0])
            };
            if let Some(place) = win.place {
                w = w.default_pos(place);
            }
            let shown = w.show(ctx, |ui| window::map_window(ui, map, win, grid, focused, project, &near, &mut self.checkpoints));
            if let Some(r) = shown {
                let rect = r.response.rect;
                self.rects.push(rect);
                if win.rect != Some(rect) {
                    win.rect = Some(rect);
                    self.places.insert((win.pack_id.clone(), win.map_id.clone()), rect);
                }
                if r.response.clicked() || r.inner.is_some_and(|took| took) {
                    self.focus = Some(win.serial);
                }
            }
        }
        // A 3D view turned, zoomed or made taller by hand is its map's own from then on.
        for w in &mut windows {
            if w.camera != w.camera_kept {
                w.camera_kept = w.camera;
                self.cameras.keep(&w.pack_id, &w.map_id, w.camera);
            }
        }
        let wanted = windows.iter_mut().find(|w| w.requests.is_pending(|r| *r == WindowRequest::Properties)).map(|w| {
            w.requests.cancel(&WindowRequest::Properties);
            (w.pack_id.clone(), w.map_id.clone())
        });
        if let Some((p, m)) = wanted {
            if native {
                // The definition form lives with the project's map manager.
                ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
                ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
            }
            self.properties(project, &p, &m);
        }
        description::open_on_comment(&mut windows, self.form.as_mut());
        for w in windows.iter_mut() {
            if let Some(WindowRequest::Check { confirm }) = w.requests.take_if(|r| matches!(r, WindowRequest::Check { .. })) {
                if native && confirm && project.pack(&w.pack_id).is_some_and(Pack::is_source) {
                    ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
                    ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
                }
                let ids = vec![w.map_id.clone()];
                self.pending.push(if confirm {
                    ListAction::Confirm(w.pack_id.clone(), ids)
                } else {
                    ListAction::Dismiss(w.pack_id.clone(), ids)
                });
            }
        }
        self.window_flags(&mut windows, project);
        // The header's arrows and PgUp/PgDn: on to the pack's previous or next map.
        let open_ids: Vec<_> = windows.iter().filter(|w| w.open).map(|w| (w.pack_id.clone(), w.map_id.clone())).collect();
        let mut moved = None;
        for win in &mut windows {
            let step = std::mem::take(&mut win.step) as i64;
            if step != 0 && self.follow.serial == Some(win.serial) {
                self.follow = Default::default();
            }
            let Some(pack) = project.pack(&win.pack_id).filter(|_| step != 0) else { continue };
            let Some(at) = pack.maps.iter().position(|m| m.map_id == win.map_id) else { continue };
            let Some(next) = neighbour(&pack.maps, at, step) else { continue };
            if !open_ids.iter().any(|(p, m)| p == &win.pack_id && m == &next.map_id) {
                self.serial += 1;
                win.move_to(&next.map_id, self.serial, &self.cameras);
            }
            // A map that has its own window already is brought forward instead.
            moved = Some((win.pack_id.clone(), next.map_id.clone()));
        }
        if let Some((pack_id, map_id)) = moved {
            if let Some(target) = windows.iter_mut().find(|w| w.pack_id == pack_id && w.map_id == map_id) {
                target.raise = true;
                self.focus = Some(target.serial);
            }
            self.pick(project, &pack_id, &map_id);
        }
        // The next window opens laid out as the one in use.
        if let Some(w) = windows.iter().find(|w| self.focus == Some(w.serial)) {
            self.last_table = self.focus;
            self.layout = Some((w.table, w.view, w.zoom));
            self.colours = w.colours;
            self.description_hidden = w.description.hidden;
            // Not while it is being dragged: this is written to the settings.
            // A native window's rectangle is its own content, not a place on screen.
            if let Some(r) = w.rect.filter(|_| !native && !ctx.input(|i| i.pointer.any_down())) {
                self.window_pos = Some([r.left().round(), r.top().round()]);
            }
        }
        if native && windows.iter().any(|w| !w.open) {
            // A native close is received inside the map's viewport pass.
            // Run its parent again to retire it and refresh all open-map lists.
            ctx.request_repaint();
        }
        windows.retain(|w| w.open);
        if self.focus.is_some_and(|f| !windows.iter().any(|w| w.serial == f)) {
            self.focus = None;
        }
        self.windows = windows;
        self.side_by_side_window(ctx, project, grid);
        self.check_and_next(project, grid);
        self.print_window(ctx, project, grid);
        self.analyser_actions(ctx);
        self.measurement_review(ctx, project, grid);
        for action in std::mem::take(&mut self.pending) {
            self.list_action(action, project, grid);
        }
        self.transpose_asked(project, grid);
        self.selection_windows(ctx, project, grid);
        self.joined_windows(ctx, project, grid);
        self.batch.window(ctx, project, grid, &self.checksum_registry, self.hosted.as_ref());
        grid.keys_elsewhere = (!native && self.focus.is_some())
            || self.joined.has_keys()
            || self.batch.open()
            || self.selection_tools.open()
            || self.side_by_side.has_keys();
        self.sync_bands(Some(project), grid);
    }

    fn form_window(&mut self, ctx: &egui::Context, project: &mut Project, grid: &mut HexGrid) {
        let Some(form) = &mut self.form else { return };
        let others: Vec<_> = project.pack_list().flat_map(|(p, _)| p.maps.iter().map(move |m| (p.name.as_str(), m))).collect();
        let (default, name) =
            if form.source.is_some() { (save_destination(project), MY_MAPS) } else { (default_pack(project), DEFAULT_PACK_NAME) };
        let default = default.map(|p| &p.pack_id);
        let mut user_packs: Vec<_> = personal_packs(project)
            .map(|p| (p.pack_id.clone(), if default == Some(&p.pack_id) { name.to_owned() } else { p.name.clone() }))
            .collect();
        user_packs.sort_by_key(|(id, _)| Some(id) != default);
        let pack = form.pack.as_ref().and_then(|id| project.pack(id));
        // Never save or hide an unseen revision after a resync.
        if let Some(source) = &mut form.source {
            if pack.filter(|p| p.is_source()).and_then(|p| p.map(&source.original.map_id)) != Some(&source.original) {
                self.form = None;
                self.problem = Some("The source map changed. Reopen its properties to review the latest definition.".into());
                return;
            }
            source.refresh(project);
            if source.destination.is_none() {
                source.destination = default.cloned();
            }
        } else if form.editing.is_some() && pack.is_none_or(Pack::is_source) {
            self.form = None;
            return;
        }
        let (outcome, rect) = form.show(ctx, grid, &others, &user_packs, DEFAULT_PACK_NAME, project.is_writable());
        self.rects.extend(rect);
        if form.editing.is_none() {
            self.define_next = form.select_next;
        }
        if std::mem::take(&mut form.recognise) {
            if self.detect_name.is_some() && project.is_writable() {
                self.requests.request(MapsRequest::CursorScan);
            } else {
                form.error = Some("Online recognition needs an available account extension and a writable project.".into());
            }
        }
        match outcome {
            crate::maps_ui::props::Outcome::Open => {}
            crate::maps_ui::props::Outcome::Cancel => self.form = None,
            crate::maps_ui::props::Outcome::HideSource => {
                let Some(pack_id) = form.pack.clone() else { return };
                let map_id = form.base.map_id.clone();
                self.set_source_hidden(project, &pack_id, &[map_id], true);
            }
            crate::maps_ui::props::Outcome::Save { map, .. } if form.source.is_some() => {
                if let Err(error) = self.save_source_edit(project, map)
                    && let Some(form) = &mut self.form
                {
                    form.error = Some(error);
                }
            }
            crate::maps_ui::props::Outcome::Save { map: mut m, copy_to_default } => {
                let editing = form.editing.is_some();
                let source = form.pack.as_ref().and_then(|id| project.pack(id));
                if editing && source.and_then(|p| p.map(&m.map_id)).is_none() {
                    form.error = Some("The original map is no longer available. Reopen its properties.".into());
                    return;
                }
                let target = if copy_to_default { default_pack(project) } else { source };
                let mut pack = target.cloned().unwrap_or_else(|| Pack::new(DEFAULT_PACK_NAME, Origin::User));
                if copy_to_default {
                    let Some(source) = source.filter(|p| !p.is_source() && p.map(&m.map_id).is_some_and(|m| m.potential)) else {
                        form.error = Some("The detected map changed. Reopen its properties.".into());
                        return;
                    };
                    let key = m.find_key();
                    if m.evidence.as_ref().is_some_and(|e| e.conflict) && !m.comment.contains("Recognition review — ") {
                        form.error = Some("Choose the definition in Map manager → Copy to… first.".into());
                        return;
                    }
                    if let Some(existing) = pack.maps.iter().find(|other| other.find_key() == key) {
                        form.error = Some(format!(
                            "“{}” already contains “{}” at {:08X} with this size and storage.",
                            pack.name, existing.name, m.address
                        ));
                        return;
                    }
                    m = manager::copy::personal_map(source, &mut pack, m, "");
                }
                let verb = if copy_to_default {
                    "add to default pack"
                } else if editing {
                    "change"
                } else {
                    "define"
                };
                let label = format!("{verb} {}", m.name);
                let (pack_id, map_id) = (pack.pack_id.clone(), m.map_id.clone());
                match pack.maps.iter_mut().find(|x| x.map_id == m.map_id) {
                    Some(slot) => *slot = m,
                    None => pack.maps.push(m),
                }
                if self.change_packs(project, &label, vec![(pack_id.clone(), Some(pack))]) {
                    self.form = None;
                    if !editing || copy_to_default {
                        self.pick(project, &pack_id, &map_id);
                        if !editing && self.define_next {
                            self.select_behind(project, grid, &pack_id, &map_id);
                        } else {
                            self.open_window(&pack_id, &map_id);
                        }
                    }
                } else if let Some(form) = &mut self.form {
                    form.error = self.problem.take();
                }
            }
        }
    }
}

impl MapsUi {
    /// Select the cells right behind a map just defined, as many as it has,
    /// so the next one can be defined on them.
    fn select_behind(&mut self, project: &Project, grid: &mut HexGrid, pack_id: &str, map_id: &str) {
        let Some(map) = project.pack(pack_id).and_then(|p| p.map(map_id)) else { return };
        let next = map.next_copy();
        if next.validate(grid.image.len()).is_err() {
            self.problem = Some(format!("{} is defined. No room for another map like it before the end of the file.", map.name));
            return;
        }
        grid.select_ranges(next.cell_ranges());
        grid.note = Some(format!("{} is defined; the cells behind it are selected for the next map", map.name));
        self.next_map = Some(next);
    }
}

fn element_of(project: &Project) -> String {
    project.active_element().element_id.clone()
}

/// The Hex and Calculated columns of the item summary: the stored and shown
/// value of a constant or flag; a table's size and value range.
fn summary_values(m: &MapDef, image: &le_core::Image, kind: crate::maps_ui::list::ItemKind) -> (String, String) {
    match kind {
        crate::maps_ui::list::ItemKind::Flag => match m.raw_at(image, 0, 0) {
            Some(raw) => (
                format!("(flag {})", m.bits.map(|b| b.label()).unwrap_or_default()),
                if raw != 0 { "Set".into() } else { "Not set".into() },
            ),
            None => ("—".into(), "—".into()),
        },
        crate::maps_ui::list::ItemKind::Constant => match m.raw_at(image, 0, 0) {
            Some(raw) => (format!("{raw:0w$X}", w = m.width() * 2), format!("{} {}", m.format_value(raw), m.unit).trim().to_string()),
            None => ("—".into(), "—".into()),
        },
        crate::maps_ui::list::ItemKind::Table => {
            let vals: Vec<f64> = (0..m.rows as usize)
                .flat_map(|r| (0..m.columns as usize).map(move |c| (r, c)))
                .filter_map(|(r, c)| m.value_at(image, r, c))
                .collect();
            let lo = vals.iter().copied().fold(f64::INFINITY, f64::min);
            let hi = vals.iter().copied().fold(f64::NEG_INFINITY, f64::max);
            let range = if vals.is_empty() {
                "—".to_string()
            } else {
                format!("{} … {} {}", trim_num(lo), trim_num(hi), m.unit).trim().to_string()
            };
            (format!("({})", m.size_text()), range)
        }
    }
}

fn trim_num(v: f64) -> String {
    if v.fract() == 0.0 || v.abs() >= 1000.0 {
        format!("{v:.0}")
    } else {
        format!("{v:.3}").trim_end_matches('0').trim_end_matches('.').to_string()
    }
}

/// The shown values a constant's slider runs over: its bounds when set,
/// otherwise everything the cell or bit field holds. None for floating point
/// without bounds.
fn single_range(map: &MapDef) -> Option<(f64, f64)> {
    // A formula need not be steady, so its ends say nothing about its range.
    if map.formula.is_some() {
        return map.bounds.min.zip(map.bounds.max);
    }
    let (raw_lo, raw_hi): (u32, u32) = match map.bits {
        Some(b) => (0, b.low_mask()),
        None if map.storage.is_float() => return map.bounds.min.zip(map.bounds.max),
        None => {
            let bits = map.width() as u32 * 8;
            let all = if bits >= 32 { u32::MAX } else { (1u32 << bits) - 1 };
            if map.signed { (1u32 << (bits - 1), (1u32 << (bits - 1)) - 1) } else { (0, all) }
        }
    };
    let (a, b) = (map.value_of(raw_lo), map.value_of(raw_hi));
    let (mut lo, mut hi) = (a.min(b), a.max(b));
    if let Some(m) = map.bounds.min {
        lo = lo.max(m);
    }
    if let Some(m) = map.bounds.max {
        hi = hi.min(m);
    }
    (lo.is_finite() && hi.is_finite() && hi > lo).then_some((lo, hi))
}

/// Cell background from low to high, in the value colours of the colour set
/// in use, faint enough for text on top.
pub fn heat(t: f32, dark: bool) -> Color32 {
    crate::theme::colours().value_tint(t, dark)
}

#[cfg(test)]
mod tests;
#[cfg(test)]
pub(crate) use tests::two_elements;
