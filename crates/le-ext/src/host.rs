//! The wasmtime host: loading, checking and running one plugin call.
//!
//! A plugin is a core WebAssembly module. It gets its own linear memory and
//! nothing else: the only functions linked in are the ones in [`HOST_FUNCTIONS`],
//! each behind a capability. No WASI is linked at all, so there is no file,
//! socket, clock, environment, process or thread access to deny. The one
//! door to the outside is `http_request`, behind the `net` capability, to the
//! hosts the plugin declared, under the rules in [`crate::net`].

use std::collections::{BTreeMap, BTreeSet, HashMap, VecDeque};
use std::fmt;
use std::ops::Range;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use le_core::Image;
use le_core::maps::MapDef;
use serde::{Deserialize, Serialize};
use wasmtime::{Caller, Config, Engine, Linker, Memory, Module, ResourceLimiter, Store, Trap, UpdateDeadline, WasmFeatures};

use crate::compat;
use crate::env::Env;
use crate::manifest::{ACCOUNT_SERVICE_ID, Capability, Manifest};
use crate::net::{self, SystemTransport, Transport};
use crate::trust::{Found, Grants, Status};
use crate::{IMPORT_MODULE, INTERFACE_REVISION};
use le_services::ServiceKind;

/// Every function a plugin may import from [`IMPORT_MODULE`], with the
/// capability it needs (`None`: always allowed). Anything else is refused at
/// load. No function here returns credentials, keys, tokens or anything from
/// the gateway; the host crate cannot reach them (EXT-7, EXT-8).
pub const HOST_FUNCTIONS: [(&str, Option<Capability>); 16] = [
    ("fail", None),
    ("image_len", Some(Capability::ImageRead)),
    ("image_read", Some(Capability::ImageRead)),
    ("original_read", Some(Capability::ImageRead)),
    ("maps_json", Some(Capability::MapsRead)),
    ("map_values", Some(Capability::MapsRead)),
    ("propose_bytes", Some(Capability::EditsPropose)),
    ("propose_map_values", Some(Capability::EditsPropose)),
    ("propose_map", Some(Capability::MapsPropose)),
    ("log", Some(Capability::Log)),
    // Interface 1, revision 3: services.
    ("input_len", Some(Capability::InputRead)),
    ("input_read", Some(Capability::InputRead)),
    ("result", None),
    ("output_write", None),
    // Interface 1, revision 4: the network, to the hosts the plugin declared.
    ("http_request", Some(Capability::Net)),
    ("http_response_read", Some(Capability::Net)),
];

/// At most this many compiled modules are kept; the oldest goes first.
const MODULE_CACHE_ENTRIES: usize = 32;
/// At most this many byte edits and this many value edits come back from one run.
pub const MAX_EDITS_PER_RUN: usize = 100_000;

/// Per-call limits (SPEC3 Appendix B).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Limits {
    /// Linear memory, bytes.
    pub memory: u64,
    /// Wall-clock time for one call.
    pub time: Duration,
    /// WebAssembly fuel (about one unit per instruction) for one call.
    pub fuel: u64,
    /// Bytes a call may hand back: proposed bytes, values (8 bytes each),
    /// map definitions and log text together.
    pub output: usize,
}

impl Default for Limits {
    fn default() -> Self {
        Limits { memory: 256 << 20, time: Duration::from_secs(5), fuel: 20_000_000_000, output: 32 << 20 }
    }
}

/// Why a call produced nothing. Every case says what happened in words a
/// user can act on.
#[derive(Clone, Debug, PartialEq)]
pub enum RunError {
    /// Not run at all: not granted, changed since granted, wrong interface,
    /// bad module, or the editor is locked.
    Refused(String),
    /// The plugin used a capability the user has not granted it.
    Denied(Capability),
    OutOfFuel(u64),
    TimeLimit(Duration),
    /// The editor locked while the plugin ran (EXT-7, AUTH-22).
    Locked,
    Cancelled,
    /// It tried to grow its memory past the cap.
    Memory(u64),
    /// It tried to hand back more than the output cap.
    OutputLimit(usize),
    /// The plugin reported a failure itself.
    Failed(String),
    /// It crashed (a WebAssembly trap) or broke the interface.
    Trap(String),
}

impl fmt::Display for RunError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            RunError::Refused(why) => write!(f, "Not run: {why}"),
            RunError::Denied(c) => {
                write!(f, "Stopped: the plugin tried to use \"{c}\" ({}), which you have not granted it.", c.describe().to_lowercase())
            }
            RunError::OutOfFuel(n) => write!(f, "Stopped: the plugin used up its {n} units of fuel (it may be stuck in a loop)."),
            RunError::TimeLimit(t) => {
                write!(f, "Stopped: the plugin ran longer than its time limit of {:.1} s (it may be stuck in a loop).", t.as_secs_f64())
            }
            RunError::Locked => write!(f, "Stopped: the editor locked, and plugins do not run while it is locked."),
            RunError::Cancelled => write!(f, "Stopped at your request."),
            RunError::Memory(n) => write!(f, "Stopped: the plugin tried to use more than its memory limit of {} MiB.", n >> 20),
            RunError::OutputLimit(n) => write!(f, "Stopped: the plugin tried to return more than its output limit of {} MiB.", n >> 20),
            RunError::Failed(why) => write!(f, "The plugin reported a problem: {why}"),
            RunError::Trap(why) => write!(f, "The plugin crashed: {why}"),
        }
    }
}

impl std::error::Error for RunError {}

/// One map as a plugin sees it (`maps_json`). Part of the frozen interface.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct MapInfo {
    pub index: u32,
    pub pack: String,
    pub pack_name: String,
    pub id: String,
    pub name: String,
    pub symbol: String,
    pub unit: String,
    pub address: u64,
    pub columns: u32,
    pub rows: u32,
    /// `u8`, `u16HiLo`, `u16LoHi`, `u32HiLo`, `u32LoHi`, `f32HiLo` or `f32LoHi`.
    pub storage: le_core::DataMode,
    pub signed: bool,
    /// The conversion as a factor and offset. For a map with a formula (or a
    /// reciprocal conversion) these are the nearest straight line: the shown
    /// values a plugin reads (`map_values`) and writes (`propose_map_values`)
    /// always go through the whole conversion.
    pub factor: f64,
    pub offset: f64,
}

/// A map definition a plugin proposes (`propose_map`). Part of the frozen interface.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NewMap {
    pub name: String,
    pub address: u64,
    pub columns: u32,
    #[serde(default = "one")]
    pub rows: u32,
    pub storage: le_core::DataMode,
    #[serde(default)]
    pub signed: bool,
    #[serde(default = "unit_factor")]
    pub factor: f64,
    #[serde(default)]
    pub offset: f64,
    #[serde(default)]
    pub unit: String,
    #[serde(default)]
    pub symbol: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub folder: String,
    /// Breakpoints across the columns, read from the file. Without it the
    /// columns are numbered 0, 1, 2, …
    #[serde(default)]
    pub x_axis: Option<NewAxis>,
    /// Breakpoints down the rows, read from the file.
    #[serde(default)]
    pub y_axis: Option<NewAxis>,
    /// The values are stored a column at a time (down the rows first).
    /// Added in interface 1, revision 2.
    #[serde(default)]
    pub column_major: bool,
    /// The first stored row belongs to the final Y breakpoint. The axis
    /// stays in its original order (interface 1, revision 5).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub rows_reversed: bool,
    /// How sure the detector is of the structure, a whole number from 0 to
    /// 100 (interface 1, revision 7). Without it the find is unscored.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub confidence: Option<u8>,
}

/// An axis of a proposed map, read from the file: one breakpoint per column
/// (X) or row (Y), stored one after another from `address`. Part of the
/// frozen interface (added in interface 1, revision 2).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NewAxis {
    pub address: u64,
    pub storage: le_core::DataMode,
    #[serde(default)]
    pub signed: bool,
    #[serde(default = "unit_factor")]
    pub factor: f64,
    #[serde(default)]
    pub offset: f64,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub unit: String,
}

/// What identification says about the ECU of the open file, passed to every
/// run so a detector can pick the byte order and layouts to try. Every field
/// may be missing (an unknown file). It holds only what the user can already
/// see in the project's details. Part of the frozen interface (interface 1,
/// revision 2).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Ecu {
    /// "Bosch", "Siemens", …
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub maker: Option<String>,
    /// The ECU model or family: "EDC16C34", "ME7.5", …
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    /// The processor: "TC1796", "C167", "MPC5554", …
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub processor: Option<String>,
    /// "big" (Motorola, HiLo) or "little" (Intel, LoHi), from the project's
    /// CPU profile.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub byte_order: Option<String>,
}

fn one() -> u32 {
    1
}

fn unit_factor() -> f64 {
    1.0
}

/// One map of the open element, handed to a run.
#[derive(Clone, Debug)]
pub struct MapRef {
    pub pack_id: String,
    pub pack_name: String,
    pub def: MapDef,
}

/// What one call works on. Built by the app from what the user has open.
#[derive(Clone)]
pub struct RunInput {
    pub command: String,
    pub params: BTreeMap<String, String>,
    /// The open element, with its original as the baseline.
    pub image: Arc<Image>,
    /// Where to work: the selection, or the whole file.
    pub ranges: Vec<Range<usize>>,
    /// `ranges` is the user's selection rather than the whole file.
    pub selection: bool,
    pub cursor: usize,
    /// The maps of the open element, from the enabled packs.
    pub maps: Vec<MapRef>,
    /// Index into `maps` of the map the cursor is in.
    pub selected_map: Option<usize>,
    /// What identification says about the ECU.
    pub ecu: Ecu,
    /// The plugin's settings, session and what the host knows of this installation.
    pub env: Env,
}

/// What a call handed back. Nothing in it has been applied.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct RunOutput {
    /// Exact bytes at an offset.
    pub bytes: Vec<(usize, Vec<u8>)>,
    /// Shown values for a map (index into the input's maps), row by row; NaN
    /// leaves a cell as it is.
    pub values: Vec<(usize, Vec<f64>)>,
    pub maps: Vec<NewMap>,
    /// Native-only X/Y constants by proposal index. Keep the frozen plugin wire types unchanged.
    pub fixed_axes: BTreeMap<usize, [Option<Vec<f64>>; 2]>,
    /// Native-only field evidence. A plugin can give only a confidence, on the proposed map itself.
    pub evidence: BTreeMap<usize, le_services::detect::Evidence>,
    pub log: Vec<String>,
    pub fuel_used: u64,
    pub elapsed: Duration,
}

/// The context passed to `lt_run`, as JSON. Part of the frozen interface.
#[derive(Serialize)]
struct Context<'a> {
    interface: u32,
    /// The host's revision of the interface.
    revision: u32,
    command: &'a str,
    params: &'a BTreeMap<String, String>,
    file_len: u64,
    ranges: Vec<[u64; 2]>,
    selection: bool,
    cursor: u64,
    selected_map: Option<u32>,
    ecu: &'a Ecu,
    #[serde(skip_serializing_if = "Option::is_none")]
    service: Option<ServiceContext<'a>>,
    /// Interface 1, revision 4: the plugin's settings by id (every declared one).
    settings: &'a BTreeMap<String, String>,
    /// The session of the plugin's sign-in, when it has one.
    #[serde(skip_serializing_if = "Option::is_none")]
    account: Option<AccountContext<'a>>,
    /// Only the parts granted: `serial` with `install.serial`, `machine` with `machine.id`.
    #[serde(skip_serializing_if = "Option::is_none")]
    install: Option<serde_json::Value>,
    /// Seconds since 1970, only with `net` (a plugin that talks to a service needs a clock for tokens).
    #[serde(skip_serializing_if = "Option::is_none")]
    time_unix: Option<u64>,
}

#[derive(Serialize)]
struct AccountContext<'a> {
    session: &'a str,
    name: &'a str,
}

/// The `service` block of the context of a service call. Part of the frozen interface.
#[derive(Serialize)]
struct ServiceContext<'a> {
    id: &'a str,
    kind: &'a str,
    /// The contract version of the kind in use.
    contract: u32,
    op: &'a str,
    args: &'a serde_json::Value,
}

/// A plugin checked and compiled, ready to run once granted.
#[derive(Clone)]
pub struct Loaded {
    pub manifest: Manifest,
    pub hash: String,
    module: Module,
}

impl fmt::Debug for Loaded {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Loaded").field("id", &self.manifest.id).field("hash", &self.hash).finish()
    }
}

/// Memory and table growth, capped, remembering when the cap was hit.
struct Limiter {
    memory: u64,
    hit: bool,
}

impl ResourceLimiter for Limiter {
    fn memory_growing(&mut self, _current: usize, desired: usize, _maximum: Option<usize>) -> wasmtime::Result<bool> {
        if desired as u64 > self.memory {
            self.hit = true;
            return Ok(false);
        }
        Ok(true)
    }

    fn table_growing(&mut self, _current: usize, desired: usize, _maximum: Option<usize>) -> wasmtime::Result<bool> {
        Ok(desired <= 100_000)
    }

    fn instances(&self) -> usize {
        1
    }

    fn memories(&self) -> usize {
        1
    }

    fn tables(&self) -> usize {
        4
    }
}

/// The state of one call.
struct Call {
    /// Minimum declared in plugin.toml, distinct from the host revision.
    declared_revision: u32,
    caps: BTreeSet<Capability>,
    input: Arc<RunInput>,
    out: RunOutput,
    out_size: usize,
    limits: Limits,
    limiter: Limiter,
    /// Why the host stopped the call, when it did.
    stop: Option<RunError>,
    failure: Option<String>,
    start: Instant,
    cancel: Arc<AtomicBool>,
    locked: Arc<AtomicBool>,
    /// A service call: `result` and `output_write` work, and `kind` says which.
    service: Option<ServiceKind>,
    /// `original_read` has an original to read.
    has_original: bool,
    /// The file being converted; empty outside a converter call.
    converter_input: Arc<Vec<u8>>,
    result: Option<Vec<u8>>,
    result_size: usize,
    output: Vec<u8>,
    /// `result` works: a service call or an account operation.
    in_service: bool,
    /// The hosts the plugin declared, and where its requests go.
    hosts: Vec<String>,
    transport: Arc<dyn Transport>,
    requests: u32,
    /// Time spent waiting for the network: not counted against the call's time limit.
    net_spent: Duration,
    /// What `http_response_read` reads: the last answer, or the reason for the last error.
    net_answer: Option<Vec<u8>>,
}

impl Call {
    /// Stop the call if the editor locked or the user cancelled.
    fn check_alive(&mut self) -> wasmtime::Result<()> {
        if self.locked.load(Ordering::SeqCst) {
            return Err(self.stop(RunError::Locked));
        }
        if self.cancel.load(Ordering::SeqCst) {
            return Err(self.stop(RunError::Cancelled));
        }
        Ok(())
    }

    fn stop(&mut self, e: RunError) -> wasmtime::Error {
        let msg = e.to_string();
        self.stop.get_or_insert(e);
        wasmtime::Error::msg(msg)
    }

    fn need(&mut self, c: Capability) -> wasmtime::Result<()> {
        if self.caps.contains(&c) { Ok(()) } else { Err(self.stop(RunError::Denied(c))) }
    }

    fn spend(&mut self, n: usize) -> wasmtime::Result<()> {
        self.out_size = self.out_size.saturating_add(n);
        if self.out_size > self.limits.output { Err(self.stop(RunError::OutputLimit(self.limits.output))) } else { Ok(()) }
    }

    /// Replace what `result` holds: the old bytes stop counting.
    fn spend_result(&mut self, n: usize) -> wasmtime::Result<()> {
        self.out_size = self.out_size.saturating_sub(self.result_size);
        self.result_size = 0;
        self.spend(n)?;
        self.result_size = n;
        Ok(())
    }
}

/// The plugin host. One per app; cheap to share between threads.
pub struct Host {
    engine: Engine,
    /// One linker per interface this host serves ([`compat::SUPPORTED`]).
    linkers: BTreeMap<u32, Linker<Call>>,
    limits: Limits,
    locked: Arc<AtomicBool>,
    alive: Arc<AtomicBool>,
    cache: Mutex<ModuleCache>,
    /// Where `http_request` goes: the real network, except in tests.
    transport: Arc<dyn Transport>,
}

/// Compiled modules by plugin hash, bounded: the oldest is dropped first.
#[derive(Default)]
struct ModuleCache {
    modules: HashMap<String, Loaded>,
    order: VecDeque<String>,
}

impl ModuleCache {
    fn get(&self, hash: &str) -> Option<Loaded> {
        self.modules.get(hash).cloned()
    }

    fn insert(&mut self, hash: String, loaded: Loaded) {
        if self.modules.insert(hash.clone(), loaded).is_none() {
            self.order.push_back(hash);
        }
        while self.order.len() > MODULE_CACHE_ENTRIES {
            if let Some(old) = self.order.pop_front() {
                self.modules.remove(&old);
            }
        }
    }
}

impl Drop for Host {
    fn drop(&mut self) {
        self.alive.store(false, Ordering::Relaxed);
    }
}

impl Host {
    pub fn new(limits: Limits) -> Host {
        Host::build(limits, Arc::new(SystemTransport::new()))
    }

    /// A host over another transport, so tests (and the fuzzer) need no network.
    /// Only built with the `test-net` feature (or in this crate's own tests): no
    /// manifest, setting or file can reach it.
    #[cfg(any(test, feature = "test-net"))]
    pub fn with_transport(limits: Limits, transport: Arc<dyn Transport>) -> Host {
        Host::build(limits, transport)
    }

    fn build(limits: Limits, transport: Arc<dyn Transport>) -> Host {
        let mut config = Config::new();
        config.consume_fuel(true);
        config.epoch_interruption(true);
        config.max_wasm_stack(1 << 20);
        pin_features(&mut config);
        let engine = Engine::new(&config).expect("wasmtime engine");
        // The epoch ticks every few milliseconds; each call checks its own
        // deadline, cancel and lock flags on every tick.
        let alive = Arc::new(AtomicBool::new(true));
        {
            let (engine, alive) = (engine.clone(), alive.clone());
            std::thread::Builder::new()
                .name("plugin-epoch".into())
                .spawn(move || {
                    while alive.load(Ordering::Relaxed) {
                        std::thread::sleep(Duration::from_millis(5));
                        engine.increment_epoch();
                    }
                })
                .expect("epoch thread");
        }
        let linkers = compat::SUPPORTED.iter().map(|s| (s.interface, linker(&engine, s.interface))).collect();
        Host {
            engine,
            linkers,
            limits,
            locked: Arc::new(AtomicBool::new(false)),
            alive,
            cache: Mutex::new(ModuleCache::default()),
            transport,
        }
    }

    pub fn limits(&self) -> Limits {
        self.limits
    }

    /// How many compiled modules are kept for reuse (at most 32).
    pub fn cached_modules(&self) -> usize {
        self.cache.lock().unwrap_or_else(|e| e.into_inner()).modules.len()
    }

    /// While locked nothing starts, and a running call stops at the next tick
    /// (EXT-7, AUTH-22).
    pub fn set_locked(&self, locked: bool) {
        self.locked.store(locked, Ordering::SeqCst);
    }

    pub fn is_locked(&self) -> bool {
        self.locked.load(Ordering::SeqCst)
    }

    /// Check and compile a plugin folder or package. Nothing in it runs.
    pub fn load(&self, found: &Found) -> Result<Loaded, String> {
        let manifest = found.manifest.clone()?;
        let wasm = found.wasm.as_ref().ok_or("the module could not be read")?;
        self.load_cached(manifest, &found.hash, wasm)
    }

    /// Package review can borrow the module directly from the archive.
    pub(crate) fn load_cached(&self, manifest: Manifest, hash: &str, wasm: &[u8]) -> Result<Loaded, String> {
        if let Some(l) = self.cache.lock().unwrap_or_else(|e| e.into_inner()).get(hash) {
            return Ok(l);
        }
        let loaded = self.load_bytes(manifest, hash, wasm)?;
        self.cache.lock().unwrap_or_else(|e| e.into_inner()).insert(hash.to_owned(), loaded.clone());
        Ok(loaded)
    }

    /// Check and compile a binary module. WebAssembly text is refused.
    pub fn load_bytes(&self, manifest: Manifest, hash: &str, wasm: &[u8]) -> Result<Loaded, String> {
        compat::plugin(&manifest).runnable()?;
        let support = compat::support(manifest.interface).ok_or_else(|| compat::interface_message(manifest.interface))?;
        if manifest.connection.is_some() && wasm != crate::package::EMPTY_MODULE {
            return Err("An editor-managed connection cannot supply executable code.".into());
        }
        let module = Module::new(&self.engine, wasm).map_err(|e| format!("not a valid WebAssembly module: {}", first_line(&e)))?;
        if manifest.connection.is_some() {
            return Ok(Loaded { manifest, hash: hash.to_string(), module });
        }
        let asked = manifest.requested();
        for import in module.imports() {
            let (m, name) = (import.module(), import.name());
            if let Some(v) = m.strip_prefix("lt_ext_v").and_then(|v| v.parse::<u32>().ok())
                && v != manifest.interface
            {
                return Err(compat::interface_message(v));
            }
            if m != support.import_module {
                return Err(format!(
                    "it imports \"{m}::{name}\", which this host does not provide. Plugins get no file, clock, process or system access, and the network only through http_request; only the {} functions exist.",
                    support.import_module
                ));
            }
            let Some((_, cap)) = support.functions.iter().find(|(n, _)| *n == name) else {
                return Err(format!("it imports \"{name}\", which is not part of extension interface {}.", support.interface));
            };
            if let Some(cap) = cap
                && !asked.contains(cap)
            {
                return Err(format!("it imports \"{name}\", which needs \"{cap}\", but plugin.toml does not ask for \"{cap}\"."));
            }
        }
        // Check the actual ABI, including import signatures, without creating
        // an instance (which would run the module's start function).
        self.linkers[&manifest.interface].instantiate_pre(&module).map_err(|e| format!("invalid host import: {}", first_line(&e)))?;
        if !matches!(module.get_export("memory"), Some(wasmtime::ExternType::Memory(_))) {
            return Err("it does not export its memory as \"memory\".".into());
        }
        for (name, count) in [("lt_ext_version", 0), ("lt_alloc", 1), ("lt_run", 2)] {
            let Some(wasmtime::ExternType::Func(f)) = module.get_export(name) else {
                return Err(format!("it does not export {name}; build it with le-ext-sdk's plugin! macro."));
            };
            if f.params().len() != count || !f.params().all(|p| p.is_i32()) || f.results().len() != 1 || !f.results().all(|r| r.is_i32()) {
                return Err(format!("{name} must take {count} i32 arguments and return one i32."));
            }
        }
        Ok(Loaded { manifest, hash: hash.to_string(), module })
    }

    /// Run one command of a granted plugin. Blocks until it finishes or is
    /// stopped; call it off the UI thread.
    pub fn run(&self, plugin: &Loaded, grants: &Grants, input: RunInput, cancel: Arc<AtomicBool>) -> Result<RunOutput, RunError> {
        let caps = self.granted(plugin, grants)?;
        if plugin.manifest.command(&input.command).is_none() {
            return Err(RunError::Refused(format!("\"{}\" has no command \"{}\".", plugin.manifest.name, input.command)));
        }
        if self.is_locked() {
            return Err(RunError::Locked);
        }
        Self::require_ready(plugin, &input.env)?;
        let plan = Plan { limits: self.limits, service: None, converter_input: Arc::new(Vec::new()), has_original: true };
        self.execute(plugin, caps, input, plan, cancel).map(|d| d.out)
    }

    /// Commands and services share this last check. A session can expire
    /// between selecting a provider and running the worker. Account setup
    /// itself must remain possible while signed out.
    fn require_ready(plugin: &Loaded, env: &Env) -> Result<(), RunError> {
        if let Some(why) = env.state.message() {
            return Err(RunError::Refused(why.to_owned()));
        }
        if let Some(account) = &plugin.manifest.account
            && env.session.as_ref().is_none_or(|s| s.is_expired(crate::env::now_unix()))
        {
            return Err(RunError::Refused(format!("Sign in to {} to use this plugin.", account.title)));
        }
        Ok(())
    }

    /// What the user granted, once the plugin is known to be runnable at all.
    fn granted(&self, plugin: &Loaded, grants: &Grants) -> Result<BTreeSet<Capability>, RunError> {
        let caps = match grants.status_for(&plugin.manifest, &plugin.hash) {
            Status::Granted(caps) => caps,
            Status::NotGranted => {
                return Err(RunError::Refused(format!(
                    "\"{}\" is disabled. Review its permissions and enable it first.",
                    plugin.manifest.name
                )));
            }
            Status::Changed => {
                return Err(RunError::Refused(format!(
                    "\"{}\" has changed or has incomplete approval. Review its permissions and enable it again.",
                    plugin.manifest.name
                )));
            }
        };
        compat::plugin(&plugin.manifest).runnable().map_err(|why| RunError::Refused(format!("\"{}\": {why}", plugin.manifest.name)))?;
        Ok(caps)
    }

    /// The limits a service call runs under unless the call says otherwise:
    /// 5 s (the host's time) for checksum, identify and `recognises`, six times
    /// that for a converter's `convert`; a file converter may hand back a
    /// whole element and 8 MiB more.
    pub fn service_limits(&self, kind: ServiceKind, op: &str) -> Limits {
        let mut l = self.limits;
        if op == "convert" && matches!(kind, ServiceKind::FileConvert | ServiceKind::MapConvert) {
            l.time = self.limits.time * 6;
        }
        if kind == ServiceKind::FileConvert {
            l.output = le_core::limits::MAX_ELEMENT_BYTES + (8 << 20);
        }
        l
    }

    /// Call one service of a granted plugin (see `docs/PLUGINS.md`). Everything
    /// is checked before the plugin starts: grant, compatibility of the plugin
    /// and of this service's contract, the op, the lock and the size of the
    /// input. Blocks; call it off the UI thread.
    pub fn call_service(
        &self,
        plugin: &Loaded,
        grants: &Grants,
        call: ServiceCall,
        cancel: Arc<AtomicBool>,
    ) -> Result<ServiceAnswer, RunError> {
        let caps = self.granted(plugin, grants)?;
        let name = &plugin.manifest.name;
        let Some(service) = plugin.manifest.service(&call.service) else {
            return Err(RunError::Refused(format!("\"{name}\" has no service \"{}\".", call.service)));
        };
        compat::service(&plugin.manifest, service).runnable().map_err(|why| RunError::Refused(format!("\"{name}\": {why}")))?;
        let kind = service.kind();
        if !ops_of(kind).contains(&call.op.as_str()) || (call.op == "correct" && !service.corrects) {
            return Err(RunError::Refused(format!(
                "\"{name}\": the {} service \"{}\" has no operation \"{}\".",
                kind.key(),
                service.id,
                call.op
            )));
        }
        if self.is_locked() {
            return Err(RunError::Locked);
        }
        let convert = call.op == "convert";
        let cap = match (kind, convert) {
            (ServiceKind::MapConvert, true) => le_core::limits::MAX_DEFINITION_BYTES,
            (ServiceKind::FileConvert, true) => 256 << 20,
            (ServiceKind::MapConvert | ServiceKind::FileConvert, false) => 64 << 10,
            _ => 0,
        };
        if call.input.len() as u64 > cap {
            return Err(RunError::Refused(format!(
                "\"{name}\": the file is {} bytes, more than the {cap} bytes a {} service is given.",
                call.input.len(),
                kind.key()
            )));
        }
        Self::require_ready(plugin, &call.env)?;
        let limits = call.limits.unwrap_or_else(|| self.service_limits(kind, &call.op));
        let len = call.image.len();
        let input = RunInput {
            command: String::new(),
            params: BTreeMap::new(),
            image: call.image,
            ranges: vec![0..len],
            selection: false,
            cursor: 0,
            maps: Vec::new(),
            selected_map: None,
            ecu: call.ecu,
            env: call.env,
        };
        let plan = Plan {
            limits,
            service: Some(PlannedService {
                id: service.id.clone(),
                kind: Some(kind),
                kind_key: kind.key(),
                contract: service.contract(),
                op: call.op,
                args: call.args,
            }),
            converter_input: call.input,
            has_original: call.original,
        };
        let done = self.execute(plugin, caps, input, plan, cancel)?;
        Ok(ServiceAnswer {
            result: done.result,
            output: done.output,
            log: done.out.log,
            fuel_used: done.out.fuel_used,
            elapsed: done.out.elapsed,
        })
    }

    /// Call one account operation of a granted plugin (see [`crate::account`]).
    /// Package delivery requires explicit opt-in and a current session.
    /// Each operation needs an `[account]`
    /// in `plugin.toml` and the `net` capability granted. A plugin that is not
    /// signed in or not configured can still be called: that is how it gets
    /// signed in. For `sign_in` the plugin is not handed an old session.
    /// Blocks; call it off the UI thread.
    pub fn call_account(
        &self,
        plugin: &Loaded,
        grants: &Grants,
        mut env: Env,
        op: &str,
        args: serde_json::Value,
        cancel: Arc<AtomicBool>,
    ) -> Result<ServiceAnswer, RunError> {
        let caps = self.granted(plugin, grants)?;
        let (name, m) = (&plugin.manifest.name, &plugin.manifest);
        let Some(account) = &m.account else { return Err(RunError::Refused(format!("\"{name}\" has no sign-in."))) };
        if !caps.contains(&Capability::Net) {
            return Err(RunError::Refused(format!(
                "\"{name}\": signing in to {} needs the \"net\" capability, which you have not granted.",
                account.title
            )));
        }
        let delivery = matches!(op, "packages" | "download");
        if !crate::account::OPS.contains(&op) || (op == "status" && !account.status) || (delivery && !account.delivery) {
            return Err(RunError::Refused(format!("\"{name}\" has no sign-in operation \"{op}\".")));
        }
        if delivery && (!env.state.is_ready() || env.session.as_ref().is_none_or(|s| s.is_expired(crate::env::now_unix()))) {
            return Err(RunError::Refused("Sign in to access packages from this account.".into()));
        }
        match op {
            "packages" | "download" => crate::account::check_delivery_args(op, &args),
            "sign_in" => crate::account::check_sign_in_args(m, &args),
            "sign_in_poll" => args
                .get("resume")
                .and_then(|r| r.as_str())
                .filter(|r| r.len() <= 16 * 1024)
                .map(|_| ())
                .ok_or_else(|| "a poll needs the resume text it was given".to_string()),
            _ => Ok(()),
        }
        .map_err(|why| RunError::Refused(format!("\"{name}\": {why}")))?;
        if self.is_locked() {
            return Err(RunError::Locked);
        }
        if op == "sign_in" {
            env.session = None;
        }
        let input = RunInput {
            command: String::new(),
            params: BTreeMap::new(),
            image: Arc::new(Image::new(Vec::new())),
            ranges: Vec::new(),
            selection: false,
            cursor: 0,
            maps: Vec::new(),
            selected_map: None,
            ecu: Ecu::default(),
            env,
        };
        let plan = Plan {
            limits: self.limits,
            service: Some(PlannedService {
                id: ACCOUNT_SERVICE_ID.to_string(),
                kind: None,
                kind_key: "account",
                contract: 1,
                op: op.to_string(),
                args,
            }),
            converter_input: Arc::new(Vec::new()),
            has_original: false,
        };
        // A supplier could include account or response data in an error or
        // diagnostic. Do not forward plugin-controlled diagnostics for delivery.
        let done = self.execute(plugin, caps, input, plan, cancel).map_err(|error| match error {
            RunError::Failed(_) | RunError::Trap(_) if delivery => {
                RunError::Failed("The account could not complete the package request.".into())
            }
            other => other,
        })?;
        if done.result.is_none() && op != "sign_out" {
            return Err(RunError::Failed(format!("\"{name}\" gave no answer to {op} (it never called result).")));
        }
        Ok(ServiceAnswer {
            result: done.result,
            output: Vec::new(),
            log: if delivery { Vec::new() } else { done.out.log },
            fuel_used: done.out.fuel_used,
            elapsed: done.out.elapsed,
        })
    }

    fn execute(
        &self,
        plugin: &Loaded,
        caps: BTreeSet<Capability>,
        input: RunInput,
        plan: Plan,
        cancel: Arc<AtomicBool>,
    ) -> Result<Done, RunError> {
        let limits = plan.limits;
        let selected_map = input.selected_map.filter(|_| caps.contains(&Capability::MapsRead)).map(|i| i as u32);
        let interface = plugin.manifest.interface;
        let Some(linker) = self.linkers.get(&interface) else {
            return Err(RunError::Refused(compat::interface_message(interface)));
        };
        let service_ctx =
            plan.service.as_ref().map(|s| ServiceContext { id: &s.id, kind: s.kind_key, contract: s.contract, op: &s.op, args: &s.args });
        let env = input.env.clone();
        let wants = |c: Capability| caps.contains(&c);
        let install = (wants(Capability::InstallSerial) || wants(Capability::MachineId)).then(|| {
            let mut m = serde_json::Map::new();
            if wants(Capability::InstallSerial) {
                m.insert("serial".into(), env.serial.clone().map_or(serde_json::Value::Null, serde_json::Value::String));
            }
            if wants(Capability::MachineId) {
                m.insert(
                    "machine".into(),
                    env.machine_secret
                        .as_ref()
                        .map_or(serde_json::Value::Null, |s| serde_json::Value::String(s.ident_for(&plugin.manifest.id))),
                );
            }
            serde_json::Value::Object(m)
        });
        let time_unix = wants(Capability::Net).then(crate::env::now_unix);
        let context = serde_json::to_vec(&Context {
            interface,
            revision: INTERFACE_REVISION,
            command: &input.command,
            params: &input.params,
            file_len: input.image.len() as u64,
            ranges: input.ranges.iter().map(|r| [r.start as u64, r.end as u64]).collect(),
            selection: input.selection,
            cursor: input.cursor as u64,
            selected_map,
            ecu: &input.ecu,
            service: service_ctx,
            settings: &env.settings,
            account: env.session.as_ref().map(|s| AccountContext { session: s.secret(), name: &s.name }),
            install,
            time_unix,
        })
        .expect("context serialises");
        let call = Call {
            declared_revision: plugin.manifest.revision.unwrap_or(1),
            caps,
            input: Arc::new(input),
            out: RunOutput::default(),
            out_size: 0,
            limits,
            limiter: Limiter { memory: limits.memory, hit: false },
            stop: None,
            failure: None,
            start: Instant::now(),
            cancel,
            locked: self.locked.clone(),
            service: plan.service.as_ref().and_then(|s| s.kind),
            has_original: plan.has_original,
            converter_input: plan.converter_input,
            result: None,
            result_size: 0,
            output: Vec::new(),
            in_service: plan.service.is_some(),
            hosts: plugin.manifest.hosts.clone(),
            transport: self.transport.clone(),
            requests: 0,
            net_spent: Duration::ZERO,
            net_answer: None,
        };
        let mut store = Store::new(&self.engine, call);
        store.limiter(|c| &mut c.limiter);
        store.set_fuel(limits.fuel).expect("fuel is on");
        store.set_epoch_deadline(1);
        store.epoch_deadline_callback(|mut ctx| {
            let c = ctx.data_mut();
            let why = if c.locked.load(Ordering::SeqCst) {
                Some(RunError::Locked)
            } else if c.cancel.load(Ordering::SeqCst) {
                Some(RunError::Cancelled)
            } else if c.start.elapsed().saturating_sub(c.net_spent) > c.limits.time {
                Some(RunError::TimeLimit(c.limits.time))
            } else {
                None
            };
            match why {
                Some(e) => Err(c.stop(e)),
                None => Ok(UpdateDeadline::Continue(1)),
            }
        });

        let result = (|| -> wasmtime::Result<i32> {
            let instance = linker.instantiate(&mut store, &plugin.module)?;
            let version = instance.get_typed_func::<(), i32>(&mut store, "lt_ext_version")?.call(&mut store, ())?;
            if version as u32 != interface {
                let e = RunError::Refused(compat::interface_message(version as u32));
                return Err(store.data_mut().stop(e));
            }
            let alloc = instance.get_typed_func::<i32, i32>(&mut store, "lt_alloc")?;
            let run = instance.get_typed_func::<(i32, i32), i32>(&mut store, "lt_run")?;
            let ptr = alloc.call(&mut store, context.len() as i32)?;
            let memory = instance.get_memory(&mut store, "memory").ok_or_else(|| wasmtime::Error::msg("no memory export"))?;
            memory
                .write(&mut store, ptr as u32 as usize, &context)
                .map_err(|_| wasmtime::Error::msg("lt_alloc returned a pointer outside its memory"))?;
            run.call(&mut store, (ptr, context.len() as i32))
        })();

        let fuel_left = store.get_fuel().unwrap_or(0);
        let call = store.into_data();
        let elapsed = call.start.elapsed();
        if let Some(stop) = call.stop {
            return Err(stop);
        }
        match result {
            Ok(0) => {
                let mut out = call.out;
                out.fuel_used = limits.fuel.saturating_sub(fuel_left);
                out.elapsed = elapsed;
                Ok(Done { out, result: call.result, output: call.output })
            }
            Ok(code) => Err(RunError::Failed(call.failure.unwrap_or_else(|| format!("it returned error code {code}")))),
            Err(e) => {
                if call.limiter.hit {
                    return Err(RunError::Memory(limits.memory));
                }
                match e.downcast_ref::<Trap>() {
                    Some(Trap::OutOfFuel) => Err(RunError::OutOfFuel(limits.fuel)),
                    Some(Trap::Interrupt) => Err(RunError::TimeLimit(limits.time)),
                    _ => Err(RunError::Trap(call.failure.map_or_else(|| first_line(&e), |f| format!("{f} ({})", first_line(&e))))),
                }
            }
        }
    }
}

/// The operations of each kind of service.
pub fn ops_of(kind: ServiceKind) -> &'static [&'static str] {
    match kind {
        ServiceKind::Checksum => &["compute", "correct"],
        ServiceKind::Identify => &["identify"],
        ServiceKind::FileConvert | ServiceKind::MapConvert => &["recognises", "convert"],
        ServiceKind::Detect => &[],
    }
}

/// One call of a service. Part of the host API; the plugin sees only the
/// context JSON and the host functions.
#[derive(Clone)]
pub struct ServiceCall {
    /// The service's id in `plugin.toml`.
    pub service: String,
    /// `compute`, `correct`, `identify`, `recognises` or `convert`.
    pub op: String,
    pub args: serde_json::Value,
    /// What `image_read` shows (the whole element; empty for converters that need none).
    pub image: Arc<Image>,
    /// `original_read` has an original (the image's baseline) to read; otherwise it returns -1.
    pub original: bool,
    /// What `input_read` shows: the file being converted.
    pub input: Arc<Vec<u8>>,
    pub ecu: Ecu,
    /// Limits for this call instead of [`Host::service_limits`].
    pub limits: Option<Limits>,
    /// The plugin's settings, session and what the host knows of this installation.
    pub env: Env,
}

impl ServiceCall {
    pub fn new(service: &str, op: &str, args: serde_json::Value) -> ServiceCall {
        ServiceCall {
            service: service.into(),
            op: op.into(),
            args,
            image: Arc::new(Image::new(Vec::new())),
            original: false,
            input: Arc::new(Vec::new()),
            ecu: Ecu::default(),
            limits: None,
            env: Env::default(),
        }
    }
}

/// What a service call handed back. Not yet checked against the contract of
/// its kind: the adapters in [`crate::services`] do that.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ServiceAnswer {
    /// What `result` was last given.
    pub result: Option<Vec<u8>>,
    /// What `output_write` collected.
    pub output: Vec<u8>,
    pub log: Vec<String>,
    pub fuel_used: u64,
    pub elapsed: Duration,
}

struct PlannedService {
    id: String,
    /// `None` for the account operations.
    kind: Option<ServiceKind>,
    kind_key: &'static str,
    contract: u32,
    op: String,
    args: serde_json::Value,
}

/// What differs between a command run and a service call.
struct Plan {
    limits: Limits,
    service: Option<PlannedService>,
    converter_input: Arc<Vec<u8>>,
    has_original: bool,
}

struct Done {
    out: RunOutput,
    result: Option<Vec<u8>>,
    output: Vec<u8>,
}

/// Pin the WebAssembly features instead of relying on what wasmtime enables
/// by default. Kept: what a `wasm32-unknown-unknown` Rust build needs
/// (mutable globals, sign extension, saturating float-to-int, bulk memory,
/// multi-value, reference types, SIMD, extended constants). Everything else
/// is off: no threads or shared memory, no 64-bit or multiple memories, no
/// GC, function references, exceptions, tail calls, stack switching, relaxed
/// SIMD (not deterministic), wide arithmetic, custom page sizes or components.
fn pin_features(config: &mut Config) {
    use WasmFeatures as F;
    for (feature, on) in [
        (F::MUTABLE_GLOBAL, true),
        (F::SIGN_EXTENSION, true),
        (F::SATURATING_FLOAT_TO_INT, true),
        (F::BULK_MEMORY, true),
        (F::MULTI_VALUE, true),
        (F::REFERENCE_TYPES, true),
        (F::SIMD, true),
        (F::EXTENDED_CONST, true),
        (F::FLOATS, true),
        (F::RELAXED_SIMD, false),
        (F::THREADS, false),
        (F::SHARED_EVERYTHING_THREADS, false),
        (F::MEMORY64, false),
        (F::MULTI_MEMORY, false),
        (F::GC, false),
        (F::GC_TYPES, false),
        (F::FUNCTION_REFERENCES, false),
        (F::EXCEPTIONS, false),
        (F::LEGACY_EXCEPTIONS, false),
        (F::TAIL_CALL, false),
        (F::STACK_SWITCHING, false),
        (F::WIDE_ARITHMETIC, false),
        (F::CUSTOM_PAGE_SIZES, false),
        (F::COMPONENT_MODEL, false),
        (F::MEMORY_CONTROL, false),
        (F::CUSTOM_DESCRIPTORS, false),
    ] {
        config.wasm_features(feature, on);
    }
    config.shared_memory(false);
}

fn first_line(e: &wasmtime::Error) -> String {
    let s = format!("{e:#}");
    s.lines().next().unwrap_or("").to_string()
}

fn memory_of(caller: &mut Caller<'_, Call>) -> wasmtime::Result<Memory> {
    caller.get_export("memory").and_then(|e| e.into_memory()).ok_or_else(|| wasmtime::Error::msg("the plugin exports no memory"))
}

fn read_guest(caller: &mut Caller<'_, Call>, ptr: i32, len: i32) -> wasmtime::Result<Vec<u8>> {
    if len < 0 {
        return Err(wasmtime::Error::msg("negative length"));
    }
    let memory = memory_of(caller)?;
    let mut buf = vec![0u8; len as usize];
    memory.read(&*caller, ptr as u32 as usize, &mut buf).map_err(|_| wasmtime::Error::msg("a pointer outside the plugin's memory"))?;
    Ok(buf)
}

fn write_guest(caller: &mut Caller<'_, Call>, ptr: i32, bytes: &[u8]) -> wasmtime::Result<()> {
    let memory = memory_of(caller)?;
    memory.write(&mut *caller, ptr as u32 as usize, bytes).map_err(|_| wasmtime::Error::msg("a pointer outside the plugin's memory"))
}

fn map_infos(input: &RunInput) -> Vec<MapInfo> {
    input
        .maps
        .iter()
        .enumerate()
        .map(|(i, m)| MapInfo {
            index: i as u32,
            pack: m.pack_id.clone(),
            pack_name: m.pack_name.clone(),
            id: m.def.map_id.clone(),
            name: m.def.name.clone(),
            symbol: m.def.symbol.clone(),
            unit: m.def.unit.clone(),
            address: m.def.address,
            columns: m.def.columns,
            rows: m.def.rows,
            storage: m.def.storage,
            signed: m.def.signed,
            factor: m.def.factor,
            offset: m.def.offset,
        })
        .collect()
}

/// The shown values of a map, row by row. A cell that cannot be read is NaN.
pub fn map_values(def: &MapDef, image: &Image) -> Vec<f64> {
    let (rows, cols) = (def.rows as usize, def.columns as usize);
    let mut out = Vec::with_capacity(rows * cols);
    for r in 0..rows {
        for c in 0..cols {
            out.push(def.value_at(image, r, c).unwrap_or(f64::NAN));
        }
    }
    out
}

fn linker(engine: &Engine, interface: u32) -> Linker<Call> {
    let mut l = Linker::new(engine);
    let m = compat::support(interface).map_or(IMPORT_MODULE, |s| s.import_module);
    l.func_wrap(m, "fail", |mut c: Caller<'_, Call>, ptr: i32, len: i32| -> wasmtime::Result<()> {
        let bytes = read_guest(&mut c, ptr, len.min(4096))?;
        c.data_mut().failure = Some(String::from_utf8_lossy(&bytes).into_owned());
        Ok(())
    })
    .unwrap();
    l.func_wrap(m, "image_len", |mut c: Caller<'_, Call>| -> wasmtime::Result<i64> {
        c.data_mut().need(Capability::ImageRead)?;
        Ok(c.data().input.image.len() as i64)
    })
    .unwrap();
    for (name, original) in [("image_read", false), ("original_read", true)] {
        l.func_wrap(m, name, move |mut c: Caller<'_, Call>, offset: i64, dst: i32, len: i32| -> wasmtime::Result<i32> {
            c.data_mut().need(Capability::ImageRead)?;
            if original && !c.data().has_original {
                return Ok(-1);
            }
            let input = c.data().input.clone();
            let data = if original { input.image.baseline() } else { input.image.data() };
            if offset < 0 || len < 0 || offset as u64 > data.len() as u64 {
                return Ok(-1);
            }
            let start = offset as usize;
            let end = start.saturating_add(len as usize).min(data.len());
            write_guest(&mut c, dst, &data[start..end])?;
            Ok((end - start) as i32)
        })
        .unwrap();
    }
    l.func_wrap(m, "maps_json", |mut c: Caller<'_, Call>, dst: i32, cap: i32| -> wasmtime::Result<i32> {
        c.data_mut().need(Capability::MapsRead)?;
        let json = serde_json::to_vec(&map_infos(&c.data().input)).expect("maps serialise");
        if (cap as i64) >= json.len() as i64 {
            write_guest(&mut c, dst, &json)?;
        }
        Ok(json.len() as i32)
    })
    .unwrap();
    l.func_wrap(m, "map_values", |mut c: Caller<'_, Call>, index: i32, dst: i32, cap: i32| -> wasmtime::Result<i32> {
        c.data_mut().need(Capability::MapsRead)?;
        let input = c.data().input.clone();
        let Some(map) = usize::try_from(index).ok().and_then(|i| input.maps.get(i)) else { return Ok(-1) };
        let values = map_values(&map.def, &input.image);
        if (cap as i64) >= values.len() as i64 {
            let bytes: Vec<u8> = values.iter().flat_map(|v| v.to_le_bytes()).collect();
            write_guest(&mut c, dst, &bytes)?;
        }
        Ok(values.len() as i32)
    })
    .unwrap();
    l.func_wrap(m, "propose_bytes", |mut c: Caller<'_, Call>, offset: i64, src: i32, len: i32| -> wasmtime::Result<i32> {
        c.data_mut().need(Capability::EditsPropose)?;
        let file_len = c.data().input.image.len() as u64;
        if offset < 0 || len < 0 || offset as u64 + len as u64 > file_len {
            return Ok(-1);
        }
        if c.data().out.bytes.len() >= MAX_EDITS_PER_RUN {
            let e = RunError::Failed(format!(
                "it proposed more than {MAX_EDITS_PER_RUN} byte edits in one run; propose fewer, longer runs of bytes"
            ));
            return Err(c.data_mut().stop(e));
        }
        c.data_mut().spend(len as usize)?;
        let bytes = read_guest(&mut c, src, len)?;
        c.data_mut().out.bytes.push((offset as usize, bytes));
        Ok(0)
    })
    .unwrap();
    l.func_wrap(m, "propose_map_values", |mut c: Caller<'_, Call>, index: i32, src: i32, count: i32| -> wasmtime::Result<i32> {
        c.data_mut().need(Capability::EditsPropose)?;
        let cells = usize::try_from(index).ok().and_then(|i| c.data().input.maps.get(i)).map(|m| m.def.cells());
        match cells {
            Some(n) if count >= 0 && count as usize == n => {}
            _ => return Ok(-1),
        }
        if c.data().out.values.len() >= MAX_EDITS_PER_RUN {
            let e = RunError::Failed(format!("it proposed value edits for more than {MAX_EDITS_PER_RUN} maps in one run"));
            return Err(c.data_mut().stop(e));
        }
        c.data_mut().spend(count as usize * 8)?;
        let bytes = read_guest(&mut c, src, count.saturating_mul(8))?;
        let values = bytes.as_chunks::<8>().0.iter().map(|b| f64::from_le_bytes(*b)).collect();
        c.data_mut().out.values.push((index as usize, values));
        Ok(0)
    })
    .unwrap();
    l.func_wrap(m, "propose_map", |mut c: Caller<'_, Call>, src: i32, len: i32| -> wasmtime::Result<i32> {
        c.data_mut().need(Capability::MapsPropose)?;
        c.data_mut().spend(len.max(0) as usize)?;
        let bytes = read_guest(&mut c, src, len)?;
        match serde_json::from_slice::<NewMap>(&bytes) {
            Ok(map) if map.rows_reversed && c.data().declared_revision < 5 => {
                // A layout mismatch must stop the entire scan, even if
                // the guest would otherwise ignore a rejected proposal.
                let why = "propose_map: rows_reversed requires revision = 5 in plugin.toml";
                Err(c.data_mut().stop(RunError::Failed(why.into())))
            }
            Ok(map) if map.confidence.is_some_and(|sure| sure > 100) => {
                c.data_mut().failure = Some("propose_map: confidence is a whole number from 0 to 100".into());
                Ok(-1)
            }
            Ok(map) => {
                c.data_mut().out.maps.push(map);
                Ok(0)
            }
            Err(e) => {
                c.data_mut().failure = Some(format!("propose_map: {e}"));
                Ok(-1)
            }
        }
    })
    .unwrap();
    l.func_wrap(m, "log", |mut c: Caller<'_, Call>, src: i32, len: i32| -> wasmtime::Result<()> {
        c.data_mut().need(Capability::Log)?;
        c.data_mut().spend(len.max(0) as usize)?;
        let bytes = read_guest(&mut c, src, len)?;
        let line = String::from_utf8_lossy(&bytes).into_owned();
        let log = &mut c.data_mut().out.log;
        if log.len() < 10_000 {
            log.push(line);
        }
        Ok(())
    })
    .unwrap();
    l.func_wrap(m, "input_len", |mut c: Caller<'_, Call>| -> wasmtime::Result<i64> {
        c.data_mut().need(Capability::InputRead)?;
        Ok(c.data().converter_input.len() as i64)
    })
    .unwrap();
    l.func_wrap(m, "input_read", |mut c: Caller<'_, Call>, offset: i64, dst: i32, len: i32| -> wasmtime::Result<i32> {
        c.data_mut().need(Capability::InputRead)?;
        let input = c.data().converter_input.clone();
        if offset < 0 || len < 0 || offset as u64 > input.len() as u64 {
            return Ok(-1);
        }
        let start = offset as usize;
        let end = start.saturating_add(len as usize).min(input.len());
        write_guest(&mut c, dst, &input[start..end])?;
        Ok((end - start) as i32)
    })
    .unwrap();
    l.func_wrap(m, "result", |mut c: Caller<'_, Call>, src: i32, len: i32| -> wasmtime::Result<i32> {
        if !c.data().in_service {
            return Ok(-1);
        }
        c.data_mut().spend_result(len.max(0) as usize)?;
        let bytes = read_guest(&mut c, src, len)?;
        c.data_mut().result = Some(bytes);
        Ok(0)
    })
    .unwrap();
    l.func_wrap(m, "output_write", |mut c: Caller<'_, Call>, src: i32, len: i32| -> wasmtime::Result<i64> {
        if c.data().service != Some(ServiceKind::FileConvert) {
            return Ok(-1);
        }
        c.data_mut().spend(len.max(0) as usize)?;
        let bytes = read_guest(&mut c, src, len)?;
        let at = c.data().output.len();
        c.data_mut().output.extend_from_slice(&bytes);
        Ok(at as i64)
    })
    .unwrap();
    l.func_wrap(m, "http_request", |mut c: Caller<'_, Call>, ptr: i32, len: i32| -> wasmtime::Result<i32> {
        c.data_mut().need(Capability::Net)?;
        // Nothing is sent while the editor is locked, and a call the user stopped sends nothing more.
        c.data_mut().check_alive()?;
        if len < 0 {
            return Err(wasmtime::Error::msg("negative length"));
        }
        let refuse = |c: &mut Caller<'_, Call>, code: i32, why: &str| {
            c.data_mut().net_answer = Some(why.as_bytes().to_vec());
            Ok(code)
        };
        if c.data().requests >= net::MAX_REQUESTS_PER_CALL {
            return refuse(&mut c, net::code::LIMIT, &format!("a call may make at most {} requests", net::MAX_REQUESTS_PER_CALL));
        }
        c.data_mut().requests += 1;
        // A request is its JSON: the body is base64 inside it, so it may be a third larger than the body limit.
        if len as usize > net::MAX_REQUEST_BODY / 3 * 4 + (64 << 10) {
            return refuse(&mut c, net::code::TOO_LARGE, &format!("the request is larger than {} MiB", net::MAX_REQUEST_BODY >> 20));
        }
        let bytes = read_guest(&mut c, ptr, len)?;
        let request = match net::prepare(&bytes, &c.data().hosts) {
            Ok(r) => r,
            Err(r) => return refuse(&mut c, r.code(), r.text()),
        };
        let transport = c.data().transport.clone();
        let started = Instant::now();
        let sent = transport.send(&request);
        c.data_mut().net_spent += started.elapsed();
        // A lock or a stop that came while it was in flight: the answer is thrown away.
        c.data_mut().check_alive()?;
        match sent {
            Ok(response) => {
                let json = net::encode_response(&response);
                let n = json.len();
                c.data_mut().net_answer = Some(json);
                Ok(i32::try_from(n).unwrap_or(i32::MAX))
            }
            Err(e) => refuse(&mut c, e.code(), &e.text()),
        }
    })
    .unwrap();
    l.func_wrap(m, "http_response_read", |mut c: Caller<'_, Call>, offset: i64, dst: i32, len: i32| -> wasmtime::Result<i32> {
        c.data_mut().need(Capability::Net)?;
        let Some(answer) = c.data().net_answer.clone() else { return Ok(-1) };
        if offset < 0 || len < 0 || offset as u64 > answer.len() as u64 {
            return Ok(-1);
        }
        let start = offset as usize;
        let end = start.saturating_add(len as usize).min(answer.len());
        write_guest(&mut c, dst, &answer[start..end])?;
        Ok((end - start) as i32)
    })
    .unwrap();
    l
}
