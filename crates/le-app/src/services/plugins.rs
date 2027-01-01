//! The Plugins window (SPEC3 EXT-2, EXT-3, Appendix B).
//!
//! It lists the plugins in the user's plugins folder with the capabilities
//! each requires, lets the user enable or disable the entire plugin,
//! runs a plugin command on the file or the selection, and previews what
//! the plugin proposes. Nothing changes until the user applies it:
//!
//! - edits become one [`le_core::edit::Proposal`], committed through
//!   [`HexGrid::commit`] as one undo step, exactly like an edit made by hand;
//! - proposed maps go into a pack the plugin owns, as one undo step (the app
//!   saves the pack and records the step, as for any definition change).
//!
//! Plugins run on a background thread under the host's limits. While the
//! editor is locked the app calls [`PluginsWindow::lock`]: nothing starts and
//! a running call stops (EXT-7).
//!
//! Find maps runs enabled providers on an explicit request and offers validated definitions
//! to their source packs as one undo step. The separate plugin command
//! form still previews edits. Native detectors run outside the sandbox.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::sync::mpsc::{Receiver, TryRecvError, channel};
use std::sync::{Arc, OnceLock};

mod account;
mod approval;
mod browser;
mod catalog;
mod connections;
mod module;
pub(crate) mod review_scan;

use browser::Page;
#[cfg(test)]
pub(crate) use catalog::Indicator;
pub(crate) use catalog::{PluginKey, PluginTile, ToolRibbon};
mod detection;
mod document;
mod preview;
mod saved_dtc;
use document::{PluginDocument, RunSource};
#[cfg(test)]
use preview::Decision;
mod discovery;
mod execution;
#[path = "plugins/detection/table.rs"]
pub(crate) mod map_table;

pub(crate) use execution::CommandKey;
use execution::{Request, Worker};
mod manager;
mod packages;

use crate::app::background::Background;
use crate::app::document::DocumentStamp;
use manager::PluginManager;

use eframe::egui::{self, RichText};
use le_core::Image;
use le_core::edit::{PackChange, Proposal};
use le_core::maps::{MapDef, Pack};
use le_core::project::Project;
use le_ext::proposals::Gone;
use le_ext::{
    Capability, Command, Ecu, Environment, Found, Grants, Host, Kind, Limits, Loaded, MapRef, Param, RunInput, RunOutput, Status,
};
use le_services::ServiceRegistry;
use le_services::detect::{DetectInput, DetectOutput, DetectorInfo, EcuFacts, MapDetector, ProposedAxis, ProposedMap, Storage};
use le_services::provide::Unavailable;
use serde::{Deserialize, Serialize};

use crate::grid::HexGrid;

/// At most this many patches and maps are listed in the preview.
const PREVIEW_ROWS: usize = 12;
/// The console keeps this many lines.
const CONSOLE_LINES: usize = 500;

/// Where the plugins folder is: `plugins.json` in the settings folder. With no
/// entry, the folder is `plugins` in the settings folder.
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct PluginSettings {
    pub folder: Option<PathBuf>,
    /// A removed bundled plugin must stay removed across restarts.
    #[serde(skip_serializing_if = "BTreeSet::is_empty")]
    pub offered: BTreeSet<String>,
    /// Last exact editor-supplied connection recognised on disk, keyed by id.
    /// This authorises migration of a data file only. Consent is separate.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub bundled_hashes: BTreeMap<String, String>,
}

/// The format number of the per-user `plugins.json`. Its own number, not the
/// project's. A file with no number or an older one is not read, as one that is
/// damaged; a newer one is read for the folder it names and copied aside once
/// as `plugins.json.newer-<n>.bak` before this build overwrites it, and one
/// that cannot be read as `plugins.json.unreadable-<hash>.bak`
/// (`le_core::userfile`). A bump means that older choices are lost; update
/// `docs/PROJECT-FORMAT.md` ("Format versions").
pub const PLUGINS_VERSION: u32 = 1;

impl PluginSettings {
    /// Unreadable or missing: the defaults.
    pub fn load(file: &Path) -> Self {
        Self::load_known(file).unwrap_or_default()
    }

    /// The settings, or the defaults when there is no file. `None` when a file
    /// is there but cannot be read: which bundled plugins the user removed is
    /// then unknown, so none may be installed again on the strength of it.
    pub fn load_known(file: &Path) -> Option<Self> {
        match le_core::project::fsio::read_bounded(file, le_core::limits::MAX_SMALL_FILE_BYTES) {
            Ok(bytes) => Self::parse(&bytes),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Some(Self::default()),
            Err(_) => None,
        }
    }

    /// The settings in `bytes`. An older file is not read.
    fn parse(bytes: &[u8]) -> Option<Self> {
        if !matches!(le_core::userfile::stamp(bytes), le_core::userfile::Stamp::Version(v) if v >= PLUGINS_VERSION) {
            return None;
        }
        serde_json::from_slice(bytes).ok()
    }

    /// Write with `schemaVersion`; a newer file already there, or one that
    /// cannot be read, is copied aside once first, and if that fails nothing
    /// is written.
    pub fn save(&self, file: &Path) -> std::io::Result<()> {
        le_core::userfile::before_overwrite_checked(file, PLUGINS_VERSION, |b| Self::parse(b).is_some())?;
        let value = le_core::userfile::stamped(serde_json::to_value(self).expect("settings serialise"), PLUGINS_VERSION);
        le_core::project::fsio::atomic_write(file, &serde_json::to_vec_pretty(&value).expect("settings serialise"))
    }
}

/// Map definitions the user accepted, for the app to save into the plugin's
/// pack and record as one undo step.
#[derive(Debug)]
pub struct Definitions {
    pub label: String,
    pub changes: Vec<PackChange>,
}

struct Running {
    rx: Background<Result<RunOutput, String>>,
    worker: Worker,
    label: String,
    plugin_id: String,
    plugin_name: String,
    command: Command,
    source: RunSource,
    maps: Vec<MapRef>,
}

struct Preview {
    label: String,
    plugin_id: String,
    plugin_name: String,
    command: Command,
    /// The file the maps were found in.
    element: String,
    source: RunSource,
    edit: Option<Result<Proposal, String>>,
    maps: Vec<MapDef>,
    /// Proposed maps that do not fit the file, with the reason.
    bad: Vec<String>,
    stats: String,
    row_choices: BTreeSet<String>,
    review_generation: Option<u64>,
}

pub struct PluginsWindow {
    pub open: bool,
    manager: PluginManager,
    seen_generation: u64,
    package: Option<packages::Action>,
    picked: usize,
    forms: account::Forms,
    page: Page,
    search: String,
    reveal: bool,
    select_after_scan: Option<(u64, String)>,
    command: String,
    params: BTreeMap<String, String>,
    document: PluginDocument,
    /// Notices about the plugin folder, accounts and grants are window-local.
    note: Option<(bool, String)>,
    /// The running extension's map detector, if it offers one.
    detector: Option<Arc<dyn MapDetector>>,
    /// The detector's parameters as typed in its form.
    detector_params: BTreeMap<String, String>,
    /// The editor is locked (set by [`lock`](Self::lock), cleared when the window is shown again).
    locked: bool,
    /// The extensions offered to this run (empty, and not shown, in the open build).
    pub extensions: crate::services::extensions::Registry,
}

impl Default for PluginsWindow {
    fn default() -> Self {
        let config = crate::app::settings::config_dir();
        let settings_file = config.as_ref().map(|d| d.join("plugins.json"));
        let settings: PluginSettings = settings_file.as_deref().map(PluginSettings::load).unwrap_or_default();
        let folder =
            settings.folder.or_else(|| config.as_ref().map(|d| le_ext::default_plugins_dir(d))).unwrap_or_else(|| PathBuf::from("plugins"));
        Self::with_paths(folder, settings_file, config.map(|d| d.join("plugin-grants.json")), Limits::default())
    }
}

impl PluginsWindow {
    /// Window-local controls only. A secondary viewport borrows the desktop
    /// manager while rendering. Never read a second copy of the user's grants.
    pub(crate) fn detached() -> Self {
        let mut window = Self::with_paths(PathBuf::new(), None, None, Limits::default());
        window.manager.scanned = true;
        window
    }

    /// A window over `folder`, keeping the folder choice in `settings_file` and
    /// the grants in `grants_file` (`None`: not kept).
    pub fn with_paths(folder: PathBuf, settings_file: Option<PathBuf>, grants_file: Option<PathBuf>, limits: Limits) -> Self {
        let grants = grants_file.as_deref().map(Grants::load).unwrap_or_default();
        PluginsWindow {
            open: false,
            manager: PluginManager::new(folder, settings_file, grants_file, limits, grants),
            seen_generation: 0,
            package: None,
            picked: 0,
            forms: Default::default(),
            page: Page::Auto,
            search: String::new(),
            reveal: false,
            select_after_scan: None,
            command: String::new(),
            params: BTreeMap::new(),
            document: PluginDocument::default(),
            note: None,
            detector: None,
            detector_params: BTreeMap::new(),
            locked: false,
            extensions: Default::default(),
        }
    }

    /// The detector the running extension offers, set every frame by the app
    /// (`None` while there is none, or while the extension covers the editor).
    /// A different detector gets a fresh parameter form with its defaults.
    pub fn set_detector(&mut self, detector: Option<Arc<dyn MapDetector>>) {
        let id = |d: &Option<Arc<dyn MapDetector>>| d.as_ref().map(|d| d.info().id);
        if id(&detector) != id(&self.detector) {
            self.document.discard_manual(None);
            self.detector_params = detector.as_ref().map(|d| default_params(&d.info())).unwrap_or_default();
        }
        self.detector = detector;
    }

    /// The name of the detector the map list's Detect button runs, if there is one.
    pub fn detector_name(&self) -> Option<&'static str> {
        self.detector.as_ref().map(|d| d.info().name)
    }

    /// Exercise the individual provider preview in Manage plugins.
    #[cfg(test)]
    pub fn detect_maps(&mut self, ctx: &egui::Context, grid: &HexGrid, project: Option<&Project>) {
        let Some(detector) = self.detector.clone() else { return };
        self.open = true;
        let params = default_params(&detector.info());
        self.start_detector(ctx, grid, project, detector, params, false);
    }

    /// One entry per ready service or granted detector command. Discovery
    /// never runs a provider or grants an installed plugin permissions.
    pub fn detect_options(&self) -> Vec<DetectOption> {
        let providers = self.providers();
        let mut options: Vec<_> = self
            .manager
            .services
            .ready_detectors()
            .ready
            .into_iter()
            .map(|(info, d)| {
                let detector = d.info();
                DetectOption {
                    label: providers.described(detector.name, &info),
                    name: detector.name.to_owned(),
                    id: info.id,
                    pack: d.pack_title().map(str::to_owned).unwrap_or_else(|| Pack::scan_name(detector.pack).into_owned()),
                    identification: d.requires_identification(),
                    online: d.uses_network(),
                    selection: d.supports_selection(),
                    command: None,
                }
            })
            .collect();
        options.extend(self.manager.scan_commands());
        options
    }

    pub fn can_detect(&self) -> bool {
        !self.manager.services.ready_detectors().ready.is_empty() || self.manager.has_scan_command()
    }

    /// Structural scan has something to offer: a native provider that takes a
    /// selection, or a ready plugin detector command.
    pub(crate) fn can_configure_scan(&self) -> bool {
        self.manager.has_scan_command()
            || self.manager.services.ready_detectors().ready.iter().any(|(_, d)| d.supports_selection() && !d.requires_identification())
    }

    /// A manual detector, plugin command or dedicated map search is running.
    pub fn is_running(&self) -> bool {
        self.document.is_running()
    }

    #[cfg(test)]
    fn start_detector(
        &mut self,
        ctx: &egui::Context,
        grid: &HexGrid,
        project: Option<&Project>,
        detector: Arc<dyn MapDetector>,
        params: BTreeMap<String, String>,
        on_selection: bool,
    ) {
        if self.is_running() || self.locked {
            return;
        }
        let result = self.manager.detector_run(ctx, grid, project, detector, params, on_selection);
        self.document.begin(result, on_selection);
    }

    /// Move only the file's plugin work when a Workspace wizard finishes.
    /// The account, discovery, grants and management page stay in Workspace.
    pub(crate) fn move_document_to(&mut self, editor: &mut Self) {
        editor.document = std::mem::take(&mut self.document);
        editor.seen_generation = self.seen_generation;
    }

    /// Drop any reference to the previous project, including late replies.
    pub(crate) fn discard_document(&mut self) {
        self.document = PluginDocument::default();
    }

    /// Detach every receiver before the host is unlocked on a subsequent frame.
    pub fn lock(&mut self) {
        self.reset_forms();
        self.locked = true;
        let stopped = self.is_running();
        self.discard_document();
        if stopped {
            self.document.note = Some((false, "Stopped because the editor locked.".into()));
        }
        self.lock_account();
        if let Some(h) = self.manager.host.get() {
            h.set_locked(true);
        }
    }

    pub fn toggle(&mut self) {
        self.open = !self.open;
        if !self.open {
            self.reset_forms();
        }
        if self.open && !self.manager.scanned {
            self.rescan();
        }
    }

    fn pick(&mut self, i: usize) {
        self.reset_forms();
        self.picked = i;
        self.params.clear();
        self.command.clear();
        let Some(f) = self.manager.found.get(i) else { return };
        let Ok(m) = &f.manifest else { return };
        if let Some(c) = m.commands.first() {
            self.select_command(c.id.clone());
        }
    }

    fn select_command(&mut self, id: String) {
        self.params.clear();
        if let Some(Ok(m)) = self.manager.found.get(self.picked).map(|f| &f.manifest)
            && let Some(c) = m.command(&id)
        {
            for p in &c.params {
                self.params.insert(p.id.clone(), p.default.clone());
            }
        }
        self.command = id;
    }

    pub(crate) fn offer_notices(&mut self, ui: &mut egui::Ui) {
        self.document.scan_notice(ui);
    }

    /// Capture the current form.
    fn start(&mut self, ctx: &egui::Context, grid: &HexGrid, project: Option<&Project>) {
        if self.is_running() || self.locked {
            return;
        }
        let Some(found) = self.manager.found.get(self.picked) else { return };
        let key = CommandKey::new(found, &self.command);
        let selection = self.document.on_selection;
        let request = Request::Manual { params: &self.params, on_selection: selection };
        let result = self.manager.launch(ctx, &key, request, grid, project);
        self.document.begin(result, selection);
    }

    fn poll(&mut self, grid: &HexGrid, project: Option<&Project>) {
        if self.document.poll(&self.manager, grid, project) {
            self.reveal = true;
        }
    }

    /// Draw the window. Returns map definitions the user accepted, for the app
    /// to save and record. Edits the user applies are committed to `grid` here.
    pub fn show(
        &mut self,
        ctx: &egui::Context,
        grid: &mut HexGrid,
        mut project: Option<&mut Project>,
        account: Option<&mut crate::services::extensions::Guarded>,
    ) -> Option<Definitions> {
        if self.locked {
            return None;
        }
        self.poll(grid, project.as_deref());
        let combined = account
            .as_deref()
            .filter(|a| self.document.scan.is_some() && a.online())
            .map(|a| a.services())
            .filter(|s| s.identification_detector_id().is_some());
        if let Some(changes) = self.document.detection_window(&self.manager, ctx, grid, project.as_deref_mut(), combined) {
            return Some(changes);
        }
        self.document.saved_table_window(ctx, grid, project.as_deref());
        self.show_window(ctx, Some(grid), project.as_deref(), account)
    }

    pub(crate) fn show_management(&mut self, ctx: &egui::Context, account: Option<&mut crate::services::extensions::Guarded>) {
        self.show_window(ctx, None, None, account);
    }

    /// Every provider of every kind: built in, from extensions and from plugins,
    /// with its state, and the services that were left out and why.
    fn providers_ui(&self, ui: &mut egui::Ui) {
        let providers = self.providers();
        let lines = providers.lines();
        if lines.is_empty() && self.manager.services_left_out.is_empty() {
            return;
        }
        crate::kit::section(ui, "Service providers", |ui| {
            ui.label(RichText::new("Every service the editor can use, from built-ins, extensions and plugins. A service that is not ready is not used until it is.").small().weak());
            let mut last = None;
            for l in &lines {
                if last != Some(l.kind) {
                    ui.label(RichText::new(format!("{}  (used in: {})", l.kind.title(), l.kind.used_by())).strong());
                    last = Some(l.kind);
                }
                let state = match l.state.message() {
                    None => l.state.label().to_string(),
                    Some(why) => format!("{}: {why}", l.state.label()),
                };
                ui.label(format!("{}, contract {}, {state}", providers.described(&l.info.name, &l.info), l.info.contract));
            }
            for u in &self.manager.services_left_out {
                ui.label(RichText::new(providers.left_out_text(u)).small());
            }
        });
        ui.separator();
    }

    fn detector_ui(&mut self, ui: &mut egui::Ui, grid: &HexGrid, project: Option<&Project>) {
        if self.document.running.as_ref().is_some_and(Running::is_native) && ui.button("Stop").clicked() {
            self.document.stop();
        }
        if ui
            .add_enabled(
                !self.is_running() && self.can_detect() && project.is_some_and(Project::is_writable),
                egui::Button::new("Find maps…"),
            )
            .clicked()
        {
            self.want_detect(ui.ctx(), grid, project);
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct DetectOption {
    id: String,
    pub label: String,
    name: String,
    online: bool,
    command: Option<CommandKey>,
    pack: String,
    identification: bool,
    selection: bool,
}

/// The detector's parameters with their defaults.
fn default_params(info: &DetectorInfo) -> BTreeMap<String, String> {
    info.params.iter().map(|p| (p.id.to_string(), p.default.to_string())).collect()
}

/// A detector as the command the preview and the pack update know a plugin's by.
fn detector_command(info: &DetectorInfo) -> Command {
    Command {
        id: "detect".into(),
        title: "Detect maps".into(),
        kind: Kind::Detector,
        description: String::new(),
        params: info.params.iter().map(|p| Param { id: p.id.into(), label: p.label.into(), default: p.default.into() }).collect(),
        pack: Some(info.pack.into()),
    }
}

fn facts_of(ecu: &Ecu) -> EcuFacts {
    EcuFacts { maker: ecu.maker.clone(), model: ecu.model.clone(), processor: ecu.processor.clone(), byte_order: ecu.byte_order.clone() }
}

fn data_mode(s: Storage) -> le_core::DataMode {
    use le_core::DataMode as D;
    match s {
        Storage::U8 => D::U8,
        Storage::U16HiLo => D::U16HiLo,
        Storage::U16LoHi => D::U16LoHi,
        Storage::U32HiLo => D::U32HiLo,
        Storage::U32LoHi => D::U32LoHi,
        Storage::F32HiLo => D::F32HiLo,
        Storage::F32LoHi => D::F32LoHi,
    }
}

fn new_axis(a: &ProposedAxis) -> le_ext::NewAxis {
    le_ext::NewAxis {
        address: a.address,
        storage: data_mode(a.storage),
        signed: a.signed,
        factor: a.factor,
        offset: a.offset,
        name: a.name.clone(),
        unit: a.unit.clone(),
    }
}

fn new_map(m: &ProposedMap) -> le_ext::NewMap {
    le_ext::NewMap {
        name: m.name.clone(),
        address: m.address,
        columns: m.columns,
        rows: m.rows,
        storage: data_mode(m.storage),
        rows_reversed: m.rows_reversed,
        confidence: None,
        signed: m.signed,
        factor: m.factor,
        offset: m.offset,
        unit: m.unit.clone(),
        symbol: m.symbol.clone(),
        description: m.description.clone(),
        folder: m.folder.clone(),
        x_axis: m.x_axis.as_ref().map(new_axis),
        y_axis: m.y_axis.as_ref().map(new_axis),
        column_major: m.column_major,
    }
}

/// A detector's answer as the output of a plugin run, so that it goes through
/// the same preview and pack update.
fn run_output(out: DetectOutput, elapsed: std::time::Duration) -> RunOutput {
    let mut run = RunOutput { log: out.log, elapsed, ..RunOutput::default() };
    for (index, mut map) in out.maps.into_iter().enumerate() {
        if let Some(evidence) = map.evidence.take() {
            run.evidence.insert(index, evidence);
        }
        let constants = [&mut map.x_axis, &mut map.y_axis].map(|axis| axis.as_mut().and_then(|a| a.fixed_values.take()));
        if constants.iter().any(Option::is_some) {
            run.fixed_axes.insert(index, constants);
        }
        run.maps.push(new_map(&map));
    }
    run
}

/// What the project's details say about its ECU, for a plugin run: the
/// maker, model and processor identification filled in (or the user typed),
/// and the byte order of the CPU profile.
fn ecu_of(project: &Project) -> Ecu {
    use le_core::index::keys;
    let props = &project.manifest().properties;
    let get = |k: &str| props.get(k).map(|v| v.trim().to_string()).filter(|v| !v.is_empty());
    Ecu {
        maker: get(keys::ECU_MAKER),
        model: get(keys::ECU_MODEL),
        processor: get(keys::PROCESSOR),
        byte_order: crate::services::ident::profile_hilo(project).map(|big| if big { "big" } else { "little" }.to_string()),
    }
}

/// The maps of the open element from the enabled packs, and which one the
/// cursor is in.
fn open_maps(grid: &HexGrid, project: Option<&Project>) -> (Vec<MapRef>, Option<usize>) {
    let Some(project) = project else { return (Vec::new(), None) };
    let element = project.active_element().element_id.clone();
    let maps: Vec<MapRef> = project
        .pack_list()
        .filter(|(_, on)| *on)
        .flat_map(|(pack, _)| {
            pack.maps.iter().filter(|m| m.element_id == element).map(|m| MapRef {
                pack_id: pack.pack_id.clone(),
                pack_name: pack.name.clone(),
                def: m.clone(),
            })
        })
        .collect();
    let at = grid.map_at(grid.cursor);
    let selected = at.and_then(|l| maps.iter().position(|m| m.pack_id == l.pack_id && m.def.map_id == l.map_id)).or_else(|| {
        // No band drawn (the map list may be closed): the first map holding the cursor.
        maps.iter().position(|m| m.def.cell_ranges().iter().any(|r| r.contains(&grid.cursor)))
    });
    (maps, selected)
}

#[cfg(test)]
mod tests;
