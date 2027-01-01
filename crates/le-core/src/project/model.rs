//! The JSON files of a project folder (SPEC3 §4). Field names are camelCase on
//! disk. Every JSON file carries `schemaVersion` (STO-6); see [`SCHEMA_VERSION`]
//! and `docs/PROJECT-FORMAT.md`, "Format versions".

use std::collections::BTreeMap;
use std::sync::OnceLock;

use serde::{Deserialize, Serialize};

/// Same-schema fields from other writers stay on their owning record through
/// renames, version reordering and other unrelated edits (LTPROJ section 16.6).
pub type ExtraFields = BTreeMap<String, serde_json::Value>;

/// The schema of `versions/versions.json`, whether one or several working
/// copies belong to the project.
pub const VERSIONS_SCHEMA_VERSION: u32 = 2;
/// The oldest schema of `versions/versions.json` that is read. Schema 1, which
/// LlandowEditor 0.0.11 writes, is schema 2 without `workingDrafts`. Raise
/// this to refuse those projects.
pub const OLDEST_VERSIONS_READ: u32 = 1;

/// The number written to `bank-groups.json`, the optional project file that the
/// editor's bank groups live in. Number 1 is the same without `keepInStep`. The
/// editor reads and writes the file; the number is kept here beside the other
/// format numbers so that one test can compare all of them with `spec/`.
pub const BANK_GROUPS_SCHEMA_VERSION: u32 = 2;

/// The project format number for `project.json`, the pack list, comment, bookmark, view, identity, checksum, summary and
/// side files, the `.ltv` headers, the journal header and
/// `backup.json`. A reader refuses a newer number and treats a missing or zero
/// one as invalid (`project::schema`). Pack files have a number of their own
/// ([`crate::maps::PACK_SCHEMA_VERSION`]).
///
/// Raise it when a change would make an older build misread or damage a
/// project. Only the current number is read: a bump means that projects of the
/// old number no longer open. Regenerate the fixtures in `crates/le-core/tests/fixtures`
/// and `spec/ltproj/examples/Example.ltproj` (the ignored `regenerate_fixtures` test
/// in `tests/format_versions.rs`), and describe the change in
/// `docs/PROJECT-FORMAT.md`. A stand-alone file (`.ltsel`) or a per-user file
/// has its own constant and is not covered by this one.
pub const SCHEMA_VERSION: u32 = 1;

/// The program that wrote a file, recorded in `project.json` (`createdBy`,
/// `writtenBy`), in the header of every `.ltv` file and in `backup.json`. It
/// says "so we know which build made this"; it is information only and is
/// never used to accept or refuse a file.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct WrittenBy {
    /// The program's name, for example `LlandowEditor`.
    pub app: String,
    /// Its version, as the program reports it.
    pub version: String,
    #[serde(flatten)]
    pub extra: ExtraFields,
}

static REGISTERED: OnceLock<WrittenBy> = OnceLock::new();

impl WrittenBy {
    pub fn new(app: &str, version: &str) -> Self {
        WrittenBy { app: app.into(), version: version.into(), extra: Default::default() }
    }

    /// Say, once per process, which program this is. The application calls it
    /// at start-up with its own name and version, so le-core does not have to
    /// know either. Later calls do nothing; returns whether this one took effect.
    pub fn register(by: WrittenBy) -> bool {
        REGISTERED.set(by).is_ok()
    }

    /// What new and opened projects record for this process: what was
    /// [`register`](Self::register)ed, else `le-core` with this library's own
    /// version (every crate of the workspace shares the workspace version).
    pub fn current() -> WrittenBy {
        REGISTERED.get().cloned().unwrap_or_else(|| WrittenBy::new("le-core", env!("CARGO_PKG_VERSION")))
    }
}

impl std::fmt::Display for WrittenBy {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} {}", self.app, self.version)
    }
}

/// One size limit per element, the same as the service upload limit (STO-7).
pub const MAX_ELEMENT_BYTES: usize = crate::limits::MAX_ELEMENT_BYTES;

/// `project.json`: the manifest. Published last, so a folder with a manifest
/// has everything the manifest names (STO-1).
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Manifest {
    pub schema_version: u32,
    pub project_id: String,
    pub name: String,
    pub created_at: String,
    /// The build that created the project. Set once, never changed.
    pub created_by: WrittenBy,
    /// The build that last saved this file; refreshed on every save.
    pub written_by: WrittenBy,
    pub elements: Vec<Element>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cpu_profile: Option<CpuProfile>,
    /// Free-form project properties shown in the browser: licence plate,
    /// make, model, engine code, ECU and software IDs and so on.
    #[serde(default)]
    pub properties: BTreeMap<String, String>,
    #[serde(default)]
    pub settings: BTreeMap<String, serde_json::Value>,
    #[serde(flatten)]
    pub extra: ExtraFields,
}

/// A hardware memory such as a flash chip or an EEPROM (ADR-1). Its first
/// import is `elements/<elementId>.bin`, which is never modified (VER-1).
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Element {
    pub element_id: String,
    pub name: String,
    /// Byte length of the first import. Every version has the same (VER-3).
    pub length: u64,
    /// SHA-256 of the first import.
    pub sha256: String,
    pub regions: Vec<Region>,
    #[serde(flatten)]
    pub extra: ExtraFields,
}

/// A logical (CPU) address range and what backs it (ADR-2).
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Region {
    pub region_id: String,
    pub kind: RegionKind,
    /// First logical address.
    pub start: u64,
    pub length: u64,
    pub backing: Backing,
    #[serde(flatten)]
    pub extra: ExtraFields,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
pub enum RegionKind {
    Flash,
    Calibration,
    Code,
    Ram,
    CalRam,
    Eeprom,
    CpuInternal,
    Io,
    Other,
}

/// Only image-backed storage is writable (ADR-3).
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum Backing {
    /// Bytes of the element image starting at `offset`.
    Image {
        offset: u64,
        #[serde(flatten)]
        extra: ExtraFields,
    },
    /// RAM, I/O, unmapped gaps: no bytes in the image.
    None {
        #[serde(flatten)]
        extra: ExtraFields,
    },
}

impl Backing {
    pub fn image(offset: u64) -> Self {
        Self::Image { offset, extra: Default::default() }
    }

    pub fn none() -> Self {
        Self::None { extra: Default::default() }
    }
}

/// Pointer width and default byte order (ADR-4), and how they were obtained.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct CpuProfile {
    pub name: String,
    pub pointer_width: u8,
    pub byte_order: ByteOrder,
    pub source: ProfileSource,
    #[serde(flatten)]
    pub extra: ExtraFields,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum ByteOrder {
    Big,
    Little,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum ProfileSource {
    User,
    Identification,
}

/// `summary.json`: the small row the project browser reads (§11.2). Derived
/// from the other files and rewritten with them.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Summary {
    pub schema_version: u32,
    pub project_id: String,
    pub name: String,
    pub created_at: String,
    pub modified_at: String,
    pub properties: BTreeMap<String, String>,
    pub elements: Vec<SummaryElement>,
    pub version_count: usize,
    pub original_version_id: String,
    /// The version tree, so the browser can show it without opening the
    /// project (UX-12).
    #[serde(default)]
    pub versions: Vec<SummaryVersion>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct SummaryVersion {
    pub version_id: String,
    pub parent_id: Option<String>,
    pub name: String,
    #[serde(default)]
    pub notes: String,
    pub created_at: String,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct SummaryElement {
    pub element_id: String,
    pub name: String,
    pub length: u64,
}

/// A durable journal and the saved version to which its edits apply.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct WorkingDraft {
    pub version_id: String,
    /// A plain file name inside `working/`, never a relative path.
    pub journal: String,
    #[serde(flatten)]
    pub extra: ExtraFields,
}

/// `versions/versions.json`: the version tree and the original marker (VER-5).
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct VersionsFile {
    pub schema_version: u32,
    /// The version all default comparison follows. Moving it rewrites no
    /// stored bytes (VER-6).
    pub original_version_id: String,
    /// Every move of the marker, oldest first.
    #[serde(default)]
    pub original_history: Vec<OriginalMove>,
    /// The version the working copy sits on (VER-4).
    pub working_base_version_id: String,
    /// Schema 1 has one implicit `working/journal`. Schema 2 lists every
    /// journal, including the one associated with the current base.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub working_drafts: Vec<WorkingDraft>,
    pub versions: Vec<Version>,
    #[serde(flatten)]
    pub extra: ExtraFields,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct OriginalMove {
    pub at: String,
    pub previous_version_id: Option<String>,
    pub version_id: String,
    #[serde(flatten)]
    pub extra: ExtraFields,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Version {
    pub version_id: String,
    /// `None` only for the first import.
    pub parent_id: Option<String>,
    /// Original file selected when this version was imported. Display only.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub import_path: Option<String>,
    pub name: String,
    #[serde(default)]
    pub notes: String,
    #[serde(default)]
    pub state: String,
    pub created_at: String,
    /// Per element: length and SHA-256 of this version's bytes.
    pub elements: BTreeMap<String, ElementHash>,
    #[serde(flatten)]
    pub extra: ExtraFields,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ElementHash {
    pub length: u64,
    pub sha256: String,
    /// Address layout for a text-format image imported into this version.
    #[serde(default, rename = "fileLayout", skip_serializing_if = "Option::is_none")]
    pub layout: Option<crate::formats::Layout>,
    #[serde(flatten)]
    pub extra: ExtraFields,
}

/// `packs/packs.json`: pack order (the list order) and enabled state.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct PacksFile {
    pub schema_version: u32,
    pub packs: Vec<PackEntry>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct PackEntry {
    pub pack_id: String,
    pub enabled: bool,
}

/// `comments.json`: address notes and markers. Their shape arrives with the
/// features that make them; the file exists from creation so it is versioned.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct CommentsFile {
    pub schema_version: u32,
    #[serde(default)]
    pub comments: Vec<serde_json::Value>,
    #[serde(flatten)]
    pub extra: ExtraFields,
}

/// `bookmarks.json`.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct BookmarksFile {
    pub schema_version: u32,
    #[serde(default)]
    pub bookmarks: Vec<Bookmark>,
}

/// One numbered bookmark (`Ctrl+0`–`9`). Like every persistent reference it
/// names its element and address space (ADR-3).
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Bookmark {
    /// 0–9.
    pub slot: u8,
    pub element_id: String,
    /// `file`: a byte offset into the element. Logical addresses come later.
    pub space: String,
    pub offset: u64,
}

impl Bookmark {
    pub const FILE_SPACE: &'static str = "file";

    pub fn in_file(slot: u8, element_id: &str, offset: u64) -> Self {
        Self { slot, element_id: element_id.to_string(), space: Self::FILE_SPACE.into(), offset }
    }

    pub fn is_valid(&self, manifest: &Manifest) -> bool {
        self.slot <= 9
            && self.space == Self::FILE_SPACE
            && manifest.elements.iter().any(|e| e.element_id == self.element_id && self.offset < e.length)
    }
}

impl super::Project {
    /// Set or clear the CPU profile (ADR-4) in `project.json`. Nothing is
    /// written when it is unchanged.
    pub fn set_cpu_profile(&mut self, profile: Option<CpuProfile>) -> Result<(), super::Error> {
        if self.manifest.cpu_profile == profile {
            return Ok(());
        }
        let mut manifest = self.manifest.clone();
        manifest.cpu_profile = profile;
        self.save_manifest(manifest)
    }
}

/// IDs become file names, so they are kept to a safe alphabet, and are not a
/// name Windows treats as a device (`CON`, `NUL`, `COM1`, ...): a file called
/// `CON.bin` is the console there, not a file.
pub fn is_safe_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= crate::limits::MAX_ID_LEN
        && id.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'-' || c == b'_')
        && !is_reserved_device_name(id)
}

/// A name Windows reserves for a device, with or without an extension and in
/// any case: `CON`, `PRN`, `AUX`, `NUL`, `CONIN$`, `CONOUT$`, `COM0`-`COM9`,
/// `LPT0`-`LPT9`. Judged on every system, so a project made on one opens on all.
pub fn is_reserved_device_name(name: &str) -> bool {
    let stem = name.split('.').next().unwrap_or("").trim_end_matches([' ', '.']).to_ascii_uppercase();
    match stem.as_str() {
        "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$" => true,
        s => (s.starts_with("COM") || s.starts_with("LPT")) && s.len() == 4 && s.as_bytes()[3].is_ascii_digit(),
    }
}

/// Whether `name` is one plain file name that is safe to create, read, open or
/// delete inside a folder on every system we run on: not empty, at most 255
/// bytes, no `/` or `\`, no drive or stream colon, none of `<>"|?*`, no control
/// character, not `.` or `..` or starting `..`, no trailing dot or space, and
/// not a Windows device name. `Err` says which rule it breaks.
pub fn check_file_name(name: &str) -> Result<(), &'static str> {
    if name.is_empty() {
        return Err("it is empty");
    }
    if name.len() > crate::limits::MAX_FILE_NAME_BYTES {
        return Err("it is longer than 255 bytes");
    }
    if name.contains(['/', '\\']) {
        return Err("it holds a folder separator");
    }
    if name.contains(':') {
        return Err("it holds a colon (a drive or stream name)");
    }
    if name.chars().any(|c| c.is_control()) {
        return Err("it holds a control character");
    }
    if name.contains(['<', '>', '"', '|', '?', '*']) {
        return Err("it holds a character Windows does not allow in a name");
    }
    if name == "." || name.starts_with("..") {
        return Err("it is, or starts with, ..");
    }
    if name.ends_with(['.', ' ']) {
        return Err("it ends with a dot or a space");
    }
    if is_reserved_device_name(name) {
        return Err("it is a name Windows keeps for a device");
    }
    Ok(())
}

/// [`check_file_name`] as a yes or no.
pub fn is_safe_file_name(name: &str) -> bool {
    check_file_name(name).is_ok()
}

impl Manifest {
    /// Check what serde cannot: safe and unique IDs, and regions that fit
    /// their element and do not overlap.
    pub fn validate(&self) -> Result<(), String> {
        if !is_safe_id(&self.project_id) {
            return Err("projectId is not a valid ID".into());
        }
        if self.elements.is_empty() {
            return Err("the project has no elements".into());
        }
        if self.elements.len() > crate::limits::MAX_ELEMENTS {
            return Err(format!("{} elements is more than the {} a project may have", self.elements.len(), crate::limits::MAX_ELEMENTS));
        }
        let mut ids = std::collections::BTreeSet::new();
        for e in &self.elements {
            if !is_safe_id(&e.element_id) || !ids.insert(e.element_id.as_str()) {
                return Err(format!("element ID {:?} is not valid or is repeated", e.element_id));
            }
            if e.length == 0 || e.length > MAX_ELEMENT_BYTES as u64 {
                return Err(format!("element {} has length {}, outside 1..={MAX_ELEMENT_BYTES}", e.element_id, e.length));
            }
            if e.regions.len() > crate::limits::MAX_REGIONS {
                return Err(format!(
                    "element {} has {} regions; the most allowed is {}",
                    e.element_id,
                    e.regions.len(),
                    crate::limits::MAX_REGIONS
                ));
            }
            let mut spans: Vec<(u64, u64)> = Vec::new();
            for r in &e.regions {
                if !is_safe_id(&r.region_id) {
                    return Err(format!("region ID {:?} of element {} is not valid", r.region_id, e.element_id));
                }
                let end = r.start.checked_add(r.length).filter(|_| r.length > 0);
                let Some(end) = end else {
                    return Err(format!("region {} of element {} is empty or overflows", r.region_id, e.element_id));
                };
                if let Backing::Image { offset, .. } = r.backing
                    && offset.checked_add(r.length).is_none_or(|stop| stop > e.length)
                {
                    return Err(format!("region {} reaches past the end of element {}", r.region_id, e.element_id));
                }
                if spans.iter().any(|&(s, t)| r.start < t && s < end) {
                    return Err(format!("region {} overlaps another region of element {}", r.region_id, e.element_id));
                }
                spans.push((r.start, end));
            }
        }
        Ok(())
    }
}

impl VersionsFile {
    pub fn version(&self, id: &str) -> Option<&Version> {
        self.versions.iter().find(|v| v.version_id == id)
    }

    pub fn validate(&self, manifest: &Manifest) -> Result<(), String> {
        if self.versions.len() > crate::limits::MAX_VERSIONS {
            return Err(format!("{} versions is more than the {} a project may have", self.versions.len(), crate::limits::MAX_VERSIONS));
        }
        let roots: Vec<_> = self.versions.iter().filter(|v| v.parent_id.is_none()).collect();
        if roots.len() != 1 {
            return Err(format!("expected one first-import version, found {}", roots.len()));
        }
        let mut ids = std::collections::BTreeSet::new();
        for v in &self.versions {
            if !is_safe_id(&v.version_id) || !ids.insert(v.version_id.as_str()) {
                return Err(format!("version ID {:?} is not valid or is repeated", v.version_id));
            }
        }
        for v in &self.versions {
            if let Some(p) = &v.parent_id
                && !ids.contains(p.as_str())
            {
                return Err(format!("version {} names a parent that does not exist", v.version_id));
            }
            for e in &manifest.elements {
                match v.elements.get(&e.element_id) {
                    Some(h) if h.length == e.length => {
                        if let Some(layout) = &h.layout {
                            if layout.format() == crate::formats::FileFormat::Binary {
                                return Err(format!("version {} has a binary fileLayout for element {}", v.version_id, e.element_id));
                            }
                            layout
                                .check_len(h.length)
                                .map_err(|err| format!("version {} element {}: {err}", v.version_id, e.element_id))?;
                        }
                    }
                    _ => return Err(format!("version {} does not match the layout of element {} (VER-3)", v.version_id, e.element_id)),
                }
            }
        }
        for (what, id) in [("original", &self.original_version_id), ("working base", &self.working_base_version_id)] {
            if !ids.contains(id.as_str()) {
                return Err(format!("the {what} version {id} does not exist"));
            }
        }
        self.validate_drafts(&ids)?;
        // Every version leads back to the first import by its parents: a ring of
        // versions that names only each other would never end for a reader that
        // walks up the tree. One pass, each version looked at once.
        let parent_of: std::collections::BTreeMap<&str, Option<&str>> =
            self.versions.iter().map(|v| (v.version_id.as_str(), v.parent_id.as_deref())).collect();
        let mut reaches_root: std::collections::BTreeSet<&str> = std::collections::BTreeSet::new();
        for v in &self.versions {
            let mut walk: std::collections::BTreeSet<&str> = std::collections::BTreeSet::new();
            let mut at = Some(v.version_id.as_str());
            while let Some(id) = at {
                if reaches_root.contains(id) {
                    break;
                }
                if !walk.insert(id) {
                    return Err(format!("the parents of version {id} form a loop"));
                }
                at = parent_of.get(id).copied().flatten();
            }
            reaches_root.extend(walk);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn manifest(regions: Vec<Region>) -> Manifest {
        Manifest {
            schema_version: SCHEMA_VERSION,
            project_id: "p1".into(),
            name: "t".into(),
            created_at: "2026-12-09T00:00:00Z".into(),
            created_by: WrittenBy::new("test", "0"),
            written_by: WrittenBy::new("test", "0"),
            elements: vec![Element {
                element_id: "e1".into(),
                name: "Flash".into(),
                length: 0x1000,
                sha256: String::new(),
                regions,
                extra: Default::default(),
            }],
            cpu_profile: None,
            properties: BTreeMap::new(),
            settings: BTreeMap::new(),
            extra: Default::default(),
        }
    }

    fn region(id: &str, start: u64, length: u64, backing: Backing) -> Region {
        Region { region_id: id.into(), kind: RegionKind::Flash, start, length, backing, extra: Default::default() }
    }

    #[test]
    fn regions_must_fit_and_not_overlap() {
        let ok = manifest(vec![
            region("a", 0x8000_0000, 0x800, Backing::image(0)),
            region("b", 0x8000_0800, 0x800, Backing::image(0x800)),
            region("ram", 0xD000_0000, 0x10_0000, Backing::none()),
        ]);
        assert_eq!(ok.validate(), Ok(()));
        assert!(manifest(vec![region("a", 0, 0x1001, Backing::image(0))]).validate().is_err(), "past the end");
        assert!(manifest(vec![region("a", 0, 0x10, Backing::image(u64::MAX))]).validate().is_err(), "offset overflow");
        assert!(manifest(vec![region("a", 0, 0, Backing::none())]).validate().is_err(), "empty");
        assert!(
            manifest(vec![region("a", 0, 0x800, Backing::image(0)), region("b", 0x7FF, 0x10, Backing::none())]).validate().is_err(),
            "overlap"
        );
    }

    #[test]
    fn ids_are_file_name_safe() {
        assert!(is_safe_id("3f2a-B_9"));
        for bad in ["", "..", "a/b", "a\\b", "a b", "é", &"x".repeat(65)] {
            assert!(!is_safe_id(bad), "{bad:?}");
        }
        let mut m = manifest(vec![]);
        m.elements[0].element_id = "../evil".into();
        assert!(m.validate().is_err());
    }

    #[test]
    fn backing_is_tagged_on_disk() {
        let json = serde_json::to_string(&region("a", 1, 2, Backing::image(3))).unwrap();
        assert_eq!(json, r#"{"regionId":"a","kind":"Flash","start":1,"length":2,"backing":{"type":"image","offset":3}}"#);
        let none: Backing = serde_json::from_str(r#"{"type":"none"}"#).unwrap();
        assert_eq!(none, Backing::none());
    }
}

/// How the project was last looked at (`view.json`): restored when it is
/// opened, so the data type, byte order and layout need not be worked out again.
/// Optional: a project without it opens with the defaults. Unknown or missing
/// fields take their defaults, so older and newer editors can share it.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(default, rename_all = "camelCase")]
pub struct ViewSettings {
    pub schema_version: u32,
    /// Cell width and byte order, as in packs: `u8`, `u16LoHi`, …
    pub data_mode: crate::DataMode,
    /// The byte order 16 and 32 bits use, kept while 8-bit is shown.
    pub hi_lo: bool,
    pub signed: bool,
    /// `hex`, `dec` or `bin`.
    pub base: String,
    pub factor: f64,
    pub offset: f64,
    pub precision: Option<u8>,
    pub unit: String,
    pub ignore_factor: bool,
    pub columns: u32,
    /// What is right of the cells: `ascii`, `bars` or `none`.
    pub right_pane: String,
    pub plot: bool,
    pub plot_fit: bool,
    pub map_list: bool,
}

impl Default for ViewSettings {
    fn default() -> Self {
        ViewSettings {
            schema_version: SCHEMA_VERSION,
            data_mode: crate::DataMode::U8,
            hi_lo: true,
            signed: false,
            base: "hex".into(),
            factor: 1.0,
            offset: 0.0,
            precision: None,
            unit: String::new(),
            ignore_factor: false,
            columns: 16,
            right_pane: "ascii".into(),
            plot: true,
            plot_fit: false,
            map_list: true,
        }
    }
}
