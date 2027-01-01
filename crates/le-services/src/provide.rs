//! Services a provider offers the editor, and the registry that holds them.
//!
//! Besides commands a user runs by hand, a provider can offer **services**:
//! typed contracts the editor calls by itself at defined points. There are
//! five kinds, all with the same shape:
//!
//! | kind | what it does | contract |
//! |------|--------------|----------|
//! | checksum | compute or correct a checksum block (ECU-specific methods) | [`ChecksumRoutine`] |
//! | identify | say what ECU a binary is | [`Identifier`] |
//! | file-convert | turn an incoming file in any container format into binary elements | [`FileConverter`] |
//! | map-convert | turn a map-definition file of another format into `.ltdef` text | [`MapConverter`] |
//! | detect | find maps in a binary | [`MapDetector`] |
//!
//! The same service can come from a sandboxed WebAssembly plugin, from a native
//! compiled-in extension ([`Extension::provide`](crate::ui::Extension::provide)),
//! and later from other kinds of provider: the app only ever sees trait objects
//! and a [`ProviderInfo`]. Every trait is `Send + Sync`, blocks (call it off the
//! UI thread), answers with a message a user can act on, and cannot change the
//! project: what it returns is a proposal the app checks and previews.
//!
//! Each kind has a **contract version**: the version of that kind's inputs and
//! answers, so one kind can change without touching the others. [`CONTRACTS`]
//! says which versions this editor serves; a service outside the range is not
//! registered and the reason is kept ([`ServiceRegistry::unavailable`]).

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use le_core::checksum::{ChecksumRoutine, Registry};

use crate::detect::MapDetector;

/// Where a service comes from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ProviderSource {
    /// Part of the editor itself.
    BuiltIn,
    /// A native, compiled-in extension.
    Extension,
    /// A sandboxed WebAssembly plugin; `hash` pins the exact files (the same
    /// hash a grant is given for).
    Plugin { hash: String },
}

impl ProviderSource {
    /// The key a project file records the source under (`plugin`, `extension`, `built in`).
    pub fn key(&self) -> &'static str {
        match self {
            ProviderSource::BuiltIn => le_core::provenance::BUILT_IN,
            ProviderSource::Extension => le_core::provenance::EXTENSION,
            ProviderSource::Plugin { .. } => le_core::provenance::PLUGIN,
        }
    }

    pub fn label(&self) -> &'static str {
        match self {
            ProviderSource::BuiltIn => "built in",
            ProviderSource::Extension => "extension",
            ProviderSource::Plugin { .. } => "plugin",
        }
    }
}

/// Who offers one service, and which contract version of its kind it speaks.
/// Recorded with what a service produced, so a result can say exactly which
/// provider version and contract made it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProviderInfo {
    /// Stable and unique among the registry's providers of one kind. A plugin's
    /// is `<plugin id>/<service id>`.
    pub id: String,
    /// Shown to the user.
    pub name: String,
    /// The plugin's or extension's version.
    pub version: String,
    pub source: ProviderSource,
    /// The contract version of the service's kind in use (see [`CONTRACTS`]).
    pub contract: u32,
}

impl ProviderInfo {
    /// The provider as a project file records it: what made a result, which
    /// version of it, and for a plugin the hash of the files that ran.
    pub fn record(&self) -> le_core::provenance::ProviderRecord {
        le_core::provenance::ProviderRecord {
            id: self.id.clone(),
            name: self.name.clone(),
            version: self.version.clone(),
            source: self.source.key().to_string(),
            plugin_hash: match &self.source {
                ProviderSource::Plugin { hash } => Some(hash.clone()),
                _ => None,
            },
            contract: self.contract,
        }
    }
}

/// The five kinds of service.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ServiceKind {
    Checksum,
    Identify,
    FileConvert,
    MapConvert,
    Detect,
}

impl ServiceKind {
    pub const ALL: [ServiceKind; 5] =
        [ServiceKind::Checksum, ServiceKind::Identify, ServiceKind::FileConvert, ServiceKind::MapConvert, ServiceKind::Detect];

    /// The name used in `plugin.toml` and in messages.
    pub fn key(self) -> &'static str {
        match self {
            ServiceKind::Checksum => "checksum",
            ServiceKind::Identify => "identify",
            ServiceKind::FileConvert => "file-convert",
            ServiceKind::MapConvert => "map-convert",
            ServiceKind::Detect => "detect",
        }
    }

    pub fn from_key(key: &str) -> Option<ServiceKind> {
        ServiceKind::ALL.into_iter().find(|k| k.key() == key)
    }

    /// A plain name for the kind, for lists.
    pub fn title(self) -> &'static str {
        match self {
            ServiceKind::Checksum => "Checksum method",
            ServiceKind::Identify => "ECU identifier",
            ServiceKind::FileConvert => "File converter",
            ServiceKind::MapConvert => "Map definition converter",
            ServiceKind::Detect => "Map detector",
        }
    }

    /// Where the editor uses a service of this kind, as one plain phrase.
    pub fn used_by(self) -> &'static str {
        match self {
            ServiceKind::Checksum => "Checksums window",
            ServiceKind::Identify => "Identification",
            ServiceKind::FileConvert => "New project and import",
            ServiceKind::MapConvert => "Map import",
            ServiceKind::Detect => "Find maps",
        }
    }
}

/// The contract versions this editor serves for each kind, as `(kind, lowest,
/// highest)`. Native providers are checked against it when they register. (A
/// plugin is checked against the table of the interface it was built for, in
/// le-ext.)
pub const CONTRACTS: [(ServiceKind, u32, u32); 5] = [
    (ServiceKind::Checksum, 1, 1),
    (ServiceKind::Identify, 1, 1),
    (ServiceKind::FileConvert, 1, 1),
    (ServiceKind::MapConvert, 1, 1),
    (ServiceKind::Detect, 1, 1),
];

/// The versions served for `kind`.
pub fn contract_range(kind: ServiceKind) -> (u32, u32) {
    CONTRACTS.iter().find(|(k, ..)| *k == kind).map(|&(_, lo, hi)| (lo, hi)).unwrap_or((1, 1))
}

/// Whether this editor serves `contract` of `kind`, with the reason when not.
pub fn check_contract(kind: ServiceKind, contract: u32) -> Result<(), String> {
    let (lo, hi) = contract_range(kind);
    if contract > hi {
        Err(format!(
            "it speaks {} contract {contract}, and this LlandowEditor serves {}. Get a newer LlandowEditor, or a build of it for contract {hi}.",
            kind.key(),
            range_text(lo, hi)
        ))
    } else if contract < lo {
        Err(format!(
            "it speaks {} contract {contract}, which this LlandowEditor no longer serves (it serves {}). Get a newer build of it.",
            kind.key(),
            range_text(lo, hi)
        ))
    } else {
        Ok(())
    }
}

fn range_text(lo: u32, hi: u32) -> String {
    if lo == hi { format!("{lo}") } else { format!("{lo} to {hi}") }
}

// ---- identify -----------------------------------------------------------------

/// What an identifier is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct IdentifierInfo {
    pub name: String,
    pub description: String,
    /// The identify contract version it speaks.
    pub contract: u32,
}

/// What an identifier is given.
pub struct IdentifyInput<'a> {
    /// The file's name, when it has one.
    pub file_name: Option<&'a str>,
    pub bytes: &'a [u8],
}

/// What an identifier says about a binary.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Identified {
    pub maker: Option<String>,
    pub model: Option<String>,
    pub processor: Option<String>,
    /// "big" or "little".
    pub byte_order: Option<String>,
    pub software: Option<String>,
    pub hardware: Option<String>,
    /// 0 to 1: how sure the identifier is.
    pub confidence: f32,
    pub notes: Vec<String>,
}

impl Identified {
    /// Whether the answer names anything about the ECU. An answer with nothing
    /// in it is not an identification.
    pub fn says_anything(&self) -> bool {
        [&self.maker, &self.model, &self.processor, &self.software, &self.hardware]
            .iter()
            .any(|t| t.as_deref().is_some_and(|t| !t.trim().is_empty()))
    }
}

/// Says what ECU a binary is.
pub trait Identifier: Send + Sync {
    fn info(&self) -> IdentifierInfo;

    /// `Ok(None)`: not one of mine.
    fn identify(&self, input: &IdentifyInput<'_>) -> Result<Option<Identified>, String>;
}

// ---- converters ------------------------------------------------------------------

/// What a converter is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ConverterInfo {
    pub name: String,
    /// The file extensions it handles: lower case, no dot.
    pub extensions: Vec<String>,
    pub description: String,
    /// The contract version of its kind (file-convert or map-convert) it speaks.
    pub contract: u32,
}

/// One binary a converted file holds.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ConvertedElement {
    pub name: String,
    /// Where the bytes start in the processor's address space, when the format says.
    pub base_address: Option<u64>,
    pub bytes: Vec<u8>,
}

/// An incoming file turned into binary elements.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ConvertedFile {
    pub elements: Vec<ConvertedElement>,
    pub notes: Vec<String>,
}

impl ConvertedFile {
    /// At least one element, each within [`le_core::limits::MAX_ELEMENT_BYTES`].
    pub fn check(&self) -> Result<(), String> {
        if self.elements.is_empty() {
            return Err("it gave no binary".into());
        }
        if let Some(e) = self.elements.iter().find(|e| e.bytes.len() > le_core::limits::MAX_ELEMENT_BYTES) {
            return Err(format!(
                "\"{}\" is {} bytes, more than the {} bytes a binary may have",
                e.name,
                e.bytes.len(),
                le_core::limits::MAX_ELEMENT_BYTES
            ));
        }
        Ok(())
    }
}

/// Turns an incoming file (any container format) into binary elements.
pub trait FileConverter: Send + Sync {
    fn info(&self) -> ConverterInfo;

    /// Cheap: whether this looks like a file of the format. `head` is the
    /// first 4 KiB.
    fn recognises(&self, file_name: &str, head: &[u8]) -> bool;

    fn convert(&self, file_name: &str, bytes: &[u8]) -> Result<ConvertedFile, String>;
}

/// The binary a definition is being converted for.
pub struct ConvertTarget<'a> {
    pub image: &'a [u8],
    /// SHA-256 of `image`, hex.
    pub sha256: &'a str,
}

/// Turns a map-definition file of another format into `.ltdef` text.
pub trait MapConverter: Send + Sync {
    fn info(&self) -> ConverterInfo;

    fn recognises(&self, file_name: &str, head: &[u8]) -> bool;

    /// `.ltdef` JSON text. The app parses and validates it with the ordinary
    /// reader: a converter is never trusted to be valid.
    fn convert(&self, file_name: &str, bytes: &[u8], target: &ConvertTarget<'_>) -> Result<String, String>;
}

// ---- the registry ------------------------------------------------------------------

/// A service that was offered and not registered, and why. For the Plugins window.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Unavailable {
    pub provider: ProviderInfo,
    pub kind: ServiceKind,
    pub reason: String,
}

/// Whether a provider can be used right now. Every provider (a plugin, a
/// native extension) has one, kept in the registry; the default is
/// [`Ready`](ProviderState::Ready). A provider that is registered but not ready
/// is skipped by the `ready_*` lookups of [`ServiceRegistry`], which say who was
/// skipped and why, so the app can tell the user instead of silently using
/// nothing.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum ProviderState {
    /// It can be called.
    #[default]
    Ready,
    /// The user has to sign in to the service it talks to first.
    NeedsSignIn { message: String },
    /// A setting it needs has not been given.
    NeedsConfiguration { message: String },
    /// It cannot be used, with the reason.
    Unavailable { reason: String },
}

impl ProviderState {
    pub fn is_ready(&self) -> bool {
        matches!(self, ProviderState::Ready)
    }

    /// A short name for a list: "ready", "needs sign-in", "needs configuration" or "unavailable".
    pub fn label(&self) -> &'static str {
        match self {
            ProviderState::Ready => "ready",
            ProviderState::NeedsSignIn { .. } => "needs sign-in",
            ProviderState::NeedsConfiguration { .. } => "needs configuration",
            ProviderState::Unavailable { .. } => "unavailable",
        }
    }

    /// What to tell the user: the message or the reason. `None` when ready.
    pub fn message(&self) -> Option<&str> {
        match self {
            ProviderState::Ready => None,
            ProviderState::NeedsSignIn { message } | ProviderState::NeedsConfiguration { message } => Some(message),
            ProviderState::Unavailable { reason } => Some(reason),
        }
    }
}

/// A registered provider a `ready_*` lookup left out because it is not ready.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Skipped {
    pub provider: ProviderInfo,
    pub kind: ServiceKind,
    pub state: ProviderState,
}

impl Skipped {
    /// A sentence for the user: "X needs you to sign in: ...".
    pub fn message(&self) -> String {
        let name = &self.provider.name;
        let with = |what: &str, text: &str| if text.is_empty() { format!("{name} {what}.") } else { format!("{name} {what}: {text}") };
        match &self.state {
            ProviderState::Ready => format!("{name} is ready."),
            ProviderState::NeedsSignIn { message } => with("needs you to sign in", message),
            ProviderState::NeedsConfiguration { message } => with("needs to be configured", message),
            ProviderState::Unavailable { reason } => with("is not available", reason),
        }
    }
}

/// The ready providers of a lookup, and the ones left out with their state.
pub struct Ready<T: ?Sized> {
    pub ready: Vec<(ProviderInfo, Arc<T>)>,
    pub skipped: Vec<Skipped>,
}

impl<T: ?Sized> Ready<T> {
    /// One sentence for every skipped provider.
    pub fn skipped_messages(&self) -> Vec<String> {
        self.skipped.iter().map(Skipped::message).collect()
    }
}

/// Everything the registered providers offer. Providers are consulted in the
/// order they were added; the app adds built-ins, then extensions, then
/// plugins sorted by id, so the order is stable.
#[derive(Default, Clone)]
pub struct ServiceRegistry {
    checksums: Vec<(ProviderInfo, Arc<dyn ChecksumRoutine>)>,
    identifiers: Vec<(ProviderInfo, Arc<dyn Identifier>)>,
    file_converters: Vec<(ProviderInfo, Arc<dyn FileConverter>)>,
    map_converters: Vec<(ProviderInfo, Arc<dyn MapConverter>)>,
    detectors: Vec<(ProviderInfo, Arc<dyn MapDetector>)>,
    unavailable: Vec<Unavailable>,
    /// The state of each provider by id; a provider with none is ready.
    states: BTreeMap<String, ProviderState>,
}

fn put<T: ?Sized>(list: &mut Vec<(ProviderInfo, Arc<T>)>, info: ProviderInfo, service: Arc<T>) {
    list.retain(|(i, _)| i.id != info.id);
    list.push((info, service));
}

impl ServiceRegistry {
    pub fn new() -> Self {
        Self::default()
    }

    /// Checks the contract and adds the service, replacing one of the same
    /// kind with the same provider id. Out of range: not added, the reason is
    /// kept in [`unavailable`](Self::unavailable) and returned.
    fn admit(&mut self, kind: ServiceKind, info: &ProviderInfo) -> Result<(), String> {
        match check_contract(kind, info.contract) {
            Ok(()) => Ok(()),
            Err(reason) => {
                self.unavailable.push(Unavailable { provider: info.clone(), kind, reason: reason.clone() });
                Err(format!("{}: {reason}", info.name))
            }
        }
    }

    pub fn add_checksum(&mut self, info: ProviderInfo, routine: Arc<dyn ChecksumRoutine>) -> Result<(), String> {
        self.admit(ServiceKind::Checksum, &info)?;
        put(&mut self.checksums, info, routine);
        Ok(())
    }

    /// The identifier's own [`IdentifierInfo::contract`] is the one checked and recorded.
    pub fn add_identifier(&mut self, mut info: ProviderInfo, identifier: Arc<dyn Identifier>) -> Result<(), String> {
        info.contract = identifier.info().contract;
        self.admit(ServiceKind::Identify, &info)?;
        put(&mut self.identifiers, info, identifier);
        Ok(())
    }

    /// The converter's own [`ConverterInfo::contract`] is the one checked and recorded.
    pub fn add_file_converter(&mut self, mut info: ProviderInfo, converter: Arc<dyn FileConverter>) -> Result<(), String> {
        info.contract = converter.info().contract;
        self.admit(ServiceKind::FileConvert, &info)?;
        put(&mut self.file_converters, info, converter);
        Ok(())
    }

    /// The converter's own [`ConverterInfo::contract`] is the one checked and recorded.
    pub fn add_map_converter(&mut self, mut info: ProviderInfo, converter: Arc<dyn MapConverter>) -> Result<(), String> {
        info.contract = converter.info().contract;
        self.admit(ServiceKind::MapConvert, &info)?;
        put(&mut self.map_converters, info, converter);
        Ok(())
    }

    pub fn add_detector(&mut self, info: ProviderInfo, detector: Arc<dyn MapDetector>) -> Result<(), String> {
        self.admit(ServiceKind::Detect, &info)?;
        put(&mut self.detectors, info, detector);
        Ok(())
    }

    /// Record a service that could not be offered at all (a plugin that is not
    /// granted, say), for the Plugins window.
    pub fn note_unavailable(&mut self, provider: ProviderInfo, kind: ServiceKind, reason: String) {
        self.unavailable.push(Unavailable { provider, kind, reason });
    }

    pub fn checksums(&self) -> &[(ProviderInfo, Arc<dyn ChecksumRoutine>)] {
        &self.checksums
    }

    pub fn identifiers(&self) -> &[(ProviderInfo, Arc<dyn Identifier>)] {
        &self.identifiers
    }

    pub fn file_converters(&self) -> &[(ProviderInfo, Arc<dyn FileConverter>)] {
        &self.file_converters
    }

    pub fn map_converters(&self) -> &[(ProviderInfo, Arc<dyn MapConverter>)] {
        &self.map_converters
    }

    pub fn detectors(&self) -> &[(ProviderInfo, Arc<dyn MapDetector>)] {
        &self.detectors
    }

    /// Services offered and not registered, with the reason for each.
    pub fn unavailable(&self) -> &[Unavailable] {
        &self.unavailable
    }

    /// Every service registered, as `(kind, provider)`.
    pub fn providers(&self) -> Vec<(ServiceKind, &ProviderInfo)> {
        let mut out: Vec<(ServiceKind, &ProviderInfo)> = Vec::new();
        out.extend(self.checksums.iter().map(|(i, _)| (ServiceKind::Checksum, i)));
        out.extend(self.identifiers.iter().map(|(i, _)| (ServiceKind::Identify, i)));
        out.extend(self.file_converters.iter().map(|(i, _)| (ServiceKind::FileConvert, i)));
        out.extend(self.map_converters.iter().map(|(i, _)| (ServiceKind::MapConvert, i)));
        out.extend(self.detectors.iter().map(|(i, _)| (ServiceKind::Detect, i)));
        out
    }

    pub fn is_empty(&self) -> bool {
        self.providers().is_empty()
    }

    /// Add everything `other` holds after what is here (a provider id already
    /// here is replaced), and its notes about services left out.
    pub fn extend(&mut self, other: &ServiceRegistry) {
        for (i, s) in &other.checksums {
            put(&mut self.checksums, i.clone(), s.clone());
        }
        for (i, s) in &other.identifiers {
            put(&mut self.identifiers, i.clone(), s.clone());
        }
        for (i, s) in &other.file_converters {
            put(&mut self.file_converters, i.clone(), s.clone());
        }
        for (i, s) in &other.map_converters {
            put(&mut self.map_converters, i.clone(), s.clone());
        }
        for (i, s) in &other.detectors {
            put(&mut self.detectors, i.clone(), s.clone());
        }
        self.unavailable.extend(other.unavailable.iter().cloned());
        for (id, state) in &other.states {
            self.states.insert(id.clone(), state.clone());
        }
    }

    /// Take every service (and unavailable note) of the provider with this id out.
    pub fn remove_provider(&mut self, id: &str) {
        self.retain_providers(|i| i.id != id);
    }

    /// Keep only the providers `keep` says yes to, in every kind.
    pub fn retain_providers(&mut self, keep: impl Fn(&ProviderInfo) -> bool) {
        self.checksums.retain(|(i, _)| keep(i));
        self.identifiers.retain(|(i, _)| keep(i));
        self.file_converters.retain(|(i, _)| keep(i));
        self.map_converters.retain(|(i, _)| keep(i));
        self.detectors.retain(|(i, _)| keep(i));
        self.unavailable.retain(|u| keep(&u.provider));
        let kept: BTreeSet<String> = self.providers().into_iter().map(|(_, i)| i.id.clone()).collect();
        self.states.retain(|id, _| kept.contains(id));
    }

    /// Record the state of the provider with this id (`Ready` clears it).
    pub fn set_state(&mut self, provider_id: &str, state: ProviderState) {
        if state.is_ready() {
            self.states.remove(provider_id);
        } else {
            self.states.insert(provider_id.to_string(), state);
        }
    }

    /// The state of the provider with this id; ready when nothing was recorded.
    pub fn state_of(&self, provider_id: &str) -> ProviderState {
        self.states.get(provider_id).cloned().unwrap_or_default()
    }

    /// Every registered provider that is not ready, with its state.
    pub fn not_ready(&self) -> Vec<Skipped> {
        self.providers().into_iter().filter_map(|(kind, info)| self.skipped(kind, info)).collect()
    }

    fn skipped(&self, kind: ServiceKind, info: &ProviderInfo) -> Option<Skipped> {
        let state = self.state_of(&info.id);
        (!state.is_ready()).then(|| Skipped { provider: info.clone(), kind, state })
    }

    fn only_ready<T: ?Sized>(&self, kind: ServiceKind, list: &[(ProviderInfo, Arc<T>)]) -> Ready<T> {
        let mut out = Ready { ready: Vec::new(), skipped: Vec::new() };
        for (info, service) in list {
            match self.skipped(kind, info) {
                Some(s) => out.skipped.push(s),
                None => out.ready.push((info.clone(), service.clone())),
            }
        }
        out
    }

    /// The checksum routines whose provider is ready, and those skipped.
    pub fn ready_checksums(&self) -> Ready<dyn ChecksumRoutine> {
        self.only_ready(ServiceKind::Checksum, &self.checksums)
    }

    /// As [`checksum_registry`](Self::checksum_registry), with only the ready
    /// providers' routines, and the providers left out.
    pub fn ready_checksum_registry(&self) -> (Registry, Vec<Skipped>) {
        let ready = self.ready_checksums();
        let mut r = Registry::empty();
        for (_, routine) in &ready.ready {
            r.register_shared(routine.clone());
        }
        (r, ready.skipped)
    }

    /// The routine registered under this method id, and who provides it, whatever
    /// the provider's state.
    pub fn checksum_provider(&self, method_id: &str) -> Option<(ProviderInfo, Arc<dyn ChecksumRoutine>)> {
        self.checksums.iter().find(|(_, r)| r.info().id == method_id).map(|(i, r)| (i.clone(), r.clone()))
    }

    /// Why the checksum method `method_id` cannot be used now, or `None` when
    /// it can: the provider's own state message when it is registered and not
    /// ready, the reason it was left out when it was offered and could not be
    /// registered (not granted, changed, incompatible), else that nothing
    /// provides it. The text is what a block that names the method shows.
    pub fn checksum_unusable(&self, method_id: &str) -> Option<String> {
        if let Some((info, _)) = self.checksum_provider(method_id) {
            return self.skipped(ServiceKind::Checksum, &info).map(|s| s.message());
        }
        if let Some(u) = self.unavailable.iter().find(|u| u.kind == ServiceKind::Checksum && u.provider.id == method_id) {
            return Some(u.reason.clone());
        }
        Some(format!("No checksum method {method_id} is installed. The plugin or extension that provided it is missing."))
    }

    /// The registry of the ready checksum routines for the blocks that name
    /// `method_ids`: every routine of a ready provider, and for each id that
    /// cannot be used, the reason ([`checksum_unusable`](Self::checksum_unusable)),
    /// so verify and correct report those blocks as "cannot be checked".
    pub fn checksum_registry_for<'a>(&self, method_ids: impl IntoIterator<Item = &'a str>) -> Registry {
        let (mut registry, _) = self.ready_checksum_registry();
        for id in method_ids {
            if registry.get(id).is_none()
                && let Some(why) = self.checksum_unusable(id)
            {
                registry.mark_unavailable(id, why);
            }
        }
        registry
    }

    /// The identifiers whose provider is ready, and those skipped.
    pub fn ready_identifiers(&self) -> Ready<dyn Identifier> {
        self.only_ready(ServiceKind::Identify, &self.identifiers)
    }

    /// The map detectors whose provider is ready, and those skipped.
    pub fn ready_detectors(&self) -> Ready<dyn MapDetector> {
        self.only_ready(ServiceKind::Detect, &self.detectors)
    }

    /// The file extensions the ready converters of this kind declare (lower
    /// case, no dot), each once, for a file dialog's filter.
    pub fn ready_converter_extensions(&self, kind: ServiceKind) -> Vec<String> {
        let mut out: Vec<String> = match kind {
            ServiceKind::FileConvert => {
                self.only_ready(kind, &self.file_converters).ready.iter().flat_map(|(_, c)| c.info().extensions).collect()
            }
            ServiceKind::MapConvert => {
                self.only_ready(kind, &self.map_converters).ready.iter().flat_map(|(_, c)| c.info().extensions).collect()
            }
            _ => Vec::new(),
        };
        out.sort();
        out.dedup();
        out
    }

    /// As [`file_converter_for`](Self::file_converter_for), asking only the
    /// ready providers (a provider that is not ready is never called, so it
    /// cannot say whether it recognises the file). `skipped` lists the ones
    /// that are not ready and name this file's extension.
    pub fn ready_file_converters_for(&self, file_name: &str, head: &[u8]) -> Ready<dyn FileConverter> {
        let all = self.only_ready(ServiceKind::FileConvert, &self.file_converters);
        let ready = candidates_of(&all.ready, file_name, head, |c| c.info().extensions, |c, n, h| c.recognises(n, h));
        let ext = extension_of(file_name);
        let skipped = all
            .skipped
            .into_iter()
            .filter(|s| self.file_converters.iter().any(|(i, c)| i.id == s.provider.id && c.info().extensions.contains(&ext)))
            .collect();
        Ready { ready, skipped }
    }

    /// The ready file converters that declare this file's extension, whether or
    /// not they recognise its content. For a file none recognised: one with a
    /// converter's own extension goes to that converter, which then says what is
    /// wrong with it, instead of being read as something else.
    pub fn ready_file_converters_by_extension(&self, file_name: &str) -> Vec<(ProviderInfo, Arc<dyn FileConverter>)> {
        let ext = extension_of(file_name);
        self.only_ready(ServiceKind::FileConvert, &self.file_converters)
            .ready
            .into_iter()
            .filter(|(_, c)| c.info().extensions.contains(&ext))
            .collect()
    }

    /// As [`map_converter_for`](Self::map_converter_for), for ready providers only.
    pub fn ready_map_converters_for(&self, file_name: &str, head: &[u8]) -> Ready<dyn MapConverter> {
        let all = self.only_ready(ServiceKind::MapConvert, &self.map_converters);
        let ready = candidates_of(&all.ready, file_name, head, |c| c.info().extensions, |c, n, h| c.recognises(n, h));
        let ext = extension_of(file_name);
        let skipped = all
            .skipped
            .into_iter()
            .filter(|s| self.map_converters.iter().any(|(i, c)| i.id == s.provider.id && c.info().extensions.contains(&ext)))
            .collect();
        Ready { ready, skipped }
    }

    /// The checksum routines a project can use: every provided routine (the
    /// built-in generic algorithms need no registration).
    pub fn checksum_registry(&self) -> Registry {
        let mut r = Registry::empty();
        for (_, routine) in &self.checksums {
            r.register_shared(routine.clone());
        }
        r
    }

    /// File converters that claim this file: those listing its extension first,
    /// then the others that [`recognise`](FileConverter::recognises) it, each
    /// group in registration order. A converter is a candidate only if it
    /// recognises the file. `head` is the file's first 4 KiB. More than one
    /// candidate is for the user to choose between. Blocks while plugins answer.
    pub fn file_converter_for(&self, file_name: &str, head: &[u8]) -> Vec<(ProviderInfo, Arc<dyn FileConverter>)> {
        candidates(&self.file_converters, file_name, head, |c| c.info().extensions, |c, n, h| c.recognises(n, h))
    }

    /// As [`file_converter_for`](Self::file_converter_for), for definition files.
    pub fn map_converter_for(&self, file_name: &str, head: &[u8]) -> Vec<(ProviderInfo, Arc<dyn MapConverter>)> {
        candidates(&self.map_converters, file_name, head, |c| c.info().extensions, |c, n, h| c.recognises(n, h))
    }
}

/// The lower-case extension of a file name, without the dot.
pub fn extension_of(file_name: &str) -> String {
    let name = file_name.rsplit(['/', '\\']).next().unwrap_or(file_name);
    match name.rsplit_once('.') {
        Some((stem, ext)) if !stem.is_empty() => ext.to_ascii_lowercase(),
        _ => String::new(),
    }
}

fn candidates<T: ?Sized>(
    list: &[(ProviderInfo, Arc<T>)],
    file_name: &str,
    head: &[u8],
    extensions: impl Fn(&T) -> Vec<String>,
    recognises: impl Fn(&T, &str, &[u8]) -> bool,
) -> Vec<(ProviderInfo, Arc<T>)> {
    candidates_of(list, file_name, head, extensions, recognises)
}

fn candidates_of<T: ?Sized>(
    list: &[(ProviderInfo, Arc<T>)],
    file_name: &str,
    head: &[u8],
    extensions: impl Fn(&T) -> Vec<String>,
    recognises: impl Fn(&T, &str, &[u8]) -> bool,
) -> Vec<(ProviderInfo, Arc<T>)> {
    let ext = extension_of(file_name);
    let head = &head[..head.len().min(4096)];
    let mut out = Vec::new();
    let mut taken = BTreeSet::new();
    for by_extension in [true, false] {
        for (i, (info, service)) in list.iter().enumerate() {
            if taken.contains(&i) || extensions(service).contains(&ext) != by_extension {
                continue;
            }
            if recognises(service, file_name, head) {
                taken.insert(i);
                out.push((info.clone(), service.clone()));
            }
        }
    }
    out
}

#[cfg(test)]
mod tests;
