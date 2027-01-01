//! One service registry and compilation queue for the whole desktop.
//! Window controls and per-document work stay behind when the manager is lent.

use super::*;

pub(super) struct PluginManager {
    pub(super) connections: connections::Connections,
    pub(super) generation: u64,
    /// Provider replacement or withdrawal invalidates work using the registry.
    /// Background compilation alone must not invalidate opening-time requests.
    provider_revision: u64,
    /// Independent commands use only their own account and settings.
    module_revisions: BTreeMap<String, u64>,
    pub(super) folder: PathBuf,
    pub(super) settings_file: Option<PathBuf>,
    pub(super) grants_file: Option<PathBuf>,
    pub(super) host: OnceLock<Arc<Host>>,
    pub(super) limits: Limits,
    pub(super) found: Vec<Found>,
    pub(super) loaded: BTreeMap<String, Result<Loaded, String>>,
    /// Hashes of plugins whose module is still being compiled on a background thread.
    pub(super) checking: BTreeSet<String>,
    pub(super) check_rx: Option<Receiver<(String, Result<Loaded, String>)>>,
    /// The egui context, to wake the window when a check finishes.
    pub(super) repaint: Option<egui::Context>,
    pub(super) grants: Grants,
    pub(super) scanned: bool,
    pub(super) discovery: Option<discovery::Discovery>,
    /// Present only while the running extension can provide services.
    ext_provided: Option<ServiceRegistry>,
    #[cfg(test)]
    test_providers: Option<ServiceRegistry>,
    /// Every service on offer: the running extension's, then the granted plugins'.
    pub(super) services: ServiceRegistry,
    /// Plugin services that are not on offer, with the reason.
    pub(super) services_left_out: Vec<Unavailable>,
    /// The names of the plugins found, by id: what a provider is named after.
    pub(super) plugin_names: BTreeMap<String, String>,
    /// Settings, sessions and this installation's identity, shared with the extensions.
    pub(super) env: Arc<Environment>,
    /// Shared account calls and active sign-in.
    pub(super) acct: account::AccountUi,
}

impl PluginManager {
    pub(super) fn new(
        folder: PathBuf,
        settings_file: Option<PathBuf>,
        grants_file: Option<PathBuf>,
        limits: Limits,
        grants: Grants,
    ) -> Self {
        Self {
            connections: Default::default(),
            generation: 0,
            provider_revision: 0,
            module_revisions: BTreeMap::new(),
            folder,
            settings_file,
            grants_file,
            host: OnceLock::new(),
            limits,
            found: Vec::new(),
            loaded: BTreeMap::new(),
            checking: BTreeSet::new(),
            check_rx: None,
            repaint: None,
            grants,
            scanned: false,
            discovery: None,
            ext_provided: None,
            #[cfg(test)]
            test_providers: None,
            services: ServiceRegistry::new(),
            services_left_out: Vec::new(),
            plugin_names: BTreeMap::new(),
            // Nothing is kept anywhere until the app hands over the real one (see `set_environment`).
            env: Arc::new(Environment::in_memory()),
            acct: Default::default(),
        }
    }
}

impl PluginsWindow {
    pub(crate) fn plugin_folder(&self) -> &Path {
        &self.manager.folder
    }

    /// Native viewports render sequentially. Lend the live manager to the
    /// secondary window during its frame, returning it to the primary after.
    pub(crate) fn swap_manager(&mut self, other: &mut Self) {
        std::mem::swap(&mut self.manager, &mut other.manager);
        std::mem::swap(&mut self.extensions, &mut other.extensions);
        other.set_detector(self.detector.clone());
    }

    /// Pump only validation while the signed account is starting. Preserve
    /// open documents and pending edits if the download finishes mid-session.
    pub(crate) fn startup_login(&mut self, ctx: &egui::Context) -> bool {
        if self.manager.connections.checking_companion() {
            self.poll_connections(ctx);
            if self.manager.connections.checking_companion() {
                ctx.request_repaint_after(std::time::Duration::from_millis(50));
                return true;
            }
        }
        self.extensions.show_startup_login(ctx)
    }

    pub(crate) fn awaiting_login(&self) -> bool {
        self.manager.connections.checking_companion() || self.extensions.awaiting_login()
    }

    fn poll_connections(&mut self, ctx: &egui::Context) {
        self.poll_discovery();
        self.manager.repaint = Some(ctx.clone());
        self.manager.poll_checks();
        if self.manager.connections.has_pending() && self.manager.discovery.is_none() {
            self.activate_connections(ctx);
        }
    }

    pub(crate) fn pump(&mut self, ctx: &egui::Context) {
        self.locked = false;
        if let Some(host) = self.manager.host.get() {
            host.set_locked(false);
        }
        self.poll_connections(ctx);
        self.poll_account();
        if self.is_checking() {
            ctx.request_repaint_after(std::time::Duration::from_millis(100));
        }
        self.package_ui(ctx);
    }

    /// Use these settings, sessions and identity (the app's, kept on disk and in the
    /// operating system's credential store).
    pub fn set_environment(&mut self, env: Arc<Environment>) {
        self.manager.env = env;
        self.manager.generation = self.manager.generation.wrapping_add(1);
        self.manager.providers_changed();
    }

    /// Every service on offer right now: the running extension's (while it runs and
    /// does not cover the editor), then those of granted plugins. Kept up to
    /// date when plugins are rescanned, checked, granted or revoked and when the
    /// extension stops.
    pub fn services(&self) -> &ServiceRegistry {
        &self.manager.services
    }

    /// Services of plugins that are not on offer, with the reason for each.
    #[cfg(test)]
    pub fn services_left_out(&self) -> &[Unavailable] {
        &self.manager.services_left_out
    }

    /// The registry with the names of the plugins in it: what every window that
    /// uses a service is given.
    pub fn providers(&self) -> crate::services::providers::Providers<'_> {
        crate::services::providers::Providers::new(&self.manager.services, &self.manager.plugin_names)
    }

    /// Grant every plugin everything it asks for (tests only).
    #[cfg(test)]
    pub(crate) fn grant_everything(&mut self) {
        for f in self.manager.found.clone() {
            if let Ok(m) = &f.manifest {
                self.manager.grants.grant(m, &f.hash, &m.requested());
            }
        }
        self.manager.rebuild_services();
    }

    /// Offer these services as the running extension's (tests only).
    #[cfg(test)]
    pub(crate) fn provide_for_test(&mut self, provided: ServiceRegistry) {
        self.manager.test_providers = Some(provided);
        self.manager.providers_changed();
    }

    /// Wait for the background checks to finish (tests only).
    #[cfg(test)]
    pub(crate) fn finish_checks(&mut self) {
        let start = std::time::Instant::now();
        while start.elapsed() < crate::tests::PATIENCE {
            self.poll_discovery();
            self.manager.poll_checks();
            if !self.is_checking() {
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        panic!("the plugin checks did not finish");
    }

    pub(crate) fn generation(&self) -> u64 {
        self.manager.generation
    }

    /// Provider-dependent operations wait for discovery and compilation.
    pub fn is_checking(&self) -> bool {
        self.manager.is_checking()
    }

    /// Tell the window about the running extension, every frame: its services
    /// are asked for once per active session ([`Extension::provide`](le_services::ui::Extension::provide))
    /// and withdrawn while signed out, stopped or covering the editor.
    pub(crate) fn sync_extension(&mut self, account: Option<&crate::services::extensions::Guarded>, covered: bool) {
        let active = account.filter(|a| !covered && a.stopped().is_none() && a.state().is_ready());
        if active.is_some() != self.manager.ext_provided.is_some() {
            self.manager.ext_provided = active.map(|account| account.provide());
            self.manager.providers_changed();
        }
    }

    pub(crate) fn start_discovery(&mut self, ctx: &egui::Context) {
        self.manager.repaint = Some(ctx.clone());
        self.rescan();
    }

    pub fn rescan(&mut self) {
        self.document.invalidate_scan();
        self.select_after_scan = None;
        self.manager.scan();
    }

    fn poll_discovery(&mut self) {
        if self.seen_generation != self.manager.generation {
            self.document.invalidate_scan();
        }
        if let Some(scan) = &self.manager.discovery {
            let Some(result) = scan.poll() else { return };
            self.manager.discovery = None;
            if let Err(e) = result.and_then(|(found, problem)| {
                if let Some(why) = problem {
                    self.note = Some((false, format!("Could not install the bundled plugin. {why}")));
                }
                self.manager.begin_checks(found)
            }) {
                self.note = Some((false, e));
            }
        }
        // Another viewport may have polled the same manager first. Each
        // window refreshes its own selection against the published list.
        if self.seen_generation != self.manager.generation {
            self.seen_generation = self.manager.generation;
            let installed = self
                .select_after_scan
                .take()
                .filter(|(generation, _)| *generation == self.seen_generation)
                .and_then(|(_, hash)| self.manager.found.iter().position(|f| f.hash == hash));
            let previous = match &self.page {
                Page::Item(PluginKey::Module(path)) => self.manager.found.iter().position(|f| &f.folder == path),
                _ => None,
            };
            if let Some(index) = installed {
                self.open_item(PluginKey::Module(self.manager.found[index].folder.clone()));
            } else {
                self.pick(previous.unwrap_or_default());
            }
        }
    }

    #[cfg(test)]
    pub(super) fn finish_discovery(&mut self) {
        let start = std::time::Instant::now();
        while start.elapsed() < crate::tests::PATIENCE {
            self.poll_discovery();
            if self.manager.discovery.is_none() {
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        panic!("plugin discovery did not finish");
    }

    pub(super) fn save_grants(&mut self, message: String) {
        self.manager.generation = self.manager.generation.wrapping_add(1);
        self.seen_generation = self.manager.generation;
        self.document.invalidate_scan();
        self.note = Some((true, message));
        if let Some(f) = &self.manager.grants_file
            && let Err(e) = self.manager.grants.save(f)
        {
            self.note = Some((false, format!("Plugin preferences could not be saved: {e}")));
        }
    }

    pub(super) fn set_folder(&mut self, folder: PathBuf) {
        self.manager.folder = folder;
        if let Some(f) = &self.manager.settings_file {
            let mut settings = PluginSettings::load(f);
            settings.folder = Some(self.manager.folder.clone());
            if let Err(e) = settings.save(f) {
                self.note = Some((false, format!("Folder changed for this session only. Could not save it: {e}")));
            }
        }
        self.rescan();
    }
}

impl PluginManager {
    pub(super) fn is_checking(&self) -> bool {
        self.discovery.is_some() || !self.checking.is_empty()
    }

    /// A combined scan or native detector depends on the registry. A module
    /// command must survive unrelated providers signing in or out.
    pub(super) fn revision_for(&self, module: Option<&str>) -> u64 {
        match module {
            Some(id) => self.module_revisions.get(id).copied().unwrap_or_default(),
            None => self.provider_revision,
        }
    }

    pub(super) fn module_changed(&mut self, id: &str) {
        self.providers_changed();
        self.module_revisions.insert(id.into(), self.provider_revision);
    }

    fn providers_changed(&mut self) {
        self.provider_revision = self.provider_revision.wrapping_add(1);
        self.rebuild_services();
    }

    /// Put the registry together again: the extension's services, then those
    /// of each granted plugin that has been checked, by plugin id.
    pub(super) fn rebuild_services(&mut self) {
        let mut registry = ServiceRegistry::new();
        #[cfg(test)]
        if let Some(provided) = &self.test_providers {
            registry.extend(provided);
        }
        if let Some(provided) = &self.ext_provided {
            registry.extend(provided);
        }
        let mut left_out = Vec::new();
        let mut plugins: Vec<&Found> = self.found.iter().filter(|f| f.manifest.as_ref().is_ok_and(|m| m.connection.is_none())).collect();
        plugins.sort_by_key(|f| f.id());
        let host = self.host().clone();
        for f in plugins {
            if let Some(Ok(loaded)) = self.loaded.get(&f.hash) {
                left_out.extend(le_ext::services::provide_plugin(&host, loaded, &self.grants, &self.env, &mut registry));
            } else if let Ok(m) = &f.manifest {
                // Installed and not checked yet, so not granted either: whatever names one
                // of its services (a checksum block) says that, not that the plugin is gone.
                for s in &m.services {
                    let provider = le_services::ProviderInfo {
                        id: le_ext::services::provider_id(&m.id, &s.id),
                        name: s.title.clone(),
                        version: m.version.clone(),
                        source: le_services::ProviderSource::Plugin { hash: f.hash.clone() },
                        contract: s.contract(),
                    };
                    registry.note_unavailable(provider, s.kind(), format!("{}: disabled. Open Plugins to review and enable it.", m.name));
                }
            }
        }
        // The registry keeps the reasons too, for the windows that name a service.
        for u in &left_out {
            registry.note_unavailable(u.provider.clone(), u.kind, u.reason.clone());
        }
        self.services = registry;
        self.services_left_out = left_out;
        self.plugin_names = self.found.iter().filter_map(|f| f.manifest.as_ref().ok().map(|m| (m.id.clone(), m.name.clone()))).collect();
    }

    /// The host, made the first time a plugin is loaded.
    pub(super) fn host(&self) -> &Arc<Host> {
        self.host.get_or_init(|| Arc::new(Host::new(self.limits)))
    }

    /// Revoke the old list immediately. Dropping a previous discovery cancels
    /// it and dropping its check receiver stops any remaining compilation.
    fn scan(&mut self) {
        self.generation = self.generation.wrapping_add(1);
        self.scanned = true;
        self.discovery = None;
        self.check_rx = None;
        self.checking.clear();
        self.loaded.clear();
        self.found.clear();
        self.module_revisions.clear();
        self.rebuild_services();
        self.discovery = Some(discovery::Discovery::start(
            self.folder.clone(),
            self.repaint.clone(),
            self.connections.defaults(self.settings_file.clone()),
        ));
    }

    fn begin_checks(&mut self, found: Vec<Found>) -> Result<(), String> {
        self.found = found;
        if let Some(f) = &self.grants_file {
            self.grants = Grants::load(f);
        }
        let host = self.host().clone();
        let todo: Vec<Found> = self.found.iter().filter(|f| f.manifest.is_ok()).cloned().collect();
        // The worker is the last owner of each raw module until compilation.
        for plugin in &mut self.found {
            plugin.wasm = None;
        }
        self.checking = todo.iter().map(|f| f.hash.clone()).collect();
        // A new channel: the thread of an earlier scan finds its receiver gone and stops.
        let (tx, rx) = channel();
        self.check_rx = (!todo.is_empty()).then_some(rx);
        if !todo.is_empty() {
            let repaint = self.repaint.clone();
            if let Err(e) = std::thread::Builder::new().name("plugin-check".into()).spawn(move || {
                for f in todo {
                    let result = host.load(&f);
                    if tx.send((f.hash.clone(), result)).is_err() {
                        break;
                    }
                    if let Some(ctx) = &repaint {
                        ctx.request_repaint();
                    }
                }
            }) {
                self.check_rx = None;
                let problem = format!("Could not start plugin checks: {e}");
                for hash in std::mem::take(&mut self.checking) {
                    self.loaded.insert(hash, Err(problem.clone()));
                }
                self.rebuild_services();
                return Err(problem);
            }
        }
        self.rebuild_services();
        Ok(())
    }

    /// Take the results of the background checks that have arrived.
    pub(super) fn poll_checks(&mut self) {
        let Some(rx) = self.check_rx.take() else { return };
        let mut changed = false;
        let mut keep = true;
        loop {
            match rx.try_recv() {
                Ok((hash, result)) => {
                    self.checking.remove(&hash);
                    self.loaded.insert(hash, result);
                    changed = true;
                }
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => {
                    // The thread ended before it finished: what is left was not checked.
                    for hash in std::mem::take(&mut self.checking) {
                        self.loaded.insert(hash, Err("the check ended without an answer".into()));
                    }
                    changed = true;
                    keep = false;
                    break;
                }
            }
        }
        if self.checking.is_empty() {
            keep = false;
        }
        if keep {
            self.check_rx = Some(rx);
        }
        if changed {
            self.rebuild_services();
        }
    }
}
