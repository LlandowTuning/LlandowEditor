//! Native measurement workbench. This executable never opens an ECU image.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
#![forbid(unsafe_code)]
use le_analyser::capture;
mod chrome;
mod demo;
mod derived;
mod dyno;
mod gauges;
mod imports;
mod layouts;
mod live;
#[cfg(test)]
mod live_test;
mod maps;
mod network_ui;
mod plot;
#[cfg(test)]
mod tests;
mod ui;
mod wide_export;
use eframe::egui;
use le_telemetry::*;
use le_ui::theme::{Appearance, ThemeKind};
use live::Connections;
use maps::{Bindings, MapView};
use serde::{Deserialize, Serialize};
use std::{
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
    sync::{Arc, mpsc},
    time::{Duration, Instant},
};

/// UI tests stop on the first settled frame. Allow extra repaints when a busy
/// machine needs more than the four frames egui_kittest gives by default.
#[cfg(test)]
fn test_harness<S>() -> egui_kittest::HarnessBuilder<S> {
    egui_kittest::Harness::builder().with_max_steps(32)
}

fn main() -> eframe::Result {
    let mut args = std::env::args_os().skip(1);
    let arg = args.next();
    let pipe = arg.as_deref() == Some(std::ffi::OsStr::new(LINK_ARG));
    let mut viewport = egui::ViewportBuilder::default()
        .with_title("Llandow Analyser")
        .with_decorations(false)
        .with_inner_size([1340., 835.])
        .with_min_inner_size([880., 540.]);
    if let Ok(icon) = eframe::icon_data::from_png_bytes(include_bytes!("../../../packaging/icons/icon-256.png")) {
        viewport = viewport.with_icon(icon);
    }
    let mut options = eframe::NativeOptions { viewport, ..Default::default() };
    if std::env::var("LLANDOWEDITOR_DRAW").is_ok_and(|s| s.eq_ignore_ascii_case("opengl")) {
        options.renderer = eframe::Renderer::Glow;
    }
    eframe::run_native(
        "llandowanalyser",
        options,
        Box::new(move |cc| {
            ui::style(&cc.egui_ctx);
            let mut app = App::new(pipe.then(AnalyserLink::from_stdio));
            app.apply_appearance(&cc.egui_ctx);
            if !pipe && let Some(arg) = arg {
                if arg == "--example" {
                    app.example();
                } else if arg == "--project-log" {
                    match (args.next(), args.next(), args.next()) {
                        (Some(path), Some(sha256), Some(label)) => {
                            app.open_project_log(path.into(), sha256.to_string_lossy().into_owned(), label.to_string_lossy().into_owned());
                        }
                        _ => app.status = "Choose a recording in the project window to open its tested version.".into(),
                    }
                } else if arg == "--ltn" {
                    if let Some(endpoint) = args.next() {
                        app.connect(endpoint.to_string_lossy().into_owned(), None);
                    }
                } else {
                    app.open(arg.into(), None, false, Default::default());
                }
            }
            Ok(Box::new(app))
        }),
    )
}

#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
struct Preferences {
    appearance: Option<Appearance>,
    bindings: HashMap<String, Bindings>,
    layouts: HashMap<String, Vec<layouts::Trace>>,
    calculations: std::collections::BTreeMap<String, derived::Recipe>,
    setups: HashMap<String, derived::Setup>,
    gauge_layouts: std::collections::BTreeMap<String, Vec<gauges::Gauge>>,
    profiles: HashMap<String, le_log_import::Options>,
    /// Set when an unreadable file could not be backed up. Saving would destroy it.
    #[serde(skip)]
    blocked: Option<String>,
    /// Where `save` writes. `None` means there is nowhere to save.
    #[serde(skip)]
    file: Option<PathBuf>,
}
impl Preferences {
    fn path() -> Option<PathBuf> {
        le_files::config_dir_named("LlandowAnalyser", "LlandowAnalyser").map(|d| d.join("preferences.json"))
    }
    /// Loads preferences and a notice for the status line when the file was unusable.
    fn load() -> (Self, Option<String>) {
        let file = Self::path();
        let (mut prefs, notice) = file.as_deref().map_or_else(Default::default, Self::load_from);
        prefs.file = file;
        (prefs, notice)
    }
    /// An unreadable file is copied aside before defaults are used, so a later save cannot destroy it.
    fn load_from(file: &Path) -> (Self, Option<String>) {
        let data = match std::fs::read(file) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Default::default(),
            Err(e) => Err(e),
            Ok(v) => match serde_json::from_slice(&v) {
                Ok(prefs) => return (prefs, None),
                Err(_) => Ok(v),
            },
        };
        match data.and_then(|v| Self::backup(file, &v)) {
            Ok(Some(copy)) => {
                let name = copy.file_name().unwrap_or_default().to_string_lossy();
                (
                    Default::default(),
                    Some(format!("Saved preferences could not be read, so defaults are in use. The original was kept as {name}.")),
                )
            }
            Ok(None) => (Default::default(), Some("Saved preferences could not be read, so defaults are in use.".into())),
            Err(e) => {
                let why = format!("{} could not be read or backed up ({e})", file.display());
                let prefs = Self {
                    blocked: Some(format!("Preferences not saved: {why}. Move or fix that file, then restart.")),
                    ..Default::default()
                };
                (prefs, Some(format!("Defaults are in use and changes will not be saved: {why}.")))
            }
        }
    }
    /// Copies the unreadable `data` aside by the shared per-user file rule, as a
    /// sibling such as preferences.json.unreadable-0123456789ab.bak, named by its
    /// contents so the same bytes are kept once. `None` when the file held only
    /// white space, which is nothing to keep.
    fn backup(file: &Path, data: &[u8]) -> std::io::Result<Option<PathBuf>> {
        Self::keep_unreadable(file)?;
        let copy = le_files::userfile::unreadable_path(file, data);
        Ok(copy.exists().then_some(copy))
    }
    /// The preferences carry no `schemaVersion`, so no number counts as newer.
    fn keep_unreadable(file: &Path) -> std::io::Result<Option<PathBuf>> {
        le_files::userfile::before_overwrite_checked(file, u32::MAX, |b| serde_json::from_slice::<Self>(b).is_ok())
    }
    fn save(&self) -> Result<(), String> {
        self.save_to(self.file.as_deref().ok_or("No configuration directory")?)
    }
    fn save_to(&self, file: &Path) -> Result<(), String> {
        if let Some(e) = &self.blocked {
            return Err(e.clone());
        }
        let data = serde_json::to_vec_pretty(self).map_err(|e| e.to_string())?;
        std::fs::create_dir_all(file.parent().unwrap())
            .and_then(|_| Self::keep_unreadable(file))
            .and_then(|_| le_files::atomic_write(file, &data))
            .map_err(|e| e.to_string())
    }
}
#[derive(Clone, Copy, PartialEq, Eq)]
enum View {
    Timeline,
    Map,
    Scatter,
    Stats,
    Gauges,
}
struct App {
    chrome: chrome::Chrome,
    log: Arc<Log>,
    compare: Option<Log>,
    offset: f64,
    visible: Vec<usize>,
    filter: String,
    cursor: f64,
    span: f64,
    speed: f64,
    playing: bool,
    following: bool,
    last: Instant,
    view: View,
    maps: Vec<MapView>,
    active: usize,
    link: Option<AnalyserLink>,
    last_push: Instant,
    live: Connections,
    network: bool,
    picker: Option<imports::Picker>,
    pending: Option<imports::Pending>,
    recording: Option<imports::Recording>,
    prefs: Preferences,
    status: String,
    details: bool,
    chart: plot::Charts,
    custom: maps::Custom,
    tools: bool,
    derived: derived::Panel,
    dyno: Option<dyno::Panel>,
    layout: String,
    pending_layout: Option<layouts::Resolve>,
    gauges: gauges::Dashboard,
    save_mark: String,
    show_marks: bool,
    csv_options: Option<wide_export::Options>,
    /// Keeps a test's private preferences folder alive as long as the app.
    #[cfg(test)]
    scratch: Option<tempfile::TempDir>,
}
impl App {
    fn new(link: Option<AnalyserLink>) -> Self {
        let (prefs, notice) = Preferences::load();
        let chrome = chrome::Chrome::new(prefs.file.as_deref());
        Self::with(link, prefs, notice, chrome)
    }
    /// An app for tests. Its preferences live in a private temporary folder, never in the user's profile.
    #[cfg(test)]
    fn isolated(link: Option<AnalyserLink>) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let prefs = Preferences { file: Some(dir.path().join("LlandowAnalyser").join("preferences.json")), ..Default::default() };
        let mut app = Self::with(link, prefs, None, Default::default());
        app.scratch = Some(dir);
        app
    }
    fn with(link: Option<AnalyserLink>, prefs: Preferences, notice: Option<String>, chrome: chrome::Chrome) -> Self {
        Self {
            chrome,
            log: Default::default(),
            compare: None,
            offset: 0.,
            visible: vec![],
            filter: String::new(),
            cursor: 0.,
            span: 0.,
            speed: 1.,
            playing: false,
            following: false,
            last: Instant::now(),
            view: View::Timeline,
            maps: vec![],
            active: 0,
            link,
            last_push: Instant::now(),
            live: Connections::new(),
            network: false,
            picker: None,
            pending: None,
            recording: None,
            prefs,
            status: notice.unwrap_or_else(|| "Open a recording or connect an LTN publisher".into()),
            details: false,
            chart: Default::default(),
            custom: Default::default(),
            tools: false,
            derived: Default::default(),
            dyno: None,
            layout: "Default".into(),
            pending_layout: None,
            gauges: Default::default(),
            save_mark: "Mark".into(),
            show_marks: false,
            csv_options: None,
            #[cfg(test)]
            scratch: None,
        }
    }
    fn replace(&mut self, mut log: Log) {
        self.recording = None;
        self.retain_maps(|m| m.linked);
        for m in &mut self.maps {
            m.window = None;
            m.reset();
        }
        self.playing = false;
        self.following = false;
        self.cursor = 0.;
        self.span = 0.;
        self.filter.clear();
        self.pending_layout = None;
        self.compare = None;
        self.chart = Default::default();
        self.derived = Default::default();
        self.dyno = None;
        self.view = if self.maps.is_empty() { View::Timeline } else { View::Map };
        self.custom = Default::default();
        self.show_marks = false;
        self.csv_options = None;
        self.visible = log
            .channels
            .iter()
            .enumerate()
            .filter(|(_, c)| c.samples.iter().take(200).any(|s| s.number().is_some()))
            .map(|(i, _)| i)
            .take(4)
            .collect();
        self.status = format!("{}  ·  {} channels  ·  {} marks", log.format, log.channels.len(), log.marks.len());
        if !log.warnings.is_empty() {
            self.status.push_str(&format!("  ·  {} import notes", log.warnings.len()));
        }
        if log.name.is_empty() {
            log.name = "Recording".into()
        }
        self.derived.load_setup(&log, &self.prefs);
        self.log = Arc::new(log);
        if let Some(link) = &self.link {
            let _ = link.send(FromAnalyser::Clear);
        }
    }
    fn example(&mut self) {
        if !self.live.sources.is_empty() || self.pending.is_some() {
            self.status = "Disconnect live sources or finish the import first".into();
            return;
        }
        let (log, map) = demo::example();
        self.replace(log);
        let mut view = MapView::new(map, false, &self.prefs);
        view.bind.demo(&self.log);
        self.maps.push(view);
        self.active = self.maps.len() - 1;
        self.cursor = 6.;
        self.view = View::Map;
        self.status = "Synthetic data · choose a cell to revisit both pulls".into();
    }
    fn connect(&mut self, address: String, expected: Option<String>) {
        let address = address.trim().to_string();
        if self.pending.is_some() || self.live.sources.len() >= 16 || self.live.sources.iter().any(|s| s.endpoint == address) {
            self.status = "Source already selected, busy or at the 16 source limit".into();
            return;
        }
        match live::Source::connect(address, expected) {
            Err(e) => self.status = e,
            Ok(source) => {
                if self.live.sources.is_empty() {
                    let log = self.live.begin();
                    self.replace(log);
                    self.span = 30.;
                    self.following = true;
                }
                self.live.sources.push(source);
                self.status = "Waiting for LTN catalogue…".into();
            }
        }
    }
    fn end(&self) -> f64 {
        self.log.duration().max(if self.live.sources.is_empty() { 0. } else { self.live.now() })
    }
    fn range(&self) -> (f64, f64) {
        let end = self.end().max(0.001);
        let span = if self.span == 0. { end } else { self.span.min(end) };
        let left = (self.cursor - span * 0.5).clamp(0., (end - span).max(0.));
        (left, left + span)
    }
    fn seek(&mut self, t: f64) {
        self.following = false;
        self.playing = false;
        self.cursor = t.clamp(0., self.end());
    }
    /// Local controls and the linked editor must agree on what counts as the
    /// current mark, even if the displayed clock has rounded to milliseconds.
    fn apply_transport(&mut self, action: Transport) {
        const MARK_TOLERANCE: f64 = 0.001;
        match action {
            Transport::Toggle => {
                if self.log.channels.is_empty() {
                    return;
                }
                if self.following {
                    self.following = false;
                    self.playing = false;
                    return;
                }
                if self.cursor >= self.end() {
                    self.cursor = 0.;
                }
                self.playing = !self.playing;
            }
            Transport::Live => {
                if !self.live.sources.is_empty() {
                    self.following = true;
                    self.playing = false;
                }
            }
            Transport::Previous => {
                if let Some(mark) = self.log.marks.iter().rev().find(|m| m.t < self.cursor - MARK_TOLERANCE) {
                    self.seek(mark.t);
                }
            }
            Transport::Next => {
                if let Some(mark) = self.log.marks.iter().find(|m| m.t > self.cursor + MARK_TOLERANCE) {
                    self.seek(mark.t);
                }
            }
        }
    }
    fn tick(&mut self, ctx: &egui::Context) {
        let dt = self.last.elapsed().as_secs_f64().min(0.25);
        self.last = Instant::now();
        self.poll_files();
        self.editor();
        let streaming = !self.live.sources.is_empty();
        if streaming {
            let mut required: HashSet<_> = self.maps.iter().flat_map(|m| m.bind.required()).collect();
            let log = Arc::make_mut(&mut self.log);
            self.live.poll(log, &mut self.visible);
            if self.derived.update(log, self.live.now(), &mut required) {
                self.chart.reset_traces();
            }
            if let Some(note) = self.live.notice.take() {
                self.status = note;
            }
            // Switching workspace must not interrupt a pinned channel's history.
            required.extend(self.gauges.required(log));
            self.live.select(log, &self.visible, &required);
            if self.following {
                self.cursor = self.end()
            }
            if let Some(err) = self.live.rec.as_ref().and_then(|r| r.issue()) {
                self.status = err;
            }
        }
        if self.playing {
            self.cursor += dt * self.speed;
            if self.cursor >= self.end() {
                self.cursor = self.end();
                self.playing = false;
                self.following = streaming;
            }
        }
        if self.last_push.elapsed() >= Duration::from_millis(32) {
            self.update_maps(streaming);
            self.last_push = Instant::now();
        }
        if self.playing || streaming {
            ctx.request_repaint_after(Duration::from_millis(16))
        } else if self.link.is_some() || self.pending.is_some() || self.live.probe.is_some() || self.maps.iter().any(|m| m.busy()) {
            ctx.request_repaint_after(Duration::from_millis(40))
        }
    }
}
impl eframe::App for App {
    fn ui(&mut self, ui: &mut egui::Ui, _: &mut eframe::Frame) {
        self.tick(ui.ctx());
        self.draw(ui);
    }
}
impl Drop for App {
    fn drop(&mut self) {
        if let Some(imports::Pending::Save(job)) = self.pending.take() {
            let _ = job.join();
        }
        if let Err(e) = self.live.finish() {
            eprintln!("Capture: {e}");
        }
    }
}
