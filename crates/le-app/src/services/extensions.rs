//! Extensions the program that embeds the editor passes to [`crate::run`]:
//! which of them start, the user's block list, and how each appears in the
//! Plugins window.
//!
//! The editor knows no extension by name. The signed startup account
//! presents only its login UI until sign-in or Disable. Other extensions
//! require explicit review. Each arrives as an
//! [`ExtensionFactory`]. Ordinary extensions wait until the user has
//! accepted what it declares it does ([`ExtensionInfo::uses`]): its factory's
//! `start` is not called, so none of its code runs. The per-user file
//! `extensions.json` keeps the choices:
//! `{"blocked": ["<id>", ...], "accepted": [{"id", "version", "usesHash"}, ...]}`.
//!
//! - An ordinary extension with no recorded acceptance, or whose declared uses have
//!   changed since (their hash differs), is not started; the first window shows
//!   a dialog with everything it does. Enable accepts it all and starts it.
//!   Not now defers the choice to the next start.
//! - Disable blocks future starts and withdraws the entire approval. A running
//!   extension stays active for the rest of this session.
//!
//! The editor has one account slot, so at most one extension runs: the first
//! factory that is accepted and starts. Later ones are listed as not started.

mod permissions;

use std::cell::Cell;
use std::collections::{BTreeMap, BTreeSet};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use eframe::egui;
use le_ext::Environment;
use le_services::ProviderState;
use le_services::capabilities::{Capabilities, Format};
use le_services::conversion::Converted;
use le_services::detect::MapDetector;
use le_services::feedback::{Delivery, Report};
use le_services::identify::Outcome;
use le_services::ui::{Extension, ExtensionFactory, ExtensionInfo, HostContext, UseKind};
use le_services::vin::VinLookup;
use le_services::{OnlineServices, ServiceRegistry, Services};
use serde::{Deserialize, Serialize};

/// The file name of the user's choices (blocked and accepted), in the per-user settings folder.
pub const FILE_NAME: &str = "extensions.json";

/// The format number of the per-user `extensions.json`. Its own number, not
/// the project's. A file without an `accepted` list accepts nothing. A missing
/// file blocks nothing and accepts nothing. A corrupt, newer or older file (no
/// number is older) accepts nothing either, and what it blocked
/// is unknown: whatever can still be read of its block list is honoured, and
/// nothing starts until the user enables it again. A signed account, which
/// would otherwise show its sign-in on first use, counts as disabled. A newer file is copied
/// aside once as `extensions.json.newer-<n>.bak` before this build overwrites
/// it, and a corrupt or older one as `extensions.json.unreadable-<hash>.bak`
/// (`le_core::userfile`). A bump means that the old choices are lost; update
/// `docs/PROJECT-FORMAT.md` ("Format versions").
pub const EXTENSIONS_VERSION: u32 = 1;

#[derive(Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct BlockFile {
    #[serde(default)]
    schema_version: u32,
    #[serde(default)]
    blocked: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    accepted: Vec<Accepted>,
}

/// What the user accepted of one extension: which version they were looking at
/// and the hash of the uses it declared then. Only the hash decides whether it
/// is asked about again.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Accepted {
    pub id: String,
    pub version: String,
    pub uses_hash: String,
}

/// The user's choices about extensions: the ids they blocked and what they accepted.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Blocked {
    blocked: BTreeSet<String>,
    accepted: BTreeMap<String, Accepted>,
    /// The file was there but unreadable, corrupt or newer: it may have blocked
    /// more than is known here, so nothing starts without being enabled again.
    unknown: bool,
}

impl Blocked {
    /// Read the choices. A missing file blocks nothing and accepts nothing. An
    /// unreadable, corrupt, newer or older one accepts nothing, keeps the blocks that
    /// can still be read, and is [`unknown`](Self::is_unknown).
    pub fn load(file: &Path) -> Self {
        let unknown = Blocked { unknown: true, ..Blocked::default() };
        let bytes = match le_core::project::fsio::read_bounded(file, le_core::limits::MAX_SMALL_FILE_BYTES) {
            Ok(bytes) => bytes,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Blocked::default(),
            Err(_) => return unknown,
        };
        let Ok(parsed) = serde_json::from_slice::<BlockFile>(&bytes) else { return unknown };
        let blocked = parsed.blocked.into_iter().collect();
        if parsed.schema_version != EXTENSIONS_VERSION {
            return Blocked { blocked, ..unknown };
        }
        Blocked { blocked, accepted: parsed.accepted.into_iter().map(|a| (a.id.clone(), a)).collect(), unknown: false }
    }

    /// The saved choices could not be read in full, so a block may have been lost.
    pub fn is_unknown(&self) -> bool {
        self.unknown
    }

    /// Write the block list, creating the folder if needed.
    pub fn save(&self, file: &Path) -> std::io::Result<()> {
        if let Some(dir) = file.parent() {
            std::fs::create_dir_all(dir)?;
        }
        le_core::userfile::before_overwrite_checked(file, EXTENSIONS_VERSION, |b| {
            serde_json::from_slice::<BlockFile>(b).is_ok_and(|f| f.schema_version == EXTENSIONS_VERSION)
        })?;
        let body = BlockFile {
            schema_version: EXTENSIONS_VERSION,
            blocked: self.blocked.iter().cloned().collect(),
            accepted: self.accepted.values().cloned().collect(),
        };
        let json = serde_json::to_vec_pretty(&body).map_err(std::io::Error::other)?;
        // Written beside and renamed over, so a crash never leaves half a file.
        le_core::project::fsio::atomic_write(file, &json)
    }

    pub fn is_blocked(&self, id: &str) -> bool {
        self.blocked.contains(id)
    }

    pub fn set_blocked(&mut self, id: &str, blocked: bool) {
        if blocked {
            self.blocked.insert(id.to_string());
        } else {
            self.blocked.remove(id);
        }
    }

    /// The user accepted what this extension declares, at this version.
    pub fn accept(&mut self, info: &ExtensionInfo) {
        self.accepted.insert(
            info.id.to_string(),
            Accepted { id: info.id.to_string(), version: info.version.to_string(), uses_hash: info.uses_hash() },
        );
    }

    /// Forget the acceptance: the extension is asked about again at the next start.
    pub fn withdraw(&mut self, id: &str) {
        self.accepted.remove(id);
    }

    /// What was accepted of this extension, if anything (whatever its uses are now).
    pub fn accepted_of(&self, id: &str) -> Option<&Accepted> {
        self.accepted.get(id)
    }

    /// The user accepted exactly what this extension declares now: the hash of
    /// its declared uses is the one recorded.
    pub fn has_accepted(&self, info: &ExtensionInfo) -> bool {
        self.accepted.get(info.id).is_some_and(|a| a.uses_hash == info.uses_hash())
    }

    /// For tests: everything offered is accepted.
    #[cfg(test)]
    pub fn accepting(infos: &[ExtensionInfo]) -> Blocked {
        let mut b = Blocked::default();
        for i in infos {
            b.accept(i);
        }
        b
    }
}

/// Which of the offered extensions (by position) are to be started: those the
/// user has accepted (exactly what they declare now) and not blocked, and none
/// for `--ungated` or the scripted benchmark.
pub fn to_start(infos: &[ExtensionInfo], choices: &Blocked, ungated: bool, bench: bool) -> Vec<usize> {
    if ungated || bench {
        return Vec::new();
    }
    (0..infos.len()).filter(|&i| !choices.is_blocked(infos[i].id) && choices.has_accepted(&infos[i])).collect()
}

/// What happened to one extension at this start.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Status {
    Running,
    /// The user has blocked it.
    Blocked,
    /// Not started for this run: `--ungated` or the benchmark.
    Skipped,
    /// Not started: the user has not accepted what it declares (or what it
    /// declares has changed since). Nothing of it has run.
    NeedsAcceptance,
    /// Another extension already holds the account slot.
    NotNeeded,
    /// Its `start` returned this error.
    Failed(String),
}

struct Item {
    info: ExtensionInfo,
    /// A bundled account plugin has its own service summary and account screen.
    connection: bool,
    startup_login: bool,
    status: Status,
    /// Set when the running extension stopped after an internal error.
    stop: Option<Stop>,
    /// Kept until enabled and started. A disabled extension can be turned
    /// back on from Plugins without running its factory in the meantime.
    factory: Option<Box<dyn ExtensionFactory>>,
    /// The connection package was removed during this session.
    removed: bool,
    /// The user chose "Not now": not asked again until the next start.
    deferred: bool,
    /// Feedback about this extension's most recent saved choice.
    note: Option<(bool, String)>,
}

/// Why a running extension was stopped, shared between the guard and the
/// Plugins window's list.
pub type Stop = Arc<Mutex<Option<String>>>;

thread_local! {
    /// How many calls into an extension this thread is inside, so that the
    /// panic hook knows a panic is going to be caught.
    static IN_EXTENSION: Cell<u32> = const { Cell::new(0) };
}

/// This thread is inside a call into an extension that catches panics. The
/// panic hook still writes `crash.log` but does not offer a crash report: the
/// editor carries on.
pub(crate) fn in_extension_call() -> bool {
    IN_EXTENSION.with(|c| c.get() > 0)
}

pub(crate) fn inside<R>(f: impl FnOnce() -> R) -> std::thread::Result<R> {
    IN_EXTENSION.with(|c| c.set(c.get() + 1));
    let r = catch_unwind(AssertUnwindSafe(f));
    IN_EXTENSION.with(|c| c.set(c.get().saturating_sub(1)));
    r
}

/// What the editor says when an extension panics.
pub fn stopped_note(name: &str) -> String {
    format!("{name} stopped after an internal error; the editor carries on without it. Restart to try again.")
}

/// The online services of an extension that is not running: every call fails
/// cleanly, as the contract promises while nothing is online.
struct Offline;

impl OnlineServices for Offline {
    fn identify(&self, _element_id: &str, _bytes: &[u8]) -> Outcome {
        Outcome::Unavailable { detail: "the online extension is not running".into() }
    }

    fn lookup_vin(&self, _vin: &str) -> VinLookup {
        VinLookup::Unavailable { detail: "the online extension is not running".into() }
    }

    fn convert(&self, _format: Format, _element: &str, _image_sha: &str, _image_len: u64, _bytes: &[u8]) -> Result<Converted, String> {
        Err("the online extension is not running".into())
    }

    fn cached_capabilities(&self) -> Option<Capabilities> {
        None
    }

    fn translate(&self, _from: &str, _to: &str, _texts: &[String]) -> Result<Vec<String>, String> {
        Err("the online extension is not running".into())
    }

    fn send_feedback(&self, _report: &Report) -> Delivery {
        Delivery::Later { detail: "the online extension is not running".into() }
    }
}

/// The running extension, behind a guard: every call the editor makes into it
/// on the UI thread catches a panic. After the first panic the extension is
/// treated as not running (no cover, offline, no services) for the rest of
/// the run, the editor stays usable, and [`take_report`](Self::take_report)
/// hands over one note naming it.
pub struct Guarded {
    ext: Option<Box<dyn Extension>>,
    name: String,
    stop: Stop,
    reported: bool,
    startup_account_check: bool,
    offline: Services,
}

impl Guarded {
    #[cfg(test)]
    pub fn new(ext: Box<dyn Extension>) -> Guarded {
        let name = inside(|| ext.name().to_string()).unwrap_or_else(|_| "An extension".to_string());
        Guarded::with_stop(ext, name, Arc::default())
    }

    fn with_stop(ext: Box<dyn Extension>, name: String, stop: Stop) -> Guarded {
        Guarded { ext: Some(ext), name, stop, reported: false, startup_account_check: true, offline: Arc::new(Offline) }
    }

    /// The extension's name, as it gave it when it started.
    pub fn name(&self) -> &str {
        &self.name
    }

    /// The note, when the extension has stopped after an internal error.
    pub fn stopped(&self) -> Option<String> {
        self.stop.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }

    /// The note once, the first time it is asked for after the extension stopped.
    pub fn take_report(&mut self) -> Option<String> {
        if self.reported {
            return None;
        }
        let note = self.stopped()?;
        self.reported = true;
        Some(note)
    }

    fn fail(&self) {
        self.stop.lock().unwrap_or_else(|e| e.into_inner()).get_or_insert_with(|| stopped_note(&self.name));
    }

    fn live(&self) -> Option<&dyn Extension> {
        if self.stopped().is_some() { None } else { self.ext.as_deref() }
    }

    fn guard<R>(&self, default: R, f: impl FnOnce(&dyn Extension) -> R) -> R {
        let Some(ext) = self.live() else { return default };
        match inside(|| f(ext)) {
            Ok(r) => r,
            Err(_) => {
                self.fail();
                default
            }
        }
    }

    fn guard_mut<R>(&mut self, default: R, f: impl FnOnce(&mut dyn Extension) -> R) -> R {
        if self.stopped().is_some() {
            return default;
        }
        let Some(ext) = self.ext.as_deref_mut() else { return default };
        match inside(|| f(ext)) {
            Ok(r) => r,
            Err(_) => {
                self.fail();
                default
            }
        }
    }

    /// Let the stopped extension go (a panic in its destructor is caught too).
    fn release(&mut self) {
        if self.stopped().is_some()
            && let Some(ext) = self.ext.take()
        {
            let _ = inside(move || drop(ext));
        }
    }

    pub fn begin_frame(&mut self) {
        self.release();
        self.guard_mut((), |e| e.begin_frame());
    }

    pub fn covers(&self) -> bool {
        self.guard(false, |e| e.covers())
    }

    /// Offer sign-in once when startup needs interaction. A deliberate
    /// sign-out later in the session must not reopen the Plugins window.
    pub fn take_startup_prompt(&mut self) -> bool {
        if !self.startup_account_check || self.covers() {
            return false;
        }
        if self.online() {
            self.startup_account_check = false;
            return false;
        }
        if matches!(self.state(), ProviderState::NeedsSignIn { .. }) {
            self.startup_account_check = false;
            return true;
        }
        false
    }

    pub fn show_cover(&mut self, ui: &mut egui::Ui) {
        self.guard_mut((), |e| e.show_cover(ui));
    }

    pub fn online(&self) -> bool {
        self.guard(false, |e| e.online())
    }

    pub fn services(&self) -> Services {
        self.guard(self.offline.clone(), |e| e.services())
    }

    pub fn status_bar(&mut self, ui: &mut egui::Ui) {
        self.guard_mut((), |e| e.status_bar(ui));
    }

    pub fn about_line(&self) -> Option<String> {
        self.guard(None, |e| e.about_line())
    }

    /// Whether the extension can be used right now (see [`Extension::state`]).
    /// A stopped one is unavailable.
    pub fn state(&self) -> ProviderState {
        let note = self.stopped();
        self.guard(ProviderState::Unavailable { reason: note.unwrap_or_else(|| stopped_note(&self.name)) }, |e| e.state())
    }

    /// The extension's own sign-in panel in the Plugins window; whether it drew anything.
    pub fn show_account(&mut self, ui: &mut egui::Ui) -> bool {
        self.guard_mut(false, |e| e.show_account(ui))
    }

    pub fn map_detector(&self) -> Option<Arc<dyn MapDetector>> {
        self.guard(None, |e| e.map_detector())
    }

    /// The services the extension offers, with its map detector added when it
    /// did not add one itself. Empty once it has stopped; nothing is taken
    /// from a call that panicked.
    pub fn provide(&self) -> ServiceRegistry {
        let mut registry = ServiceRegistry::new();
        if self.guard(false, |e| {
            e.provide(&mut registry);
            true
        }) {
            if let Some(detector) = self.map_detector()
                && registry.detectors().is_empty()
            {
                let info = detector.info();
                let provider = le_services::ProviderInfo {
                    id: info.id.to_string(),
                    name: info.name.to_string(),
                    version: String::new(),
                    source: le_services::ProviderSource::Extension,
                    contract: 1,
                };
                let _ = registry.add_detector(provider, detector);
            }
            registry
        } else {
            ServiceRegistry::new()
        }
    }
}

/// What starting an extension later (when the user accepts it) needs.
struct Relaunch {
    egui: egui::Context,
    config_dir: Option<PathBuf>,
    client_build: String,
    options: Vec<(String, String)>,
    env: Arc<Environment>,
}

impl Relaunch {
    /// Start one factory with what the host knows. The serial number and the
    /// machine identifier go only to an extension that declared it uses them
    /// (and so was asked about them): a factory that did not declare them gets none.
    fn start(&self, factory: &dyn ExtensionFactory, info: &ExtensionInfo) -> Result<(Guarded, Stop), String> {
        let own: Vec<(String, String)> =
            self.options.iter().filter(|(flag, _)| factory.options().contains(&flag.as_str())).cloned().collect();
        let declares = |kind: UseKind| info.uses.iter().any(|u| u.kind == kind);
        let identity = self.env.identity();
        let host = HostContext {
            egui: &self.egui,
            config_dir: self.config_dir.clone(),
            client_build: &self.client_build,
            options: &own,
            install_serial: if declares(UseKind::InstallSerial) { identity.serial().map(str::to_string) } else { None },
            machine_ident: if declares(UseKind::MachineIdent) { identity.machine_ident(info.id) } else { None },
        };
        // An extension that panics while starting is one that did not start.
        match inside(|| factory.start(&host)).unwrap_or_else(|_| Err("an internal error stopped it".to_string())) {
            Ok(extension) => {
                let note: Stop = Arc::default();
                Ok((Guarded::with_stop(extension, info.name.to_string(), note.clone()), note))
            }
            Err(e) => {
                eprintln!("{} did not start: {e}", info.name);
                Err(e)
            }
        }
    }
}

/// The extensions offered to this run, what became of each, and the user's
/// choices as the Plugins window and the acceptance dialog edit them. Empty
/// (and invisible) in a build with none.
#[derive(Default)]
pub struct Registry {
    items: Vec<Item>,
    choices: Blocked,
    file: Option<PathBuf>,
    relaunch: Option<Relaunch>,
    /// An extension started after the user accepted it; the app takes it with [`take_started`](Self::take_started).
    started: Option<Guarded>,
    /// The account is not attached and cannot receive queued work until signed in.
    login: Option<(usize, Guarded)>,
    login_title: bool,
    /// Some extension holds the account slot.
    slot_taken: bool,
}

impl Registry {
    #[cfg(test)]
    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    /// The status of the extension with this id.
    #[cfg(test)]
    pub fn status(&self, id: &str) -> Option<&Status> {
        self.items.iter().find(|i| i.info.id == id).map(|i| &i.status)
    }

    /// A line for the start screen when an extension that should have started
    /// did not, so the user is not left wondering why sign-in is missing.
    pub fn problem(&self) -> Option<String> {
        let failed: Vec<String> = self
            .items
            .iter()
            .filter_map(|i| match &i.status {
                Status::Failed(e) => Some(format!("{} did not start: {e}. LlandowEditor is running without it.", i.info.name)),
                _ => None,
            })
            .collect();
        (!failed.is_empty()).then(|| failed.join(" "))
    }

    /// The note of the extension with this id, when it stopped after an internal error.
    pub fn stopped(&self, id: &str) -> Option<String> {
        self.items
            .iter()
            .find(|i| i.info.id == id)
            .and_then(|i| i.stop.as_ref())
            .and_then(|s| s.lock().unwrap_or_else(|e| e.into_inner()).clone())
    }

    /// The extension that was started because the user accepted it just now, once.
    pub fn take_started(&mut self) -> Option<Guarded> {
        self.started.take()
    }

    pub(crate) fn entries(&self) -> impl Iterator<Item = (ExtensionInfo, &Status)> {
        self.items.iter().map(|item| (item.info, &item.status))
    }

    fn save_choices(&mut self, index: usize, saved: Option<&str>) {
        self.items[index].note = match self.file.as_deref().map(|f| self.choices.save(f)) {
            Some(Ok(())) => saved.map(|text| (true, text.to_owned())),
            Some(Err(e)) => Some((false, format!("Could not save the choice: {e}"))),
            None => Some((false, "Could not save the choice: there is no settings folder.".to_string())),
        };
    }

    /// One decision approves the complete current declaration and removes any
    /// block. Never launch a second instance while a restart is pending.
    fn enable(&mut self, i: usize) {
        let info = self.items[i].info;
        if self.items[i].removed {
            return;
        }
        self.choices.set_blocked(info.id, false);
        self.choices.accept(&info);
        self.items[i].deferred = false;
        self.save_choices(i, None);
        if self.items[i].factory.is_some() {
            self.start_item(i);
        }
    }

    fn disable(&mut self, i: usize) {
        if self.login.as_ref().is_some_and(|(index, _)| *index == i) {
            self.login_title = false;
            self.login = None;
            self.slot_taken = false;
            self.items[i].status = Status::Blocked;
            self.items[i].stop = None;
        }
        let item = &mut self.items[i];
        self.choices.withdraw(item.info.id);
        self.choices.set_blocked(item.info.id, true);
        let message = if item.status == Status::Running {
            "Restart the editor to disable this extension. It keeps running until then."
        } else {
            if item.status != Status::Skipped {
                item.status = Status::Blocked;
            }
            "Disabled. You can enable this extension again in Plugins."
        };
        self.save_choices(i, Some(message));
    }

    /// A checked connection package can only activate a factory already
    /// supplied by the application or the signed companion loader.
    pub(crate) fn offer_connection(&mut self, factory: Box<dyn ExtensionFactory>, signed_account: bool) {
        let info = factory.info();
        let index = self.items.len();
        // The signed account can show sign-in before approval. A provider
        // that requests device identifiers must go through explicit review.
        let startup_login = signed_account
            && info
                .uses
                .iter()
                .all(|u| matches!(u.kind, UseKind::SignIn | UseKind::CredentialStore | UseKind::Network | UseKind::Provides));
        // A lost block list may have held this account's "Disable extension",
        // so it counts as disabled (and is saved so) until it is enabled again.
        let lost = startup_login && self.choices.is_unknown() && !self.choices.is_blocked(info.id);
        if lost {
            self.choices.set_blocked(info.id, true);
        }
        let status = if self.choices.is_blocked(info.id) { Status::Blocked } else { Status::NeedsAcceptance };
        self.items.push(Item {
            info,
            connection: true,
            startup_login,
            status,
            stop: None,
            factory: Some(factory),
            removed: false,
            deferred: false,
            note: lost
                .then(|| (false, "Your saved extension choices could not be read, so this is disabled. Enable it to use it.".to_owned())),
        });
        let first_login = startup_login && self.choices.accepted_of(info.id).is_none();
        if !self.choices.is_blocked(info.id) && (first_login || self.choices.has_accepted(&info)) {
            self.start_item(index);
        }
    }

    pub(crate) fn forget_connection(&mut self, id: &str) {
        self.choices.withdraw(id);
        if let Some(i) = self.items.iter().position(|item| item.info.id == id) {
            self.items[i].deferred = true;
            self.items[i].removed = true;
            self.items[i].factory = None;
            self.save_choices(i, Some("Removed. Restart the editor to finish disconnecting this plugin."));
        } else if let Some(file) = &self.file {
            let _ = self.choices.save(file);
        }
    }

    fn start_item(&mut self, i: usize) {
        let info = self.items[i].info;
        let Some(factory) = self.items[i].factory.as_ref() else { return };
        if self.slot_taken {
            self.items[i].status = Status::NotNeeded;
            return;
        }
        let Some(launch) = &self.relaunch else {
            self.items[i].status = Status::Failed("the editor could not start it".into());
            return;
        };
        match launch.start(factory.as_ref(), &info) {
            Ok((guard, stop)) => {
                self.items[i].status = Status::Running;
                self.items[i].stop = Some(stop);
                self.slot_taken = true;
                if self.items[i].startup_login {
                    self.login = Some((i, guard));
                } else {
                    self.items[i].factory = None;
                    self.started = Some(guard);
                }
                // Only the primary window attaches a new account, even when
                // the user enabled it in a secondary window.
                launch.egui.request_repaint_of(egui::ViewportId::ROOT);
            }
            Err(e) => self.items[i].status = Status::Failed(e),
        }
    }
}

/// What a start needs besides the factories.
pub struct Launch<'a> {
    /// The settings folder (`None`: nothing is blocked or accepted and a choice cannot be kept).
    pub dir: Option<&'a Path>,
    /// `--ungated`: no extension is started.
    pub ungated: bool,
    /// The scripted benchmark: no extension is started.
    pub bench: bool,
    pub egui_ctx: &'a egui::Context,
    pub client_build: &'a str,
    /// All the extension options given on the command line; each factory gets those it declared.
    pub options: &'a [(String, String)],
    /// Settings, sessions and this installation's identity.
    pub env: &'a Arc<Environment>,
}

/// Start what is to be started and report. Reads the user's choices from
/// `extensions.json`; an extension is started only if it is not blocked and the
/// user has accepted exactly what it declares. The rest wait (their factories
/// kept, `start` not called) for the acceptance dialog. Returns the running
/// extension, if any, and the registry.
pub fn start(factories: Vec<Box<dyn ExtensionFactory>>, launch: &Launch<'_>) -> (Option<Guarded>, Registry) {
    let file = launch.dir.map(|d| d.join(FILE_NAME));
    let choices = file.as_deref().map(Blocked::load).unwrap_or_default();
    start_with_choices(factories, choices, file, launch)
}

/// [`start`] with the choices given (tests pre-accept through this).
pub(crate) fn start_with_choices(
    factories: Vec<Box<dyn ExtensionFactory>>,
    choices: Blocked,
    file: Option<PathBuf>,
    launch: &Launch<'_>,
) -> (Option<Guarded>, Registry) {
    let relaunch = Relaunch {
        egui: launch.egui_ctx.clone(),
        config_dir: launch.dir.map(Path::to_path_buf),
        client_build: launch.client_build.to_string(),
        options: launch.options.to_vec(),
        env: launch.env.clone(),
    };
    let infos: Vec<ExtensionInfo> = factories.iter().map(|f| f.info()).collect();
    let wanted = to_start(&infos, &choices, launch.ungated, launch.bench);
    let mut running: Option<Guarded> = None;
    let mut items = Vec::new();
    for (i, (factory, info)) in factories.into_iter().zip(infos).enumerate() {
        let mut stop = None;
        let status = if launch.ungated || launch.bench {
            Status::Skipped
        } else if choices.is_blocked(info.id) {
            Status::Blocked
        } else if !wanted.contains(&i) {
            // Nothing runs until the user enables the extension.
            Status::NeedsAcceptance
        } else if running.is_some() {
            Status::NotNeeded
        } else {
            match relaunch.start(factory.as_ref(), &info) {
                Ok((guard, note)) => {
                    running = Some(guard);
                    stop = Some(note);
                    Status::Running
                }
                Err(e) => Status::Failed(e),
            }
        };
        let keep = (!matches!(status, Status::Running | Status::Skipped)).then_some(factory);
        items.push(Item {
            info,
            connection: false,
            startup_login: false,
            status,
            stop,
            factory: keep,
            removed: false,
            deferred: false,
            note: None,
        });
    }
    let slot_taken = running.is_some();
    (running, Registry { items, choices, file, relaunch: Some(relaunch), started: None, login: None, login_title: false, slot_taken })
}

#[cfg(test)]
pub(crate) mod tests;
