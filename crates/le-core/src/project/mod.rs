//! A project on disk: the `.ltproj` folder of SPEC3 §4 and the storage
//! guarantees of §3.4.
//!
//! - **Create** imports one `.bin` as the first import of a single element
//!   (VER-1, ADR-5: the alpha ships single-element projects; the model holds
//!   several). Every file is written whole and renamed into place, and
//!   `project.json` is written last, so a folder with a manifest is complete
//!   (STO-1).
//! - **Edits** change the working copy at once and are journalled on a
//!   background thread; an edit counts as acknowledged once its line is on
//!   disk (VER-4, STO-2). See [`journal::Writer`].
//! - **One writer** (STO-5): the writer holds an OS lock on
//!   `.lteditor/lock`. The OS drops it when the process ends, however it ends,
//!   so a stale lock never blocks anyone. A second instance opens read-only.
//! - **External changes** to the files this instance wrote are detected
//!   before it writes again, and refused rather than overwritten (STO-5).
//! - `.lteditor/` is cache: deleting it loses nothing (STO-4).

pub mod attachments;
pub mod backup;
pub mod checksums;
pub mod deleted;
pub mod diagnostics;
mod drafts;
pub mod dyno;
pub mod fsio;
pub mod journal;
pub mod ltpack;
pub mod map_flags;
pub mod model;
mod pack_edit;
pub mod receipts;
pub mod resize;
pub mod schema;
pub mod upkeep;
pub mod versions;

use std::collections::BTreeMap;
use std::fmt;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use crate::limits;

use fsio::{Fingerprint, atomic_write, now_utc, sha256_hex, unhex};
use journal::{Journal, Tail, Writer, WriterError};
pub use model::*;
pub use resize::{Resize, ResizeReport};
pub use versions::{CHECKPOINT_HOPS, Sum8, VersionProps, blob_file, changed_ranges, sum8, sum8_difference};

pub const MANIFEST: &str = "project.json";
pub const IDENTITY: &str = "identity.json";
pub const SUMMARY: &str = "summary.json";
pub const COMMENTS: &str = "comments.json";
pub const BOOKMARKS: &str = "bookmarks.json";
pub const VIEW: &str = "view.json";
/// One answer per version imported from a file (ONL-1), kept beside `identity.json`.
pub const VERSION_IDENTITY: &str = "version-identity.json";
pub const VERSIONS: &str = "versions/versions.json";
pub const PACKS: &str = "packs/packs.json";
pub const JOURNAL: &str = "working/journal";
pub const CACHE_DIR: &str = ".lteditor";
pub const LOCK: &str = ".lteditor/lock";
/// Folder names end with this (§4).
pub const EXTENSION: &str = "ltproj";

#[derive(Debug)]
pub enum Error {
    Io {
        path: PathBuf,
        source: io::Error,
    },
    /// No `project.json` and nothing else of a project.
    NotAProject(PathBuf),
    /// Project files but no `project.json`: a creation that never finished.
    Incomplete(PathBuf),
    /// Create refused: the folder exists and is not empty.
    AlreadyExists(PathBuf),
    BadFolderName(PathBuf),
    EmptyImage,
    TooLarge {
        len: u64,
    },
    /// A file is not what this build expects.
    Invalid {
        path: PathBuf,
        reason: String,
    },
    /// Written by a newer LlandowEditor. Nothing is written to it (STO-6).
    NewerSchema {
        path: PathBuf,
        found: u32,
        supported: u32,
    },
    /// Written by an older LlandowEditor, in a version this build does not read.
    OlderSchema {
        path: PathBuf,
        found: u32,
        oldest: u32,
    },
    ReadOnly(ReadOnlyReason),
    /// Something else changed this file since we read or wrote it.
    ExternalChange(PathBuf),
    /// A project resize, or putting one back from its backup, could not be
    /// done or finished. The message says why and what was left as it was.
    Migration(String),
    OutOfRange {
        element: usize,
        offset: u64,
        len: usize,
    },
    UnknownElement(usize),
    InvalidEdit(String),
    /// No version with this ID.
    UnknownVersion(String),
    /// The working copy differs from its base version; save or discard first.
    UnsavedEdits,
    /// A file to import is not the element's length (VER-3).
    LengthMismatch {
        element: usize,
        expected: u64,
        found: u64,
    },
    /// A version operation that is not allowed, with the reason.
    VersionRefused(String),
    /// A version rebuilt to bytes other than the ones it recorded.
    RebuildMismatch {
        version_id: String,
        element_id: String,
        expected: String,
        found: String,
    },
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Io { path, source } => write!(f, "{}: {source}", path.display()),
            Error::NotAProject(p) => write!(f, "{} is not an LlandowEditor project (no {MANIFEST})", p.display()),
            Error::Incomplete(p) => write!(f, "{} was never finished being created (no {MANIFEST}); nothing in it was in use", p.display()),
            Error::AlreadyExists(p) => write!(f, "{} already exists and is not empty", p.display()),
            Error::BadFolderName(p) => write!(f, "{}: a project folder name must end .{EXTENSION}", p.display()),
            Error::EmptyImage => write!(f, "the file is empty"),
            Error::TooLarge { len } => write!(f, "the file is {len} bytes; the limit is {MAX_ELEMENT_BYTES} bytes (64 MiB) per element"),
            Error::Invalid { path, reason } => write!(f, "{}: {reason}", path.display()),
            Error::NewerSchema { path, found, supported } => {
                write!(f, "{} was written by a newer LlandowEditor (schema {found}; this build reads up to {supported})", path.display())
            }
            Error::OlderSchema { path, found, oldest } => write!(
                f,
                "{} was saved by an older LlandowEditor (schema {found}; the oldest this build reads is {oldest}) and is not supported",
                path.display()
            ),
            Error::ReadOnly(why) => write!(f, "the project is open read-only: {why}"),
            Error::ExternalChange(p) => write!(f, "{} was changed by something else since it was opened; not overwritten", p.display()),
            Error::Migration(why) => write!(f, "{why}"),
            Error::OutOfRange { element, offset, len } => write!(f, "{len} bytes at {offset:#x} are outside element {element}"),
            Error::InvalidEdit(reason) => write!(f, "{reason}"),
            Error::UnknownElement(i) => write!(f, "there is no element {i}"),
            Error::UnknownVersion(id) => write!(f, "there is no version {id}"),
            Error::UnsavedEdits => write!(f, "the working copy has unsaved edits; save them as a version or discard them first"),
            Error::LengthMismatch { element, expected, found } => write!(
                f,
                "the file is {found} bytes but element {element} is {expected} bytes; every version has the same length (VER-3), so open it as a separate project to compare"
            ),
            Error::VersionRefused(why) => write!(f, "{why}"),
            Error::RebuildMismatch { version_id, element_id, expected, found } => write!(
                f,
                "version {version_id}, element {element_id}: the stored data rebuilds to SHA-256 {found}, not the recorded {expected}; the version store is damaged"
            ),
        }
    }
}

impl std::error::Error for Error {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Error::Io { source, .. } => Some(source),
            _ => None,
        }
    }
}

fn io_at(path: &Path) -> impl FnOnce(io::Error) -> Error + '_ {
    move |source| Error::Io { path: path.to_path_buf(), source }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ReadOnlyReason {
    /// Another instance is the writer. `holder` is what it wrote in the lock
    /// file, when that could be read.
    OtherWriter { holder: Option<String> },
    /// The journal is damaged part-way through; edits before the damage are
    /// shown, and nothing is written until it is dealt with.
    JournalDamaged { line: usize },
    /// A failed group of pack writes could not be rolled back in this session.
    PackRecovery,
    /// A version overwrite could not finish rolling back in this session.
    VersionRecovery,
    /// The lock file could not be created, for example on a read-only folder.
    CannotLock,
    /// Opened with [`Project::open_read_only`]: the writer lock was not asked for.
    Requested,
}

impl fmt::Display for ReadOnlyReason {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ReadOnlyReason::OtherWriter { holder: Some(h) } => write!(f, "another LlandowEditor has it open for writing ({h})"),
            ReadOnlyReason::OtherWriter { holder: None } => write!(f, "another LlandowEditor has it open for writing"),
            ReadOnlyReason::JournalDamaged { line } => write!(f, "the unsaved-edits journal is damaged at line {line}"),
            ReadOnlyReason::PackRecovery => write!(f, "reopen the project to recover an interrupted pack edit"),
            ReadOnlyReason::VersionRecovery => write!(f, "reopen the project to recover an interrupted version overwrite"),
            ReadOnlyReason::CannotLock => write!(f, "the project folder cannot be locked for writing"),
            ReadOnlyReason::Requested => write!(f, "opened read-only"),
        }
    }
}

/// What opening found, for the UI to report.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct OpenReport {
    /// Unsaved edits replayed from the journal.
    pub recovered_edits: usize,
    /// An append was interrupted; its unacknowledged line was dropped.
    pub dropped_torn_edit: bool,
    pub read_only: Option<ReadOnlyReason>,
    /// A resize (or putting one back) was interrupted, and open finished it
    /// from this backup folder, relative to the project folder: an
    /// interrupted resize is undone, an interrupted restore completed.
    pub resize_recovered: Option<String>,
    /// Optional files written by a newer build. They are not read and never
    /// written while they are newer; the rest of the project works.
    pub newer_files: Vec<NewerFile>,
    /// Optional files that were refused because something in them is not
    /// allowed (an unsafe linked-file name, for one). They are not used and
    /// never written; the rest of the project works.
    pub refused_files: Vec<RefusedFile>,
    /// What was found wrong with the unsaved-edits journal that did not stop
    /// the project opening: an empty file (unsaved edits may have been lost),
    /// or the line that ended the readable part. For the user to be told.
    pub journal_note: Option<String>,
}

/// An optional project file that was refused, and why.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RefusedFile {
    /// Relative to the project folder.
    pub name: String,
    pub reason: String,
}

impl fmt::Display for RefusedFile {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} ({})", self.name, self.reason)
    }
}

/// An optional project file whose `schemaVersion` is newer than this build reads.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NewerFile {
    /// Relative to the project folder.
    pub name: String,
    pub found: u32,
}

impl fmt::Display for NewerFile {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} (schema {}; this build reads up to {SCHEMA_VERSION})", self.name, self.found)
    }
}

/// The optional files [`OpenReport::newer_files`] looks at.
const OPTIONAL_FILES: [&str; 11] = [
    VIEW,
    IDENTITY,
    VERSION_IDENTITY,
    diagnostics::FILE,
    checksums::FILE,
    map_flags::FILE,
    crate::maps::join::file::FILE,
    versions::VERSION_DETAILS,
    attachments::ATTACHMENTS,
    receipts::RECEIPTS,
    dyno::FILE,
];

impl OpenReport {
    /// One sentence for the user when optional files were refused, else `None`.
    pub fn refused_files_message(&self) -> Option<String> {
        if self.refused_files.is_empty() {
            return None;
        }
        let names: Vec<String> = self.refused_files.iter().map(|f| f.to_string()).collect();
        Some(format!(
            "these files are not used, because they are not safe or not valid: {}. The rest of the project works",
            names.join("; ")
        ))
    }

    /// One sentence for the user when optional files came from a newer build,
    /// else `None`.
    pub fn newer_files_message(&self) -> Option<String> {
        if self.newer_files.is_empty() {
            return None;
        }
        let names: Vec<String> = self.newer_files.iter().map(|f| f.to_string()).collect();
        Some(format!(
            "these files were written by a newer LlandowEditor and are left as they are: {}. Update LlandowEditor to use {}",
            names.join(", "),
            if names.len() == 1 { "it" } else { "them" }
        ))
    }
}

struct ElementBytes {
    /// The version marked Original (VER-5).
    original: Arc<Vec<u8>>,
    /// The version the working copy sits on.
    base: Arc<Vec<u8>>,
    working: Vec<u8>,
}

/// Keep the timestamp paired with the bytes until publication succeeds.
struct EncodedSummary {
    bytes: Vec<u8>,
    modified_at: String,
}

pub struct Project {
    /// The current editor's memory, restored by its viewport on acquiring
    /// this project. Never changes manifest order or journal indices.
    active_index: usize,
    root: PathBuf,
    manifest: Manifest,
    summary_modified_at: String,
    versions: VersionsFile,
    packs: PacksFile,
    /// The pack files, in the order of `packs`.
    pack_data: Vec<crate::maps::Pack>,
    pack_generation: u64,
    elements: Vec<ElementBytes>,
    /// Held while we are the writer; dropping it releases the OS lock.
    lock: Option<File>,
    journal: Option<Writer>,
    /// Inactive views keep their own byte buffers and writer, sharing all
    /// project metadata and the single lock with the selected draft.
    parked: BTreeMap<String, drafts::Parked>,
    /// What each JSON file held when last read or written by us.
    known: BTreeMap<String, Option<Fingerprint>>,
    report: OpenReport,
    comment_fields: ExtraFields,
    bookmarks: Vec<Bookmark>,
    view: Option<ViewSettings>,
    /// A few rebuilt versions: (version ID, element ID, bytes).
    cache: Mutex<Vec<CacheEntry>>,
    /// One optional cache writer for this open. Joined before releasing the
    /// lock or invalidating version files.
    cache_writer: Option<std::thread::JoinHandle<()>>,
    /// Who this process is, written into `writtenBy` and the `.ltv` headers.
    build: WrittenBy,
}

/// (version ID, element ID, bytes).
type CacheEntry = (String, String, Arc<Vec<u8>>);

/// Reserve the original memory's identity before a new project exists.
/// Only the project library generates these IDs, since they become file names.
#[derive(Debug, Clone)]
pub struct InitialElement(String);

impl Default for InitialElement {
    fn default() -> Self {
        Self(new_id())
    }
}

impl InitialElement {
    pub fn id(&self) -> &str {
        &self.0
    }
}

impl Project {
    /// Create a project in `root` (a new or empty folder named `*.ltproj`)
    /// from the bytes of a `.bin`, as its single element.
    pub fn create(root: &Path, name: &str, image: Vec<u8>) -> Result<Project, Error> {
        Project::create_with(root, name, image, BTreeMap::new())
    }

    /// Create with the vehicle, engine, ECU and client details already filled
    /// in, so the first `project.json` written has them.
    pub fn create_with(root: &Path, name: &str, image: Vec<u8>, properties: BTreeMap<String, String>) -> Result<Project, Error> {
        Project::create_as(root, name, image, properties, WrittenBy::current())
    }

    /// [`create_with`](Project::create_with), saying which build is creating
    /// it: recorded as `createdBy` and `writtenBy`, and used for what this
    /// project writes while it is open.
    pub fn create_as(
        root: &Path,
        name: &str,
        image: Vec<u8>,
        properties: BTreeMap<String, String>,
        by: WrittenBy,
    ) -> Result<Project, Error> {
        Self::create_inner(root, name, image, None, properties, by, InitialElement::default())
    }

    /// Create with the original record layout for a text-format image.
    pub fn create_with_layout(
        root: &Path,
        name: &str,
        image: Vec<u8>,
        layout: Option<crate::formats::Layout>,
        properties: BTreeMap<String, String>,
    ) -> Result<Project, Error> {
        Self::create_with_element(root, name, image, layout, properties, InitialElement::default())
    }

    /// Create with the same memory ID that was used for pre-creation identification.
    pub fn create_with_element(
        root: &Path,
        name: &str,
        image: Vec<u8>,
        layout: Option<crate::formats::Layout>,
        properties: BTreeMap<String, String>,
        first: InitialElement,
    ) -> Result<Project, Error> {
        Self::create_inner(root, name, image, layout, properties, WrittenBy::current(), first)
    }

    fn create_inner(
        root: &Path,
        name: &str,
        image: Vec<u8>,
        layout: Option<crate::formats::Layout>,
        properties: BTreeMap<String, String>,
        by: WrittenBy,
        first: InitialElement,
    ) -> Result<Project, Error> {
        let layout = layout.filter(|l| l.format() != crate::formats::FileFormat::Binary);
        if let Some(l) = &layout {
            l.check(&image).map_err(|e| Error::Invalid { path: root.join(VERSIONS), reason: e.to_string() })?;
        }
        if root.extension().and_then(|e| e.to_str()).is_none_or(|e| !e.eq_ignore_ascii_case(EXTENSION)) {
            return Err(Error::BadFolderName(root.to_path_buf()));
        }
        if image.is_empty() {
            return Err(Error::EmptyImage);
        }
        if image.len() > MAX_ELEMENT_BYTES {
            return Err(Error::TooLarge { len: image.len() as u64 });
        }
        match fs::read_dir(root) {
            Ok(mut entries) => {
                if entries.next().is_some() {
                    return Err(Error::AlreadyExists(root.to_path_buf()));
                }
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => {}
            Err(e) => return Err(io_at(root)(e)),
        }
        for dir in ["", "elements", "versions", "working", "packs", CACHE_DIR] {
            let path = root.join(dir);
            fs::create_dir_all(&path).map_err(io_at(&path))?;
        }
        let lock = match take_lock(root)? {
            Ok(file) => file,
            Err(holder) => return Err(Error::ReadOnly(ReadOnlyReason::OtherWriter { holder })),
        };

        let now = now_utc();
        let element_id = first.0;
        let version_id = new_id();
        let sha256 = sha256_hex(&image);
        let length = image.len() as u64;

        let bin = root.join("elements").join(format!("{element_id}.bin"));
        atomic_write(&bin, &image).map_err(io_at(&bin))?;
        // The first import is never modified (VER-1); make that visible on disk too.
        let mut perms = fs::metadata(&bin).map_err(io_at(&bin))?.permissions();
        perms.set_readonly(true);
        fs::set_permissions(&bin, perms).map_err(io_at(&bin))?;

        let mut properties = properties;
        crate::index::keys::apply_source_properties(&mut properties);
        let manifest = Manifest {
            schema_version: SCHEMA_VERSION,
            project_id: new_id(),
            name: name.to_string(),
            created_at: now.clone(),
            created_by: by.clone(),
            written_by: by.clone(),
            elements: vec![Element {
                element_id: element_id.clone(),
                name: "Flash".into(),
                length,
                sha256: sha256.clone(),
                regions: vec![Region {
                    region_id: new_id(),
                    kind: RegionKind::Flash,
                    start: 0,
                    length,
                    backing: Backing::image(0),
                    extra: Default::default(),
                }],
                extra: Default::default(),
            }],
            cpu_profile: None,
            properties: properties.into_iter().filter(|(_, v)| !v.trim().is_empty()).map(|(k, v)| (k, v.trim().to_string())).collect(),
            settings: BTreeMap::new(),
            extra: Default::default(),
        };
        let versions = VersionsFile {
            schema_version: VERSIONS_SCHEMA_VERSION,
            original_version_id: version_id.clone(),
            original_history: vec![OriginalMove {
                at: now.clone(),
                previous_version_id: None,
                version_id: version_id.clone(),
                extra: Default::default(),
            }],
            working_base_version_id: version_id.clone(),
            working_drafts: Vec::new(),
            versions: vec![Version {
                version_id: version_id.clone(),
                parent_id: None,
                import_path: None,
                name: "Original".into(),
                notes: String::new(),
                state: String::new(),
                created_at: now,
                elements: BTreeMap::from([(element_id, ElementHash { length, sha256, layout, extra: Default::default() })]),
                extra: Default::default(),
            }],
            extra: Default::default(),
        };
        let packs = PacksFile { schema_version: SCHEMA_VERSION, packs: Vec::new() };

        let mut project = Project {
            active_index: 0,
            root: root.to_path_buf(),
            summary_modified_at: String::new(),
            manifest,
            versions,
            packs,
            pack_data: Vec::new(),
            pack_generation: 0,
            elements: {
                let image = Arc::new(image);
                vec![ElementBytes { working: image.to_vec(), base: image.clone(), original: image }]
            },
            lock: Some(lock),
            journal: None,
            parked: BTreeMap::new(),
            known: BTreeMap::from([
                (BOOKMARKS.to_string(), None),
                (VIEW.to_string(), None),
                (diagnostics::FILE.to_string(), None),
                (dyno::FILE.to_string(), None),
            ]),
            report: OpenReport::default(),
            comment_fields: Default::default(),
            bookmarks: Vec::new(),
            view: None,
            cache: Mutex::new(Vec::new()),
            cache_writer: None,
            build: by,
        };
        let journal_path = root.join(JOURNAL);
        project.journal = Some(Writer::start(Journal::create(&journal_path, &version_id).map_err(io_at(&journal_path))?));
        // Everything the manifest names first; the manifest last (STO-1).
        project.write_json(VERSIONS, &project.versions.clone())?;
        project.write_json(PACKS, &project.packs.clone())?;
        project.write_json(COMMENTS, &CommentsFile { schema_version: SCHEMA_VERSION, comments: Vec::new(), extra: Default::default() })?;
        project.write_summary(project.encode_summary(project.summary())?)?;
        project.write_json(MANIFEST, &project.manifest.clone())?;
        Ok(project)
    }

    /// Decode a project input once, with bounds on both text and decoded bytes.
    pub fn read_image_file(path: &Path) -> Result<crate::formats::FileImage, Error> {
        use crate::formats::{self, ReadOptions};
        let raw = fsio::read_bounded(path, 4 * MAX_ELEMENT_BYTES as u64).map_err(io_at(path))?;
        if raw.is_empty() {
            return Err(Error::EmptyImage);
        }
        let format = formats::detect(&raw);
        if format == formats::FileFormat::Binary {
            if raw.len() > MAX_ELEMENT_BYTES {
                return Err(Error::TooLarge { len: raw.len() as u64 });
            }
            let layout = formats::Layout::new(formats::FileFormat::Binary, 0, raw.len() as u32);
            return Ok(formats::FileImage { bytes: raw, layout });
        }
        let opts = ReadOptions { max_len: MAX_ELEMENT_BYTES, ..ReadOptions::default() };
        let image =
            formats::read_as(format, &raw, &opts).map_err(|e| Error::Invalid { path: path.to_path_buf(), reason: e.to_string() })?;
        if image.bytes.is_empty() {
            return Err(Error::EmptyImage);
        }
        Ok(image)
    }

    /// Create from a binary, Intel HEX or S-record file on disk.
    pub fn create_from_file(root: &Path, name: &str, bin: &Path) -> Result<Project, Error> {
        let image = Self::read_image_file(bin)?;
        let properties = BTreeMap::from([(crate::index::keys::IMPORT_SOURCE.into(), versions::import_source_path(bin))]);
        Project::create_with_layout(root, name, image.bytes, Some(image.layout), properties)
    }

    /// Layout attached to the version that the working copy is based on.
    pub fn working_layout(&self, i: usize) -> Option<&crate::formats::Layout> {
        let version = self.versions.version(&self.versions.working_base_version_id)?;
        version.elements.get(&self.manifest.elements.get(i)?.element_id)?.layout.as_ref()
    }

    /// Open a project: as the writer if no other instance is, otherwise
    /// read-only (see [`Project::report`]).
    pub fn open(root: &Path) -> Result<Project, Error> {
        Self::open_as(root, true)
    }

    /// Open a project read-only without asking for the writer lock, so a
    /// writer elsewhere (another LlandowEditor, or this one's main editor) is not
    /// disturbed and a later writer is not kept out. Nothing in the folder is
    /// created or changed. Used for a compare side.
    pub fn open_read_only(root: &Path) -> Result<Project, Error> {
        Self::open_as(root, false)
    }

    fn open_as(root: &Path, want_writer: bool) -> Result<Project, Error> {
        // Finish an interrupted resize first, so the files agree (see `resize`).
        let resize_recovered = resize::recover_on_open(root, want_writer)?;
        let mut p = Self::open_current(root, want_writer)?;
        p.report.newer_files = OPTIONAL_FILES
            .iter()
            .filter_map(|name| schema::newer_on_disk(&root.join(name)).map(|found| NewerFile { name: (*name).to_string(), found }))
            .collect();
        // Optional lists that hold something not allowed are refused whole: the
        // project opens, the file is not used (and is never written over).
        let refused = |name: &str, r: Result<(), Error>| match r {
            Err(Error::Invalid { reason, .. }) => Some(RefusedFile { name: name.to_string(), reason }),
            Err(Error::OlderSchema { found, oldest, .. }) => Some(RefusedFile {
                name: name.to_string(),
                reason: format!("an older LlandowEditor wrote it (schema {found}; the oldest this build reads is {oldest})"),
            }),
            _ => None,
        };
        p.report.refused_files = [
            refused(diagnostics::FILE, p.check_diagnostics()),
            refused(dyno::FILE, p.check_dyno_links()),
            refused(
                attachments::ATTACHMENTS,
                versions::read_side_file::<attachments::AttachmentsFile>(root, attachments::ATTACHMENTS).map(drop),
            ),
            refused(receipts::RECEIPTS, versions::read_side_file::<receipts::ReceiptsFile>(root, receipts::RECEIPTS).map(drop)),
            refused(
                versions::VERSION_DETAILS,
                versions::read_side_file::<versions::VersionDetailsFile>(root, versions::VERSION_DETAILS).map(drop),
            ),
        ]
        .into_iter()
        .flatten()
        .collect();
        p.report.resize_recovered = resize_recovered;
        Ok(p)
    }

    fn open_current(root: &Path, want_writer: bool) -> Result<Project, Error> {
        let manifest_path = root.join(MANIFEST);
        if !manifest_path.exists() {
            let started = ["elements", "versions", "working"].iter().any(|d| root.join(d).exists());
            return Err(if started { Error::Incomplete(root.to_path_buf()) } else { Error::NotAProject(root.to_path_buf()) });
        }
        check_layout(root)?;
        let mut known = BTreeMap::new();
        let manifest: Manifest = read_json(root, MANIFEST, &mut known)?;
        manifest.validate().map_err(|reason| Error::Invalid { path: manifest_path.clone(), reason })?;

        // A writer must hold one continuous lock from its snapshot through
        // recovery and cleanup. Otherwise a previous writer could die after
        // withdrawing the pack index or changing the working base, and we
        // would clean up its recovery files using a stale snapshot.
        let (lock, read_only) = if want_writer {
            let _ = fs::create_dir_all(root.join(CACHE_DIR));
            match take_lock(root) {
                Ok(Ok(lock)) => {
                    // We validated the manifest before creating the cache.
                    let current = Fingerprint::of_file(&manifest_path).map_err(io_at(&manifest_path))?;
                    if known.get(MANIFEST) != Some(&current) {
                        return Err(Error::ExternalChange(manifest_path));
                    }
                    (Some(lock), None)
                }
                Ok(Err(holder)) => (None, Some(ReadOnlyReason::OtherWriter { holder })),
                Err(_) => (None, Some(ReadOnlyReason::CannotLock)),
            }
        } else {
            (None, Some(ReadOnlyReason::Requested))
        };
        versions::overwrite::recover_if_needed(root, &manifest, lock.as_ref())?;
        let mut versions: VersionsFile = read_json_at(root, VERSIONS, &mut known, OLDEST_VERSIONS_READ..=VERSIONS_SCHEMA_VERSION)?;
        versions.validate(&manifest).map_err(|reason| Error::Invalid { path: root.join(VERSIONS), reason })?;
        // The file keeps its number until something else in it is saved.
        versions.schema_version = VERSIONS_SCHEMA_VERSION;
        pack_edit::recover_if_needed(root, &manifest, lock.as_ref())?;
        let packs: PacksFile = read_json(root, PACKS, &mut known)?;
        if packs.packs.len() > crate::limits::MAX_PACKS {
            return Err(Error::Invalid {
                path: root.join(PACKS),
                reason: format!("{} packs is more than the {} a project may have", packs.packs.len(), crate::limits::MAX_PACKS),
            });
        }
        let mut pack_ids = std::collections::BTreeSet::new();
        for entry in &packs.packs {
            if !pack_ids.insert(entry.pack_id.as_str()) {
                return Err(Error::Invalid { path: root.join(PACKS), reason: format!("pack \"{}\" is named twice", entry.pack_id) });
            }
        }
        let mut pack_data = Vec::with_capacity(packs.packs.len());
        for entry in &packs.packs {
            if !is_safe_id(&entry.pack_id) {
                return Err(Error::Invalid { path: root.join(PACKS), reason: format!("\"{}\" is not a valid pack ID", entry.pack_id) });
            }
            let name = pack_file(&entry.pack_id);
            let schemas = crate::maps::OLDEST_PACK_READ..=crate::maps::PACK_SCHEMA_VERSION;
            let mut pack: crate::maps::Pack = read_json_at(root, &name, &mut known, schemas)?;
            let bad = |reason: String| Error::Invalid { path: root.join(&name), reason };
            pack.check_schema().map_err(bad)?;
            // As for the versions: written in the current schema when it is next saved.
            pack.schema_version = crate::maps::PACK_SCHEMA_VERSION;
            pack.validate().map_err(bad)?;
            // The linear fit beside a formula is made from it, not trusted from the file.
            pack.sync_linear_fits();
            pack.resolve_tables();
            if pack.pack_id != entry.pack_id {
                return Err(bad(format!("holds pack {} instead", pack.pack_id)));
            }
            // Every map must fit its element, as when the pack was saved: one
            // that does not overflows when it is walked (SEC-6).
            for m in &pack.maps {
                let Some(e) = manifest.elements.iter().find(|e| e.element_id == m.element_id) else {
                    return Err(bad(format!("map \"{}\" names an unknown element", m.name)));
                };
                m.validate(e.length as usize).map_err(|r| bad(format!("map \"{}\": {r}", m.name)))?;
            }
            pack.validate_placement(|id| manifest.elements.iter().find(|e| e.element_id == id).map(|e| e.length as usize)).map_err(bad)?;
            pack_data.push(pack);
        }
        let CommentsFile { extra: comment_fields, .. } = read_json(root, COMMENTS, &mut known)?;
        // Bookmarks are optional; ones that no longer point into the file are dropped.
        let bookmarks = if root.join(BOOKMARKS).exists() {
            let file: BookmarksFile = read_json(root, BOOKMARKS, &mut known)?;
            file.bookmarks.into_iter().filter(|b| b.is_valid(&manifest)).collect()
        } else {
            known.insert(BOOKMARKS.to_string(), None);
            Vec::new()
        };
        // The view is optional too; one that cannot be read is ignored, not an
        // error, and one from a newer build is left as it is (see
        // `set_view_settings`).
        let view = if root.join(VIEW).exists() {
            match read_json::<ViewSettings>(root, VIEW, &mut known) {
                Ok(v) => Some(v),
                Err(_) => {
                    known.insert(VIEW.to_string(), Fingerprint::of_file(&root.join(VIEW)).map_err(io_at(&root.join(VIEW)))?);
                    None
                }
            }
        } else {
            known.insert(VIEW.to_string(), None);
            None
        };
        // The summary is derived; a missing or unreadable one is rewritten. One
        // from a newer build is not: this build would replace it with its own.
        let stored_summary = read_summary(root, &mut known)?;

        let mut p = Project {
            active_index: 0,
            root: root.into(),
            // A read-only project without a usable summary cannot repair it.
            summary_modified_at: stored_summary.as_ref().map_or(&manifest.created_at, |s| &s.modified_at).clone(),
            manifest,
            versions,
            packs,
            pack_generation: 0,
            pack_data,
            elements: Vec::new(),
            lock,
            journal: None,
            parked: BTreeMap::new(),
            known,
            report: OpenReport { read_only, ..OpenReport::default() },
            comment_fields,
            bookmarks,
            view,
            cache: Mutex::new(Vec::new()),
            cache_writer: None,
            build: WrittenBy::current(),
        };
        let cache_writes = p.load_elements()?;
        let writer = p.lock.is_some();
        let clean = p.inspect_inactive_drafts()?;
        p.replay(writer)?;
        p.retire_clean_drafts(clean)?;
        if p.is_writable() {
            p.remove_temp_files();
            p.tidy_version_folders();
            // Bring a missing or stale summary up to date.
            let summary = p.summary();
            // Only the generation timestamp varies when all source data is
            // unchanged. Compare the rest, including the Original marker.
            if stored_summary.is_none_or(|mut stored| {
                stored.modified_at.clone_from(&summary.modified_at);
                stored != summary
            }) {
                p.write_summary(p.encode_summary(summary)?)?;
            }
            p.start_cache_writer(cache_writes);
        }
        Ok(p)
    }

    /// Replay the journal onto the working copy. As the writer, also open it
    /// for appending (creating it if missing, cutting off a torn tail).
    fn replay(&mut self, writer: bool) -> Result<(), Error> {
        let path = self.journal_path();
        let base = self.versions.working_base_version_id.clone();
        let (contents, resume) = match journal::read_for_replay(&path) {
            Ok(c) => c,
            // A journal of 0 bytes is not one the editor writes (it writes the
            // header whole, then renames it into place). It means the file was
            // cut to nothing, perhaps with unsaved edits in it: carry on without
            // a journal, but say so, never silently.
            Err(e) if journal::is_empty_file(&e) && self.versions.working_drafts.is_empty() => {
                self.report.journal_note = Some(
                    "the unsaved-edits journal was empty (0 bytes), so any edits not saved as a version before the last close are lost"
                        .into(),
                );
                if writer {
                    self.journal = Some(Writer::start(Journal::create(&path, &base).map_err(io_at(&path))?));
                }
                return Ok(());
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound && self.versions.working_drafts.is_empty() => {
                if writer {
                    let dir = self.root.join("working");
                    fs::create_dir_all(&dir).map_err(io_at(&dir))?;
                    self.journal = Some(Writer::start(Journal::create(&path, &base).map_err(io_at(&path))?));
                }
                return Ok(());
            }
            Err(e) => {
                return Err(match journal::newer_header(&e) {
                    Some(found) => Error::NewerSchema { path, found, supported: SCHEMA_VERSION },
                    None => Error::Invalid { path, reason: e.to_string() },
                });
            }
        };
        if resume.interrupted() && contents.header.base_version_id != base {
            return Err(Error::Invalid { path, reason: "interrupted edit belongs to a different working base".into() });
        }
        if contents.header.base_version_id != base {
            // Saving a version or moving the working copy was interrupted
            // between writing `versions.json` and the new journal. Accept the
            // journal only when that is all it can be: empty, or holding
            // exactly the edits the working base already has.
            if !self.journal_already_saved(&contents, &base) {
                return Err(Error::Invalid {
                    path,
                    reason: format!("the journal is for version {}, not the working base {base}", contents.header.base_version_id),
                });
            }
            if writer {
                self.journal = Some(Writer::start(Journal::create(&path, &base).map_err(io_at(&path))?));
            }
            return Ok(());
        }
        let next_seq = match contents.records.last() {
            None => 1,
            // A damaged number must not overflow (SEC-6).
            Some(r) => r.seq.checked_add(1).ok_or_else(|| Error::Invalid {
                path: path.clone(),
                reason: format!("edit {} (line {}) has a number too large to follow", r.seq, contents.records.len() + 1),
            })?,
        };
        let mut images: Vec<Vec<u8>> = self.elements.iter_mut().map(|e| std::mem::take(&mut e.working)).collect();
        let applied = apply_records(&self.manifest, &path, &contents.records, &mut images);
        for (e, image) in self.elements.iter_mut().zip(images) {
            e.working = image;
        }
        applied?;
        self.report.recovered_edits = contents.records.len();
        match contents.tail {
            Tail::Clean => self.report.journal_note = contents.note.clone(),
            Tail::Torn => {
                self.report.dropped_torn_edit = true;
                self.report.journal_note = contents.note.clone();
            }
            Tail::Damaged { line } => {
                self.report.read_only = Some(ReadOnlyReason::JournalDamaged { line });
                self.report.journal_note = contents.note.clone();
                return Ok(());
            }
        }
        if writer {
            self.journal = Some(Writer::start(Journal::resume(&path, contents.good_len, next_seq, resume).map_err(io_at(&path))?));
        }
        Ok(())
    }

    fn remove_temp_files(&self) {
        for dir in ["", "elements", "versions", "working", "packs"] {
            let Ok(entries) = fs::read_dir(self.root.join(dir)) else { continue };
            for entry in entries.flatten() {
                if fsio::is_temp_name(&entry.file_name().to_string_lossy()) {
                    let _ = fs::remove_file(entry.path());
                }
            }
        }
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    /// Transient view choice. All project storage APIs retain explicit indices.
    pub fn active_index(&self) -> usize {
        self.active_index
    }

    pub fn active_element(&self) -> &Element {
        &self.manifest.elements[self.active_index]
    }

    pub fn set_active_index(&mut self, index: usize) -> bool {
        if index >= self.manifest.elements.len() || index >= self.elements.len() {
            return false;
        }
        self.active_index = index;
        true
    }

    pub fn manifest(&self) -> &Manifest {
        &self.manifest
    }

    /// Detect a property change between editor passes without re-reading project.json.
    pub fn manifest_fingerprint(&self) -> Option<&str> {
        self.known.get(MANIFEST)?.as_ref().map(|f| f.sha256.as_str())
    }

    pub fn versions(&self) -> &VersionsFile {
        &self.versions
    }

    pub fn packs(&self) -> &PacksFile {
        &self.packs
    }

    /// The packs in their order, with whether each is enabled.
    pub fn pack_list(&self) -> impl Iterator<Item = (&crate::maps::Pack, bool)> {
        self.pack_data.iter().zip(&self.packs.packs).map(|(p, e)| (p, e.enabled))
    }

    pub fn pack(&self, id: &str) -> Option<&crate::maps::Pack> {
        self.pack_data.iter().find(|p| p.pack_id == id)
    }

    /// Changes to definitions, pack order or visibility in this open project.
    pub fn pack_generation(&self) -> u64 {
        self.pack_generation
    }

    /// A new pack is added at the end, enabled. An existing one is replaced.
    pub fn save_pack(&mut self, pack: crate::maps::Pack) -> Result<(), Error> {
        self.apply_pack_changes(vec![(pack.pack_id.clone(), Some(pack))], None, &Default::default())
    }

    /// Show or hide a pack's maps.
    pub fn set_pack_enabled(&mut self, id: &str, enabled: bool) -> Result<(), Error> {
        if let Some(why) = &self.report.read_only {
            return Err(Error::ReadOnly(why.clone()));
        }
        let mut file = self.packs.clone();
        let Some(e) = file.packs.iter_mut().find(|e| e.pack_id == id) else { return Ok(()) };
        if e.enabled == enabled {
            return Ok(());
        }
        e.enabled = enabled;
        self.check_unchanged(PACKS)?;
        self.write_json(PACKS, &file)?;
        self.packs = file;
        self.pack_generation = self.pack_generation.wrapping_add(1);
        Ok(())
    }

    /// Move a pack to place `to` in the order (0 = first; past the end = last).
    /// The order is the list's order and the order packs are drawn in.
    pub fn move_pack(&mut self, id: &str, to: usize) -> Result<(), Error> {
        if let Some(why) = &self.report.read_only {
            return Err(Error::ReadOnly(why.clone()));
        }
        let Some(from) = self.packs.packs.iter().position(|e| e.pack_id == id) else { return Ok(()) };
        let to = to.min(self.packs.packs.len() - 1);
        if from == to {
            return Ok(());
        }
        let mut file = self.packs.clone();
        let entry = file.packs.remove(from);
        file.packs.insert(to, entry);
        self.check_unchanged(PACKS)?;
        self.write_json(PACKS, &file)?;
        self.packs = file;
        self.pack_generation = self.pack_generation.wrapping_add(1);
        let data = self.pack_data.remove(from);
        self.pack_data.insert(to, data);
        Ok(())
    }

    /// Remove the pack and its index entry as one change.
    pub fn delete_pack(&mut self, id: &str) -> Result<(), Error> {
        self.apply_pack_changes(vec![(id.to_owned(), None)], None, &Default::default())
    }

    pub fn report(&self) -> &OpenReport {
        &self.report
    }

    pub fn is_writable(&self) -> bool {
        self.lock.is_some() && self.report.read_only.is_none() && self.journal.as_ref().is_some_and(|j| j.failure().is_none())
    }

    pub fn element_count(&self) -> usize {
        self.elements.len()
    }

    /// Element `i` of the version marked Original (VER-5): the first import
    /// until As Original moves the marker ([`Project::set_original`]).
    /// Default comparison follows it. [`Project::first_import`] is always the
    /// first import.
    pub fn original(&self, i: usize) -> Option<&[u8]> {
        self.elements.get(i).map(|e| e.original.as_slice())
    }

    /// The working copy of element `i`: the base version plus unsaved edits.
    pub fn working(&self, i: usize) -> Option<&[u8]> {
        self.elements.get(i).map(|e| e.working.as_slice())
    }

    /// True when there are edits not yet saved as a version.
    pub fn has_unsaved_edits(&self) -> bool {
        self.journal.as_ref().is_some_and(|j| !j.is_empty()) || self.report.recovered_edits > 0
    }

    /// Replace bytes of element `i` in place (the length never changes,
    /// VER-3). The working copy changes at once and the edit is queued for the
    /// journal; it is acknowledged, and survives a crash, once
    /// [`Project::acknowledged`] reaches the returned number or
    /// [`Project::flush`] returns `Ok`. Never waits for the disk.
    pub fn write(&mut self, i: usize, offset: u64, bytes: &[u8]) -> Result<u64, Error> {
        if let Some(why) = &self.report.read_only {
            return Err(Error::ReadOnly(why.clone()));
        }
        if let Some(why) = self.edit_lock() {
            return Err(Error::VersionRefused(why.into()));
        }
        let element = self.elements.get(i).ok_or(Error::UnknownElement(i))?;
        let range =
            usize::try_from(offset).ok().and_then(|s| Some(s..s.checked_add(bytes.len())?)).filter(|r| r.end <= element.working.len());
        let Some(range) = range else { return Err(Error::OutOfRange { element: i, offset, len: bytes.len() }) };
        let journal = self.journal.as_mut().ok_or(Error::ReadOnly(ReadOnlyReason::CannotLock))?;
        if element.working[range.clone()] == *bytes {
            return Ok(journal.submitted());
        }
        let before = element.working[range.clone()].to_vec();
        let element_id = &self.manifest.elements[i].element_id;
        let path = journal.path().to_path_buf();
        let seq = journal.submit(element_id, offset, &before, bytes).map_err(|e| writer_error(path, e))?;
        self.elements[i].working[range].copy_from_slice(bytes);
        Ok(seq)
    }

    /// Submit one logical edit. Every patch must describe the current bytes,
    /// have equal lengths and be disjoint. All its changed ranges enter the
    /// queue together, or neither the working copy nor the queue changes.
    /// The writer stages the whole group before appending ordinary v1 lines.
    /// On interruption this editor replays the complete group or refuses it.
    pub fn write_batch(&mut self, i: usize, patches: &[crate::edit::Patch]) -> Result<u64, Error> {
        if let Some(why) = &self.report.read_only {
            return Err(Error::ReadOnly(why.clone()));
        }
        if let Some(why) = self.edit_lock() {
            return Err(Error::VersionRefused(why.into()));
        }
        self.write_patches(i, patches)
    }

    /// [`Project::write_batch`] without the rule that a version built from
    /// parts takes no edits by hand: a rebuild writes its image through here.
    fn write_patches(&mut self, i: usize, patches: &[crate::edit::Patch]) -> Result<u64, Error> {
        if let Some(why) = &self.report.read_only {
            return Err(Error::ReadOnly(why.clone()));
        }
        if self.lock.is_none() {
            return Err(Error::ReadOnly(ReadOnlyReason::CannotLock));
        }
        let element = self.elements.get_mut(i).ok_or(Error::UnknownElement(i))?;
        crate::edit::validate_patches(&element.working, patches).map_err(Error::InvalidEdit)?;
        let journal = self.journal.as_mut().ok_or(Error::ReadOnly(ReadOnlyReason::CannotLock))?;
        let edits = patches.iter().filter(|p| p.before != p.after).map(|p| (p.offset as u64, p.before.as_slice(), p.after.as_slice()));
        let seq = journal
            .submit_batch(&self.manifest.elements[i].element_id, edits)
            .map_err(|e| writer_error(journal.path().to_path_buf(), e))?;
        for p in patches {
            element.working[p.offset..p.offset + p.after.len()].copy_from_slice(&p.after);
        }
        Ok(seq)
    }

    /// Highest edit number on disk. Edits up to it survive a crash.
    pub fn acknowledged(&self) -> u64 {
        self.journal.as_ref().map_or(0, Writer::acknowledged)
    }

    /// Highest edit number made, on disk or not.
    pub fn submitted(&self) -> u64 {
        self.journal.as_ref().map_or(0, Writer::submitted)
    }

    /// Wait until every edit made so far is on disk.
    pub fn flush(&self) -> Result<(), Error> {
        match &self.journal {
            Some(j) => j.wait().map_err(|e| writer_error(j.path().to_path_buf(), e)),
            None => Ok(()),
        }
    }

    /// Set when the journal writer has stopped (disk error, or something else
    /// changed the journal). The project is then read-only, and edits shown
    /// after [`Project::acknowledged`] are not kept.
    pub fn journal_failure(&self) -> Option<Error> {
        let j = self.journal.as_ref()?;
        j.failure().map(|e| writer_error(j.path().to_path_buf(), e))
    }

    pub fn set_name(&mut self, name: &str) -> Result<(), Error> {
        let mut manifest = self.manifest.clone();
        manifest.name = name.to_string();
        self.save_manifest(manifest)
    }

    /// Set several browser properties in one write; empty values remove them.
    /// Keys not named are kept.
    pub fn set_properties(&mut self, values: &std::collections::BTreeMap<String, String>) -> Result<(), Error> {
        let mut manifest = self.manifest.clone();
        for (key, value) in values {
            let value = value.trim();
            if value.is_empty() {
                manifest.properties.remove(key);
            } else {
                manifest.properties.insert(key.clone(), value.to_string());
            }
        }
        if manifest.properties == self.manifest.properties {
            return Ok(());
        }
        self.save_manifest(manifest)
    }

    /// Set a browser property such as `licencePlate`; an empty value removes it.
    pub fn set_property(&mut self, key: &str, value: &str) -> Result<(), Error> {
        let mut manifest = self.manifest.clone();
        if value.is_empty() {
            manifest.properties.remove(key);
        } else {
            manifest.properties.insert(key.to_string(), value.to_string());
        }
        self.save_manifest(manifest)
    }

    /// Record what identification found (`identity.json`, SPEC3 §4, ONL-3):
    /// the service's answer as given, with when it was obtained.
    pub fn set_identity(&mut self, result: serde_json::Value) -> Result<(), Error> {
        self.set_identity_from("Online identification", result)
    }

    /// As [`set_identity`](Project::set_identity), saying where the answer
    /// came from (`source` in `identity.json`), for an answer that did not
    /// come from the online service: a local identifier names itself.
    pub fn set_identity_from(&mut self, source: &str, result: serde_json::Value) -> Result<(), Error> {
        if let Some(why) = &self.report.read_only {
            return Err(Error::ReadOnly(why.clone()));
        }
        // An identification reply may arrive after another project replaced this folder.
        self.check_unchanged(MANIFEST)?;
        schema::refuse_if_newer(&self.root.join(IDENTITY))?;
        let record = serde_json::json!({
            "schemaVersion": SCHEMA_VERSION,
            "obtainedAt": now_utc(),
            "source": source,
            "elementId": self.manifest.elements[0].element_id,
            "result": result,
        });
        self.write_json(IDENTITY, &record)
    }

    /// Numbered bookmarks (`bookmarks.json`, SPEC3 HEX-11, ADR-3).
    pub fn bookmarks(&self) -> &[Bookmark] {
        &self.bookmarks
    }

    /// Replace the saved bookmarks. Invalid ones are refused, not dropped.
    pub fn set_bookmarks(&mut self, mut bookmarks: Vec<Bookmark>) -> Result<(), Error> {
        if let Some(why) = &self.report.read_only {
            return Err(Error::ReadOnly(why.clone()));
        }
        let path = self.root.join(BOOKMARKS);
        if let Some(bad) = bookmarks.iter().find(|b| !b.is_valid(&self.manifest)) {
            return Err(Error::Invalid { path, reason: format!("bookmark {} does not point into the project", bad.slot) });
        }
        bookmarks.sort_by_key(|b| b.slot);
        bookmarks.dedup_by_key(|b| b.slot);
        self.check_unchanged(BOOKMARKS)?;
        self.write_json(BOOKMARKS, &BookmarksFile { schema_version: SCHEMA_VERSION, bookmarks: bookmarks.clone() })?;
        self.bookmarks = bookmarks;
        Ok(())
    }

    /// The digest last read or published by this project, without disk I/O.
    pub fn note_entries_fingerprint(&self) -> Option<&str> {
        self.known.get(COMMENTS)?.as_ref().map(|f| f.sha256.as_str())
    }

    /// The entries of `comments.json`: notes and markers (`le_core::notes`).
    /// Reading takes the file as it is now, so a later save does not see it as
    /// changed by someone else.
    pub fn note_entries(&mut self) -> Result<Vec<serde_json::Value>, Error> {
        let file: CommentsFile = read_json(&self.root, COMMENTS, &mut self.known)?;
        self.comment_fields = file.extra;
        Ok(file.comments)
    }

    /// Replace the entries of `comments.json`.
    pub fn set_note_entries(&mut self, comments: Vec<serde_json::Value>) -> Result<(), Error> {
        if let Some(why) = &self.report.read_only {
            return Err(Error::ReadOnly(why.clone()));
        }
        self.check_unchanged(COMMENTS)?;
        self.write_json(COMMENTS, &CommentsFile { schema_version: SCHEMA_VERSION, comments, extra: self.comment_fields.clone() })
    }

    /// How the project was last looked at, if saved (`view.json`).
    pub fn view_settings(&self) -> Option<&ViewSettings> {
        self.view.as_ref()
    }

    /// Save how the project is looked at. Nothing is written if it is unchanged.
    pub fn set_view_settings(&mut self, view: ViewSettings) -> Result<(), Error> {
        if self.view.as_ref() == Some(&view) {
            return Ok(());
        }
        if let Some(why) = &self.report.read_only {
            return Err(Error::ReadOnly(why.clone()));
        }
        self.check_unchanged(VIEW)?;
        schema::refuse_if_newer(&self.root.join(VIEW))?;
        self.write_json(VIEW, &view)?;
        self.view = Some(view);
        Ok(())
    }

    /// Changes when background identification writes a reply during this
    /// session. Lets views cache the saved identity without polling the disk.
    pub fn identity_fingerprint(&self) -> Option<&str> {
        self.known.get(IDENTITY)?.as_ref().map(|f| f.sha256.as_str())
    }

    /// The saved identification, if any. One from a newer build is not read
    /// (and is not written over: see [`OpenReport::newer_files`]).
    pub fn identity(&self) -> Option<serde_json::Value> {
        let bytes = fsio::read_confined(&self.root, &self.root.join(IDENTITY), limits::MAX_PROJECT_JSON_BYTES).ok()?;
        let value = serde_json::from_slice::<serde_json::Value>(&bytes).ok()?;
        schema::check(&self.root.join(IDENTITY), &value).ok()?;
        value.get("result").cloned()
    }

    /// The build that created the project (`createdBy` in `project.json`).
    pub fn created_by(&self) -> &WrittenBy {
        &self.manifest.created_by
    }

    /// The build that last saved `project.json` (`writtenBy`).
    pub fn written_by(&self) -> &WrittenBy {
        &self.manifest.written_by
    }

    /// Say which build this project's writes are made by, from now on: the
    /// next save of `project.json` records it as `writtenBy`, and new `.ltv`
    /// files carry it. Opening starts from [`WrittenBy::current`].
    pub fn set_writer(&mut self, by: WrittenBy) {
        self.build = by;
    }

    fn save_manifest(&mut self, mut manifest: Manifest) -> Result<(), Error> {
        if let Some(why) = &self.report.read_only {
            return Err(Error::ReadOnly(why.clone()));
        }
        manifest.written_by = self.build.clone();
        // Check both before writing either, so a refusal changes nothing.
        self.check_unchanged(MANIFEST)?;
        self.check_unchanged(SUMMARY)?;
        let summary = self.encode_summary(Self::derive_summary(&manifest, &self.versions, now_utc()))?;
        self.write_json(MANIFEST, &manifest)?;
        self.manifest = manifest;
        self.write_summary(summary)
    }

    /// Files changed on disk by something else since this instance read or
    /// wrote them.
    pub fn external_changes(&self) -> Vec<PathBuf> {
        let mut changed: Vec<PathBuf> =
            self.known.keys().filter(|name| self.check_unchanged(name).is_err()).map(|name| self.root.join(name)).collect();
        for j in self.journal.iter().chain(self.parked.values().filter_map(|d| d.journal.as_ref())) {
            let external = matches!(j.failure(), Some(WriterError::ExternalChange))
                || j.settled_len().is_some_and(|len| fs::metadata(j.path()).map(|m| m.len()).ok() != Some(len));
            if external {
                changed.push(j.path().to_path_buf());
            }
        }
        changed
    }

    fn check_unchanged(&self, name: &str) -> Result<(), Error> {
        let path = self.root.join(name);
        let now = Fingerprint::of_file(&path).map_err(io_at(&path))?;
        match self.known.get(name) {
            Some(expected) if *expected == now => Ok(()),
            _ => Err(Error::ExternalChange(path)),
        }
    }

    fn write_json<T: serde::Serialize>(&mut self, name: &str, value: &T) -> Result<(), Error> {
        let bytes = self.encode_json(name, value)?;
        self.write_encoded(name, &bytes)
    }

    fn encode_json<T: serde::Serialize>(&self, name: &str, value: &T) -> Result<Vec<u8>, Error> {
        json_bytes(name, value).map_err(|e| Error::Invalid { path: self.root.join(name), reason: e.to_string() })
    }

    fn write_encoded(&mut self, name: &str, bytes: &[u8]) -> Result<(), Error> {
        let path = self.root.join(name);
        atomic_write(&path, bytes).map_err(io_at(&path))?;
        self.known.insert(name.to_string(), Some(Fingerprint::of(bytes)));
        Ok(())
    }

    fn encode_summary(&self, summary: Summary) -> Result<EncodedSummary, Error> {
        Ok(EncodedSummary { bytes: self.encode_json(SUMMARY, &summary)?, modified_at: summary.modified_at })
    }

    fn write_summary(&mut self, summary: EncodedSummary) -> Result<(), Error> {
        self.write_encoded(SUMMARY, &summary.bytes)?;
        self.summary_modified_at = summary.modified_at;
        Ok(())
    }

    pub fn summary(&self) -> Summary {
        Self::derive_summary(&self.manifest, &self.versions, now_utc())
    }

    /// Derive the live browser row using the last saved summary's timestamp.
    pub fn browser_summary(&self) -> Summary {
        Self::derive_summary(&self.manifest, &self.versions, self.summary_modified_at.clone())
    }

    fn derive_summary(manifest: &Manifest, versions: &VersionsFile, modified_at: String) -> Summary {
        Summary {
            schema_version: SCHEMA_VERSION,
            project_id: manifest.project_id.clone(),
            name: manifest.name.clone(),
            created_at: manifest.created_at.clone(),
            modified_at,
            properties: manifest.properties.clone(),
            elements: manifest
                .elements
                .iter()
                .map(|e| SummaryElement { element_id: e.element_id.clone(), name: e.name.clone(), length: e.length })
                .collect(),
            version_count: versions.versions.len(),
            original_version_id: versions.original_version_id.clone(),
            versions: versions
                .versions
                .iter()
                .map(|v| SummaryVersion {
                    version_id: v.version_id.clone(),
                    parent_id: v.display_parent_id().map(str::to_owned),
                    name: v.name.clone(),
                    notes: v.notes.clone(),
                    created_at: v.created_at.clone(),
                })
                .collect(),
        }
    }
}

impl Project {
    /// Release the document after the editor has checked [`Self::flush`].
    /// The next writer can open immediately. On Windows only the unlocked
    /// handle for the process label may finish closing in the background.
    /// Ordinary drop still closes every handle synchronously.
    pub fn close(mut self) {
        if let Some(lock) = self.finish_writes() {
            #[cfg(windows)]
            fsio::release_editor_lock(lock);
            #[cfg(not(windows))]
            drop(lock);
        }
    }

    /// Never give up the lock while a journal or cache write is in flight.
    fn finish_writes(&mut self) -> Option<File> {
        self.journal = None;
        self.parked.clear();
        self.finish_cache_writer();
        self.lock.take()
    }
}

impl Drop for Project {
    fn drop(&mut self) {
        drop(self.finish_writes());
    }
}

#[test]
fn browser_summary_retains_saved_time_until_the_next_write() {
    let root = std::env::temp_dir().join(format!("summary-{}.ltproj", new_id()));
    let saved = || read_summary(&root, &mut BTreeMap::new()).unwrap().unwrap();
    let p = Project::create(&root, "Example", vec![0; 64]).unwrap();
    assert_eq!(p.browser_summary(), saved());
    drop(p);
    for version in [false, true] {
        let mut prior = saved();
        prior.modified_at = "2000-01-01T00:00:00Z".into();
        fs::write(root.join(SUMMARY), serde_json::to_vec(&prior).unwrap()).unwrap();
        let mut p = Project::open(&root).unwrap();
        assert_eq!(p.browser_summary(), prior);
        assert_ne!(p.summary().modified_at, prior.modified_at);
        if version {
            p.write(0, 1, &[1]).unwrap();
            p.save_version(VersionProps::named("Test")).unwrap();
        } else {
            p.set_name("Renamed").unwrap();
        }
        assert_ne!(p.browser_summary().modified_at, prior.modified_at);
        assert_eq!(p.browser_summary(), saved());
    }
    remove_tree(&root).unwrap();
}

/// Apply journal records to element images, checking each one's
/// before-bytes.
fn apply_records(manifest: &Manifest, path: &Path, records: &[journal::Record], images: &mut [Vec<u8>]) -> Result<(), Error> {
    for (i, r) in records.iter().enumerate() {
        let bad = |why: &str| Error::Invalid { path: path.to_path_buf(), reason: format!("edit {} (line {}): {why}", r.seq, i + 2) };
        let index = manifest.elements.iter().position(|e| e.element_id == r.element_id).ok_or_else(|| bad("names an unknown element"))?;
        let working = images.get_mut(index).ok_or_else(|| bad("names an unknown element"))?;
        // The place and the size are checked against the image before anything
        // is decoded or allocated: a record claiming more bytes than the element
        // holds, or a place past its end, is refused without reading them.
        if r.before.len() != r.after.len() || r.before.len() % 2 != 0 {
            return Err(bad("has before and after bytes of different or odd length"));
        }
        let count = r.after.len() / 2;
        let start = usize::try_from(r.offset).ok().filter(|&s| s.checked_add(count).is_some_and(|end| end <= working.len()));
        let Some(start) = start else { return Err(bad("is outside the element")) };
        let (Some(before), Some(after)) = (unhex(&r.before), unhex(&r.after)) else { return Err(bad("bytes are not hex")) };
        if working[start..start + before.len()] != before[..] {
            return Err(bad("was made against different bytes"));
        }
        working[start..start + after.len()].copy_from_slice(&after);
    }
    Ok(())
}

fn writer_error(path: PathBuf, e: WriterError) -> Error {
    match e {
        WriterError::ExternalChange => Error::ExternalChange(path),
        WriterError::Io(message) => Error::Io { path, source: io::Error::other(message) },
        WriterError::Full => Error::VersionRefused(format!(
            "the unsaved-edits journal is full ({} MiB): save the edits as a version, then go on",
            crate::limits::MAX_JOURNAL_BYTES >> 20
        )),
    }
}

/// A folder name from the project's details: make, model, engine code and
/// software number, as many as are filled in, else `fallback`. Characters
/// Windows does not allow in names are replaced.
pub fn folder_name(properties: &BTreeMap<String, String>, fallback: &str) -> String {
    let get = |k: &str| properties.get(k).map(|v| v.trim()).filter(|v| !v.is_empty());
    let parts: Vec<&str> = ["make", "model", "engineCode", "ecuSoftware"].iter().filter_map(|k| get(k)).collect();
    let raw = if parts.is_empty() { fallback.to_string() } else { parts.join(" ") };
    let mut name: String = raw.chars().map(|c| if c.is_control() || r#"<>:"/\|?*"#.contains(c) { '_' } else { c }).collect();
    name = name.trim().trim_end_matches(['.', ' ']).to_string();
    if name.chars().count() > 80 {
        name = name.chars().take(80).collect::<String>().trim_end().to_string();
    }
    if name.is_empty() || is_reserved_device_name(&name) {
        name = format!("Project {name}").trim().to_string();
    }
    name
}

/// `<root>/<name>.ltproj`, or `<name> (2).ltproj` and so on if taken.
pub fn unique_project_dir(root: &Path, name: &str) -> PathBuf {
    let mut n = 1;
    loop {
        let candidate = if n == 1 { root.join(format!("{name}.{EXTENSION}")) } else { root.join(format!("{name} ({n}).{EXTENSION}")) };
        if !candidate.exists() {
            return candidate;
        }
        n += 1;
    }
}

/// Hold the same OS lock as a writer, shared and read-only. A project
/// delivered without its disposable cache must still be importable from
/// read-only media. In that case check that no writer created a lock while
/// the files were copied.
fn import_lock(source: &Path) -> Result<Option<File>, Error> {
    check_layout(source)?;
    let path = source.join(LOCK);
    match fs::symlink_metadata(&path) {
        Ok(meta) if !meta.is_file() || !fsio::is_inside(source, &path) => {
            return Err(Error::Invalid { path, reason: "the project lock is not a plain file inside the project".into() });
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(io_at(&path)(e)),
        Ok(_) => {}
    }
    let file = File::open(&path).map_err(io_at(&path))?;
    match file.try_lock_shared() {
        Ok(()) => Ok(Some(file)),
        Err(fs::TryLockError::WouldBlock) => Err(Error::ReadOnly(ReadOnlyReason::OtherWriter { holder: None })),
        Err(fs::TryLockError::Error(e)) => Err(io_at(&path)(e)),
    }
}

/// Copy the project at `source` into `projects_root` and check the copy
/// opens. The source is only read. Returns the new folder. A project already
/// under the root is not copied: its own path is returned.
pub fn import_project(source: &Path, projects_root: &Path) -> Result<PathBuf, Error> {
    if !source.join(MANIFEST).is_file() {
        return Err(Error::NotAProject(source.to_path_buf()));
    }
    let canon = |p: &Path| fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf());
    if canon(source).starts_with(canon(projects_root)) {
        return Ok(source.to_path_buf());
    }
    if fsio::is_inside(source, projects_root) {
        return Err(Error::Invalid {
            path: projects_root.to_owned(),
            reason: "choose a projects folder outside the project being imported".into(),
        });
    }
    let lock = import_lock(source)?;
    let stem = source.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_else(|| "Imported".into());
    fs::create_dir_all(projects_root).map_err(io_at(projects_root))?;
    let dest = unique_project_dir(projects_root, &stem);
    // Only clean up a destination this import created, even if two windows
    // chose the same free name before either started copying.
    fs::create_dir(&dest).map_err(io_at(&dest))?;
    let copied = copy_tree(source, &dest).and_then(|_| {
        let path = source.join(LOCK);
        if lock.is_none() && path.try_exists().map_err(io_at(&path))? {
            return Err(Error::ExternalChange(path));
        }
        Ok(())
    });
    drop(lock);
    let checked = copied.and_then(|_| Project::open(&dest).map(drop));
    if let Err(e) = checked {
        let _ = remove_tree(&dest);
        return Err(e);
    }
    Ok(dest)
}

/// Inspect a closed project under the import lock and optionally copy it into
/// an empty folder already reserved by the caller. The caller owns cleanup of
/// that folder on failure. Never open the provider's project for writing.
pub fn inspect_closed_project<T>(
    source: &Path,
    destination: Option<&Path>,
    inspect: impl FnOnce(&Project) -> Result<T, String>,
) -> Result<T, Error> {
    for path in std::iter::once(source).chain(destination) {
        if !path.extension().is_some_and(|ext| ext.eq_ignore_ascii_case(EXTENSION)) {
            return Err(Error::BadFolderName(path.into()));
        }
        let meta = fs::symlink_metadata(path).map_err(io_at(path))?;
        if !meta.is_dir() || meta.is_symlink() {
            return Err(Error::Invalid { path: path.into(), reason: "expected a project folder, not a link or file".into() });
        }
    }
    if let Some(dest) = destination {
        if fsio::is_inside(source, dest) || fsio::is_inside(dest, source) {
            return Err(Error::Invalid { path: dest.into(), reason: "source and destination must be separate folders".into() });
        }
        if fs::read_dir(dest).map_err(io_at(dest))?.next().is_some() {
            return Err(Error::AlreadyExists(dest.into()));
        }
    }
    let lock = import_lock(source)?;
    let project = Project::open_read_only(source)?;
    let verified = inspect(&project).map_err(|reason| Error::Invalid { path: source.into(), reason })?;
    if let Some(dest) = destination {
        copy_tree(source, dest)?;
    }
    let path = source.join(LOCK);
    if lock.is_none() && path.try_exists().map_err(io_at(&path))? {
        return Err(Error::ExternalChange(path));
    }
    Ok(verified)
}

/// Where deleted projects go, under the projects folder.
pub const DELETED_DIR: &str = "Deleted projects";

/// Delete a project by moving it to `Deleted projects` under
/// `projects_root`, renamed `<name>.ltproj.deleted-<UTC time>` so the list no
/// longer shows it. Nothing is removed: rename it back to restore it.
/// Refused while another instance is the project's writer (its lock is
/// held), and for a folder that is not a project. Returns where it went.
pub fn delete_project(project: &Path, projects_root: &Path) -> Result<PathBuf, Error> {
    if !project.join(MANIFEST).is_file() {
        return Err(Error::NotAProject(project.to_path_buf()));
    }
    // Take the writer lock to learn whether anyone holds it, then let go:
    // a folder with an open file in it cannot be moved on Windows anyway.
    match take_lock(project)? {
        Ok(lock) => drop(lock),
        Err(holder) => return Err(Error::ReadOnly(ReadOnlyReason::OtherWriter { holder })),
    }
    let bin = projects_root.join(DELETED_DIR);
    fs::create_dir_all(&bin).map_err(io_at(&bin))?;
    let name = project.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| "project".into());
    let stamp = now_utc().replace([':', '-'], "");
    let mut dest = bin.join(format!("{name}.deleted-{stamp}"));
    let mut n = 2;
    while dest.exists() {
        dest = bin.join(format!("{name}.deleted-{stamp}-{n}"));
        n += 1;
    }
    fs::rename(project, &dest).map_err(io_at(project))?;
    Ok(dest)
}

/// How deep a project folder may nest when it is copied: the layout is two
/// levels (`versions/<id>/`, `attachments/<id>/`), so this is generous.
const MAX_COPY_DEPTH: usize = 12;

/// Copy a folder, leaving out the disposable cache and leftover temp files. A
/// link in the folder is refused (it would copy what it points at, which may
/// be anywhere), and so is a folder nested deeper than [`MAX_COPY_DEPTH`].
fn copy_tree(from: &Path, to: &Path) -> Result<(), Error> {
    copy_tree_at(from, to, 0)
}

fn copy_tree_at(from: &Path, to: &Path, depth: usize) -> Result<(), Error> {
    if depth > MAX_COPY_DEPTH {
        return Err(Error::Invalid { path: from.to_path_buf(), reason: "folders nested deeper than a project's are".into() });
    }
    fs::create_dir_all(to).map_err(io_at(to))?;
    for entry in fs::read_dir(from).map_err(io_at(from))? {
        let entry = entry.map_err(io_at(from))?;
        let name = entry.file_name();
        let name_text = name.to_string_lossy();
        if name_text == CACHE_DIR || fsio::is_temp_name(&name_text) {
            continue;
        }
        let (src, dst) = (entry.path(), to.join(&name));
        let kind = entry.file_type().map_err(io_at(&src))?;
        if kind.is_symlink() {
            return Err(Error::Invalid {
                path: src,
                reason: "a project folder holds a link; it is not copied (it could lead anywhere)".into(),
            });
        }
        if kind.is_dir() {
            copy_tree_at(&src, &dst, depth + 1)?;
        } else {
            fs::copy(&src, &dst).map_err(io_at(&src))?;
        }
    }
    Ok(())
}

/// Remove a folder made by a failed import, read-only files included.
fn remove_tree(path: &Path) -> io::Result<()> {
    for entry in fs::read_dir(path)?.flatten() {
        let p = entry.path();
        if entry.file_type()?.is_dir() {
            remove_tree(&p)?;
        } else {
            let mut perms = fs::metadata(&p)?.permissions();
            #[allow(clippy::permissions_set_readonly_false)]
            perms.set_readonly(false);
            let _ = fs::set_permissions(&p, perms);
            fs::remove_file(&p)?;
        }
    }
    fs::remove_dir(path)
}

/// The folders a project keeps its files in must be real folders inside the
/// project, never links to somewhere else: the editor writes in them.
fn check_layout(root: &Path) -> Result<(), Error> {
    let resolved = root.canonicalize().map_err(io_at(root))?;
    for name in ["elements", "versions", "working", "packs", "attachments", "backups", CACHE_DIR] {
        let path = root.join(name);
        match fs::symlink_metadata(&path) {
            Ok(meta) if meta.file_type().is_symlink() || !meta.is_dir() => {
                return Err(Error::Invalid { path, reason: "it must be a folder of the project, not a link or a file".into() });
            }
            Ok(_) if !path.canonicalize().is_ok_and(|dir| dir.starts_with(&resolved)) => {
                return Err(Error::Invalid { path, reason: "it leads out of the project folder".into() });
            }
            _ => {}
        }
    }
    Ok(())
}

/// The file of pack `id`, relative to the project folder.
pub fn pack_file(id: &str) -> String {
    format!("packs/{id}.json")
}

fn new_id() -> String {
    uuid::Uuid::new_v4().simple().to_string()
}

/// The most a JSON file of the project is read at: a pack may be as large as a
/// definition file, any other file is smaller (`limits`).
fn json_limit(name: &str) -> u64 {
    if name.starts_with("packs/") && name != PACKS && name.ends_with(".json") {
        limits::MAX_DEFINITION_BYTES
    } else {
        limits::MAX_PROJECT_JSON_BYTES
    }
}

/// Never publish a file we cannot reopen. The reader's byte budget includes
/// indentation, JSON escapes and the final line break.
fn json_bytes<T: serde::Serialize>(name: &str, value: &T) -> io::Result<Vec<u8>> {
    let mut bytes = serde_json::to_vec_pretty(value).map_err(io::Error::other)?;
    bytes.push(b'\n');
    let limit = json_limit(name);
    if bytes.len() as u64 > limit {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("{name} would be {} bytes, over the {limit} byte limit", bytes.len()),
        ));
    }
    Ok(bytes)
}

/// Check the schema, remember the fingerprint and check freshness from the
/// same bytes. A summary larger than the project JSON budget still needs
/// newer-schema protection before a writer can replace it.
fn read_summary(root: &Path, known: &mut BTreeMap<String, Option<Fingerprint>>) -> Result<Option<Summary>, Error> {
    let path = root.join(SUMMARY);
    let bytes = match fsio::read_confined(root, &path, limits::MAX_DEFINITION_BYTES) {
        Ok(bytes) => bytes,
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
            known.insert(SUMMARY.to_string(), None);
            return Ok(None);
        }
        Err(e) => return Err(io_at(&path)(e)),
    };
    if let Some(found) = schema::newer_in(&bytes) {
        return Err(Error::NewerSchema { path, found, supported: SCHEMA_VERSION });
    }
    known.insert(SUMMARY.to_string(), Some(Fingerprint::of(&bytes)));
    if bytes.len() as u64 > limits::MAX_PROJECT_JSON_BYTES {
        return Ok(None);
    }
    Ok(serde_json::from_slice(&bytes).ok())
}

fn read_json<T: serde::de::DeserializeOwned>(
    root: &Path,
    name: &str,
    known: &mut BTreeMap<String, Option<Fingerprint>>,
) -> Result<T, Error> {
    read_json_at(root, name, known, SCHEMA_VERSION..=SCHEMA_VERSION)
}

/// As [`read_json`], for a file with schema numbers of its own.
fn read_json_at<T: serde::de::DeserializeOwned>(
    root: &Path,
    name: &str,
    known: &mut BTreeMap<String, Option<Fingerprint>>,
    schemas: std::ops::RangeInclusive<u32>,
) -> Result<T, Error> {
    let path = root.join(name);
    let bytes = fsio::read_confined(root, &path, json_limit(name)).map_err(io_at(&path))?;
    let invalid = |reason: String| Error::Invalid { path: path.clone(), reason };
    let raw: serde_json::Value = serde_json::from_slice(&bytes).map_err(|e| invalid(format!("not valid JSON: {e}")))?;
    schema::check_at(&path, &raw, schemas)?;
    let value = serde_json::from_value(raw).map_err(|e| invalid(e.to_string()))?;
    known.insert(name.to_string(), Some(Fingerprint::of(&bytes)));
    Ok(value)
}

/// Try to become the writer. `Ok(Err(holder))` means another instance is.
fn take_lock(root: &Path) -> Result<Result<File, Option<String>>, Error> {
    let path = root.join(LOCK);
    // The lock file is written to (and cut to nothing first): it must be a plain
    // file inside the project, never a link that leads to some other file.
    if let Ok(meta) = fs::symlink_metadata(&path)
        && (meta.file_type().is_symlink() || !meta.is_file())
    {
        return Err(Error::Invalid { path, reason: "the lock file is a link or a folder, not a plain file".into() });
    }
    if !fsio::is_inside(root, &path) {
        return Err(Error::Invalid { path, reason: "the lock file leads out of the project folder".into() });
    }
    let mut file = OpenOptions::new().read(true).write(true).create(true).truncate(false).open(&path).map_err(io_at(&path))?;
    match file.try_lock() {
        Ok(()) => {}
        Err(fs::TryLockError::WouldBlock) => {
            let holder = fsio::read_bounded(&path, 4096)
                .ok()
                .and_then(|b| String::from_utf8(b).ok())
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty());
            return Ok(Err(holder));
        }
        Err(fs::TryLockError::Error(e)) => return Err(io_at(&path)(e)),
    }
    // Who holds it, for the read-only instance to show. Informational only:
    // the OS lock, not this text, decides who writes.
    let who = format!("process {} since {}", std::process::id(), now_utc());
    // The label is useful only while this process holds the lock. Forcing
    // it to stable storage costs a network flush on every open.
    let _ = file.set_len(0).and_then(|_| file.write_all(who.as_bytes()));
    Ok(Ok(file))
}
