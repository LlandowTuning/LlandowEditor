//! Portable builds check for a required editor update before opening. Installer
//! builds use only the background check. On portable Windows builds the
//! extension list also gets a moment to refresh before extensions are loaded.
mod catalogue;
#[cfg(all(windows, target_arch = "x86_64"))]
mod companion;
mod install;
#[cfg(target_os = "macos")]
mod macos;
#[cfg(all(windows, target_arch = "x86_64"))]
mod native;
mod progress;
#[cfg(all(windows, target_arch = "x86_64"))]
mod setup;
#[cfg(all(windows, target_arch = "x86_64"))]
pub(crate) use setup::{UNINSTALL, uninstall};

use catalogue::{Catalogue, Source};
use eframe::egui;
use install::{Installation, Pending};
use le_ext::package;
use le_services::ui::ExtensionFactory;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
#[cfg(all(windows, target_arch = "x86_64"))]
use std::time::Duration;

/// How long opening the editor waits for the publisher's extension list, and
/// how much longer once the list names a build that has to be downloaded.
/// Anything slower finishes in the background and is used by the next launch.
#[cfg(all(windows, target_arch = "x86_64"))]
const LIST_WAIT: Duration = Duration::from_secs(2);
#[cfg(all(windows, target_arch = "x86_64"))]
const DOWNLOAD_WAIT: Duration = Duration::from_secs(20);

const STARTUP: &str = "Checks llandoweditor.tuning.wales for editor and installed plugin updates on startup.";
const DEVELOPMENT: bool = cfg!(any(debug_assertions, feature = "test-services", feature = "dev-tools", test));

pub(crate) fn edition(extensions: &[Box<dyn ExtensionFactory>]) -> Option<&'static str> {
    match extensions {
        [] => Some("open"),
        [extension] => extension.update_edition().filter(|id| !id.is_empty() && *id != "open"),
        _ => None, // Third-party embedders supply their own editor.
    }
}

/// The signed list of releases the update check asks for, and the proxy test with it.
pub(crate) fn list_url() -> String {
    format!("{}/latest.json", catalogue::ROOT)
}

/// Set for the editor a launch starts after installing it, naming that version.
const UPDATED: &str = "LLANDOW_EDITOR_UPDATED";

/// What a launch does about a newer editor, before anything opens.
#[derive(Debug, PartialEq)]
pub(crate) enum Launch {
    /// This is the newest editor, or the release list could not be read.
    Continue,
    /// This version replaced the editor on disk. Start it in place of this one.
    Restart { path: PathBuf, version: String },
    /// This copy installed the editor for this Windows user. Start the installed
    /// one in place of it. The installed one removes this copy.
    #[cfg(all(windows, target_arch = "x86_64"))]
    Installed { path: PathBuf, from: PathBuf },
    /// A newer editor is published and could not be installed.
    Quit(String),
}

/// A portable launch installs a newer published build and starts it, or
/// explains why installation failed and stops. If the release list is
/// unavailable the editor opens as usual.
pub(crate) fn before_opening(edition: &str) -> Launch {
    if DEVELOPMENT {
        return Launch::Continue;
    }
    let Ok(app) = Installation::current() else { return Launch::Continue };
    let client = catalogue::https();
    let target = format!("{}-{}", std::env::consts::OS, std::env::consts::ARCH);
    let previous = std::env::var(UPDATED).ok();
    if !portable(&app) {
        return Launch::Continue;
    }
    progress::while_checking(|| {
        #[cfg(all(windows, target_arch = "x86_64"))]
        match setup::settle(&app.path) {
            setup::Settled::Here => {}
            setup::Settled::Moved(path) => return Launch::Installed { path, from: app.path.clone() },
            setup::Settled::Failed(why) => return Launch::Quit(why),
        }
        bring_up_to_date(&client, Catalogue::fetch, edition, &target, &app, crate::BUILD, previous.as_deref())
    })
}

fn portable(app: &Installation) -> bool {
    matches!(app.format, "exe" | "bin" | "appimage")
}

fn bring_up_to_date<C: Source>(
    client: &C,
    fetch: impl FnOnce(&C) -> Result<Catalogue, String>,
    edition: &str,
    target: &str,
    app: &Installation,
    installed: &str,
    previous: Option<&str>,
) -> Launch {
    if !portable(app) {
        return Launch::Continue;
    }
    let Ok(feed) = fetch(client) else { return Launch::Continue };
    let Some(file) = feed.editor(edition, target, app.format, installed) else { return Launch::Continue };
    let version = &file.version;
    // The launch before this one installed it and this is still the older editor.
    if previous == Some(version.as_str()) {
        return Launch::Quit(format!(
            "LlandowEditor {version} was installed but this copy is still {installed}. Download it again from llandoweditor.tuning.wales."
        ));
    }
    progress::say(&format!("Downloading and installing LlandowEditor {version}..."));
    match app.download(file, client, || true).and_then(|stage| app.apply(stage, file)) {
        Ok(_) => Launch::Restart { path: app.path.clone(), version: version.clone() },
        Err(e) => Launch::Quit(format!(
            "LlandowEditor {version} is available and has to be installed before the editor opens. {e} You can also download it from llandoweditor.tuning.wales."
        )),
    }
}

/// Start the editor a launch has just installed, with the same arguments.
pub(crate) fn restart(path: &Path, version: &str) -> Result<(), String> {
    std::process::Command::new(path)
        .args(std::env::args_os().skip(1))
        .env(UPDATED, version)
        .spawn()
        .map(drop)
        .map_err(|e| format!("LlandowEditor {version} is installed. Start the editor again to use it. {e}"))
}

/// Start the editor this copy has just installed, with the same arguments.
#[cfg(all(windows, target_arch = "x86_64"))]
pub(crate) fn start_installed(path: &Path, from: &Path) -> Result<(), String> {
    std::process::Command::new(path)
        .args(std::env::args_os().skip(1))
        .env(setup::SOURCE, from)
        .spawn()
        .map(drop)
        .map_err(|e| format!("LlandowEditor is installed. Start it from the Start menu. {e}"))
}

#[derive(Default)]
pub(crate) struct Session {
    cancelled: AtomicBool,
    #[cfg(all(windows, target_arch = "x86_64"))]
    offer: AtomicBool,
    /// The extension check started before the window opened.
    #[cfg(all(windows, target_arch = "x86_64"))]
    early: Mutex<Option<Early>>,
    /// The list names a build that is not cached yet, and its download has begun.
    #[cfg(all(windows, target_arch = "x86_64"))]
    fetching: AtomicBool,
    /// The builds and the list that names them are in the cache.
    #[cfg(all(windows, target_arch = "x86_64"))]
    stored: AtomicBool,
    message: Mutex<String>,
    rescan: Mutex<Option<PathBuf>>,
    // Closing can interrupt a download, never an in-progress replacement.
    installing: Mutex<Option<Pending>>,
}

#[cfg(all(windows, target_arch = "x86_64"))]
struct Early {
    check: std::thread::JoinHandle<Result<companion::Change, String>>,
    /// What it cached was in place when the extensions were loaded, so it is what this launch runs.
    in_use: bool,
}

/// Held while one editor checks for updates. A second editor leaves the cache alone.
fn lock(dir: &Path) -> Result<std::fs::File, String> {
    std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    let lock = std::fs::File::options()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(dir.join("updates.lock"))
        .map_err(|e| e.to_string())?;
    lock.try_lock().map_err(|_| "Another editor is checking for updates.")?;
    Ok(lock)
}

fn session(ctx: &egui::Context) -> Option<Arc<Session>> {
    ctx.data_mut(|d| d.get_temp(egui::Id::unique("release-updates")))
}

pub(crate) fn status(ctx: &egui::Context) -> String {
    if DEVELOPMENT {
        return "Automatic updates run in release builds only.".into();
    }
    match session(ctx) {
        Some(s) if s.active() => s.message.lock().unwrap().clone(),
        _ => STARTUP.into(),
    }
}

pub(crate) fn refresh_plugins(ctx: &egui::Context, plugins: &mut crate::services::plugins::PluginsWindow) {
    #[cfg(all(windows, target_arch = "x86_64"))]
    if let Some(s) = session(ctx)
        && s.active()
        && s.offer.swap(false, Ordering::AcqRel)
    {
        for factory in cached_factories() {
            plugins.register_companion(factory);
        }
        plugins.rescan();
    }
    if let Some(s) = session(ctx)
        && s.rescan.lock().unwrap().take().as_deref() == Some(plugins.plugin_folder())
    {
        plugins.rescan();
    }
}

fn cached_factories() -> Vec<Box<dyn ExtensionFactory>> {
    #[cfg(all(windows, target_arch = "x86_64"))]
    if !DEVELOPMENT && let Some(dir) = crate::app::settings::config_dir() {
        return companion::load(&dir).unwrap_or_default();
    }
    Vec::new()
}

impl Session {
    fn active(&self) -> bool {
        !self.cancelled.load(Ordering::Acquire)
    }

    /// Before the extensions are loaded: bring the cached builds up to the
    /// publisher's list, so one published since the last run is used by this
    /// launch. A slow or absent site is not waited for beyond a moment.
    pub fn refresh_extensions(self: &Arc<Self>) {
        #[cfg(all(windows, target_arch = "x86_64"))]
        if !DEVELOPMENT
            && let Some(dir) = crate::app::settings::config_dir()
            && let Ok(app) = Installation::current()
            && app.format == "exe"
        {
            self.check_early(LIST_WAIT, DOWNLOAD_WAIT, move |session| {
                let _lock = lock(&dir)?;
                // Only under the lock: another editor may be writing there.
                companion::sweep(&dir);
                if let Some(home) = setup::home() {
                    install::remove_installed_stages(&app.path, &home);
                }
                companion::sync(session, &dir, &app.path, &catalogue::https())
            });
        }
    }

    #[cfg(all(windows, target_arch = "x86_64"))]
    fn check_early(
        self: &Arc<Self>,
        list: Duration,
        download: Duration,
        check: impl FnOnce(&Session) -> Result<companion::Change, String> + Send + 'static,
    ) {
        let (worker, (done, finished)) = (self.clone(), std::sync::mpsc::channel());
        let started = std::thread::Builder::new().name("extension-updates".into()).spawn(move || {
            let result = check(&worker);
            let _ = done.send(());
            result
        });
        let Ok(check) = started else { return };
        let since = std::time::Instant::now();
        // A dropped sender is a finished check too.
        while finished.recv_timeout(Duration::from_millis(10)) == Err(std::sync::mpsc::RecvTimeoutError::Timeout) {
            let limit = if self.fetching.load(Ordering::Acquire) { list + download } else { list };
            if since.elapsed() >= limit {
                break;
            }
        }
        *self.early.lock().unwrap() = Some(Early { check, in_use: false });
    }

    /// The extensions downloaded from the publisher's list, in its order.
    pub fn cached_extensions(&self) -> Vec<Box<dyn ExtensionFactory>> {
        // Builds are stored under this lock, so they are all in place or none is.
        #[cfg(all(windows, target_arch = "x86_64"))]
        let _stored = self.installing.lock().unwrap();
        #[cfg(all(windows, target_arch = "x86_64"))]
        if let Some(early) = self.early.lock().unwrap().as_mut() {
            early.in_use = self.stored.load(Ordering::Acquire);
        }
        cached_factories()
    }

    pub fn start(self: Arc<Self>, ctx: &egui::Context, edition: &'static str, folder: &Path) {
        if DEVELOPMENT {
            return;
        }
        ctx.data_mut(|d| d.insert_temp(egui::Id::unique("release-updates"), self.clone()));
        *self.message.lock().unwrap() = "Checking for editor and plugin updates…".into();
        let ctx = ctx.clone();
        let folder = folder.to_owned();
        let worker = self.clone();
        let started = std::thread::Builder::new().name("release-updates".into()).spawn(move || {
            let result = worker.check(&catalogue::https(), edition, &folder, &ctx);
            *worker.message.lock().unwrap() = result.unwrap_or_else(|error| error);
            ctx.request_repaint();
        });
        if started.is_err() {
            *self.message.lock().unwrap() = "Could not start the update check.".into();
        }
    }

    pub fn finish(&self, clean_exit: bool) {
        let cancelled = self.cancelled.swap(true, Ordering::AcqRel);
        let pending = self.installing.lock().unwrap().take();
        if clean_exit
            && !cancelled
            && let Some(installer) = pending
            && let Err(e) = installer.launch()
        {
            let _ = rfd::MessageDialog::new()
                .set_title("LlandowEditor update")
                .set_description(format!("Could not start the installer. {e}"))
                .show();
        }
    }

    fn check(&self, client: &impl Source, edition: &str, folder: &Path, ctx: &egui::Context) -> Result<String, String> {
        if !self.active() {
            return Err("Updates cancelled.".into());
        }
        let dir = crate::app::settings::config_dir().ok_or("Cannot find the settings folder.")?;
        // The check made before the window opened holds the lock until it ends.
        #[cfg(all(windows, target_arch = "x86_64"))]
        let early = self.early.lock().unwrap().take().map(|early| {
            let change = early.check.join().unwrap_or_else(|_| Err("The extension check stopped.".into()));
            companion::after_launch(change, early.in_use)
        });
        let _lock = lock(&dir)?;
        let installed = Installation::current();
        let feed = Catalogue::fetch(client);
        let mut notes = Vec::new();
        #[cfg(all(windows, target_arch = "x86_64"))]
        if edition == "open"
            && self.active()
            && let Ok(app) = &installed
            && app.format == "exe"
        {
            match early.unwrap_or_else(|| companion::sync(self, &dir, &app.path, client)) {
                Ok(companion::Change::First) => {
                    self.offer.store(true, Ordering::Release);
                    ctx.request_repaint();
                    notes.push("Extensions were downloaded from llandoweditor.tuning.wales. You can disable them in Plugins.".into());
                }
                Ok(companion::Change::Updated) => notes.push("Restart to use the updated extensions.".into()),
                Ok(companion::Change::None) => {}
                Err(e) => notes.push(format!("Extension check failed. {e}")),
            }
        }
        match feed {
            Ok(feed) if self.active() => {
                match installed.and_then(|app| self.editor(client, &feed, edition, &app, ctx)) {
                    Ok(Some(note)) | Err(note) => notes.push(note),
                    Ok(None) => {}
                }
                if self.active() && !feed.plugins.is_empty() && folder.is_absolute() {
                    self.plugins(client, &feed, folder, &mut notes, ctx)?;
                }
            }
            Ok(_) => return Err("Updates cancelled.".into()),
            Err(e) => notes.push(e),
        }
        if notes.is_empty() {
            notes.push(format!("Checked llandoweditor.tuning.wales. No newer releases for this installation ({}).", crate::BUILD));
        }
        Ok(notes.join(" "))
    }

    fn editor(
        &self,
        client: &impl Source,
        feed: &Catalogue,
        edition: &str,
        app: &Installation,
        ctx: &egui::Context,
    ) -> Result<Option<String>, String> {
        let target = format!("{}-{}", std::env::consts::OS, std::env::consts::ARCH);
        let Some(file) = feed.editor(edition, &target, app.format, crate::BUILD) else { return Ok(None) };
        let version = &file.version;
        *self.message.lock().unwrap() = format!("Downloading Llandow Editor {version}…");
        ctx.request_repaint();
        let stage = app.download(file, client, || self.active())?;
        let mut pending = self.installing.lock().unwrap();
        if !self.active() {
            return Ok(None);
        }
        *pending = app.apply(stage, file)?;
        Ok(Some(if pending.is_some() {
            format!("Version {version} will install when you close the editor.")
        } else {
            format!("Version {version} is installed. Restart the editor to use it.")
        }))
    }

    fn plugins(
        &self,
        client: &impl Source,
        feed: &Catalogue,
        folder: &Path,
        notes: &mut Vec<String>,
        ctx: &egui::Context,
    ) -> Result<(), String> {
        let installed = package::updates(folder)?;
        let host = std::sync::OnceLock::new();
        let mut updated = 0;
        for entry in &feed.plugins {
            let Some(package) = installed.get(&entry.id) else { continue };
            let file = &entry.file;
            if !package.is_older_than(&file.version) || !entry.replaces.iter().any(|hash| hash == package.sha256()) {
                continue;
            }
            if !self.active() {
                break;
            }
            let mut bytes = Vec::new();
            let result = file.download(client, &mut bytes, || self.active()).and_then(|()| {
                let _applying = self.installing.lock().unwrap();
                if !self.active() {
                    return Err("Update cancelled.".into());
                }
                let host = host.get_or_init(|| le_ext::Host::new(le_ext::Limits::default()));
                package.update(host, &file.version, bytes, crate::BUILD)
            });
            match result {
                Ok(_) => updated += 1,
                Err(e) => notes.push(format!("Could not update {}. {e}", entry.id)),
            }
        }
        if updated != 0 {
            *self.rescan.lock().unwrap() = Some(folder.to_owned());
            ctx.request_repaint();
            let noun = if updated == 1 { "plugin" } else { "plugins" };
            notes.push(format!("Updated {updated} {noun}. Review permissions in Plugins to enable the new versions."));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests;
