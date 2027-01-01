//! Plugin services as the editor's provider-agnostic contracts.
//!
//! One adapter per kind turns a sandboxed plugin's service into the trait the
//! app codes against ([`ChecksumRoutine`], [`Identifier`], [`FileConverter`],
//! [`MapConverter`]). Each adapter holds the host, the loaded plugin and a
//! snapshot of the grants, builds the call, runs it through
//! [`Host::call_service`] and validates the answer against the contract of its
//! kind. A missing, malformed or oversize answer is an `Err` that names the
//! plugin and the service, never a panic. The adapters are registered only for
//! a plugin approved with every capability it declares, unchanged since it
//! was granted, and whose contract this editor serves ([`provide_plugin`]).

use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use le_core::Image;
use le_core::checksum::{ChecksumRoutine, Input, MethodInfo};
use le_core::limits::{MAX_ELEMENT_BYTES, MAX_ELEMENTS, MAX_NAME_BYTES};
use le_services::provide::Unavailable;
use le_services::{
    ConvertTarget, ConvertedElement, ConvertedFile, ConverterInfo, FileConverter, Identified, Identifier, IdentifierInfo, IdentifyInput,
    MapConverter, ProviderInfo, ProviderSource, ServiceKind, ServiceRegistry,
};
use serde::Deserialize;
use serde_json::json;

use crate::compat;
use crate::env::Environment;
use crate::host::{Host, Loaded, RunError, ServiceAnswer, ServiceCall};
use crate::manifest::Service;
use crate::trust::{Grants, Status};

/// The first bytes of a file a converter's `recognises` is shown.
pub const HEAD_BYTES: usize = 4096;
/// The most writes a checksum `correct` may answer.
const MAX_CORRECTIONS: usize = 10_000;

/// What every adapter shares.
#[derive(Clone)]
struct Shared {
    host: Arc<Host>,
    loaded: Loaded,
    grants: Grants,
    service: Service,
    /// The plugin's settings, session and state, read afresh at every call.
    env: Arc<Environment>,
}

impl Shared {
    /// `"Plugin" / "service"`, for messages.
    fn who(&self) -> String {
        format!("{} ({})", self.loaded.manifest.name, self.service.title)
    }

    fn call(&self, mut call: ServiceCall) -> Result<ServiceAnswer, String> {
        call.service = self.service.id.clone();
        let op = call.op.clone();
        if self.host.is_locked() {
            return Err(format!("{}: not run, the editor is locked.", self.who()));
        }
        let granted = match self.grants.status_for(&self.loaded.manifest, &self.loaded.hash) {
            Status::Granted(caps) => caps,
            _ => return Err(format!("{} needs approval before it can run.", self.who())),
        };
        // The state is worked out now, not when the service was registered: a setting may have changed since.
        call.env = self.env.env_for(&self.loaded.manifest, &granted).map_err(|why| format!("{}: {why}", self.who()))?;
        if let Some(why) = call.env.state.message() {
            return Err(why.to_string());
        }
        self.host.call_service(&self.loaded, &self.grants, call, Arc::new(AtomicBool::new(false))).map_err(|e| match e {
            RunError::Refused(why) => format!("{}: {why}", self.who()),
            other => format!("{}, {op}: {other}", self.who()),
        })
    }

    fn answer<'a>(&self, a: &'a ServiceAnswer) -> Result<&'a [u8], String> {
        a.result.as_deref().ok_or_else(|| format!("{} gave no answer (it never called result).", self.who()))
    }

    fn json<T: for<'de> Deserialize<'de>>(&self, a: &ServiceAnswer) -> Result<T, String> {
        serde_json::from_slice(self.answer(a)?)
            .map_err(|e| format!("{} gave an answer that is not what the contract says: {e}", self.who()))
    }

    fn recognises(&self, file_name: &str, head: &[u8]) -> bool {
        let mut call = ServiceCall::new(&self.service.id, "recognises", json!({ "file_name": file_name }));
        call.input = Arc::new(head[..head.len().min(HEAD_BYTES)].to_vec());
        self.call(call).and_then(|a| self.json::<bool>(&a)).unwrap_or_default()
    }
}

fn image_of(image: &[u8], original: Option<&[u8]>) -> Arc<Image> {
    match original {
        Some(o) => Arc::new(Image::with_baseline(o.to_vec(), image.to_vec()).unwrap_or_else(|| Image::new(image.to_vec()))),
        None => Arc::new(Image::new(image.to_vec())),
    }
}

pub fn to_hex(bytes: &[u8]) -> String {
    le_core::project::fsio::hex(bytes)
}

/// Strict: an even number of hex digits.
pub fn from_hex(text: &str) -> Result<Vec<u8>, String> {
    if !text.len().is_multiple_of(2) || !text.is_ascii() {
        return Err("hex text needs an even number of hex digits".into());
    }
    (0..text.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&text[i..i + 2], 16).map_err(|_| "hex text has a character that is not a hex digit".to_string()))
        .collect()
}

// ---- checksum -------------------------------------------------------------------------

/// A plugin's checksum service as a [`ChecksumRoutine`].
pub struct PluginChecksum {
    shared: Shared,
    info: MethodInfo,
}

impl ChecksumRoutine for PluginChecksum {
    fn info(&self) -> MethodInfo {
        self.info.clone()
    }

    fn compute(&self, input: &Input) -> Result<Vec<u8>, String> {
        let mut call = ServiceCall::new(&self.shared.service.id, "compute", json!({ "block": input.block }));
        call.image = image_of(input.image, input.original);
        call.original = input.original.is_some();
        let answer = self.shared.call(call)?;
        let value = self.shared.answer(&answer)?;
        if value.len() != self.info.storage_bytes {
            return Err(format!(
                "{} gave a value of {} bytes, but its service says it takes {}.",
                self.shared.who(),
                value.len(),
                self.info.storage_bytes
            ));
        }
        Ok(value.to_vec())
    }

    fn correct(&self, input: &Input, storage: &[u8]) -> Result<Vec<(usize, Vec<u8>)>, String> {
        if !self.shared.service.corrects {
            return Ok(vec![(input.block.storage.offset as usize, storage.to_vec())]);
        }
        let mut call = ServiceCall::new(&self.shared.service.id, "correct", json!({ "block": input.block, "storage": to_hex(storage) }));
        call.image = image_of(input.image, input.original);
        call.original = input.original.is_some();
        let answer = self.shared.call(call)?;
        #[derive(Deserialize)]
        struct Write {
            offset: u64,
            bytes: String,
        }
        let writes: Vec<Write> = self.shared.json(&answer)?;
        if writes.len() > MAX_CORRECTIONS {
            return Err(format!("{} asked for {} writes; at most {MAX_CORRECTIONS} are accepted.", self.shared.who(), writes.len()));
        }
        let (mut out, mut total) = (Vec::new(), 0usize);
        for w in writes {
            let bytes = from_hex(&w.bytes).map_err(|e| format!("{} gave a write that is not valid: {e}.", self.shared.who()))?;
            let end = w.offset.checked_add(bytes.len() as u64);
            if end.is_none_or(|e| e > input.image.len() as u64) {
                return Err(format!(
                    "{} asked to write {} bytes at {:X}h, past the end of the file ({} bytes).",
                    self.shared.who(),
                    bytes.len(),
                    w.offset,
                    input.image.len()
                ));
            }
            total += bytes.len();
            if total > self.shared.host.limits().output {
                return Err(format!("{} asked to write more than {} bytes in all.", self.shared.who(), self.shared.host.limits().output));
            }
            out.push((w.offset as usize, bytes));
        }
        Ok(out)
    }
}

// ---- identify ---------------------------------------------------------------------------

/// A plugin's identify service as an [`Identifier`].
pub struct PluginIdentifier {
    shared: Shared,
}

#[derive(Deserialize)]
struct IdentifiedJson {
    #[serde(default)]
    maker: Option<String>,
    #[serde(default)]
    model: Option<String>,
    #[serde(default)]
    processor: Option<String>,
    #[serde(default)]
    byte_order: Option<String>,
    #[serde(default)]
    software: Option<String>,
    #[serde(default)]
    hardware: Option<String>,
    #[serde(default = "full_confidence")]
    confidence: f32,
    #[serde(default)]
    notes: Vec<String>,
}

fn full_confidence() -> f32 {
    1.0
}

impl Identifier for PluginIdentifier {
    fn info(&self) -> IdentifierInfo {
        let s = &self.shared.service;
        IdentifierInfo { name: s.title.clone(), description: s.description.clone(), contract: s.contract() }
    }

    fn identify(&self, input: &IdentifyInput<'_>) -> Result<Option<Identified>, String> {
        let mut call = ServiceCall::new(&self.shared.service.id, "identify", json!({ "file_name": input.file_name.unwrap_or("") }));
        call.image = image_of(input.bytes, None);
        let answer = self.shared.call(call)?;
        let Some(j) = self.shared.json::<Option<IdentifiedJson>>(&answer)? else { return Ok(None) };
        let who = self.shared.who();
        if !j.confidence.is_finite() || !(0.0..=1.0).contains(&j.confidence) {
            return Err(format!("{who} gave a confidence of {}; it must be from 0 to 1.", j.confidence));
        }
        if let Some(b) = &j.byte_order
            && b != "big"
            && b != "little"
        {
            return Err(format!(
                "{who} gave the byte order \"{}\"; it must be \"big\" or \"little\".",
                b.chars().take(20).collect::<String>()
            ));
        }
        let texts = [&j.maker, &j.model, &j.processor, &j.software, &j.hardware];
        if texts.iter().any(|t| t.as_ref().is_some_and(|t| t.len() > MAX_NAME_BYTES))
            || j.notes.len() > 100
            || j.notes.iter().any(|n| n.len() > MAX_NAME_BYTES)
        {
            return Err(format!("{who} gave texts longer than {MAX_NAME_BYTES} bytes, or more than 100 notes."));
        }
        Ok(Some(Identified {
            maker: j.maker,
            model: j.model,
            processor: j.processor,
            byte_order: j.byte_order,
            software: j.software,
            hardware: j.hardware,
            confidence: j.confidence,
            notes: j.notes,
        }))
    }
}

// ---- converters ---------------------------------------------------------------------------

fn converter_info(s: &Service) -> ConverterInfo {
    ConverterInfo { name: s.title.clone(), extensions: s.extensions.clone(), description: s.description.clone(), contract: s.contract() }
}

/// A plugin's file-convert service as a [`FileConverter`].
pub struct PluginFileConverter {
    shared: Shared,
}

#[derive(Deserialize)]
struct ElementJson {
    name: String,
    #[serde(default)]
    base_address: Option<u64>,
    offset: u64,
    len: u64,
}

#[derive(Deserialize)]
struct ConvertedJson {
    elements: Vec<ElementJson>,
    #[serde(default)]
    notes: Vec<String>,
}

impl FileConverter for PluginFileConverter {
    fn info(&self) -> ConverterInfo {
        converter_info(&self.shared.service)
    }

    fn recognises(&self, file_name: &str, head: &[u8]) -> bool {
        self.shared.recognises(file_name, head)
    }

    fn convert(&self, file_name: &str, bytes: &[u8]) -> Result<ConvertedFile, String> {
        let mut call = ServiceCall::new(&self.shared.service.id, "convert", json!({ "file_name": file_name }));
        call.input = Arc::new(bytes.to_vec());
        let answer = self.shared.call(call)?;
        let j: ConvertedJson = self.shared.json(&answer)?;
        let who = self.shared.who();
        if j.elements.is_empty() {
            return Err(format!("{who} found no binary in the file."));
        }
        if j.elements.len() > MAX_ELEMENTS || j.notes.len() > 100 || j.notes.iter().any(|n| n.len() > MAX_NAME_BYTES) {
            return Err(format!("{who} gave more than {MAX_ELEMENTS} binaries, or more than 100 notes, or a note that is too long."));
        }
        let blob = &answer.output;
        let mut elements = Vec::new();
        for e in j.elements {
            let end = e.offset.checked_add(e.len).filter(|end| *end <= blob.len() as u64);
            let Some(end) = end else {
                return Err(format!(
                    "{who} named bytes {}..+{} of its output for \"{}\", but it wrote only {} bytes.",
                    e.offset,
                    e.len,
                    e.name.chars().take(60).collect::<String>(),
                    blob.len()
                ));
            };
            if e.len > MAX_ELEMENT_BYTES as u64 {
                return Err(format!("{who} gave a binary of {} bytes, more than the {MAX_ELEMENT_BYTES} a binary may have.", e.len));
            }
            if e.name.trim().is_empty() || e.name.len() > MAX_NAME_BYTES {
                return Err(format!("{who} gave a binary with no name, or a name longer than {MAX_NAME_BYTES} bytes."));
            }
            elements.push(ConvertedElement {
                name: e.name,
                base_address: e.base_address,
                bytes: blob[e.offset as usize..end as usize].to_vec(),
            });
        }
        Ok(ConvertedFile { elements, notes: j.notes })
    }
}

/// A plugin's map-convert service as a [`MapConverter`].
pub struct PluginMapConverter {
    shared: Shared,
}

impl MapConverter for PluginMapConverter {
    fn info(&self) -> ConverterInfo {
        converter_info(&self.shared.service)
    }

    fn recognises(&self, file_name: &str, head: &[u8]) -> bool {
        self.shared.recognises(file_name, head)
    }

    fn convert(&self, file_name: &str, bytes: &[u8], target: &ConvertTarget<'_>) -> Result<String, String> {
        let mut call = ServiceCall::new(
            &self.shared.service.id,
            "convert",
            json!({ "file_name": file_name, "image_len": target.image.len(), "image_sha256": target.sha256 }),
        );
        call.input = Arc::new(bytes.to_vec());
        call.image = image_of(target.image, None);
        let answer = self.shared.call(call)?;
        let text = self.shared.answer(&answer)?;
        if text.is_empty() {
            return Err(format!("{} gave an empty definition.", self.shared.who()));
        }
        String::from_utf8(text.to_vec()).map_err(|_| format!("{} gave a definition that is not UTF-8 text.", self.shared.who()))
    }
}

// ---- registering a plugin's services ---------------------------------------------------------

/// The provider id of one service of a plugin: `<plugin id>/<service id>`. It
/// is also the id of a checksum service's routine, which blocks in a project record.
pub fn provider_id(plugin_id: &str, service_id: &str) -> String {
    format!("{plugin_id}/{service_id}")
}

/// Register every service of `loaded` that can run: the plugin is granted
/// exactly the files loaded, every capability the plugin declares is
/// granted, and this editor serves the plugin's interface, revision and the
/// service's contract. The services that cannot are returned with the reason,
/// for the Plugins window; the plugin's other services are not affected.
pub fn provide_plugin(
    host: &Arc<Host>,
    loaded: &Loaded,
    grants: &Grants,
    env: &Arc<Environment>,
    registry: &mut ServiceRegistry,
) -> Vec<Unavailable> {
    let m = &loaded.manifest;
    let mut left_out = Vec::new();
    let info_of = |s: &Service| ProviderInfo {
        id: provider_id(&m.id, &s.id),
        name: s.title.clone(),
        version: m.version.clone(),
        source: ProviderSource::Plugin { hash: loaded.hash.clone() },
        contract: s.contract(),
    };
    let status = grants.status_for(m, &loaded.hash);
    for s in &m.services {
        let mut no =
            |why: String| left_out.push(Unavailable { provider: info_of(s), kind: s.kind(), reason: format!("{}: {why}", m.name) });
        let caps = match &status {
            Status::Granted(caps) => caps,
            Status::NotGranted => {
                no("disabled. Review its permissions and enable it first.".into());
                continue;
            }
            Status::Changed => {
                no("changed or has incomplete approval. Review its permissions and enable it again.".into());
                continue;
            }
        };
        if let Err(why) = compat::service(m, s).runnable() {
            no(why);
            continue;
        }
        if !caps.contains(&s.needs()) {
            no(format!("a {} service needs \"{}\", which you have not granted.", s.kind().key(), s.needs()));
            continue;
        }
        let shared = Shared { host: host.clone(), loaded: loaded.clone(), grants: grants.clone(), service: s.clone(), env: env.clone() };
        let state = env.state_of(m, caps);
        let info = info_of(s);
        let added = match s.kind() {
            ServiceKind::Checksum => {
                let method = MethodInfo {
                    id: info.id.clone(),
                    version: m.version.clone(),
                    name: s.title.clone(),
                    variants: s.variants.clone(),
                    covers: s.covers.clone(),
                    storage_bytes: s.storage_bytes.unwrap_or(1),
                    needs_original: s.needs_original,
                    qualified: false,
                };
                registry.add_checksum(info, Arc::new(PluginChecksum { shared, info: method }))
            }
            ServiceKind::Identify => registry.add_identifier(info, Arc::new(PluginIdentifier { shared })),
            ServiceKind::FileConvert => registry.add_file_converter(info, Arc::new(PluginFileConverter { shared })),
            ServiceKind::MapConvert => registry.add_map_converter(info, Arc::new(PluginMapConverter { shared })),
            ServiceKind::Detect => continue,
        };
        match added {
            // Registered, but not ready when the plugin still needs signing in or configuring: the
            // registry never calls a provider that is not ready.
            Ok(()) => registry.set_state(&provider_id(&m.id, &s.id), state),
            // The registry kept its own note of this one.
            Err(_why) => {}
        }
    }
    left_out
}
