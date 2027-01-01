//! The project index (SPEC3 UX-10…12): one file per
//! projects root listing every `.ltproj` folder under it, with a copy of each
//! project's `summary.json`.
//!
//! - **A cache.** Deleting the index file loses nothing: [`Index::refresh`]
//!   rebuilds it from the summaries.
//! - **Incremental.** A refresh lists folders and checks each summary's size
//!   and modification time; only changed summaries are read again.
//! - **Self-healing.** A project whose summary is missing or unreadable is
//!   still listed, with the problem, and is checked again on every refresh.
//! - The browser reads only this. Opening a project never needs it.

use std::cmp::Ordering;
use std::collections::{HashMap, HashSet};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::UNIX_EPOCH;

use serde::{Deserialize, Serialize};

use crate::project::fsio::{atomic_write, read_open_bounded};
use crate::project::{EXTENSION, SCHEMA_VERSION, SUMMARY, Summary};

pub mod fingerprints;
pub mod own;
pub mod sketch;
#[cfg(test)]
mod tests;

/// The format number of the index cache file, which lives outside any project
/// and is only a cache: a file with any other number (older or newer) is
/// ignored and rebuilt, so a bump needs no migration and no fixture.
pub const INDEX_SCHEMA: u32 = 1;

/// How deep under the root to look for project folders.
pub const MAX_DEPTH: usize = 6;

/// Property keys in `project.json`: the vehicle, engine, ECU and client
/// details entered when a project is created (and shown by the browser).
pub mod keys {
    use std::collections::BTreeMap;

    pub const VEHICLE_TYPE: &str = "vehicleType";
    pub const MAKE: &str = "make";
    pub const MODEL: &str = "model";
    pub const SERIES: &str = "series";
    pub const BUILD_YEAR: &str = "buildYear";
    pub const VIN: &str = "vin";
    pub const LICENCE_PLATE: &str = "licencePlate";

    pub const ENGINE_CODE: &str = "engineCode";
    pub const ENGINE_TYPE: &str = "engineType";
    pub const DISPLACEMENT: &str = "displacement";
    pub const OUTPUT_PS: &str = "outputPs";
    pub const OUTPUT_KW: &str = "outputKw";
    pub const TORQUE_NM: &str = "torqueNm";
    pub const TRANSMISSION: &str = "transmission";

    pub const USE: &str = "use";
    pub const ECU_MAKER: &str = "ecuMaker";
    pub const ECU_MODEL: &str = "ecuModel";
    pub const ECU_HARDWARE: &str = "ecuHardware";
    pub const ECU_SOFTWARE: &str = "ecuSoftware";
    pub const ECU_SOFTWARE_VERSION: &str = "ecuSoftwareVersion";
    pub const ECU_VEHICLE_NUMBER: &str = "ecuVehicleNumber";
    pub const PROCESSOR: &str = "processor";

    pub const CLIENT_NAME: &str = "clientName";
    pub const CLIENT_NUMBER: &str = "clientNumber";
    pub const NOTES: &str = "notes";

    /// Where the first version was imported from, and who imported it.
    /// Set when the project is made; not on the Properties form.
    pub const IMPORT_SOURCE: &str = "importSource";
    pub const IMPORTED_BY: &str = "importedBy";

    // When the user clears an imported field the project removes its key.
    // Keep the original source and remember that its defaults were already offered.
    pub(super) const SOURCE_DEFAULTS: &str = "sourcePropertiesMapped";

    /// Fill the editable fields from an import's own metadata. Done once, when the project is made.
    /// Only recognised metadata names are eligible. Keep all source values intact.
    pub fn apply_source_properties(properties: &mut BTreeMap<String, String>) {
        if properties.contains_key(SOURCE_DEFAULTS) {
            return;
        }
        let mut mapped = false;
        for (source, field) in [
            ("source.VehicleProducer", MAKE),
            ("source.VehicleSeries", SERIES),
            ("source.VehicleModel", MODEL),
            ("source.VehicleModelyear", BUILD_YEAR),
            ("source.EngineType", ENGINE_TYPE),
            ("source.EngineDisplacement", DISPLACEMENT),
            ("source.EngineTransmission", TRANSMISSION),
            ("source.OutputPS", OUTPUT_PS),
            ("source.OutputKW", OUTPUT_KW),
            ("source.EcuProducer", ECU_MAKER),
            ("source.EcuBuild", ECU_MODEL),
            ("source.EcuProdNr", ECU_VEHICLE_NUMBER),
            ("source.EcuStgNr", ECU_HARDWARE),
            ("source.EcuSoftware", ECU_SOFTWARE),
        ] {
            let Some(value) = properties.get(source).map(|v| v.trim()).filter(|v| !v.is_empty()) else { continue };
            mapped = true;
            if properties.contains_key(field) {
                continue;
            }
            let normalized = if field == DISPLACEMENT { litres_to_cc(value) } else { None };
            properties.insert(field.to_owned(), normalized.unwrap_or_else(|| value.to_owned()));
        }
        if mapped {
            properties.insert(SOURCE_DEFAULTS.into(), "1".into());
        }
    }

    /// Only convert explicit litre values that are an exact whole number of cc.
    fn litres_to_cc(value: &str) -> Option<String> {
        let litres = value.strip_suffix(['L', 'l'])?.trim_end();
        let (whole, fraction) = litres.split_once(['.', ',']).unwrap_or((litres, ""));
        let fraction = fraction.trim_end_matches('0');
        if whole.is_empty() || fraction.len() > 3 || !whole.bytes().chain(fraction.bytes()).all(|c| c.is_ascii_digit()) {
            return None;
        }
        let cc = format!("{whole}{fraction:0<3}");
        let cc = cc.trim_start_matches('0');
        Some(if cc.is_empty() { "0" } else { cc }.to_owned())
    }

    /// The form: tabs, and the fields on each with their labels.
    pub const GROUPS: [(&str, &[(&str, &str)]); 5] = [
        (
            "Vehicle",
            &[
                (VEHICLE_TYPE, "Vehicle type"),
                (MAKE, "Make"),
                (MODEL, "Model"),
                (SERIES, "Series / generation"),
                (BUILD_YEAR, "Build year"),
                (VIN, "VIN"),
                (LICENCE_PLATE, "Licence plate"),
            ],
        ),
        (
            "Engine",
            &[
                (ENGINE_CODE, "Engine code"),
                (ENGINE_TYPE, "Fuel / engine type"),
                (DISPLACEMENT, "Displacement (cc)"),
                (OUTPUT_PS, "Output (PS)"),
                (OUTPUT_KW, "Output (kW)"),
                (TORQUE_NM, "Torque (Nm)"),
                (TRANSMISSION, "Transmission"),
            ],
        ),
        (
            "ECU",
            &[
                (USE, "Use (engine, gearbox…)"),
                (ECU_MAKER, "ECU maker"),
                (ECU_MODEL, "ECU model"),
                (ECU_HARDWARE, "Hardware number"),
                (ECU_SOFTWARE, "Software number"),
                (ECU_SOFTWARE_VERSION, "Software version"),
                (ECU_VEHICLE_NUMBER, "Vehicle maker's ECU number"),
                (PROCESSOR, "Processor"),
            ],
        ),
        ("Client", &[(CLIENT_NAME, "Client name"), (CLIENT_NUMBER, "Client / job number")]),
        ("Notes", &[(NOTES, "Notes")]),
    ];

    /// Every field, in form order.
    pub fn all() -> impl Iterator<Item = (&'static str, &'static str)> {
        GROUPS.iter().flat_map(|(_, fields)| fields.iter().copied())
    }
}

/// Size and modification time of a summary, to tell when to read it again.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Stamp {
    pub len: u64,
    pub secs: u64,
    pub nanos: u32,
}

impl Stamp {
    fn of(meta: &fs::Metadata) -> Self {
        let t = meta.modified().ok().and_then(|t| t.duration_since(UNIX_EPOCH).ok()).unwrap_or_default();
        Self { len: meta.len(), secs: t.as_secs(), nanos: t.subsec_nanos() }
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Entry {
    /// Project folder relative to the root, with `/` separators.
    pub rel_path: String,
    #[serde(default)]
    pub stamp: Option<Stamp>,
    #[serde(default)]
    pub summary: Option<Summary>,
    /// Why there is no summary: missing or unreadable.
    #[serde(default)]
    pub problem: Option<String>,
    /// Lower-case text searched by the search box. Not stored.
    #[serde(skip)]
    pub haystack: String,
}

impl Entry {
    /// Prepare a searchable row for an open document without indexing its folder.
    pub fn for_open_project(label: String, summary: Summary) -> Self {
        let mut entry = Self::empty(label);
        entry.summary = Some(summary);
        entry.prepare();
        entry
    }

    fn empty(rel_path: String) -> Self {
        Self { rel_path, stamp: None, summary: None, problem: None, haystack: String::new() }
    }

    pub fn property(&self, key: &str) -> &str {
        self.summary.as_ref().and_then(|s| s.properties.get(key)).map_or("", String::as_str)
    }

    pub fn name(&self) -> &str {
        match &self.summary {
            Some(s) => &s.name,
            None => self.rel_path.rsplit('/').next().unwrap_or(&self.rel_path),
        }
    }

    pub fn modified_at(&self) -> &str {
        self.summary.as_ref().map_or("", |s| s.modified_at.as_str())
    }

    fn prepare(&mut self) {
        let mut h = String::new();
        h.push_str(self.name());
        h.push('\u{1}');
        h.push_str(&self.rel_path);
        if let Some(s) = &self.summary {
            for (key, v) in &s.properties {
                if key == keys::SOURCE_DEFAULTS {
                    continue;
                }
                h.push('\u{1}');
                h.push_str(v);
            }
        }
        self.haystack = h.to_lowercase();
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Index {
    pub schema_version: u32,
    /// The root this index describes, as given when it was built.
    pub root: String,
    pub entries: Vec<Entry>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct RefreshStats {
    /// Project folders listed, including cached rows under unreadable folders.
    pub projects: usize,
    /// Summaries read because they were new or had changed.
    pub read: usize,
    /// Projects no longer under the root.
    pub removed: usize,
}

impl Index {
    pub fn empty(root: &Path) -> Self {
        Self { schema_version: INDEX_SCHEMA, root: root.to_string_lossy().into_owned(), entries: Vec::new() }
    }

    /// The saved index for `root`, or `None` when it is missing, unreadable,
    /// for another root or from a newer build. `None` just means "rebuild".
    pub fn load(file: &Path, root: &Path) -> Option<Self> {
        let bytes = crate::project::fsio::read_bounded(file, crate::limits::MAX_PROJECT_JSON_BYTES).ok()?;
        let mut index: Index = serde_json::from_slice(&bytes).ok()?;
        if index.schema_version != INDEX_SCHEMA || index.root != root.to_string_lossy() {
            return None;
        }
        // The cache is a plain file in the user's own settings folder, but
        // whatever is in it becomes a path under the projects folder: an
        // entry that is not a relative path of plain folder names is dropped
        // (the refresh finds the real ones again). `root` itself is the
        // projects folder as the user chose it, absolute by nature.
        index.entries.retain(|e| is_plain_relative(&e.rel_path));
        for e in &mut index.entries {
            e.prepare();
        }
        Some(index)
    }

    pub fn save(&self, file: &Path) -> io::Result<()> {
        if let Some(dir) = file.parent() {
            fs::create_dir_all(dir)?;
        }
        atomic_write(file, &serde_json::to_vec(self).map_err(io::Error::other)?)
    }

    /// Bring the index up to date with the readable folders under `root`.
    /// Use [`Index::try_refresh`] before persisting an updated cache.
    pub fn refresh(&mut self, root: &Path) -> RefreshStats {
        self.refresh_with(discover(root), |entry| recheck(root, entry))
    }

    /// An incomplete scan returns the first enumeration error. The index still
    /// updates readable subtrees and retains cached rows under inaccessible
    /// folders. A completely unavailable root leaves the index untouched.
    pub fn try_refresh(&mut self, root: &Path) -> io::Result<RefreshStats> {
        let mut scan = discover(root);
        let problem = scan.problem.take();
        let stats = self.refresh_with(scan, |entry| recheck(root, entry));
        problem.map_or(Ok(stats), Err)
    }

    fn refresh_with(&mut self, scan: Discovery, lookup: impl Fn(&mut Entry) -> bool + Sync) -> RefreshStats {
        if scan.skipped.contains("") && scan.projects.is_empty() {
            return RefreshStats { projects: self.entries.len(), ..Default::default() };
        }
        let mut old: HashMap<String, Entry> = self.entries.drain(..).map(|e| (e.rel_path.clone(), e)).collect();
        // Discovery already sorts the paths. Check entries in place so the
        // order stays stable regardless of which disk requests finish first.
        self.entries.extend(scan.projects.into_iter().map(|rel| old.remove(&rel).unwrap_or_else(|| Entry::empty(rel))));
        let missing = old.len();
        let found = self.entries.len();
        // A failed listing cannot establish a deletion. Keep old rows only
        // under those exact directory prefixes, without probing them again.
        if !scan.skipped.is_empty() {
            self.entries.extend(old.drain().filter_map(|(path, entry)| under_skipped(&path, &scan.skipped).then_some(entry)));
        }
        drop(old);
        let read = check_entries(&mut self.entries[..found], lookup);
        let retained = self.entries.len() - found;
        if retained > 0 {
            self.entries.sort_unstable_by(|a, b| a.rel_path.cmp(&b.rel_path));
        }
        RefreshStats { projects: self.entries.len(), read, removed: missing - retained }
    }

    /// Re-read one project after this app changed it, without a full refresh.
    /// Returns false for paths outside the root and missing project directories.
    pub fn update_one(&mut self, root: &Path, project: &Path) -> bool {
        let Some(rel) = relative(root, project) else { return false };
        let mut entry = Entry::empty(rel.clone());
        recheck(root, &mut entry);
        // A valid summary proves the directory exists. Probe the parent
        // only on failure so a queued change cannot revive a deleted project.
        if entry.summary.is_none() && !project.is_dir() {
            return false;
        }
        match self.entries.binary_search_by(|e| e.rel_path.cmp(&rel)) {
            Ok(i) => self.entries[i] = entry,
            Err(i) => self.entries.insert(i, entry),
        }
        true
    }

    pub fn path_of(&self, root: &Path, entry: &Entry) -> PathBuf {
        entry.rel_path.split('/').fold(root.to_path_buf(), |p, part| p.join(part))
    }
}

fn relative(root: &Path, project: &Path) -> Option<String> {
    let rel = project.strip_prefix(root).ok()?;
    let parts: Vec<String> = rel.components().map(|c| c.as_os_str().to_string_lossy().into_owned()).collect();
    (!parts.is_empty()).then(|| parts.join("/"))
}

fn is_project_dir(name: &str) -> bool {
    Path::new(name).extension().is_some_and(|e| e.eq_ignore_ascii_case(EXTENSION))
}

/// Every `.ltproj` folder under `root`, relative, sorted. Does not look inside
/// project folders or hidden folders, nor deeper than [`MAX_DEPTH`].
pub fn find_projects(root: &Path) -> Vec<String> {
    discover(root).projects
}

#[derive(Default)]
struct Discovery {
    projects: Vec<String>,
    children: Vec<(PathBuf, String)>,
    skipped: HashSet<String>,
    problem: Option<io::Error>,
}

fn under_skipped(mut path: &str, skipped: &HashSet<String>) -> bool {
    while !skipped.contains(path) {
        let Some((parent, _)) = path.rsplit_once('/') else { return skipped.contains("") };
        path = parent;
    }
    true
}

impl Discovery {
    fn skip(&mut self, path: &Path, rel: &str, error: io::Error) {
        self.skipped.insert(rel.to_string());
        self.problem.get_or_insert_with(|| io::Error::new(error.kind(), format!("{}: {error}", path.display())));
    }

    fn visit(&mut self, dir: &Path, rel: &str, depth: usize) {
        let entries = match fs::read_dir(dir) {
            Ok(entries) => entries,
            Err(e) => return self.skip(dir, rel, e),
        };
        for entry in entries {
            let entry = match entry {
                Ok(entry) => entry,
                Err(e) => {
                    self.skip(dir, rel, e);
                    continue;
                }
            };
            let name = entry.file_name().to_string_lossy().into_owned();
            if name.starts_with('.') {
                continue;
            }
            // DirEntry::file_type does not follow directory links.
            match entry.file_type() {
                Ok(kind) if kind.is_dir() => {}
                Ok(_) => continue,
                Err(e) => {
                    let child = if rel.is_empty() { name } else { format!("{rel}/{name}") };
                    self.skip(&entry.path(), &child, e);
                    continue;
                }
            }
            let child_rel = if rel.is_empty() { name.clone() } else { format!("{rel}/{name}") };
            if is_project_dir(&name) {
                self.projects.push(child_rel);
            } else if depth + 1 < MAX_DEPTH {
                self.children.push((entry.path(), child_rel));
            }
        }
    }
}

/// List sibling folders concurrently, one depth at a time. Workers own their
/// results, and the only shared lock hands out paths before directory I/O.
fn discover(root: &Path) -> Discovery {
    let mut scan = Discovery::default();
    scan.visit(root, "", 0);
    for depth in 1..MAX_DEPTH {
        if scan.children.is_empty() {
            break;
        }
        let workers = scan.children.len().div_ceil(2);
        let dirs = Mutex::new(std::mem::take(&mut scan.children).into_iter());
        for part in run_workers(workers, || {
            let mut part = Discovery::default();
            loop {
                let Some((dir, rel)) = dirs.lock().unwrap().next() else { return part };
                part.visit(&dir, &rel, depth);
            }
        }) {
            scan.children.extend(part.children);
            scan.projects.extend(part.projects);
            scan.skipped.extend(part.skipped);
            scan.problem = scan.problem.or(part.problem);
        }
    }
    scan.projects.sort_unstable();
    scan
}

/// `a/b/c`: every part a plain name, none empty, `.`, `..`, with a separator or a colon.
fn is_plain_relative(rel: &str) -> bool {
    !rel.is_empty()
        && rel
            .split('/')
            .all(|p| !p.is_empty() && p != "." && p != ".." && !p.contains(['\\', ':']) && crate::project::check_file_name(p).is_ok())
}

fn summary_path(root: &Path, rel: &str) -> PathBuf {
    rel.split('/').fold(root.to_path_buf(), |p, part| p.join(part)).join(SUMMARY)
}

/// Use short batches so that a handful of slower reads cannot monopolize
/// the end of a refresh. Keep small lists serial.
fn check_entries(entries: &mut [Entry], lookup: impl Fn(&mut Entry) -> bool + Sync) -> usize {
    let check = |batch: &mut [Entry]| batch.iter_mut().map(|e| usize::from(lookup(e))).sum::<usize>();
    let workers = entries.len().div_ceil(8);
    if workers <= 1 {
        return check(entries);
    }
    let batches = Mutex::new(entries.chunks_mut(2));
    run_workers(workers, || {
        let mut read = 0;
        loop {
            let Some(batch) = batches.lock().unwrap().next() else { return read };
            read += check(batch);
        }
    })
    .into_iter()
    .sum()
}

/// At most three helpers plus the caller. If thread creation fails, the
/// caller can finish all pending work itself.
fn run_workers<T: Send>(workers: usize, work: impl Fn() -> T + Sync) -> Vec<T> {
    if workers <= 1 {
        return vec![work()];
    }
    std::thread::scope(|scope| {
        let mut helpers = Vec::new();
        for _ in 1..workers.min(4) {
            let Ok(thread) = std::thread::Builder::new().name("lt-index-check".into()).spawn_scoped(scope, &work) else { break };
            helpers.push(thread);
        }
        let mut results = vec![work()];
        for helper in helpers {
            results.push(helper.join().expect("index worker panicked"));
        }
        results
    })
}

/// Windows SMB can serve handle metadata and the subsequent read together.
/// A separate path lookup costs another round trip and may refer to a
/// different file if the editor replaces the summary while we check it.
fn changed_summary(path: &Path, previous: Option<Stamp>) -> io::Result<Option<(Stamp, Vec<u8>)>> {
    #[cfg(not(windows))]
    if let Some(old) = previous
        && fs::metadata(path).is_ok_and(|m| Stamp::of(&m) == old)
    {
        return Ok(None);
    }
    let file = fs::File::open(path)?;
    let stamp = Stamp::of(&file.metadata()?);
    if Some(stamp) == previous {
        return Ok(None);
    }
    let bytes = read_open_bounded(file, stamp.len, crate::limits::MAX_PROJECT_JSON_BYTES)?;
    Ok(Some((stamp, bytes)))
}

/// Missing or broken summaries are always retried, even if their stamp matches.
fn recheck(root: &Path, entry: &mut Entry) -> bool {
    let previous = entry.summary.as_ref().and(entry.stamp);
    let result = changed_summary(&summary_path(root, &entry.rel_path), previous);
    match result {
        Ok(None) => return false,
        Ok(Some((stamp, bytes))) => {
            entry.stamp = Some(stamp);
            entry.summary = None;
            entry.problem = None;
            match parse_summary(&bytes) {
                Ok(summary) => entry.summary = Some(summary),
                Err(problem) => entry.problem = Some(problem),
            }
        }
        Err(e) => {
            entry.stamp = None;
            entry.summary = None;
            entry.problem = Some(if e.kind() == io::ErrorKind::NotFound {
                "no summary.json (open the project once to create it)".into()
            } else {
                format!("summary.json: {e}")
            });
        }
    }
    entry.prepare();
    true
}

fn parse_summary(bytes: &[u8]) -> Result<Summary, String> {
    let newer = |found| format!("summary from a newer LlandowEditor (schema {found})");
    match serde_json::from_slice::<Summary>(bytes) {
        Ok(s) if s.schema_version == 0 => Err("summary.json has schemaVersion 0, which is not valid".into()),
        Ok(s) if s.schema_version > SCHEMA_VERSION => Err(newer(s.schema_version)),
        Ok(s) => Ok(s),
        // A newer build can change the shape as well as the version number.
        Err(_) => Err(crate::project::schema::newer_in(bytes).map(newer).unwrap_or_else(|| "summary.json is unreadable".into())),
    }
}

// ---------------------------------------------------------------------------
// Columns, filtering and sorting: what the browser shows, kept here so it is
// testable and fast without a UI.

/// A column the project list can show. Saved by name in the settings, so
/// variants may be added but never renamed.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub enum Column {
    // Project
    Name,
    Created,
    Modified,
    Versions,
    FlashSize,
    Elements,
    ImportedFrom,
    ImportedBy,
    Folder,
    Notes,
    // Vehicle
    VehicleType,
    Make,
    Model,
    Series,
    BuildYear,
    Vin,
    LicencePlate,
    // Engine
    EngineCode,
    EngineType,
    Displacement,
    Output,
    OutputPs,
    OutputKw,
    Torque,
    Transmission,
    // ECU
    Use,
    Ecu,
    EcuMaker,
    EcuModel,
    EcuHardware,
    Software,
    EcuSoftwareVersion,
    EcuVehicleNumber,
    Processor,
    // Client
    ClientName,
    ClientNumber,
    /// A field the user defined, or one a project brought with it. It is not
    /// in [`Column::ALL`]: which there are depends on the user and the projects.
    Own(own::OwnKey),
}

/// The group [`Column::Own`] columns are listed under, after [`COLUMN_GROUPS`].
pub const OWN_GROUP: &str = "Own fields";

/// The groups columns are listed under, in order.
pub const COLUMN_GROUPS: [&str; 5] = ["Project", "Vehicle", "Engine", "ECU", "Client"];

impl Column {
    /// Every column the editor has itself, grouped as [`COLUMN_GROUPS`].
    pub const ALL: [Column; 36] = [
        Column::Name,
        Column::Created,
        Column::Modified,
        Column::Versions,
        Column::FlashSize,
        Column::Elements,
        Column::ImportedFrom,
        Column::ImportedBy,
        Column::Folder,
        Column::Notes,
        Column::VehicleType,
        Column::Make,
        Column::Model,
        Column::Series,
        Column::BuildYear,
        Column::Vin,
        Column::LicencePlate,
        Column::EngineCode,
        Column::EngineType,
        Column::Displacement,
        Column::Output,
        Column::OutputPs,
        Column::OutputKw,
        Column::Torque,
        Column::Transmission,
        Column::Use,
        Column::Ecu,
        Column::EcuMaker,
        Column::EcuModel,
        Column::EcuHardware,
        Column::Software,
        Column::EcuSoftwareVersion,
        Column::EcuVehicleNumber,
        Column::Processor,
        Column::ClientName,
        Column::ClientNumber,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Column::Name => "Name",
            Column::Created => "Created",
            Column::Modified => "Modified",
            Column::Versions => "Versions",
            Column::FlashSize => "Size",
            Column::Elements => "Elements",
            Column::ImportedFrom => "Imported from",
            Column::ImportedBy => "Imported by",
            Column::Folder => "Folder",
            Column::Notes => "Notes",
            Column::VehicleType => "Vehicle type",
            Column::Make => "Make",
            Column::Model => "Model",
            Column::Series => "Series",
            Column::BuildYear => "Year",
            Column::Vin => "VIN",
            Column::LicencePlate => "Licence plate",
            Column::EngineCode => "Engine code",
            Column::EngineType => "Engine type",
            Column::Displacement => "Displacement (cc)",
            Column::Output => "Output",
            Column::OutputPs => "Output (PS)",
            Column::OutputKw => "Output (kW)",
            Column::Torque => "Torque",
            Column::Transmission => "Transmission",
            Column::Use => "Use",
            Column::Ecu => "ECU",
            Column::EcuMaker => "ECU maker",
            Column::EcuModel => "ECU model",
            Column::EcuHardware => "Hardware number",
            Column::Software => "Software ID",
            Column::EcuSoftwareVersion => "Software version",
            Column::EcuVehicleNumber => "Maker's ECU number",
            Column::Processor => "Processor",
            Column::ClientName => "Client name",
            Column::ClientNumber => "Client / job number",
            Column::Own(key) => key.name(),
        }
    }

    /// A longer description, for the column chooser.
    pub fn hint(self) -> &'static str {
        match self {
            Column::Name => "The project's name",
            Column::Created => "When the project was created",
            Column::Modified => "When the project last changed",
            Column::Versions => "How many versions the project holds",
            Column::FlashSize => "Total size of the project's memory (all elements)",
            Column::Elements => "How many memory elements (flash, EEPROM…) the project has",
            Column::ImportedFrom => "The file the first version was imported from",
            Column::ImportedBy => "Who imported the first version",
            Column::Folder => "Where the project is, relative to the projects folder",
            Column::Notes => "The project's notes",
            Column::Output => "Output in PS and kW together",
            Column::Torque => "Torque in Nm",
            Column::Ecu => "ECU maker and model together",
            Column::Software => "The ECU software number",
            Column::Use => "What the ECU controls: engine, gearbox…",
            Column::EcuVehicleNumber => "The vehicle maker's part number for the ECU",
            _ => "",
        }
    }

    /// The group the column is listed under, one of [`COLUMN_GROUPS`] or [`OWN_GROUP`].
    pub fn group(self) -> &'static str {
        match self {
            Column::Name
            | Column::Created
            | Column::Modified
            | Column::Versions
            | Column::FlashSize
            | Column::Elements
            | Column::ImportedFrom
            | Column::ImportedBy
            | Column::Folder
            | Column::Notes => "Project",
            Column::VehicleType
            | Column::Make
            | Column::Model
            | Column::Series
            | Column::BuildYear
            | Column::Vin
            | Column::LicencePlate => "Vehicle",
            Column::EngineCode
            | Column::EngineType
            | Column::Displacement
            | Column::Output
            | Column::OutputPs
            | Column::OutputKw
            | Column::Torque
            | Column::Transmission => "Engine",
            Column::Use
            | Column::Ecu
            | Column::EcuMaker
            | Column::EcuModel
            | Column::EcuHardware
            | Column::Software
            | Column::EcuSoftwareVersion
            | Column::EcuVehicleNumber
            | Column::Processor => "ECU",
            Column::ClientName | Column::ClientNumber => "Client",
            Column::Own(_) => OWN_GROUP,
        }
    }

    /// True for columns holding a size in bytes, shown in decimal or hex.
    pub fn is_size(self) -> bool {
        self == Column::FlashSize
    }

    /// The text shown in the cell, with sizes in decimal. Filters match this.
    pub fn text(self, e: &Entry) -> String {
        let p = |k| e.property(k).to_string();
        let s = e.summary.as_ref();
        match self {
            Column::Name => e.name().to_string(),
            Column::Created => s.map_or_else(String::new, |s| timestamp(&s.created_at)),
            Column::Modified => timestamp(e.modified_at()),
            Column::Versions => s.map_or_else(String::new, |s| s.version_count.max(s.versions.len()).to_string()),
            Column::FlashSize => e.flash_size().map_or_else(String::new, |n| n.to_string()),
            Column::Elements => s.map_or_else(String::new, |s| s.elements.len().to_string()),
            Column::ImportedFrom => e.property(keys::IMPORT_SOURCE).rsplit(['/', '\\']).next().unwrap_or_default().to_string(),
            Column::ImportedBy => p(keys::IMPORTED_BY),
            Column::Folder => e.rel_path.clone(),
            Column::Notes => e.property(keys::NOTES).split_whitespace().collect::<Vec<_>>().join(" "),
            Column::VehicleType => p(keys::VEHICLE_TYPE),
            Column::Make => p(keys::MAKE),
            Column::Model => p(keys::MODEL),
            Column::Series => p(keys::SERIES),
            Column::BuildYear => p(keys::BUILD_YEAR),
            Column::Vin => p(keys::VIN),
            Column::LicencePlate => p(keys::LICENCE_PLATE),
            Column::EngineCode => p(keys::ENGINE_CODE),
            Column::EngineType => p(keys::ENGINE_TYPE),
            Column::Displacement => p(keys::DISPLACEMENT),
            Column::Output => match (e.property(keys::OUTPUT_PS), e.property(keys::OUTPUT_KW)) {
                ("", "") => String::new(),
                (ps, "") => format!("{ps} PS"),
                ("", kw) => format!("{kw} kW"),
                (ps, kw) => format!("{ps} PS / {kw} kW"),
            },
            Column::OutputPs => p(keys::OUTPUT_PS),
            Column::OutputKw => p(keys::OUTPUT_KW),
            Column::Torque => match e.property(keys::TORQUE_NM) {
                "" => String::new(),
                nm => format!("{nm} Nm"),
            },
            Column::Transmission => p(keys::TRANSMISSION),
            Column::Use => p(keys::USE),
            Column::Ecu => {
                let parts = [e.property(keys::ECU_MAKER), e.property(keys::ECU_MODEL)];
                parts.into_iter().filter(|v| !v.is_empty()).collect::<Vec<_>>().join(" ")
            }
            Column::EcuMaker => p(keys::ECU_MAKER),
            Column::EcuModel => p(keys::ECU_MODEL),
            Column::EcuHardware => p(keys::ECU_HARDWARE),
            Column::Software => p(keys::ECU_SOFTWARE),
            Column::EcuSoftwareVersion => p(keys::ECU_SOFTWARE_VERSION),
            Column::EcuVehicleNumber => p(keys::ECU_VEHICLE_NUMBER),
            Column::Processor => p(keys::PROCESSOR),
            Column::ClientName => p(keys::CLIENT_NAME),
            Column::ClientNumber => p(keys::CLIENT_NUMBER),
            Column::Own(key) => p(key.property()),
        }
    }

    /// The text shown in the cell: as [`Column::text`], with sizes in hex
    /// unless `decimal_sizes`.
    pub fn display(self, e: &Entry, decimal_sizes: bool) -> String {
        if self.is_size() && !decimal_sizes {
            return e.flash_size().map_or_else(String::new, |n| format!("{n:#X}"));
        }
        self.text(e)
    }

    /// A value as [`Column::text`] gives it, shown as [`Column::display`] would.
    pub fn display_value(self, text: &str, decimal_sizes: bool) -> String {
        match text.parse::<u64>() {
            Ok(n) if self.is_size() && !decimal_sizes => format!("{n:#X}"),
            _ => text.to_string(),
        }
    }

    /// The value sorted on: the raw number for numeric columns.
    fn sort_key(self, e: &Entry) -> std::borrow::Cow<'_, str> {
        match self {
            Column::Output => e.property(keys::OUTPUT_PS).into(),
            Column::Torque => e.property(keys::TORQUE_NM).into(),
            Column::Modified => e.modified_at().into(),
            Column::Created => e.summary.as_ref().map_or("", |s| s.created_at.as_str()).into(),
            other => other.text(e).into(),
        }
    }
}

fn timestamp(iso: &str) -> String {
    iso.replace('T', " ").trim_end_matches('Z').to_string()
}

impl Entry {
    /// The project's memory size: every element's length added up.
    pub fn flash_size(&self) -> Option<u64> {
        let s = self.summary.as_ref()?;
        (!s.elements.is_empty()).then(|| s.elements.iter().map(|el| el.length).sum())
    }
}

/// A filter on one column: the row's cell must be one of `values` (when any
/// are ticked) and contain `contains` (when not blank), ignoring case.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ColumnFilter {
    pub column: Column,
    /// Cell texts as [`Column::text`] gives them; the empty string stands
    /// for an empty cell.
    #[serde(default)]
    pub values: std::collections::BTreeSet<String>,
    #[serde(default)]
    pub contains: String,
}

impl ColumnFilter {
    pub fn new(column: Column) -> Self {
        Self { column, values: Default::default(), contains: String::new() }
    }

    /// False when the filter lets every row through.
    pub fn is_active(&self) -> bool {
        !self.values.is_empty() || !self.contains.trim().is_empty()
    }

    pub fn matches(&self, e: &Entry) -> bool {
        Prepared::of(self).matches(e)
    }
}

/// A filter with its text lower-cased once rather than per row.
struct Prepared<'a> {
    column: Column,
    values: &'a std::collections::BTreeSet<String>,
    contains: String,
}

impl<'a> Prepared<'a> {
    fn of(f: &'a ColumnFilter) -> Self {
        Self { column: f.column, values: &f.values, contains: f.contains.trim().to_lowercase() }
    }

    fn matches(&self, e: &Entry) -> bool {
        let text = self.column.text(e);
        (self.values.is_empty() || self.values.contains(&text))
            && (self.contains.is_empty() || text.to_lowercase().contains(&self.contains))
    }
}

/// Filter tabs.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Tab {
    All,
    Today,
    Week,
    Month,
    Problems,
}

impl Tab {
    pub const ALL: [Tab; 5] = [Tab::All, Tab::Today, Tab::Week, Tab::Month, Tab::Problems];

    pub fn label(self) -> &'static str {
        match self {
            Tab::All => "All",
            Tab::Today => "Today",
            Tab::Week => "Last 7 days",
            Tab::Month => "Last 30 days",
            Tab::Problems => "Needs attention",
        }
    }

    fn days(self) -> Option<i64> {
        match self {
            Tab::Today => Some(1),
            Tab::Week => Some(7),
            Tab::Month => Some(30),
            _ => None,
        }
    }

    fn predicate(self, now_secs: i64) -> impl Fn(&Entry) -> bool {
        let cutoff = self.days().map(|d| crate::project::fsio::format_utc(now_secs - d * 86_400));
        move |entry| match self {
            Tab::Problems => entry.problem.is_some(),
            _ => cutoff.as_deref().is_none_or(|c| entry.modified_at() >= c),
        }
    }
}

/// Positions in `entries` that match `tab` and every word of `query`
/// (case-insensitive, any order, anywhere in the name, folder or properties),
/// sorted by `sort` (ascending unless `descending`). `now_secs` is the
/// current Unix time, passed in so tests are repeatable.
pub fn view(entries: &[Entry], tab: Tab, query: &str, sort: Column, descending: bool, now_secs: i64) -> Vec<usize> {
    view_filtered(entries, tab, query, &[], sort, descending, now_secs)
}

/// As [`view`], keeping only rows that pass every column filter too.
pub fn view_filtered(
    entries: &[Entry],
    tab: Tab,
    query: &str,
    filters: &[ColumnFilter],
    sort: Column,
    descending: bool,
    now_secs: i64,
) -> Vec<usize> {
    let rows = matching(entries, tab, query, filters, now_secs);
    sort_rows(entries, rows, sort, descending)
}

/// The filtered view plus counts in [`Tab::ALL`] order. Apply the search and
/// column filters once, regardless of how many tabs include a project.
pub fn view_with_counts(
    entries: &[Entry],
    tab: Tab,
    query: &str,
    filters: &[ColumnFilter],
    sort: Column,
    descending: bool,
    now_secs: i64,
) -> (Vec<usize>, [usize; 5]) {
    let tabs = Tab::ALL.map(|t| (t, t.predicate(now_secs)));
    let mut counts = [0; 5];
    let mut rows = matching(entries, Tab::All, query, filters, now_secs);
    rows.retain(|&i| {
        let mut selected = false;
        for ((t, includes), count) in tabs.iter().zip(&mut counts) {
            if includes(&entries[i]) {
                *count += 1;
                selected |= *t == tab;
            }
        }
        selected
    });
    (sort_rows(entries, rows, sort, descending), counts)
}

fn sort_rows(entries: &[Entry], mut rows: Vec<usize>, sort: Column, descending: bool) -> Vec<usize> {
    // Prepare only selected rows. Parsing a number and folding case on every
    // comparison otherwise dominates large result sets.
    let mut keys: Vec<_> = rows
        .iter()
        .map(|&i| {
            let key = sort.sort_key(&entries[i]);
            (i, key.to_lowercase(), key.trim().parse::<f64>().ok())
        })
        .collect();
    keys.sort_by(|(a, x, n), (b, y, m)| {
        // Empty cells go last whichever way the column is sorted.
        match (x.is_empty(), y.is_empty()) {
            (true, false) => return Ordering::Greater,
            (false, true) => return Ordering::Less,
            _ => {}
        }
        let o = match (n, m) {
            (Some(n), Some(m)) => n.total_cmp(m),
            _ => x.cmp(y),
        }
        .then_with(|| entries[*a].rel_path.cmp(&entries[*b].rel_path));
        if descending { o.reverse() } else { o }
    });
    for (row, (index, _, _)) in rows.iter_mut().zip(keys) {
        *row = index;
    }
    rows
}

/// Positions in `entries` that pass the tab, the search and the filters,
/// in index order.
pub fn matching(entries: &[Entry], tab: Tab, query: &str, filters: &[ColumnFilter], now_secs: i64) -> Vec<usize> {
    let words: Vec<String> = query.split_whitespace().map(str::to_lowercase).collect();
    let in_tab = tab.predicate(now_secs);
    let filters: Vec<Prepared<'_>> = filters.iter().filter(|f| f.is_active()).map(Prepared::of).collect();
    entries
        .iter()
        .enumerate()
        .filter(|(_, e)| in_tab(e))
        .filter(|(_, e)| words.iter().all(|w| e.haystack.contains(w.as_str())))
        .filter(|(_, e)| filters.iter().all(|f| f.matches(e)))
        .map(|(i, _)| i)
        .collect()
}

/// The different texts `column` holds in the given rows, each with how many
/// rows hold it: numbers in order, text alphabetically, the empty cell last.
pub fn distinct(entries: &[Entry], rows: &[usize], column: Column) -> Vec<(String, usize)> {
    let mut counts: std::collections::HashMap<String, usize> = std::collections::HashMap::new();
    for &i in rows {
        *counts.entry(column.text(&entries[i])).or_default() += 1;
    }
    let mut out: Vec<(String, usize)> = counts.into_iter().collect();
    out.sort_by(|(a, _), (b, _)| match (a.is_empty(), b.is_empty()) {
        (true, false) => Ordering::Greater,
        (false, true) => Ordering::Less,
        _ => natural(a, b).then_with(|| a.cmp(b)),
    });
    out
}

/// Numbers compare as numbers, text case-insensitively.
fn natural(a: &str, b: &str) -> Ordering {
    match (a.trim().parse::<f64>(), b.trim().parse::<f64>()) {
        (Ok(x), Ok(y)) => x.total_cmp(&y),
        _ => a.to_lowercase().cmp(&b.to_lowercase()),
    }
}

/// The version tree flattened for display: (depth, version), children after
/// their parent, oldest first.
pub fn version_tree(summary: &Summary) -> Vec<(usize, &crate::project::SummaryVersion)> {
    let mut out = Vec::new();
    let mut stack: Vec<(usize, &crate::project::SummaryVersion)> =
        summary.versions.iter().filter(|v| v.parent_id.is_none()).rev().map(|v| (0, v)).collect();
    while let Some((depth, v)) = stack.pop() {
        out.push((depth, v));
        let mut children: Vec<_> = summary.versions.iter().filter(|c| c.parent_id.as_deref() == Some(&v.version_id)).collect();
        children.sort_by(|a, b| a.created_at.cmp(&b.created_at));
        // A version cannot be its own ancestor in a valid file; the depth
        // limit stops a damaged one from looping.
        if depth < 64 {
            stack.extend(children.into_iter().rev().map(|c| (depth + 1, c)));
        }
    }
    out
}
