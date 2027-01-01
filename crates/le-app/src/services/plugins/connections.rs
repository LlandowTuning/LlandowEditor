//! Data-only connection packages select an integration supplied by the editor.
//! The manifest cannot supply executable code, change the provider's hosts,
//! receive credentials or opt the user in to a service.
use super::*;
use le_ext::package;
use le_services::ui::ExtensionFactory;
use semver::Version;

#[derive(Default)]
pub(super) struct Connections {
    map_providers: Vec<le_services::ui::MapProvider>,
    expected: BTreeMap<&'static str, String>,
    pending: Vec<Pending>,
}

struct Pending {
    factory: Box<dyn ExtensionFactory>,
    signed_account: bool,
}

impl Connections {
    pub(super) fn has_pending(&self) -> bool {
        !self.pending.is_empty()
    }

    pub(super) fn checking_companion(&self) -> bool {
        self.pending.iter().any(|p| p.signed_account)
    }

    pub(super) fn known(&self, id: &str) -> bool {
        self.expected.contains_key(id)
    }

    pub(super) fn matches(&self, f: &Found) -> bool {
        f.manifest.as_ref().is_ok_and(|m| m.connection.is_some() && self.expected.get(m.id.as_str()) == Some(&f.hash))
            && package::is_package(&f.folder)
    }

    pub(super) fn accepts(&self, review: &package::Review) -> Result<(), String> {
        match (self.expected.get(review.manifest.id.as_str()), &review.manifest.connection) {
            (None, None) => Ok(()),
            (Some(hash), Some(_)) if *hash == review.hash => Ok(()),
            _ => Err("This build does not recognise that connection package. Use the package supplied with your editor.".into()),
        }
    }

    pub(super) fn defaults(&self, file: Option<PathBuf>) -> Defaults {
        Defaults {
            file,
            manifests: self.pending.iter().filter_map(|p| Some((p.factory.info().id, p.factory.connection_manifest()?))).collect(),
        }
    }
}

/// The scan worker seeds each bundled package once. Uninstalling or changing
/// the plugin folder never silently reinstalls a previously offered package.
pub(super) struct Defaults {
    file: Option<PathBuf>,
    manifests: Vec<(&'static str, &'static str)>,
}

impl Defaults {
    pub(super) fn install(self, root: &Path) -> Result<(), String> {
        let Some(file) = self.file else { return Ok(()) };
        if self.manifests.is_empty() {
            return Ok(());
        }
        // A damaged file may have recorded a removal: install nothing on its word.
        let Some(mut settings) = PluginSettings::load_known(&file) else { return Ok(()) };
        let host = OnceLock::new();
        for (id, text) in self.manifests {
            let first = settings.offered.insert(id.into());
            let hash = package::connection_hash(text.as_bytes())?;
            let known = settings.bundled_hashes.get(id);
            if !first && known == Some(&hash) {
                continue;
            }
            let bytes = package::connection_bytes(text.as_bytes())?;
            let review = package::review_bytes(host.get_or_init(|| Host::new(Limits::default())), root, bytes)?;
            // Adopt a legacy install only if it matches this build exactly.
            // Never replace a removed, unrecognised or locally modified file.
            let recognised = match &review.previous {
                None if first => {
                    review.install(false)?;
                    true
                }
                Some(old) if old.hash == hash => true,
                Some(old) if !first && known == Some(&old.hash) && newer_connection(old, &review.manifest.version) => {
                    review.install(true)?;
                    true
                }
                _ => false,
            };
            if recognised {
                settings.bundled_hashes.insert(id.into(), hash);
            }
            if first || recognised {
                settings.save(&file).map_err(|e| format!("Could not save the bundled plugin choice. {e}"))?;
            }
        }
        Ok(())
    }
}

fn newer_connection(old: &Found, version: &str) -> bool {
    let Ok(m) = &old.manifest else { return false };
    let (Ok(old), Ok(new)) = (Version::parse(&m.version), Version::parse(version)) else { return false };
    m.connection.is_some() && new.pre.is_empty() && old.cmp_precedence(&new).is_lt()
}

impl PluginsWindow {
    pub(crate) fn map_providers(&self) -> &[le_services::ui::MapProvider] {
        &self.manager.connections.map_providers
    }

    /// Only trusted application code registers a provider. A package cannot
    /// add a new one by copying its display name or choosing a matching ID.
    pub(crate) fn register_connections(&mut self, factories: Vec<Box<dyn ExtensionFactory>>, skip: bool) -> Vec<Box<dyn ExtensionFactory>> {
        self.register_factories(factories, skip, false)
    }

    /// Only the verified, host-bound native download enters this path. A
    /// manifest or an installed plugin cannot opt itself into startup.
    pub(crate) fn register_companion(&mut self, factory: Box<dyn ExtensionFactory>) {
        self.register_factories(vec![factory], false, true);
    }

    fn register_factories(
        &mut self,
        factories: Vec<Box<dyn ExtensionFactory>>,
        skip: bool,
        companion: bool,
    ) -> Vec<Box<dyn ExtensionFactory>> {
        let mut immediate = Vec::new();
        for factory in factories {
            // Trusted, static display metadata only. Old projects still have
            // their source IDs when a service is disabled or signed out.
            if let Some(provider) = factory.map_provider().filter(|p| p.id == factory.info().id) {
                self.manager.connections.map_providers.push(provider);
            }
            let Some(text) = factory.connection_manifest() else {
                immediate.push(factory);
                continue;
            };
            if skip {
                continue;
            }
            let info = factory.info();
            let Some(hash) = le_ext::Manifest::parse(text)
                .ok()
                .filter(|m| m.id == info.id && m.name == info.name && m.version == info.version && m.author == info.publisher)
                .and_then(|_| package::connection_hash(text.as_bytes()).ok())
            else {
                self.note = Some((false, format!("{} has an invalid bundled connection.", info.name)));
                continue;
            };
            self.manager.connections.expected.insert(info.id, hash);
            let signed_account = companion && info.uses.iter().any(|u| u.kind == le_services::ui::UseKind::SignIn);
            self.manager.connections.pending.push(Pending { factory, signed_account });
        }
        immediate
    }

    /// Finish only after duplicate detection and validation. Readiness of a
    /// connection does not depend on compilation of unrelated large plugins.
    pub(super) fn activate_connections(&mut self, ctx: &egui::Context) {
        for pending in std::mem::take(&mut self.manager.connections.pending) {
            let id = pending.factory.info().id;
            let Some(found) = self.manager.found.iter().find(|f| f.manifest.as_ref().is_ok_and(|m| m.id == id)) else { continue };
            if !self.manager.connections.matches(found) {
                continue;
            }
            if self.manager.checking.contains(&found.hash) {
                self.manager.connections.pending.push(pending);
            } else if self.manager.loaded.get(&found.hash).is_some_and(Result::is_ok) {
                self.extensions.offer_connection(pending.factory, pending.signed_account);
                ctx.request_repaint();
            }
        }
    }

    pub(super) fn connection_file(&self, id: &str) -> Option<&Found> {
        self.manager.found.iter().find(|f| self.manager.connections.matches(f) && f.manifest.as_ref().is_ok_and(|m| m.id == id))
    }
}
