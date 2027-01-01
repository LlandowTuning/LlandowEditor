//! What the editor keeps for a plugin between calls, and hands it in the
//! context: its settings, its sign-in session, and (when granted) the install
//! serial number and a machine identifier.
//!
//! - **Settings** (`[[settings]]` in `plugin.toml`) are stored per plugin id in
//!   the per-user file `plugin-settings.json` (versioned, [`SETTINGS_VERSION`]).
//!   A `secret` setting is **not** written to that file: it goes in the
//!   operating system's credential store ([`crate::secrets`]), under a name
//!   that includes the plugin id. The file only records the *names* of a
//!   plugin's secret settings, so that "Forget" can remove them later.
//! - A plugin's **session** (what its sign-in handed back) is kept in the
//!   credential store too, under its own name. It is never written to a plain
//!   file, never shown, and has a [`Debug`](std::fmt::Debug) that says nothing.
//! - A plugin's **state** ([`ProviderState`]) follows from these without
//!   running any plugin code: a required setting that is empty is
//!   `NeedsConfiguration`; a plugin with an `[account]` and no session is
//!   `NeedsSignIn`; the answer to its `status` call, when it has one, is cached
//!   here.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fmt;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use le_services::ProviderState;
use serde::{Deserialize, Serialize};

use crate::identity::{Identity, MachineSecret};
use crate::manifest::{Capability, Manifest, Setting, SettingKind};
use crate::secrets::{SecretStore, session_key, setting_key};

/// The format number of the per-user `plugin-settings.json`. Its own number: a
/// file of another version, or with none, is not read (no values) and is copied
/// aside once as `plugin-settings.json.newer-<n>.bak` or
/// `plugin-settings.json.unreadable-<hash>.bak` before this build overwrites it
/// (`le_core::userfile`). A bump means that the old values are lost; update
/// `docs/PROJECT-FORMAT.md` ("Format versions").
pub const SETTINGS_VERSION: u32 = 1;

/// The file name in the per-user configuration folder.
pub const FILE_NAME: &str = "plugin-settings.json";

/// The longest a session may be (the opaque text a plugin hands back).
pub const MAX_SESSION_BYTES: usize = 16 * 1024;
/// The longest an account name may be.
pub const MAX_ACCOUNT_NAME: usize = 128;

/// What a plugin's sign-in handed back. The text is the plugin's own and is
/// given back to that plugin only.
#[derive(Clone, PartialEq, Eq)]
pub struct Session {
    secret: String,
    /// The name to show: the account the user signed in as.
    pub name: String,
    /// When it stops being good, seconds since 1970.
    pub expires_unix: Option<u64>,
}

impl fmt::Debug for Session {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Session(..)")
    }
}

#[derive(Serialize, Deserialize)]
struct SessionJson {
    session: String,
    #[serde(default)]
    name: String,
    #[serde(default)]
    expires_unix: Option<u64>,
}

impl Session {
    /// Checks the sizes: the session is 1 byte to 16 KiB; the name at most 128 characters without control characters.
    pub fn new(secret: String, name: String, expires_unix: Option<u64>) -> Result<Session, String> {
        if secret.is_empty() || secret.len() > MAX_SESSION_BYTES {
            return Err(format!("the session text must be 1 byte to {} KiB", MAX_SESSION_BYTES >> 10));
        }
        if name.chars().count() > MAX_ACCOUNT_NAME || name.chars().any(char::is_control) {
            return Err(format!("the account name must be at most {MAX_ACCOUNT_NAME} characters"));
        }
        Ok(Session { secret, name, expires_unix })
    }

    /// The opaque text the plugin gave. Only the host puts it in a context.
    pub(crate) fn secret(&self) -> &str {
        &self.secret
    }

    pub fn is_expired(&self, now_unix: u64) -> bool {
        self.expires_unix.is_some_and(|e| e <= now_unix)
    }

    fn to_json(&self) -> String {
        serde_json::to_string(&SessionJson { session: self.secret.clone(), name: self.name.clone(), expires_unix: self.expires_unix })
            .expect("session serialises")
    }

    fn from_json(text: &str) -> Option<Session> {
        let j: SessionJson = serde_json::from_str(text).ok()?;
        Session::new(j.session, j.name, j.expires_unix).ok()
    }
}

/// What one call hands a plugin besides the file: its settings, its session,
/// and what the host knows of this installation. The host decides what of it
/// the plugin sees (the serial number and the machine identifier only with
/// their capabilities).
#[derive(Clone, Default)]
pub struct Env {
    /// Every declared setting, by id: the value, else the default, else "".
    pub settings: BTreeMap<String, String>,
    pub session: Option<Session>,
    pub serial: Option<String>,
    pub machine_secret: Option<MachineSecret>,
    /// Whether the plugin can be used now; anything but ready refuses its commands and services.
    pub state: ProviderState,
}

impl fmt::Debug for Env {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Env")
            .field("settings", &self.settings.keys().collect::<Vec<_>>())
            .field("session", &self.session.is_some())
            .field("state", &self.state)
            .finish()
    }
}

#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct PluginValues {
    /// Non-secret settings the user has set.
    #[serde(default)]
    values: BTreeMap<String, String>,
    /// The ids of the secret settings that have a value in the credential store (names only).
    #[serde(default)]
    secrets: BTreeSet<String>,
}

#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct SettingsFile {
    #[serde(default)]
    plugins: BTreeMap<String, PluginValues>,
}

pub(crate) fn now_unix() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

/// Settings, sessions and identity for every plugin. One per editor; share it
/// in an `Arc`.
pub struct Environment {
    secrets: Arc<dyn SecretStore>,
    file: Option<PathBuf>,
    values: Mutex<SettingsFile>,
    /// Sessions already read from the credential store (`None`: there is none).
    sessions: Mutex<HashMap<String, Option<Session>>>,
    /// The last answer to a plugin's `status` call.
    statuses: Mutex<HashMap<String, ProviderState>>,
    identity: Identity,
}

impl Environment {
    /// `file` is `plugin-settings.json` (`None`: nothing is kept between runs).
    pub fn new(secrets: Arc<dyn SecretStore>, file: Option<PathBuf>, identity: Identity) -> Environment {
        let values = file.as_deref().map(load_file).unwrap_or_default();
        Environment { secrets, file, values: Mutex::new(values), sessions: Mutex::default(), statuses: Mutex::default(), identity }
    }

    /// An environment that keeps nothing and knows nothing, over an in-memory store (tests, tools).
    pub fn in_memory() -> Environment {
        Environment::new(Arc::new(crate::secrets::MemorySecretStore::new()), None, Identity::none())
    }

    pub fn identity(&self) -> &Identity {
        &self.identity
    }

    // ---- settings ---------------------------------------------------------------------

    /// What the user has set for `s` (`""` when nothing), not the default.
    fn stored(&self, plugin_id: &str, s: &Setting) -> Result<String, String> {
        if s.kind == SettingKind::Secret {
            return Ok(self.secrets.get(&setting_key(plugin_id, &s.id))?.unwrap_or_default());
        }
        let values = self.values.lock().unwrap_or_else(|e| e.into_inner());
        Ok(values.plugins.get(plugin_id).and_then(|p| p.values.get(&s.id)).cloned().unwrap_or_default())
    }

    /// The value in force: what was set, else the default, else "".
    pub fn setting(&self, manifest: &Manifest, id: &str) -> Result<String, String> {
        let s = manifest.setting(id).ok_or_else(|| format!("{} has no setting \"{id}\"", manifest.name))?;
        let v = self.stored(&manifest.id, s)?;
        Ok(if v.is_empty() { s.default.clone() } else { v })
    }

    /// Every declared setting by id, as the plugin is given them.
    pub fn settings(&self, manifest: &Manifest) -> Result<BTreeMap<String, String>, String> {
        manifest.settings.iter().map(|s| Ok((s.id.clone(), self.setting(manifest, &s.id)?))).collect()
    }

    /// Set a setting after checking the value. An empty value clears it. The
    /// plugin's cached `status` answer is dropped: it has to be asked again.
    pub fn set_setting(&self, manifest: &Manifest, id: &str, value: &str) -> Result<(), String> {
        let s = manifest.setting(id).ok_or_else(|| format!("{} has no setting \"{id}\"", manifest.name))?;
        s.check(value)?;
        let mut values = self.values.lock().unwrap_or_else(|e| e.into_inner());
        let mut next = values.clone();
        let entry = next.plugins.entry(manifest.id.clone()).or_default();
        if s.kind == SettingKind::Secret {
            let key = setting_key(&manifest.id, id);
            if value.is_empty() {
                self.secrets.delete(&key)?;
                entry.secrets.remove(id);
            } else {
                self.secrets.set(&key, value)?;
                entry.secrets.insert(id.to_string());
            }
        } else if value.is_empty() {
            entry.values.remove(id);
        } else {
            entry.values.insert(id.to_string(), value.to_string());
        }
        if entry.values.is_empty() && entry.secrets.is_empty() {
            next.plugins.remove(&manifest.id);
        }
        self.save(&next)?;
        *values = next;
        self.statuses.lock().unwrap_or_else(|e| e.into_inner()).remove(&manifest.id);
        Ok(())
    }

    /// Remove every setting of the plugin (the secret ones from the credential
    /// store too) and its session. The user asks for this; it is never done silently.
    pub fn forget(&self, plugin_id: &str) -> Result<(), String> {
        let mut values = self.values.lock().unwrap_or_else(|e| e.into_inner());
        let mut next = values.clone();
        if let Some(p) = next.plugins.remove(plugin_id) {
            for id in &p.secrets {
                self.secrets.delete(&setting_key(plugin_id, id))?;
            }
        }
        self.save(&next)?;
        *values = next;
        drop(values);
        self.clear_session(plugin_id)?;
        self.statuses.lock().unwrap_or_else(|e| e.into_inner()).remove(plugin_id);
        Ok(())
    }

    fn save(&self, file: &SettingsFile) -> Result<(), String> {
        let Some(path) = &self.file else { return Ok(()) };
        let write = || -> std::io::Result<()> {
            if let Some(dir) = path.parent() {
                std::fs::create_dir_all(dir)?;
            }
            le_core::userfile::before_overwrite_checked(path, SETTINGS_VERSION, |b| {
                !le_core::userfile::older_than(b, SETTINGS_VERSION) && serde_json::from_slice::<SettingsFile>(b).is_ok()
            })?;
            let value = le_core::userfile::stamped(serde_json::to_value(file).expect("settings serialise"), SETTINGS_VERSION);
            le_core::project::fsio::atomic_write(path, &serde_json::to_vec_pretty(&value).expect("settings serialise"))
        };
        write().map_err(|e| format!("the plugin settings could not be saved: {e}"))
    }

    /// The first required setting that is empty, as `"<name>: <label> is not set"`.
    pub fn missing_required(&self, manifest: &Manifest) -> Result<Option<String>, String> {
        for s in manifest.settings.iter().filter(|s| s.required) {
            if self.setting(manifest, &s.id)?.trim().is_empty() {
                return Ok(Some(format!("{}: {} is not set", manifest.name, s.label)));
            }
        }
        Ok(None)
    }

    // ---- sessions ---------------------------------------------------------------------

    /// The plugin's session. One that has expired is dropped (and forgotten
    /// from the credential store) and counts as none.
    pub fn session(&self, plugin_id: &str) -> Result<Option<Session>, String> {
        self.session_at(plugin_id, now_unix())
    }

    pub fn session_at(&self, plugin_id: &str, now: u64) -> Result<Option<Session>, String> {
        let cached = self.sessions.lock().unwrap_or_else(|e| e.into_inner()).get(plugin_id).cloned();
        let session = match cached {
            Some(s) => s,
            None => {
                let read = self.secrets.get(&session_key(plugin_id))?.and_then(|t| Session::from_json(&t));
                self.sessions.lock().unwrap_or_else(|e| e.into_inner()).insert(plugin_id.to_string(), read.clone());
                read
            }
        };
        match session {
            Some(s) if s.is_expired(now) => {
                self.clear_session(plugin_id)?;
                Ok(None)
            }
            other => Ok(other),
        }
    }

    pub fn set_session(&self, plugin_id: &str, session: Session) -> Result<(), String> {
        self.secrets.set(&session_key(plugin_id), &session.to_json())?;
        self.sessions.lock().unwrap_or_else(|e| e.into_inner()).insert(plugin_id.to_string(), Some(session));
        self.statuses.lock().unwrap_or_else(|e| e.into_inner()).remove(plugin_id);
        Ok(())
    }

    /// Forget the session (sign out).
    pub fn clear_session(&self, plugin_id: &str) -> Result<(), String> {
        self.secrets.delete(&session_key(plugin_id))?;
        self.sessions.lock().unwrap_or_else(|e| e.into_inner()).insert(plugin_id.to_string(), None);
        self.statuses.lock().unwrap_or_else(|e| e.into_inner()).remove(plugin_id);
        Ok(())
    }

    // ---- status -----------------------------------------------------------------------

    /// Remember the answer to a plugin's `status` call (`None` forgets it).
    pub fn set_status(&self, plugin_id: &str, state: Option<ProviderState>) {
        let mut s = self.statuses.lock().unwrap_or_else(|e| e.into_inner());
        match state {
            Some(state) => {
                s.insert(plugin_id.to_string(), state);
            }
            None => {
                s.remove(plugin_id);
            }
        }
    }

    pub fn status(&self, plugin_id: &str) -> Option<ProviderState> {
        self.statuses.lock().unwrap_or_else(|e| e.into_inner()).get(plugin_id).cloned()
    }

    // ---- state and the call environment ---------------------------------------------

    /// Whether the plugin can be used now, worked out without running any of
    /// its code, `granted` being what the user allowed it:
    ///
    /// 1. an `[account]` without the `net` capability granted: unavailable;
    /// 2. a required setting that is empty: needs configuration;
    /// 3. an `[account]` and no session: needs sign-in;
    /// 4. the cached answer of its `status` call, if it has one;
    /// 5. otherwise ready (until the first `status` answer arrives, too).
    pub fn state_of(&self, manifest: &Manifest, granted: &BTreeSet<Capability>) -> ProviderState {
        self.state_at(manifest, granted, now_unix())
    }

    pub fn state_at(&self, manifest: &Manifest, granted: &BTreeSet<Capability>, now: u64) -> ProviderState {
        let name = &manifest.name;
        let Some(account) = &manifest.account else {
            return match self.missing_required(manifest) {
                Ok(None) => ProviderState::Ready,
                Ok(Some(message)) => ProviderState::NeedsConfiguration { message },
                Err(reason) => ProviderState::Unavailable { reason: format!("{name}: {reason}") },
            };
        };
        if !granted.contains(&Capability::Net) {
            return ProviderState::Unavailable {
                reason: format!("{name}: the \"net\" capability has not been granted, and signing in to {} needs it", account.title),
            };
        }
        match self.missing_required(manifest) {
            Ok(None) => {}
            Ok(Some(message)) => return ProviderState::NeedsConfiguration { message },
            Err(reason) => return ProviderState::Unavailable { reason: format!("{name}: {reason}") },
        }
        match self.session_at(&manifest.id, now) {
            Ok(Some(_)) => {}
            Ok(None) => return ProviderState::NeedsSignIn { message: format!("{}: sign in to use this", account.title) },
            Err(reason) => return ProviderState::Unavailable { reason: format!("{name}: {reason}") },
        }
        if account.status
            && let Some(answer) = self.status(&manifest.id)
        {
            return answer;
        }
        ProviderState::Ready
    }

    /// What one call of this plugin is handed (see [`Env`]). Fails only when
    /// the credential store cannot be read.
    pub fn env_for(&self, manifest: &Manifest, granted: &BTreeSet<Capability>) -> Result<Env, String> {
        Ok(Env {
            settings: self.settings(manifest)?,
            session: if manifest.account.is_some() { self.session(&manifest.id)? } else { None },
            serial: self.identity.serial().map(str::to_string),
            machine_secret: if granted.contains(&Capability::MachineId) { self.identity.machine_secret() } else { None },
            state: self.state_of(manifest, granted),
        })
    }
}

fn load_file(path: &std::path::Path) -> SettingsFile {
    let Ok(bytes) = le_core::project::fsio::read_bounded(path, le_core::limits::MAX_SMALL_FILE_BYTES) else {
        return SettingsFile::default();
    };
    if le_core::userfile::stamp(&bytes) != le_core::userfile::Stamp::Version(SETTINGS_VERSION) {
        return SettingsFile::default();
    }
    serde_json::from_slice(&bytes).unwrap_or_default()
}

#[cfg(test)]
mod tests;
