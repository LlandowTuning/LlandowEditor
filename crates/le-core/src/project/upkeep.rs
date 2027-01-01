//! Upkeep of a whole library: what "Update projects" asks of one project.
//!
//! Checking only reads: [`Project::check_stored`], [`Project::summary_state`] and
//! [`has_writer`] change nothing in the project folder.
//!
//! **The format move** ([`Project::move_to_current_format`]) writes the files an
//! older build saved (the version list, map packs, the linked file list) in the
//! current format: what the next save of each would do anyway. The old files
//! are copied to `backups/format-<UTC time>/files/…` first, at the same relative
//! paths, and every copy is read back and compared before a project file is
//! touched. Each file is written whole and renamed into place, and a project
//! with only some of them moved is still a whole project, so an interrupted
//! move needs no repair. The copies are never deleted. `format-move.json` in
//! the folder lists them with their SHA-256; it is not a `backup.json`, so
//! nothing takes the folder for a resize backup.
//!
//! **Tidying fields** ([`tidy_fields`]) is worked out from the fields of the
//! listed projects alone, so that a preview can show it before anything is saved.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use super::attachments::{ATTACHMENTS, ATTACHMENTS_SCHEMA_VERSION, AttachmentsFile};
use super::backup::{self, Writes};
use super::fsio::{self, Fingerprint, sha256_hex};
use super::{
    Error, IDENTITY, MANIFEST, Manifest, OpenReport, Project, ReadOnlyReason, VERSION_IDENTITY, VERSIONS, VERSIONS_SCHEMA_VERSION,
    VersionsFile, checksums, pack_file, schema,
};
use crate::index::keys;

#[cfg(test)]
mod tests;

/// True while a LlandowEditor has the project open for writing. Only looks:
/// nothing in the folder is created or changed.
pub fn has_writer(root: &Path) -> Result<bool, Error> {
    match super::import_lock(root) {
        Ok(_) => Ok(false),
        Err(Error::ReadOnly(ReadOnlyReason::OtherWriter { .. })) => Ok(true),
        Err(e) => Err(e),
    }
}

/// The fields of the project at `root` as `project.json` has them now, without
/// opening the project.
pub fn stored_properties(root: &Path) -> Result<BTreeMap<String, String>, Error> {
    super::read_json::<Manifest>(root, MANIFEST, &mut BTreeMap::new()).map(|m| m.properties)
}

/// The two files a planned change is tied to, as they are on disk now. Read
/// without opening the project, because opening one for writing repairs what
/// it finds.
pub struct Stored {
    pub project_id: String,
    /// SHA-256 of `project.json`, as [`Project::manifest_fingerprint`] gives it.
    pub manifest: String,
    /// SHA-256 of `versions/versions.json`, as [`Project::versions_fingerprint`] gives it.
    pub versions: String,
    list: VersionsFile,
}

impl Stored {
    pub fn read(root: &Path) -> Result<Self, Error> {
        let bytes = |name: &str| {
            let path = root.join(name);
            fsio::read_confined(root, &path, super::json_limit(name)).map_err(super::io_at(&path))
        };
        fn parsed<T: serde::de::DeserializeOwned>(root: &Path, name: &str, bytes: &[u8]) -> Result<T, Error> {
            serde_json::from_slice(bytes).map_err(|e| Error::Invalid { path: root.join(name), reason: e.to_string() })
        }
        let (manifest, versions) = (bytes(MANIFEST)?, bytes(VERSIONS)?);
        Ok(Self {
            project_id: parsed::<Manifest>(root, MANIFEST, &manifest)?.project_id,
            manifest: sha256_hex(&manifest),
            versions: sha256_hex(&versions),
            list: parsed(root, VERSIONS, &versions)?,
        })
    }

    /// True when `project`, opened after this was read, has the same versions
    /// and marker: at most its list of unsaved drafts differs, which opening
    /// for writing tidies by itself.
    pub fn same_versions(&self, project: &Project) -> bool {
        let plain = |list: &VersionsFile| VersionsFile { schema_version: 0, working_drafts: Vec::new(), ..list.clone() };
        plain(&self.list) == plain(&project.versions)
    }
}

/// What opening the project for writing did by itself, each as a sentence for
/// a result list; empty when it only opened.
pub fn open_notices(report: &OpenReport) -> Vec<String> {
    let mut said = Vec::new();
    if let Some(dir) = &report.resize_recovered {
        said.push(format!("Opening it settled an interrupted resize from {dir}."));
    }
    if report.dropped_torn_edit {
        said.push("Opening it dropped an edit that a crash had interrupted.".to_owned());
    }
    match report.recovered_edits {
        0 => {}
        1 => said.push("It holds 1 unsaved edit.".to_owned()),
        n => said.push(format!("It holds {n} unsaved edits.")),
    }
    said
}

/// How `summary.json`, the row a project list shows, stands against the project.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SummaryState {
    Current,
    /// There is none, or it cannot be read.
    Missing,
    /// It says something else than the project's own files.
    Stale,
}

/// A project file that an older build saved, and still carries its format number.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OlderFile {
    /// Relative to the project folder.
    pub file: String,
    pub found: u32,
    pub current: u32,
}

/// Start with a capital and end with a full stop, as one line of a result list.
fn sentence(text: &str) -> String {
    let mut chars = text.trim().chars();
    let Some(first) = chars.next() else { return String::new() };
    let mut out: String = first.to_uppercase().chain(chars).collect();
    if !out.ends_with(['.', '!', '?']) {
        out.push('.');
    }
    out
}

impl Project {
    /// What is wrong with the project as stored, each in plain words; empty
    /// when nothing is. Every element of every saved version is rebuilt and
    /// compared with its recorded SHA-256, the side files are parsed and every
    /// linked file is read and compared with its recorded SHA-256. Reads only.
    pub fn check_stored(&self) -> Vec<String> {
        let mut found = Vec::new();
        found.extend(self.report.refused_files_message().map(|m| sentence(&m)));
        found.extend(self.report.newer_files_message().map(|m| sentence(&m)));
        found.extend(self.report.journal_note.as_deref().map(sentence));
        if let Some(ReadOnlyReason::JournalDamaged { line }) = &self.report.read_only {
            found.push(format!("The unsaved-edits journal is damaged at line {line}."));
        }
        // Name the first few; a damaged store can fail every version the same way.
        let mut damaged = 0;
        for v in &self.versions.versions {
            for i in 0..self.manifest.elements.len() {
                if let Err(e) = self.rebuild_version(&v.version_id, i) {
                    damaged += 1;
                    if damaged <= 3 {
                        found.push(sentence(&format!("Version \"{}\" cannot be rebuilt: {e}", v.name)));
                    }
                }
            }
        }
        if damaged > 3 {
            found.push(format!("{} more saved images cannot be rebuilt.", damaged - 3));
        }
        if let Err(e) = checksums::load(&self.root) {
            found.push(sentence(&format!("The checksum settings cannot be read: {e}")));
        }
        if let Err(e) = crate::preflight::mirrors::Rules::read(self) {
            found.push(sentence(&format!("The mirror ranges cannot be read: {e}")));
        }
        for name in [IDENTITY, VERSION_IDENTITY] {
            found.extend(self.check_identity_file(name));
        }
        // An unreadable list is among the refused files above.
        for a in self.attachments().unwrap_or_default() {
            let read = self.attachment_path(&a).and_then(|path| {
                fsio::read_confined(&self.root, &path, super::attachments::MAX_ATTACHMENT_BYTES).map_err(super::io_at(&path))
            });
            match read {
                Ok(bytes) if sha256_hex(&bytes) == a.sha256 => {}
                Ok(_) => found.push(format!("The linked file \"{}\" is not the file that was linked: its SHA-256 differs.", a.file_name)),
                Err(Error::Io { source, .. }) if source.kind() == std::io::ErrorKind::NotFound => {
                    found.push(format!("The linked file \"{}\" is missing.", a.file_name));
                }
                Err(e) => found.push(sentence(&format!("The linked file \"{}\" cannot be read: {e}", a.file_name))),
            }
        }
        found
    }

    /// One from a newer build is listed with the newer files, not here.
    fn check_identity_file(&self, name: &str) -> Option<String> {
        let path = self.root.join(name);
        let bytes = match fsio::read_confined(&self.root, &path, crate::limits::MAX_PROJECT_JSON_BYTES) {
            Ok(bytes) => bytes,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return None,
            Err(e) => return Some(sentence(&format!("{name} cannot be read: {e}"))),
        };
        let checked = serde_json::from_slice::<serde_json::Value>(&bytes).map_err(|e| format!("not valid JSON: {e}")).and_then(|raw| {
            match schema::check(&path, &raw) {
                Ok(_) | Err(Error::NewerSchema { .. }) => Ok(()),
                Err(e) => Err(e.to_string()),
            }
        });
        checked.err().map(|why| sentence(&format!("{name} cannot be read: {why}")))
    }

    /// Whether `summary.json` says what the project's own files say. Reads only.
    /// A summary from a newer build is an error: it is not for this build to replace.
    pub fn summary_state(&self) -> Result<SummaryState, Error> {
        let Some(mut stored) = super::read_summary(&self.root, &mut BTreeMap::new())? else { return Ok(SummaryState::Missing) };
        // Only the time it was written differs when nothing else does.
        let now = self.summary();
        stored.modified_at.clone_from(&now.modified_at);
        Ok(if stored == now { SummaryState::Current } else { SummaryState::Stale })
    }

    /// The files of this project that carry an older format number than this
    /// build writes. They are read as they are; saving one writes the current
    /// number. Reads only.
    pub fn older_format_files(&self) -> Result<Vec<OlderFile>, Error> {
        let mut names = vec![(VERSIONS.to_owned(), VERSIONS_SCHEMA_VERSION)];
        names.extend(self.pack_data.iter().map(|p| (pack_file(&p.pack_id), crate::maps::PACK_SCHEMA_VERSION)));
        names.push((ATTACHMENTS.to_owned(), ATTACHMENTS_SCHEMA_VERSION));
        let mut older = Vec::new();
        for (file, current) in names {
            let Some(bytes) = self.read_stored(&file)? else { continue };
            let found = serde_json::from_slice::<serde_json::Value>(&bytes).ok().and_then(|raw| raw.get("schemaVersion")?.as_u64());
            if let Some(found) = found.filter(|&n| n > 0 && n < u64::from(current)) {
                older.push(OlderFile { file, found: found as u32, current });
            }
        }
        Ok(older)
    }

    fn read_stored(&self, name: &str) -> Result<Option<Vec<u8>>, Error> {
        let path = self.root.join(name);
        match fsio::read_confined(&self.root, &path, super::json_limit(name)) {
            Ok(bytes) => Ok(Some(bytes)),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(source) => Err(Error::Io { path, source }),
        }
    }

    /// Write every file of [`Project::older_format_files`] in the current
    /// format, after copying the old ones to a new folder under `backups` and
    /// checking the copies. Returns that folder, or `None` when no file is
    /// older. Refused on a read-only project and when something else changed
    /// one of the files. A failure leaves every project file as it was.
    pub fn move_to_current_format(&mut self) -> Result<Option<PathBuf>, Error> {
        self.move_format_with(None)
    }

    /// `stop_after`: fail, as a full disk would, after this many file writes.
    fn move_format_with(&mut self, stop_after: Option<usize>) -> Result<Option<PathBuf>, Error> {
        self.ensure_writable()?;
        // (name, the file as it is, the file as this build writes it)
        let mut files: Vec<(String, Vec<u8>, Vec<u8>)> = Vec::new();
        for older in self.older_format_files()? {
            let name = older.file;
            if self.known.contains_key(&name) {
                self.check_unchanged(&name)?;
            }
            let Some(old) = self.read_stored(&name)? else { continue };
            let new = if name == VERSIONS {
                self.encode_json(&name, &self.versions)?
            } else if name == ATTACHMENTS {
                let (mut list, _) = super::versions::read_side_file::<AttachmentsFile>(&self.root, ATTACHMENTS)?;
                list.schema_version = ATTACHMENTS_SCHEMA_VERSION;
                self.encode_json(&name, &list)?
            } else {
                let pack = self.pack_data.iter().find(|p| pack_file(&p.pack_id) == name).expect("listed from the packs");
                self.encode_json(&name, pack)?
            };
            files.push((name, old, new));
        }
        if files.is_empty() {
            return Ok(None);
        }
        let root = self.root.clone();
        let dir = backup::new_backup_dir_named(&root, &format!("format-{}", backup::stamp()));
        let mut writes = Writes::new(stop_after);
        let copy_of = |name: &str| dir.join("files").join(name);
        for (name, old, _) in &files {
            writes.write(&copy_of(name), old)?;
        }
        // The backup counts only once it is on disk as it was meant to be.
        for (name, old, _) in &files {
            let path = copy_of(name);
            let copy = fsio::read_bounded(&path, crate::limits::MAX_DEFINITION_BYTES).map_err(super::io_at(&path))?;
            if copy != *old {
                return Err(Error::Migration(format!(
                    "The backup copy of {name} in {} is not the same as the file. Nothing was changed.",
                    backup::relative(&root, &dir)
                )));
            }
        }
        // For a person: what the copies are. Readers of backups look for `backup.json` only.
        let listed: Vec<_> = files.iter().map(|(name, old, _)| serde_json::json!({ "file": name, "sha256": sha256_hex(old) })).collect();
        let record = serde_json::json!({
            "what": "Project files as they were before LlandowEditor wrote them in the current format",
            "createdAt": fsio::now_utc(),
            "files": listed,
        });
        writes.write(&dir.join(FORMAT_RECORD), &self.encode_json(FORMAT_RECORD, &record)?)?;
        let mut written = 0;
        let applied = files.iter().try_for_each(|(name, _, new)| {
            written += 1;
            writes.write(&root.join(name), new)
        });
        if let Err(e) = applied {
            // Put back the files written so far, the one that failed included.
            let mut undo = Writes::new(None);
            let put_back = files[..written].iter().try_for_each(|(name, old, _)| undo.write(&root.join(name), old));
            return Err(match put_back {
                Ok(()) => e,
                Err(again) => Error::Migration(format!(
                    "The move to the current format failed ({e}) and a file could not be put back ({again}). The files as they were are in {}.",
                    backup::relative(&root, &dir)
                )),
            });
        }
        for (name, _, new) in &files {
            if self.known.contains_key(name) {
                self.known.insert(name.clone(), Some(Fingerprint::of(new)));
            }
        }
        Ok(Some(dir))
    }
}

/// The list of copies in a `backups/format-…` folder.
pub const FORMAT_RECORD: &str = "format-move.json";

/// 17 characters of the VIN alphabet (no I, O or Q) with letters and digits.
pub fn is_vin(t: &str) -> bool {
    t.len() == 17
        && t.bytes().all(|b| (b.is_ascii_uppercase() && !matches!(b, b'I' | b'O' | b'Q')) || b.is_ascii_digit())
        && t.bytes().filter(u8::is_ascii_digit).count() >= 3
        && t.bytes().filter(u8::is_ascii_uppercase).count() >= 3
}

/// One field of one project that [`tidy_fields`] would change.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FieldChange {
    pub key: &'static str,
    /// As stored now; empty when the field is not filled in.
    pub old: String,
    pub new: String,
    /// The projects (positions in the list given) the new value comes from;
    /// empty when only spaces are removed.
    pub donors: Vec<usize>,
}

/// The fields a vehicle keeps for life, so that projects of one VIN share them.
pub const VEHICLE_FIELDS: [&str; 9] = [
    keys::VEHICLE_TYPE,
    keys::MAKE,
    keys::MODEL,
    keys::SERIES,
    keys::BUILD_YEAR,
    keys::ENGINE_CODE,
    keys::ENGINE_TYPE,
    keys::DISPLACEMENT,
    keys::TRANSMISSION,
];

/// A value that stands for "not known": never a key to match on, never a value to copy.
pub fn is_placeholder(value: &str) -> bool {
    let compact: String = value.chars().filter(|c| c.is_alphanumeric()).flat_map(char::to_lowercase).collect();
    compact.chars().all(|c| c == '0')
        || matches!(
            compact.as_str(),
            "na" | "none" | "unknown" | "unset" | "null" | "tbc" | "tbd" | "notapplicable" | "notavailable" | "notset" | "missing"
        )
        || compact.len() >= 3 && compact.chars().all(|c| c == 'x')
}

/// The safe changes to the fields of each project in `projects`, in the same
/// order. Two rules, and nothing else is touched:
/// - spaces around a value of a form field are removed, but not of the notes,
///   where indentation and blank lines may be meant;
/// - an empty field of [`VEHICLE_FIELDS`] is filled from the other projects
///   with the same VIN, when at least one has a value and all that have one
///   agree. Only a whole VIN ([`is_vin`], in either letter case) matches: part
///   of one, or a job number in the field, could be two cars. A placeholder is
///   never copied, and a field that holds anything is kept.
pub fn tidy_fields(projects: &[&BTreeMap<String, String>]) -> Vec<Vec<FieldChange>> {
    let value = |p: &BTreeMap<String, String>, key: &str| p.get(key).map(|v| v.trim().to_owned()).unwrap_or_default();
    let vin_of = |p: &BTreeMap<String, String>| Some(value(p, keys::VIN).to_ascii_uppercase()).filter(|vin| is_vin(vin));
    let mut by_vin = BTreeMap::<String, Vec<usize>>::new();
    for (i, p) in projects.iter().enumerate() {
        if let Some(vin) = vin_of(p) {
            by_vin.entry(vin).or_default().push(i);
        }
    }
    let mut all = Vec::with_capacity(projects.len());
    for (i, p) in projects.iter().enumerate() {
        let mut changes = Vec::new();
        for (key, _) in keys::all().filter(|(key, _)| *key != keys::NOTES) {
            let old = p.get(key).cloned().unwrap_or_default();
            if old != old.trim() {
                changes.push(FieldChange { key, new: old.trim().to_owned(), old, donors: Vec::new() });
            }
        }
        let same_vehicle = vin_of(p).and_then(|vin| by_vin.get(&vin)).map_or(&[][..], Vec::as_slice);
        for key in VEHICLE_FIELDS {
            if !value(p, key).is_empty() {
                continue;
            }
            let donors: Vec<usize> =
                same_vehicle.iter().copied().filter(|&j| j != i && !is_placeholder(&value(projects[j], key))).collect();
            let Some(&first) = donors.first() else { continue };
            let new = value(projects[first], key);
            if donors.iter().all(|&j| value(projects[j], key) == new) {
                // A field of spaces alone is also trimmed above: the fill replaces that.
                changes.retain(|c| c.key != key);
                changes.push(FieldChange { key, old: p.get(key).cloned().unwrap_or_default(), new, donors });
            }
        }
        all.push(changes);
    }
    all
}
