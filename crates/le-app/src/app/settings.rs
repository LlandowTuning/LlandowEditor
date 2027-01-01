//! The user's settings: projects folder, browser layout, theme and colours,
//! keys, the defaults for new projects, and the session to reopen. One small
//! JSON file in the per-user configuration folder. Losing it only loses these
//! choices.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard, PoisonError};

use le_core::index::{Column, ColumnFilter};
use serde::{Deserialize, Serialize};

/// Said once on the start screen when the settings file could not be read.
pub const UNREADABLE_NOTE: &str =
    "Your saved settings could not be read, so the defaults are in use. A copy of the old file is kept in the settings folder.";

/// Said once for a run of failed saves, followed by why.
pub const UNSAVED_NOTE: &str =
    "Your settings could not be saved, so changes to preferences, recent projects and keys may be lost when the editor closes.";

/// How the saves of the settings file are going, so that a run of failures is
/// told once. It is about the file and not about one set of settings, so it is
/// kept here and not in [`Settings`].
#[derive(Default)]
struct Saves {
    /// Why the last save failed; `None` when it worked.
    error: Option<String>,
    /// The user has been told about this run of failures.
    told: bool,
}

impl Saves {
    fn save(&mut self, settings: &Settings, dir: &Path) {
        match std::fs::create_dir_all(dir).and_then(|()| settings.save_to(&dir.join("settings.json"))) {
            Ok(()) => *self = Saves::default(),
            Err(e) => self.error = Some(e.to_string()),
        }
    }

    /// What to tell the user, the first time it is asked in a run of failures.
    fn note(&mut self) -> Option<String> {
        let error = self.error.as_ref().filter(|_| !self.told)?;
        self.told = true;
        Some(format!("{UNSAVED_NOTE} ({error})"))
    }
}

static SAVES: Mutex<Saves> = Mutex::new(Saves { error: None, told: false });

fn saves() -> MutexGuard<'static, Saves> {
    // Nothing can be left half done in there, so a poisoned lock is still good.
    SAVES.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The note about settings that could not be saved, when it is still to be said.
pub fn take_save_note() -> Option<String> {
    saves().note()
}

/// How many projects the recent list keeps.
pub const RECENT: usize = 10;

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct Settings {
    /// The projects root the browser indexes (UX-11).
    pub projects_root: Option<PathBuf>,
    /// Browser columns in display order, with whether each is shown. A
    /// column this build does not know is dropped, not an error.
    #[serde(deserialize_with = "lenient::list")]
    pub columns: Vec<(Column, bool)>,
    #[serde(deserialize_with = "lenient::option")]
    pub sort: Option<Column>,
    /// The project list's column filters, kept between runs.
    #[serde(deserialize_with = "lenient::list")]
    pub list_filters: Vec<ColumnFilter>,
    /// How the project list shows sizes, headers and empty cells.
    #[serde(deserialize_with = "lenient::value")]
    pub list_options: crate::browser::ListOptions,
    pub descending: bool,
    /// The hex view and plot colours the user has set (SPEC3 §5.9); the rest
    /// come from the theme. A bad entry is dropped.
    pub colours: crate::theme::UserColours,
    /// Light, dark or high contrast (SPEC3 UX-4).
    pub theme: crate::theme::ThemeKind,
    /// Body text size in points.
    pub font_size: f32,
    /// The hex view's zoom when a project opens, 1.0 = normal.
    pub zoom: f32,
    /// How a project that has no saved view is first shown: cell width in
    /// bytes, floating point, and Motorola (HiLo) byte order.
    pub new_width: usize,
    pub new_float: bool,
    pub new_hilo: bool,
    /// `+`/`-` and `Ctrl++`/`Ctrl+-` step by these.
    pub step: i64,
    pub big_step: i64,
    /// Keys changed from the defaults: action name → keys (see `keymap`).
    pub keys: BTreeMap<String, Vec<String>>,
    /// The project open when the app last closed, and where the cursor was.
    pub last_project: Option<PathBuf>,
    pub last_version: Option<String>,
    pub last_element: Option<String>,
    /// Reopen an editor at launch alongside Workspace.
    pub restore_last: bool,
    /// Skip the welcome screen on startup. Help can still open it.
    #[serde(deserialize_with = "lenient::value")]
    pub hide_welcome: bool,
    pub last_cursor: usize,
    /// Projects opened lately, newest first, at most [`RECENT`].
    pub recent: Vec<PathBuf>,
    /// The Overview window is open.
    pub overview_open: bool,
    /// Bytes per pixel in the Overview window; `None` fits the file to the window.
    pub overview_bytes_per_px: Option<usize>,
    /// The data inspector panel is shown.
    pub data_inspector_open: bool,
    /// The History window is open.
    pub history_open: bool,
    /// The shortest run the Text strings window lists.
    pub text_min_length: usize,
    /// What the hex view shades or fades in its cells.
    #[serde(deserialize_with = "lenient::value")]
    pub hex_shading: crate::grid::HexShading,
    /// Check the checksum blocks again by themselves when the edits have stopped.
    pub checksum_auto_check: bool,
    /// How the compare workspace was last laid out.
    pub compare: CompareLayout,
    /// The compare window of two linked projects: its layout.
    pub compare_window: CompareLayout,
    /// Send crash reports without asking first. Off: ask after each crash.
    #[serde(rename = "sendCrashReportsWithFingerprint")]
    pub send_crash_reports: bool,
    /// Opt-in counts of installations and opens. Independent of crash reports.
    pub share_usage: bool,
    /// Show map IDs beside their names.
    pub map_ids: bool,
    /// The map list's filter buttons.
    pub map_filter: crate::maps_ui::filter::Filter,
    /// The map list arranged by folders or by item type.
    pub map_view_by: crate::maps_ui::list::ViewBy,
    /// Personal map tags and choice of view for each ECU family.
    #[serde(deserialize_with = "lenient::value")]
    pub(crate) map_preferences: crate::maps_ui::MapPreferences,
    /// Where the map window last used stood (left, top), for the next one opened.
    pub map_window_pos: Option<[f32; 2]>,
    /// After defining a map, select the space behind it for the next one.
    pub map_define_next: bool,
    /// First, previous, next and last difference stop only at differences from
    /// the Original, not from a chosen reference.
    #[serde(deserialize_with = "lenient::value")]
    pub diff_steps_original_only: bool,
    /// After a project is made from a file, look in the library for projects
    /// with the same or nearly the same file and offer their maps.
    pub offer_similar_maps: bool,
    /// A folder of the user's own definition files (`.ltdef`), looked through
    /// for definitions made for a project's file. None: the feature is off.
    pub definitions_folder: Option<PathBuf>,
    /// Spare the processor: fewer frames a second and no animation.
    pub low_performance: LowPerformance,
    /// The template of the file name a single export suggests (`crate::project::export_name`).
    #[serde(deserialize_with = "lenient::value")]
    pub export_name: String,
    /// Where the main window stood when the editor last closed.
    #[serde(deserialize_with = "lenient::option")]
    pub window: Option<WindowPlace>,
    /// The newest version of the editor started on this computer, for the
    /// notice after an update (`crate::whats_new`).
    #[serde(deserialize_with = "lenient::option")]
    pub(crate) last_seen_version: Option<String>,
    /// The backup of the whole projects folder: where to, how often, and how
    /// the last one went. Unreadable, it is the default: no backups.
    #[serde(deserialize_with = "lenient::value")]
    pub backup: crate::backup_ui::BackupSettings,
    /// The proxy the editor's own requests use. It belongs to this PC.
    /// Unreadable, it is the default: the system setting.
    #[serde(deserialize_with = "lenient::value")]
    pub proxy: crate::proxy::ProxySetting,
    /// A settings file was there but could not be read at this start, so the
    /// defaults are in use: the start screen says so once. Never saved.
    #[serde(skip)]
    pub(crate) unreadable_now: bool,
}

/// The main window's place on the desktop, in points.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct WindowPlace {
    /// Left and top; `None` when only the maximised state is known.
    pub pos: Option<[f32; 2]>,
    /// Width and height when not maximised.
    pub size: [f32; 2],
    pub maximized: bool,
    /// Screen pixels to a point where it stood, to find that screen again.
    pub scale: f32,
}

impl Default for WindowPlace {
    fn default() -> Self {
        WindowPlace { pos: None, size: WindowPlace::SIZE, maximized: false, scale: 1.0 }
    }
}

impl WindowPlace {
    /// The size of a window that has no place yet.
    pub const SIZE: [f32; 2] = [1280.0, 800.0];

    /// The size to open with: the kept one, unless it is not a usable size.
    pub fn open_size(&self) -> [f32; 2] {
        let ok = |v: f32, least: f32| v.is_finite() && (least..=20_000.0).contains(&v);
        if ok(self.size[0], 640.0) && ok(self.size[1], 360.0) { self.size } else { Self::SIZE }
    }

    /// The middle of the window's title bar in screen pixels, when its position is known and sane.
    pub fn title_bar_px(&self) -> Option<[i32; 2]> {
        let [x, y] = self.pos?;
        let scale = if self.scale.is_finite() && (0.5..=8.0).contains(&self.scale) { self.scale } else { 1.0 };
        let ok = x.is_finite() && y.is_finite() && x.abs() < 100_000.0 && y.abs() < 100_000.0;
        ok.then(|| [((x + self.open_size()[0] / 2.0) * scale) as i32, ((y + 15.0) * scale) as i32])
    }
}

/// When the editor runs in low performance mode.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, Default, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum LowPerformance {
    On,
    Off,
    /// On when the editor draws in software. Anything unknown reads as this.
    #[default]
    #[serde(other)]
    Auto,
}

impl LowPerformance {
    pub const ALL: [LowPerformance; 3] = [LowPerformance::Auto, LowPerformance::On, LowPerformance::Off];

    pub fn label(self) -> &'static str {
        match self {
            LowPerformance::Auto => "Automatic",
            LowPerformance::On => "On",
            LowPerformance::Off => "Off",
        }
    }

    /// Whether the mode is on, given whether the editor draws in software.
    pub fn is_on(self, software: bool) -> bool {
        match self {
            LowPerformance::Auto => software,
            LowPerformance::On => true,
            LowPerformance::Off => false,
        }
    }
}

/// What a compare pane shows.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, Default, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum PaneView {
    Hex,
    Plot,
    /// A 2D strip above the hex view. Anything unknown reads as this.
    #[default]
    #[serde(other)]
    Both,
}

/// The compare workspace's layout, kept between comparisons.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct CompareLayout {
    /// The panes side by side rather than one above the other.
    pub side_by_side: bool,
    /// Side A's pane and side B's.
    pub views: [PaneView; 2],
    /// Height of the 2D strip above each hex view, in points.
    pub strip_height: [f32; 2],
    /// Browse maps on the left of the comparison window.
    pub map_list: bool,
    /// Show the file-wide location strip and map overlays on each side.
    pub map_locations: [bool; 2],
    /// Each side's map names are drawn in its hex view and 2D view.
    pub map_names: [bool; 2],
    /// A line above each 2D view marks the visible hex range.
    pub hex_area: bool,
    /// Only the ribbon's tabs show.
    pub ribbon_collapsed: bool,
}

impl Default for CompareLayout {
    fn default() -> Self {
        Self {
            side_by_side: false,
            views: [PaneView::Both; 2],
            strip_height: [140.0; 2],
            map_list: false,
            map_locations: [true; 2],
            map_names: [true; 2],
            hex_area: true,
            ribbon_collapsed: false,
        }
    }
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            projects_root: None,
            columns: Vec::new(),
            sort: None,
            list_filters: Vec::new(),
            list_options: Default::default(),
            descending: false,
            colours: Default::default(),
            overview_open: false,
            overview_bytes_per_px: None,
            data_inspector_open: false,
            history_open: false,
            hex_shading: Default::default(),
            checksum_auto_check: true,
            theme: Default::default(),
            font_size: crate::theme::BODY_SIZE,
            zoom: 1.0,
            new_width: 1,
            new_float: false,
            new_hilo: true,
            step: crate::keymap::STEP,
            big_step: crate::keymap::BIG_STEP,
            keys: BTreeMap::new(),
            last_project: None,
            last_version: None,
            last_element: None,
            restore_last: false,
            hide_welcome: false,
            last_cursor: 0,
            recent: Vec::new(),
            text_min_length: le_core::strings::DEFAULT_TEXT_RUN,
            compare: Default::default(),
            compare_window: Default::default(),
            send_crash_reports: false,
            share_usage: false,
            map_ids: false,
            map_filter: crate::maps_ui::filter::Filter::default(),
            map_view_by: crate::maps_ui::list::ViewBy::Folders,
            map_preferences: Default::default(),
            map_window_pos: None,
            map_define_next: false,
            diff_steps_original_only: false,
            offer_similar_maps: true,
            definitions_folder: None,
            low_performance: LowPerformance::Auto,
            export_name: crate::project::export_name::DEFAULT.into(),
            window: None,
            last_seen_version: None,
            backup: Default::default(),
            proxy: Default::default(),
            unreadable_now: false,
        }
    }
}

/// Readers that drop what they cannot read rather than failing the whole
/// settings file, so settings saved by a newer build still load.
mod lenient {
    use serde::Deserialize;
    use serde::de::{DeserializeOwned, Deserializer};
    use serde_json::Value;

    /// The items that read; the rest are skipped.
    pub fn list<'de, D: Deserializer<'de>, T: DeserializeOwned>(d: D) -> Result<Vec<T>, D::Error> {
        Ok(match Value::deserialize(d)? {
            Value::Array(items) => items.into_iter().filter_map(|i| serde_json::from_value(i).ok()).collect(),
            _ => Vec::new(),
        })
    }

    /// `None` when it does not read.
    pub fn option<'de, D: Deserializer<'de>, T: DeserializeOwned>(d: D) -> Result<Option<T>, D::Error> {
        Ok(serde_json::from_value(Value::deserialize(d)?).ok().flatten())
    }

    /// The default when it does not read.
    pub fn value<'de, D: Deserializer<'de>, T: DeserializeOwned + Default>(d: D) -> Result<T, D::Error> {
        Ok(serde_json::from_value(Value::deserialize(d)?).unwrap_or_default())
    }
}

/// `%APPDATA%\LlandowEditor` on Windows, `~/Library/Application
/// Support/LlandowEditor` on macOS, `$XDG_CONFIG_HOME/llandoweditor`
/// (or `~/.config/…`) elsewhere.
pub fn config_dir() -> Option<PathBuf> {
    le_files::config_dir_named("LlandowEditor", "llandoweditor")
}

/// Reuse project preferences, but never send reports or pending ECU files
/// from another environment when a test build signs in.
pub fn service_data_dir() -> Option<PathBuf> {
    config_dir().map(|dir| if cfg!(feature = "test-services") { dir.join("test-services") } else { dir })
}

/// Where the index for `root` is cached. Local to this machine (on Windows
/// under `%LOCALAPPDATA%`), one file per root.
pub fn index_file(root: &Path) -> Option<PathBuf> {
    let base = if cfg!(windows) {
        std::env::var_os("LOCALAPPDATA").filter(|v| !v.is_empty()).map(|p| PathBuf::from(p).join("LlandowEditor"))
    } else {
        config_dir()
    }?;
    let id = &le_core::project::fsio::sha256_hex(root.to_string_lossy().as_bytes())[..16];
    Some(base.join("index").join(format!("{id}.json")))
}

/// The format number of the per-user `settings.json`. Its own number, not the
/// project's. A file with no number or an older one is not read, as one that is
/// damaged; a newer one is read as far as it is understood and copied aside
/// once as `settings.json.newer-<n>.bak` before this build overwrites it, and
/// one that cannot be read is copied aside as `settings.json.unreadable-<hash>.bak`
/// (`le_core::userfile`). A bump means that older settings are lost; update
/// `docs/PROJECT-FORMAT.md` ("Format versions").
pub const SETTINGS_VERSION: u32 = 1;

impl Settings {
    /// No settings file is the defaults. One that is there but cannot be opened
    /// is unreadable settings.
    pub fn load() -> Self {
        let Some(file) = config_dir().map(|d| d.join("settings.json")) else { return Self::default() };
        match std::fs::read(file) {
            Ok(bytes) => Self::from_bytes(&bytes),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Self::default(),
            Err(_) => Self::unreadable(),
        }
    }

    /// The defaults, marked so the start screen can say the saved ones were lost.
    fn unreadable() -> Self {
        Settings { unreadable_now: true, ..Self::default() }
    }

    /// Settings that are damaged or of an older version are the defaults. Keys
    /// this build does not know are ignored.
    pub fn from_bytes(bytes: &[u8]) -> Self {
        let Some(mut s) = Self::parse(bytes) else { return Self::unreadable() };
        s.tidy();
        s
    }

    /// The settings in `bytes`, when this build reads them.
    fn parse(bytes: &[u8]) -> Option<Self> {
        if !matches!(le_core::userfile::stamp(bytes), le_core::userfile::Stamp::Version(v) if v >= SETTINGS_VERSION) {
            return None;
        }
        serde_json::from_slice(bytes).ok()
    }

    /// Hand-edited values brought back within sense.
    fn tidy(&mut self) {
        let d = Settings::default();
        if !(self.font_size.is_finite() && (9.0..=24.0).contains(&self.font_size)) {
            self.font_size = d.font_size;
        }
        if !(self.zoom.is_finite() && (crate::grid::ZOOM_MIN..=crate::grid::ZOOM_MAX).contains(&self.zoom)) {
            self.zoom = d.zoom;
        }
        if ![1, 2, 4].contains(&self.new_width) {
            self.new_width = d.new_width;
        }
        if self.step <= 0 {
            self.step = d.step;
        }
        if self.big_step <= 0 {
            self.big_step = d.big_step;
        }
        if crate::project::export_name::examples(&self.export_name).is_err() {
            self.export_name = d.export_name;
        }
        self.recent.truncate(RECENT);
        self.proxy.tidy();
    }

    /// The hex view's data mode for a project with no saved view.
    pub fn new_mode(&self) -> le_core::DataMode {
        le_core::DataMode::of(self.new_width, self.new_float, self.new_hilo)
    }

    /// The keys in use: the defaults, the user's changes, and the step sizes.
    pub fn keymap(&self) -> crate::keymap::Keymap {
        let mut map = crate::keymap::Keymap::with_overrides(&self.keys);
        map.step = self.step;
        map.big_step = self.big_step;
        map
    }

    /// A project was opened: it goes to the top of the recent list and is the
    /// one to reopen next time.
    pub fn opened(&mut self, root: &Path) {
        if self.last_project.as_deref() != Some(root) {
            self.last_element = None;
            self.last_cursor = 0;
        }
        self.last_project = Some(root.to_path_buf());
        self.recent.retain(|p| p != root);
        self.recent.insert(0, root.to_path_buf());
        self.recent.truncate(RECENT);
    }

    /// Forget recent projects whose folder has gone. True if any went.
    pub fn prune_recent(&mut self) -> bool {
        let before = self.recent.len();
        self.recent.retain(|p| p.is_dir());
        if self.last_project.as_ref().is_some_and(|p| !p.is_dir()) {
            self.last_project = None;
        }
        self.recent.len() != before
    }

    /// The project to reopen at start-up, and the cursor to put back.
    pub fn session(&self) -> Option<(PathBuf, usize)> {
        let root = self.last_project.clone().filter(|p| p.is_dir())?;
        Some((root, self.last_cursor))
    }

    /// A save that fails does not stop the work; it is remembered, for
    /// [`take_save_note`] to tell the user once.
    pub fn save(&self) {
        // Tests never touch the real settings file.
        if cfg!(test) {
            return;
        }
        let Some(dir) = config_dir() else { return };
        saves().save(self, &dir);
    }

    /// Write the settings to `file` with `schemaVersion`. A newer file already
    /// there, or one that cannot be read, is copied aside once first; if that
    /// fails, nothing is written.
    pub fn save_to(&self, file: &Path) -> std::io::Result<()> {
        le_core::userfile::before_overwrite_checked(file, SETTINGS_VERSION, |b| Self::parse(b).is_some())?;
        le_core::project::fsio::atomic_write(file, &self.file_bytes()?)
    }

    /// The settings as the bytes of a settings file, with `schemaVersion`.
    fn file_bytes(&self) -> std::io::Result<Vec<u8>> {
        let value = le_core::userfile::stamped(serde_json::to_value(self).map_err(std::io::Error::other)?, SETTINGS_VERSION);
        serde_json::to_vec_pretty(&value).map_err(std::io::Error::other)
    }
}

pub(crate) mod transfer;

#[cfg(test)]
mod tests;
