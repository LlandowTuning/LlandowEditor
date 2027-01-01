//! ECU identification run in the background, so a slow service or a large
//! upload never holds up the window (SPEC3 §7.1). The result fills only the
//! ECU fields the user left empty, and is kept in `identity.json`.
//!
//! Identification that cannot run now (offline, locked, service down) goes
//! into the pending-work queue (`le_services::queue`, ONL-41) and is sent when
//! the gate opens. A file imported as a version is identified the same way
//! ([`queue_version`]); its answer is kept in `version-identity.json` and
//! compared with the project's. A processor in the answer fills the CPU
//! profile (SPEC3 ADR-4).

use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, TryRecvError};

use eframe::egui;
use le_core::index::keys;
use le_core::project::{ByteOrder, CpuProfile, ProfileSource, Project, SCHEMA_VERSION};
use le_core::view::DataView;
use le_services::Services;
use le_services::identify::{Outcome, cpu_hint};
use le_services::queue::{Added, Entry, Finished, Load, Queue, Request, Runner, Target};
use serde_json::{Value, json};

use crate::project::details::identity_fields;

pub struct Running {
    rx: Receiver<Outcome>,
}

/// A retaining lookup can never be adopted by the automatic retry queue.
pub(crate) struct MapLookup {
    running: Running,
    cancel: Arc<AtomicBool>,
}

impl MapLookup {
    pub(crate) fn poll(&self) -> Poll {
        self.running.poll()
    }
}

impl Drop for MapLookup {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Release);
    }
}

pub enum Poll {
    Waiting,
    Done(Outcome),
}

impl Running {
    /// Identify `bytes` on another thread. With no service (a dev build
    /// started without the gate) it finishes at once as unavailable.
    pub fn start(services: Option<Services>, element_id: String, bytes: Vec<u8>, ctx: &egui::Context) -> Self {
        Self::spawn(ctx, move || match services {
            Some(s) => s.identify(&element_id, &bytes),
            None => Outcome::Unavailable { detail: NO_SERVICE.into() },
        })
    }

    /// Explicit lookup only. The automatic queue must never inherit this permission.
    pub(crate) fn with_maps(services: Services, element: String, bytes: Vec<u8>, retain: bool, ctx: &egui::Context) -> MapLookup {
        let cancel = Arc::new(AtomicBool::new(false));
        let stop = cancel.clone();
        let running = Self::spawn(ctx, move || {
            if !retain || stop.load(Ordering::Acquire) {
                return Outcome::Unavailable { detail: "Permission to send and retain the file is required.".into() };
            }
            services.identify_with_maps_cancellable(&element, &bytes, retain, stop)
        });
        MapLookup { running, cancel }
    }

    fn spawn(ctx: &egui::Context, work: impl FnOnce() -> Outcome + Send + 'static) -> Self {
        let (tx, rx) = mpsc::channel();
        let ctx = ctx.clone();
        // A thread that cannot be started drops the sender with it, and the
        // lookup answers "identification stopped" (see poll).
        let _ = std::thread::Builder::new().name("lt-identify".into()).spawn(move || {
            let _ = tx.send(work());
            ctx.request_repaint();
        });
        Self { rx }
    }

    /// One that answers when the returned sender sends (tests).
    #[cfg(test)]
    pub fn pending() -> (Self, mpsc::Sender<Outcome>) {
        let (tx, rx) = mpsc::channel();
        (Self { rx }, tx)
    }

    pub fn poll(&self) -> Poll {
        match self.rx.try_recv() {
            Ok(o) => Poll::Done(o),
            Err(TryRecvError::Empty) => Poll::Waiting,
            Err(TryRecvError::Disconnected) => Poll::Done(Outcome::Unavailable { detail: "identification stopped".into() }),
        }
    }
}

/// The part numbers the service read from the file (`evidence`), whatever
/// it concluded: these are read from the bytes, not guessed.
fn evidence_fields(raw: &Value) -> Vec<(&'static str, String)> {
    let mut fields: Vec<(&'static str, String)> = Vec::new();
    let mut bosch = false;
    for item in raw.get("evidence").and_then(Value::as_array).into_iter().flatten() {
        let (Some(kind), Some(value)) = (item.get("kind").and_then(Value::as_str), item.get("value").and_then(Value::as_str)) else {
            continue;
        };
        let value = value.trim();
        let key = if kind.ends_with("Hardware") {
            keys::ECU_HARDWARE
        } else if kind.ends_with("Software") {
            keys::ECU_SOFTWARE
        } else {
            continue;
        };
        bosch |= kind.starts_with("Bosch");
        if !value.is_empty() && !fields.iter().any(|(k, _)| *k == key) {
            fields.push((key, value.to_string()));
        }
    }
    if bosch {
        fields.insert(0, (keys::ECU_MAKER, "Bosch".into()));
    }
    fields
}

/// What an answer can fill: the identity when matched, then the part
/// numbers read from the file. Earlier entries win.
pub fn fields(outcome: &Outcome) -> Vec<(&'static str, String)> {
    let (mut out, raw) = match outcome {
        Outcome::Matched { identity, raw } => (identity_fields(identity), raw),
        Outcome::Ambiguous { raw, .. } | Outcome::Unknown { raw } => (Vec::new(), raw),
        Outcome::Unavailable { .. } => return Vec::new(),
    };
    for (k, v) in evidence_fields(raw) {
        if !out.iter().any(|(have, _)| *have == k) {
            out.push((k, v));
        }
    }
    out
}

fn read_numbers(outcome: &Outcome) -> String {
    let parts: Vec<String> = fields(outcome).into_iter().map(|(_, v)| v).collect();
    parts.join(" · ")
}

/// Use the same validated identity for the summary and any map offers.
pub(crate) fn reply(outcome: &Outcome) -> Option<&Value> {
    match outcome {
        Outcome::Matched { raw, .. } | Outcome::Ambiguous { raw, .. } | Outcome::Unknown { raw } => Some(raw),
        Outcome::Unavailable { .. } => None,
    }
}

/// Opaque single-use references. The service checks the session and image
/// again when it releases each set of proposals.
pub(crate) struct IdentificationMaps {
    pub offers: Vec<(String, Option<MapGroup>)>,
    pub sha256: String,
    pub element: Option<String>,
}

/// Distinct owner keys keep the two provider classifications separate even
/// if the user renames the packs, or both sets refer to the same address.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum MapGroup {
    Confirmed,
    Potential,
}

impl MapGroup {
    pub(crate) fn owner(self) -> &'static str {
        match self {
            Self::Confirmed => "identification-confirmed",
            Self::Potential => "identification-potential",
        }
    }

    pub(crate) fn title(self) -> &'static str {
        match self {
            Self::Confirmed => "Confirmed maps",
            Self::Potential => "Potential maps",
        }
    }

    pub(crate) fn group_of(pack: &le_core::maps::Pack) -> Option<Self> {
        let (_, key) = pack.owner.as_deref()?.split_once(':')?;
        [Self::Confirmed, Self::Potential].into_iter().find(|group| group.owner() == key)
    }
}

fn groups(raw: &Value) -> &[Value] {
    // Older replies held a single public map result. A newer reply can
    // include the same result under the old key for earlier clients.
    if let Some(groups) = raw["mapOffers"].as_array() { groups } else { raw.get("mapOffer").map_or(&[], std::slice::from_ref) }
}

pub(crate) fn map_offers(outcome: &Outcome) -> Option<IdentificationMaps> {
    let raw = reply(outcome)?;
    let sha = raw["sha256"].as_str().filter(|s| s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit()))?;
    let mut offers = Vec::new();
    for entry in groups(raw) {
        if let Some(id) = entry["id"].as_str().filter(|s| !s.is_empty() && s.len() <= 64)
            && !offers.iter().any(|(old, _)| old == id)
        {
            let group = match entry["kind"].as_str() {
                Some("confirmed") => Some(MapGroup::Confirmed),
                Some("potential") => Some(MapGroup::Potential),
                _ => None,
            };
            offers.push((id.to_owned(), group));
        }
    }
    let element = raw.get("elementId").map(|v| v.as_str().unwrap_or_default().to_owned());
    (!offers.is_empty()).then(|| IdentificationMaps { offers, sha256: sha.to_owned(), element })
}

pub fn describe(outcome: &Outcome) -> String {
    let mut text = describe_answer(outcome);
    if let Some(raw) = reply(outcome) {
        for group in groups(raw) {
            let Some(count) = group["count"].as_u64() else { continue };
            let kind = match group["kind"].as_str() {
                Some("confirmed") => "confirmed",
                Some("potential") => "potential",
                _ => "public",
            };
            let plural = if count == 1 { "" } else { "s" };
            if raw.get("mapOffers").is_none()
                && let Some(name) = group["label"].as_str()
            {
                let number = if count == 0 { "no".to_owned() } else { count.to_string() };
                text.push_str(&format!(" · {name} found {number} {kind} map{plural}"));
            } else {
                text.push_str(&format!(" · {count} {kind} map{plural}"));
            }
        }
        if raw["mapStatus"].is_string() {
            text.push_str(" · Public map detection unavailable. Try again in Find maps.");
        }
        if raw["potentialMapStatus"].is_string() {
            text.push_str(" · Potential map detection unavailable. Try again in Find maps.");
        }
    }
    match outcome.local_provider() {
        Some(p) => format!("{text} (identified by {})", p.label()),
        None => text,
    }
}

/// The detail of an [`Outcome::Unavailable`] made here because no online
/// identification service is running at all (the open editor, or one started
/// without its extension), as against a service that did not answer.
const NO_SERVICE: &str = "no identification service is in use";

fn describe_answer(outcome: &Outcome) -> String {
    let numbers = read_numbers(outcome);
    match outcome {
        Outcome::Matched { .. } if numbers.is_empty() => "ECU identified".into(),
        Outcome::Matched { .. } => format!("ECU identified: {numbers}"),
        Outcome::Ambiguous { candidates, .. } => {
            format!("ECU identification found {} possible matches; check the ECU tab", candidates.len())
        }
        Outcome::Unknown { .. } if numbers.is_empty() => "ECU not recognised; fill in the ECU tab by hand".into(),
        Outcome::Unknown { .. } => format!("ECU not matched to a known type; read from the file: {numbers}"),
        // Nothing is waiting for anything: this build has no identification service.
        Outcome::Unavailable { detail } if detail == NO_SERVICE => {
            "No ECU identification service is in use. Fill in the ECU tab by hand.".into()
        }
        Outcome::Unavailable { detail } => format!("ECU identification pending: {detail}. It is sent again when the service answers"),
    }
}

/// "BoschSoftware" as "Bosch software".
fn kind_text(kind: &str) -> String {
    let mut out = String::new();
    for (i, c) in kind.chars().enumerate() {
        if c.is_uppercase() && i > 0 {
            out.push(' ');
            out.extend(c.to_lowercase());
        } else {
            out.push(c);
        }
    }
    out
}

/// The identity evidence saved for the project (`identity.json`), checked
/// against another file of the same ECU (VER-8): each part number the
/// service read, and what the other file holds at the same place. Empty
/// when nothing was saved, or nothing in it says where it was read.
pub fn evidence_in(raw: &Value, bytes: &[u8]) -> Vec<(String, bool)> {
    let mut out = Vec::new();
    for item in raw.get("evidence").and_then(Value::as_array).into_iter().flatten() {
        let (Some(kind), Some(value)) = (item.get("kind").and_then(Value::as_str), item.get("value").and_then(Value::as_str)) else {
            continue;
        };
        let Some(offset) = item.get("offset").and_then(Value::as_u64) else { continue };
        let len = item.get("length").and_then(Value::as_u64).unwrap_or(value.len() as u64);
        let found = usize::try_from(offset).ok().zip(usize::try_from(len).ok()).and_then(|(o, l)| bytes.get(o..o.checked_add(l)?));
        let what = format!("{} {value} at {offset:#X}", kind_text(kind));
        out.push(match found {
            Some(b) if b == value.as_bytes() => (format!("{what}: the same in this file"), true),
            Some(b) => (format!("{what}: this file has \"{}\"", String::from_utf8_lossy(b).trim()), false),
            None => (format!("{what}: outside this file"), false),
        });
    }
    out
}

/// Save the answer to the project, fill the ECU fields still empty and,
/// from a processor, the CPU profile. An unavailable answer is not saved:
/// the caller queues the project instead ([`queue_project`]).
pub fn apply(project: &mut Project, outcome: &Outcome) -> Result<(), le_core::project::Error> {
    apply_with_fields(project, outcome, fields(outcome))
}

/// New Project has already offered every suggested field for review. A blank
/// there is a decision to leave it empty. Still retain evidence and CPU hints.
pub(crate) fn apply_reviewed(project: &mut Project, outcome: &Outcome) -> Result<(), le_core::project::Error> {
    apply_with_fields(project, outcome, Vec::new())
}

fn apply_with_fields(
    project: &mut Project,
    outcome: &Outcome,
    suggestions: Vec<(&'static str, String)>,
) -> Result<(), le_core::project::Error> {
    let raw = match outcome {
        Outcome::Matched { raw, .. } | Outcome::Ambiguous { raw, .. } | Outcome::Unknown { raw } => raw.clone(),
        Outcome::Unavailable { .. } => return Ok(()),
    };
    match outcome.local_provider() {
        // Kept as the answer of the provider that gave it, never as the online service's.
        Some(p) => project.set_identity_from(&format!("local identification by {}", p.label()), raw)?,
        None => project.set_identity(raw)?,
    }
    for (key, value) in suggestions {
        if project.manifest().properties.get(key).is_none_or(|v| v.trim().is_empty()) {
            project.set_property(key, &value)?;
        }
    }
    fill_cpu_profile(project, outcome)?;
    Ok(())
}

// ----- CPU profile (SPEC3 ADR-4) -----

/// Fill the CPU profile from the processor the service named, unless the
/// user set one. A processor this build does not know is still shown (the
/// `processor` property) but sets no profile, so no byte order is assumed.
/// Returns whether the profile changed.
pub fn fill_cpu_profile(project: &mut Project, outcome: &Outcome) -> Result<bool, le_core::project::Error> {
    let Some(name) = outcome.processor() else { return Ok(false) };
    if project.manifest().cpu_profile.as_ref().is_some_and(|p| p.source == ProfileSource::User) {
        return Ok(false);
    }
    let Some(hint) = cpu_hint(name) else { return Ok(false) };
    let profile = CpuProfile {
        extra: Default::default(),
        name: name.trim().to_string(),
        pointer_width: hint.pointer_bits,
        byte_order: if hint.big_endian { ByteOrder::Big } else { ByteOrder::Little },
        source: ProfileSource::Identification,
    };
    if project.manifest().cpu_profile.as_ref() == Some(&profile) {
        return Ok(false);
    }
    project.set_cpu_profile(Some(profile))?;
    Ok(true)
}

/// One line for the project properties.
pub fn describe_cpu(profile: &CpuProfile) -> String {
    let order = match profile.byte_order {
        ByteOrder::Big => "Motorola (HiLo)",
        ByteOrder::Little => "Intel (LoHi)",
    };
    let source = match profile.source {
        ProfileSource::Identification => "from identification",
        ProfileSource::User => "set by you",
    };
    let family = cpu_hint(&profile.name).map(|h| format!(" ({})", h.family)).unwrap_or_default();
    format!("{}{family}: {order}, {}-bit pointers, {source}", profile.name, profile.pointer_width)
}

/// The default byte order for new views and maps: the CPU profile's, until
/// the user picks one. A project with a saved view counts as picked; so does
/// any byte order change after the project opens that was not made here.
#[derive(Default)]
pub struct ByteOrderDefault {
    chosen: bool,
    seen: Option<bool>,
}

fn set_hilo(view: &mut DataView, hilo: bool) -> bool {
    if view.hilo() == hilo && view.prefer_hilo == hilo {
        return false;
    }
    view.prefer_hilo = hilo;
    if view.mode.width() > 1 {
        view.mode = le_core::DataMode::of(view.mode.width(), view.mode.is_float(), hilo);
    }
    true
}

/// HiLo (true) or LoHi (false) from the project's CPU profile.
pub fn profile_hilo(project: &Project) -> Option<bool> {
    project.manifest().cpu_profile.as_ref().map(|p| p.byte_order == ByteOrder::Big)
}

impl ByteOrderDefault {
    /// A project was opened and its saved view, if any, applied to `view`.
    /// Returns whether `view` changed.
    pub fn opened(&mut self, project: &Project, view: &mut DataView) -> bool {
        self.chosen = project.view_settings().is_some();
        let changed = !self.chosen && profile_hilo(project).is_some_and(|h| set_hilo(view, h));
        self.seen = Some(view.hilo());
        changed
    }

    /// Call each frame with the view on screen.
    pub fn observe(&mut self, view: &DataView) {
        if self.seen.is_some_and(|s| s != view.hilo()) {
            self.chosen = true;
        }
        self.seen = Some(view.hilo());
    }

    /// Identification has just set the CPU profile. Returns whether `view` changed.
    pub fn profile_changed(&mut self, project: &Project, view: &mut DataView) -> bool {
        let changed = !self.chosen && profile_hilo(project).is_some_and(|h| set_hilo(view, h));
        self.seen = Some(view.hilo());
        changed
    }
}

// ----- identification by the identifiers of the service registry -----

/// The identifiers of plugins and extensions asked about a project's file, on
/// another thread: a plugin may take seconds. Nothing is sent anywhere and
/// nothing is queued: the answer is saved when it arrives
/// ([`EditorWindow::poll_local_identification`](crate::EditorWindow)).
pub struct LocalRun {
    pub root: std::path::PathBuf,
    rx: crate::app::background::Background<le_services::identify::LocalIdentification>,
    /// The user asked for it (a nobody-knows answer is then said, not kept quiet).
    pub asked: bool,
    /// Identifiers that were not asked because they are not ready, one sentence each.
    pub skipped: Vec<String>,
}

impl LocalRun {
    pub fn start(
        registry: &le_services::ServiceRegistry,
        root: std::path::PathBuf,
        file_name: Option<String>,
        bytes: Vec<u8>,
        ctx: &egui::Context,
        asked: bool,
    ) -> Self {
        let ready = registry.ready_identifiers();
        let skipped = ready.skipped_messages();
        let rx = crate::app::background::Background::spawn(ctx, "lt-identify-local", move || {
            crate::services::extensions::inside(|| le_services::identify::identify_locally(&ready, file_name.as_deref(), &bytes))
                .unwrap_or_else(|_| le_services::identify::LocalIdentification {
                    best: None,
                    problems: vec!["an identifier stopped after an internal error".into()],
                    asked: ready.ready.len(),
                })
        });
        Self { root, rx, asked, skipped }
    }

    pub fn poll(&self) -> Option<le_services::identify::LocalIdentification> {
        self.rx.poll().map(|answer| {
            answer.unwrap_or_else(|failed| le_services::identify::LocalIdentification {
                best: None,
                problems: vec![failed.message("identification stopped")],
                asked: 0,
            })
        })
    }
}

// ----- the pending-work queue (ONL-41) -----

/// Queue identification of the project's first import. Nothing is added for
/// a project already identified or read-only.
pub fn queue_project(queue: &mut Queue, project: &Project) -> Added {
    project_request(project).map_or(Added::Refused, |request| queue.add(request))
}

/// Keep a new project's lookup alive through document switches and window close.
pub fn adopt(queue: &mut Queue, project: &Project, running: Running) -> Added {
    project_request(project).map_or(Added::Refused, |request| queue.adopt(request, running.rx))
}

fn project_request(project: &Project) -> Option<Request> {
    // A saved answer, or an `identity.json` from a newer build that must not be written over.
    if !project.is_writable()
        || project.identity().is_some()
        || project.report().newer_files.iter().any(|f| f.name == le_core::project::IDENTITY)
    {
        return None;
    }
    let e = &project.manifest().elements[0];
    Some(Request {
        project_id: project.manifest().project_id.clone(),
        project_root: project.root().to_path_buf(),
        element_id: e.element_id.clone(),
        sha256: e.sha256.clone(),
        length: e.length,
        target: Target::Project,
    })
}

/// **Call this after [`Project::import_version`]** with the new version's
/// ID (SPEC3 ONL-1: importing a binary as a version identifies it). The
/// bytes are not copied: they are read from the project when the request is
/// sent, now if the gate is open or later if not. The answer is kept with
/// the version ([`version_identity`]) and compared with the project's.
pub fn queue_version(queue: &mut Queue, project: &Project, version_id: &str) -> Added {
    // Identity storage and delivery are keyed to the first element. Never
    // send an unrelated primary image when importing a secondary element.
    if project.active_index() != 0 {
        return Added::Refused;
    }
    // A `version-identity.json` from a newer build is not written over, so an answer could not be kept.
    if project.report().newer_files.iter().any(|f| f.name == VERSION_IDENTITY) {
        return Added::Refused;
    }
    let element = &project.manifest().elements[0];
    let Some(hash) = project.versions().version(version_id).and_then(|v| v.elements.get(&element.element_id)) else {
        return Added::Refused;
    };
    queue.add(Request {
        project_id: project.manifest().project_id.clone(),
        project_root: project.root().to_path_buf(),
        element_id: element.element_id.clone(),
        sha256: hash.sha256.clone(),
        length: hash.length,
        target: Target::Version { version_id: version_id.to_string() },
    })
}

/// What the queue uses to send work: the online services, bytes read
/// from the project folder, and a repaint when an answer is in.
pub fn runner(services: Services, ctx: &egui::Context) -> Runner {
    let ctx = ctx.clone();
    Runner { service: services, load: Arc::new(load), wake: Arc::new(move || ctx.request_repaint()) }
}

/// Read a queued entry's bytes from its project, without taking the writer
/// lock, so the editor (this one or another) is not disturbed.
fn load(entry: &Entry) -> Load {
    match entry.project_root.join(le_core::project::MANIFEST).try_exists() {
        Ok(false) => return Load::Gone("the project folder is gone".into()),
        Err(e) => return Load::Later(e.to_string()),
        Ok(true) => {}
    }
    let project = match Project::open_read_only(&entry.project_root) {
        Ok(p) => p,
        Err(e) => return Load::Later(e.to_string()),
    };
    if project.manifest().project_id != entry.project_id {
        return Load::Gone("another project is in that folder now".into());
    }
    let Some(i) = project.manifest().elements.iter().position(|e| e.element_id == entry.element_id) else {
        return Load::Gone("the element no longer exists".into());
    };
    for target in &entry.targets {
        if !delivery::matches_source(entry, target, project.manifest(), project.versions()) {
            continue;
        }
        let bytes = match target {
            Target::Project => project.first_import(i),
            Target::Version { version_id } => project.version_bytes(version_id, i),
        };
        match bytes {
            Ok(b) => return Load::Bytes(b.to_vec()),
            Err(e) => return Load::Later(e.to_string()),
        }
    }
    Load::Gone("the queued source was deleted or changed".into())
}

mod delivery;
pub use delivery::deliver;

// ----- identification of versions (ONL-1) -----

/// Kept beside `identity.json`: one answer per version imported from a file.
pub use le_core::project::VERSION_IDENTITY;

/// A version's identification, as saved.
#[derive(Debug, Clone, PartialEq)]
pub struct VersionIdentity {
    pub outcome: Outcome,
    /// Set when the answer disagrees with the project's own ECU.
    pub different_ecu: Option<String>,
}

/// `version-identity.json`, checked as every project file is
/// (`le_core::project::schema`): a missing file is an empty one; no
/// `schemaVersion`, 0, a shape that is not `{"versions": {…}}`, or a number
/// newer than this build reads is an error naming the file. Such a file is
/// never replaced.
fn read_version_file(root: &Path) -> Result<Value, String> {
    let path = root.join(VERSION_IDENTITY);
    let bytes = match le_core::project::fsio::read_confined(root, &path, le_core::limits::MAX_PROJECT_JSON_BYTES) {
        Ok(b) => b,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(json!({ "schemaVersion": SCHEMA_VERSION, "versions": {} })),
        Err(e) => return Err(format!("{}: {e}", path.display())),
    };
    let value: Value = serde_json::from_slice(&bytes).map_err(|e| format!("{}: not valid JSON: {e}", path.display()))?;
    le_core::project::schema::check(&path, &value).map_err(|e| e.to_string())?;
    if !value["versions"].is_object() {
        return Err(format!("{}: \"versions\" is not an object", path.display()));
    }
    Ok(value)
}

/// Read the saved answers once for a complete version list. The project
/// identity can arrive after a version's answer, so compare against it now.
pub(crate) fn version_identities(project: &Project) -> Result<std::collections::BTreeMap<String, VersionIdentity>, String> {
    let mut file = read_version_file(project.root())?;
    let mine = project.identity().and_then(|raw| Outcome::from_saved(&raw));
    let element = &project.manifest().elements[0].element_id;
    let Some(records) = file["versions"].as_object_mut() else { return Ok(Default::default()) };
    Ok(std::mem::take(records)
        .into_iter()
        .filter_map(|(id, record)| {
            if record["elementId"].as_str().is_some_and(|saved| saved != element) {
                return None;
            }
            let outcome = Outcome::from_saved(&record["result"])?;
            let different_ecu = match &mine {
                Some(project_outcome) => different_ecu(project_outcome, &outcome),
                None => record["differentEcu"].as_str().map(str::to_owned),
            };
            Some((id, VersionIdentity { outcome, different_ecu }))
        })
        .collect())
}

#[cfg(test)]
pub fn version_identity(project: &Project, version_id: &str) -> Option<VersionIdentity> {
    project.version(version_id)?;
    version_identities(project).ok()?.remove(version_id)
}

/// Save a version's answer and compare it with the project's. Returns the
/// mismatch text when the version looks like a different ECU.
pub fn apply_version(project: &mut Project, version_id: &str, outcome: &Outcome) -> Result<Option<String>, String> {
    if !project.is_writable() {
        return Err("the project is read-only".into());
    }
    let raw = match outcome {
        Outcome::Matched { raw, .. } | Outcome::Ambiguous { raw, .. } | Outcome::Unknown { raw } => raw.clone(),
        Outcome::Unavailable { .. } => return Ok(None),
    };
    if project.versions().version(version_id).is_none() {
        return Err("the version was deleted".into());
    }
    let mine = project.identity().and_then(|r| Outcome::from_saved(&r));
    let mismatch = mine.as_ref().and_then(|m| different_ecu(m, outcome));
    let mut file = read_version_file(project.root())?;
    file["versions"][version_id] = json!({
        "obtainedAt": le_core::project::fsio::now_utc(),
        "source": "Online identification",
        "elementId": project.manifest().elements[0].element_id,
        "result": raw,
        "differentEcu": mismatch,
    });
    let mut bytes = serde_json::to_vec_pretty(&file).map_err(|e| e.to_string())?;
    bytes.push(b'\n');
    let path = project.root().join(VERSION_IDENTITY);
    le_core::project::fsio::atomic_write(&path, &bytes).map_err(|e| format!("{}: {e}", path.display()))?;
    Ok(mismatch)
}

/// "This version looks like a different ECU" when maker, model, hardware
/// number or processor are known on both sides and disagree. Software and
/// calibration numbers are expected to change between versions and are not
/// compared. A model that only adds detail (ME7 and ME7.0) is not a conflict.
pub fn different_ecu(project: &Outcome, version: &Outcome) -> Option<String> {
    const COMPARED: [(&str, &str); 4] =
        [(keys::ECU_MAKER, "maker"), (keys::ECU_MODEL, "model"), (keys::ECU_HARDWARE, "hardware"), (keys::PROCESSOR, "processor")];
    let (a, b) = (fields(project), fields(version));
    let get = |f: &[(&'static str, String)], k: &str| f.iter().find(|(key, _)| *key == k).map(|(_, v)| v.trim().to_ascii_uppercase());
    let diffs: Vec<String> = COMPARED
        .iter()
        .filter_map(|(key, label)| {
            let (x, y) = (get(&a, key)?, get(&b, key)?);
            let agree = if *key == keys::ECU_MODEL { x.starts_with(&y) || y.starts_with(&x) } else { x == y };
            (!agree).then(|| format!("{label} {} here, {} in the project", get_raw(&b, key), get_raw(&a, key)))
        })
        .collect();
    (!diffs.is_empty()).then(|| format!("this version looks like a different ECU ({})", diffs.join(", ")))
}

fn get_raw(f: &[(&'static str, String)], k: &str) -> String {
    f.iter().find(|(key, _)| *key == k).map(|(_, v)| v.trim().to_string()).unwrap_or_default()
}

// ----- what to show (ONL-43) -----

/// The identification state of a project's own ECU. Pending, unavailable,
/// unknown and matched are kept apart: only the service's answer can say
/// "unknown"; a fault or a closed gate never does.
#[derive(Debug, Clone, PartialEq)]
pub enum Status {
    /// Never identified and not queued (read-only, or an old project not yet opened for writing).
    NotIdentified,
    /// Queued; the gate is not open or the request has not gone yet.
    Pending,
    /// Being sent now.
    Sending,
    /// The editor is open but the service could not answer; it is retried.
    Unavailable(String),
    Unknown,
    Ambiguous(usize),
    Matched,
    /// The only way to identify here is a plugin or extension that cannot be
    /// used until the user does something (sign in, configure); this says what.
    Blocked(String),
}

/// What can identify an ECU in this build, for what the editor says about it.
/// "Pending" is only ever said when something is going to send the request.
#[derive(Debug, Clone, PartialEq)]
pub enum Means {
    /// No account extension and no identifier: an open build identifies nothing.
    Nothing,
    /// The online service, through the account extension (its own state decides what is said).
    Online,
    /// Identifiers of plugins or extensions that are ready; they run at once.
    Local,
    /// An identifier that needs sign-in or configuration first: why.
    Blocked(String),
}

impl Status {
    /// [`of`](Status::of), saying only what can be true: with no way to send a
    /// request nothing is "pending". The online service's wording is unchanged.
    pub fn of_with(project: &Project, queue: &Queue, gate_open: bool, means: &Means) -> Status {
        let status = Status::of(project, queue, gate_open);
        match (means, &status) {
            (Means::Online, _) => status,
            (Means::Blocked(why), Status::Pending | Status::Sending | Status::Unavailable(_) | Status::NotIdentified) => {
                Status::Blocked(why.clone())
            }
            (_, Status::Pending | Status::Sending | Status::Unavailable(_)) => Status::NotIdentified,
            _ => status,
        }
    }

    /// The title bar only needs pending work. Avoid reading identity.json every frame.
    pub fn waiting(project: &Project, queue: &Queue, gate_open: bool) -> Option<Status> {
        let id = &project.manifest().project_id;
        let e = queue.for_project(id).find(|e| e.project_root == project.root() && e.targets.contains(&Target::Project))?;
        if queue.is_sending(&e.key()) {
            return Some(Status::Sending);
        }
        Some(match (&e.last_error, gate_open) {
            (Some(why), true) => Status::Unavailable(why.clone()),
            _ => Status::Pending,
        })
    }

    pub fn of(project: &Project, queue: &Queue, gate_open: bool) -> Status {
        if let Some(status) = Self::waiting(project, queue, gate_open) {
            return status;
        }
        match project.identity().and_then(|raw| Outcome::from_saved(&raw)) {
            Some(Outcome::Matched { .. }) => Status::Matched,
            Some(Outcome::Ambiguous { candidates, .. }) => Status::Ambiguous(candidates.len()),
            Some(Outcome::Unknown { .. }) => Status::Unknown,
            _ => Status::NotIdentified,
        }
    }

    pub fn label(&self) -> String {
        match self {
            Status::NotIdentified => "ECU not identified".into(),
            Status::Pending => "ECU identification pending".into(),
            Status::Sending => "identifying ECU…".into(),
            Status::Unavailable(why) => format!("ECU identification unavailable ({why}); it will be retried"),
            Status::Unknown => "unknown ECU".into(),
            Status::Ambiguous(n) => format!("ECU identification found {n} possible matches"),
            Status::Matched => "ECU matched".into(),
            Status::Blocked(why) => format!("ECU identification: {why}"),
        }
    }

    /// Worth a title-bar note: work still to do.
    pub fn is_waiting(&self) -> bool {
        matches!(self, Status::Pending | Status::Sending | Status::Unavailable(_) | Status::Blocked(_))
    }
}

#[cfg(test)]
mod tests;
