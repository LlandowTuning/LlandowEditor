//! A project as one file: the `.ltpack` format (`spec/ltpack/LTPACK.md`).
//!
//! A pack is a ZIP that holds a manifest (`ltpack.json`) first and then one
//! project folder as it is on disk. The manifest names the format, the editor
//! that wrote it, the project, and the SHA-256 of every file. This module is
//! the format without the ZIP: the editor writes and reads the container.
//!
//! - **Writing.** [`stage`] copies the project into a folder the caller
//!   owns and works on that copy alone, so the project is only ever read.
//!   What the user leaves out (linked files, saved versions) is taken out of
//!   the copy with the operations the editor itself uses, so the copy is a
//!   whole project that opens. Then every file is listed and hashed.
//! - **Reading.** [`check`] is given the folder a pack was unpacked into. The
//!   manifest is judged first, its format number before its shape; then the
//!   folder must hold exactly the files the manifest lists, each with its
//!   hash. Anything else refuses the whole pack, with the file named.
//!
//! A pack the reader would refuse is not written: [`stage`] applies the
//! limits of [`crate::limits`] that the ZIP reader applies, and says which
//! one a project breaks.

use std::collections::BTreeSet;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use super::{CACHE_DIR, Error, Project, ReadOnlyReason, WrittenBy, check_file_name, fsio};
use crate::limits::{MAX_SMALL_FILE_BYTES, MAX_ZIP_DIRECTORY_BYTES, MAX_ZIP_ENTRIES, MAX_ZIP_ENTRY_BYTES, MAX_ZIP_TOTAL_BYTES};

/// File names end with this.
pub const EXTENSION: &str = "ltpack";
/// The manifest, the first entry of the ZIP.
pub const MANIFEST: &str = "ltpack.json";
/// The value of `format` in the manifest.
pub const FORMAT: &str = "ltpack";
/// The pack format this build writes, and the newest it reads.
pub const FORMAT_VERSION: u32 = 1;
/// The most parts (`a/b/c` has three) the path of a packed file has.
pub const MAX_PATH_PARTS: usize = 12;

/// A ZIP's record of one file in its list, without the name.
const ZIP_LISTED_BYTES: u64 = 46;

/// `ltpack.json`. A key this build does not know refuses the pack: a reader
/// must never import a project while not understanding part of what the pack
/// says about it. A new key needs a new format number.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Manifest {
    /// Always [`FORMAT`].
    pub format: String,
    pub format_version: u32,
    /// The program that wrote the pack. Information only.
    pub written_by: PackWriter,
    /// When the pack was made, UTC. Information only.
    pub created_at: String,
    /// The project's name, to show before anything is imported. Information
    /// only: `project.json` in the pack is what counts.
    pub project_name: String,
    /// The one folder of the ZIP that holds the project's files.
    pub project_folder: String,
    /// What the sender chose not to put in.
    pub left_out: LeftOut,
    /// Every file of the project folder, and nothing else.
    pub files: Vec<PackedFile>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PackWriter {
    pub app: String,
    pub version: String,
}

/// How much of the project the sender left out. Both are 0 for a whole project.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, Default, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct LeftOut {
    /// Attachments, which the editor shows as linked files.
    pub attachments: u32,
    pub versions: u32,
}

impl LeftOut {
    /// What was left out, in words ("2 linked files and 1 saved version"), or
    /// `None` when the pack holds the whole project.
    pub fn summary(&self) -> Option<String> {
        let count = |n: u32, one: &str, many: &str| format!("{n} {}", if n == 1 { one } else { many });
        let parts: Vec<String> = [
            (self.attachments > 0).then(|| count(self.attachments, "linked file", "linked files")),
            (self.versions > 0).then(|| count(self.versions, "saved version", "saved versions")),
        ]
        .into_iter()
        .flatten()
        .collect();
        (!parts.is_empty()).then(|| parts.join(" and "))
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PackedFile {
    /// Relative to the project folder, with `/` between the parts.
    pub path: String,
    /// Of the file's bytes, as 64 lower-case hexadecimal digits.
    pub sha256: String,
}

impl Manifest {
    /// The manifest as it is written: indented JSON ending with a line feed.
    pub fn to_bytes(&self) -> Result<Vec<u8>, String> {
        let mut bytes = serde_json::to_vec_pretty(self).map_err(|e| e.to_string())?;
        bytes.push(b'\n');
        Ok(bytes)
    }

    /// Read a manifest. The format name and number are judged before the
    /// shape, so a pack from a newer editor is refused as that and not for a
    /// key this build does not know.
    pub fn parse(bytes: &[u8]) -> Result<Manifest, String> {
        let raw: serde_json::Value =
            serde_json::from_slice(bytes).map_err(|e| format!("The manifest of this pack ({MANIFEST}) is not valid JSON: {e}"))?;
        if raw.get("format").and_then(|f| f.as_str()) != Some(FORMAT) {
            return Err(format!("This is not a LlandowEditor project pack: its manifest does not name the format \"{FORMAT}\"."));
        }
        let version = raw
            .get("formatVersion")
            .and_then(|v| v.as_u64())
            .filter(|v| *v >= 1)
            .ok_or_else(|| format!("The manifest of this pack ({MANIFEST}) has no valid formatVersion."))?;
        if version > u64::from(FORMAT_VERSION) {
            return Err(format!(
                "This pack was saved by a newer LlandowEditor (pack format {version}; this version reads up to {FORMAT_VERSION}). Update LlandowEditor to open it."
            ));
        }
        let manifest: Manifest =
            serde_json::from_value(raw).map_err(|e| format!("The manifest of this pack ({MANIFEST}) is not valid: {e}"))?;
        manifest.validate()?;
        Ok(manifest)
    }

    /// What the shape alone does not say: every name is one that can become a
    /// path inside the project folder, and no file is listed twice.
    fn validate(&self) -> Result<(), String> {
        let bad = |what: String| format!("The manifest of this pack ({MANIFEST}) is not valid: {what}");
        check_folder_name(&self.project_folder).map_err(|why| bad(format!("projectFolder {:?} {why}", self.project_folder)))?;
        if self.files.len() >= MAX_ZIP_ENTRIES {
            return Err(bad(format!("it lists more than {} files", MAX_ZIP_ENTRIES - 1)));
        }
        let mut seen = BTreeSet::new();
        for f in &self.files {
            check_path(&f.path).map_err(|why| bad(format!("the path {:?} {why}", f.path)))?;
            if f.sha256.len() != 64 || !f.sha256.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)) {
                return Err(bad(format!("the sha256 of {:?} is not 64 lower-case hexadecimal digits", f.path)));
            }
            // Without regard to case, as Windows has it: no file may land on another.
            if !seen.insert(f.path.to_lowercase()) {
                return Err(bad(format!("{:?} is listed twice", f.path)));
            }
        }
        if !self.files.iter().any(|f| f.path == super::MANIFEST) {
            return Err(bad(format!("it does not list {}, so the pack holds no project", super::MANIFEST)));
        }
        Ok(())
    }
}

/// The name of the project folder inside a pack: one plain name ending `.ltproj`.
fn check_folder_name(name: &str) -> Result<(), String> {
    check_file_name(name).map_err(|why| format!("is not one plain folder name: {why}"))?;
    let suffix = format!(".{}", super::EXTENSION);
    if name.len() <= suffix.len() || !name.to_ascii_lowercase().ends_with(&suffix) {
        return Err(format!("does not end {suffix}"));
    }
    Ok(())
}

/// The path of a packed file: plain names joined by `/`. The cache folder and
/// a leftover temporary file are never packed, and copying a project leaves
/// both out, so a pack that listed one would lose it on the way in.
fn check_path(path: &str) -> Result<(), String> {
    let parts: Vec<&str> = path.split('/').collect();
    if parts.len() > MAX_PATH_PARTS {
        return Err(format!("has more than {MAX_PATH_PARTS} parts"));
    }
    for part in parts {
        check_file_name(part).map_err(|why| format!("is not a path of plain names: {why}"))?;
        if part.eq_ignore_ascii_case(CACHE_DIR) {
            return Err(format!("is in {CACHE_DIR}, which is cache and never packed"));
        }
        if fsio::is_temp_name(part) {
            return Err("names a leftover temporary file, which is never packed".into());
        }
    }
    Ok(())
}

/// One file found under a folder.
struct Found {
    /// Relative to the folder, with `/`.
    path: String,
    at: PathBuf,
    len: u64,
}

/// Every file under `folder`, sorted by path. A link is refused, because it
/// could lead anywhere. With `as_copied` the cache folder and leftover
/// temporary files are left out, as when a project is copied.
fn files_under(folder: &Path, as_copied: bool) -> Result<Vec<Found>, String> {
    let failed = |path: &Path, e: io::Error| format!("{}: {e}", path.display());
    let mut found = Vec::new();
    let mut folders = vec![(folder.to_path_buf(), String::new(), 0usize)];
    while let Some((dir, prefix, depth)) = folders.pop() {
        for entry in fs::read_dir(&dir).map_err(|e| failed(&dir, e))? {
            let entry = entry.map_err(|e| failed(&dir, e))?;
            let name = entry.file_name().to_string_lossy().into_owned();
            if as_copied && (name == CACHE_DIR || fsio::is_temp_name(&name)) {
                continue;
            }
            let at = entry.path();
            let path = format!("{prefix}{name}");
            let kind = entry.file_type().map_err(|e| failed(&at, e))?;
            if kind.is_symlink() {
                return Err(format!("{path} is a link. A link is not packed, because it could lead anywhere."));
            }
            if kind.is_dir() {
                if depth + 2 > MAX_PATH_PARTS {
                    return Err(format!("{path} is nested deeper than a pack holds ({MAX_PATH_PARTS} folders and names)."));
                }
                folders.push((at, format!("{path}/"), depth + 1));
            } else {
                let len = entry.metadata().map_err(|e| failed(&at, e))?.len();
                found.push(Found { path, at, len });
            }
        }
    }
    found.sort_by(|a, b| a.path.cmp(&b.path));
    Ok(found)
}

fn sha256_of(path: &Path) -> io::Result<String> {
    let mut hash = Sha256::new();
    io::copy(&mut fs::File::open(path)?, &mut hash)?;
    Ok(fsio::hex(&hash.finalize()))
}

/// What the user chose to put in the pack.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Choice {
    /// Put in the linked files: source files kept with the project, documents
    /// and data logs.
    pub linked_files: bool,
    /// Saved versions to leave out, by ID.
    pub leave_out: Vec<String>,
}

impl Default for Choice {
    /// Everything.
    fn default() -> Self {
        Self { linked_files: true, leave_out: Vec::new() }
    }
}

/// Why a version always goes into the pack.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kept {
    FirstImport,
    Original,
    WorkingCopy,
    PowerRun,
}

impl Kept {
    pub fn reason(self) -> &'static str {
        match self {
            Kept::FirstImport => "The first import always goes in: every other version is stored against it.",
            Kept::Original => "The version marked Original always goes in.",
            Kept::WorkingCopy => "A working copy sits on this version, so it always goes in.",
            Kept::PowerRun => "A power run is linked to this version, so it always goes in.",
        }
    }
}

/// One saved version, for the form that chooses what goes in.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VersionChoice {
    pub id: String,
    pub name: String,
    pub created_at: String,
    /// It cannot be left out, and why.
    pub kept: Option<Kept>,
    /// A data log was recorded against it: it can be left out only together
    /// with the linked files.
    pub has_logs: bool,
}

/// What a project holds that the user can choose from, read without changing it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Contents {
    pub name: String,
    /// In the order of the version index: oldest first.
    pub versions: Vec<VersionChoice>,
    pub linked_files: usize,
    pub linked_bytes: u64,
    /// The working copy holds edits not saved as a version. They go in.
    pub unsaved_edits: bool,
    /// The files of the project together, before compression.
    pub bytes: u64,
}

/// Read what the project at `root` holds, for the form. The project is opened
/// read-only: nothing in its folder is created or changed. `writer_here` is as
/// for [`stage`], whose refusal of a project open elsewhere is given here
/// already, before the user has filled in anything.
pub fn contents(root: &Path, writer_here: bool) -> Result<Contents, String> {
    if !writer_here && matches!(super::import_lock(root), Err(Error::ReadOnly(ReadOnlyReason::OtherWriter { .. }))) {
        return Err(OPEN_ELSEWHERE.into());
    }
    let p = Project::open_read_only(root).map_err(|e| e.to_string())?;
    let linked = p.attachments().unwrap_or_default();
    let runs = p.dyno_links().unwrap_or_default();
    let drafts = p.draft_versions();
    let index = p.versions();
    let versions = index
        .versions
        .iter()
        .map(|v| {
            let id = v.version_id.as_str();
            let kept = if v.parent_id.is_none() {
                Some(Kept::FirstImport)
            } else if id == index.original_version_id {
                Some(Kept::Original)
            } else if drafts.iter().any(|d| d == id) {
                Some(Kept::WorkingCopy)
            } else if runs.iter().any(|r| r.version_id == id) {
                Some(Kept::PowerRun)
            } else {
                None
            };
            VersionChoice {
                id: id.to_owned(),
                name: v.name.clone(),
                created_at: v.created_at.clone(),
                kept,
                has_logs: linked.iter().any(|a| a.is_project_log() && a.version_id.as_deref() == Some(id)),
            }
        })
        .collect();
    Ok(Contents {
        name: p.manifest().name.clone(),
        versions,
        linked_files: linked.len(),
        linked_bytes: linked.iter().map(|a| a.length).sum(),
        unsaved_edits: drafts.iter().any(|d| p.has_draft_changes(d)),
        bytes: files_under(root, true)?.iter().map(|f| f.len).sum(),
    })
}

/// A copy of a project, ready to be packed, with the manifest that describes
/// it. Dropping it removes the copy.
#[derive(Debug)]
pub struct Staged {
    /// The copy: a folder named as the manifest's `projectFolder`.
    pub folder: PathBuf,
    pub manifest: Manifest,
    /// The files together, before compression.
    pub bytes: u64,
}

impl Drop for Staged {
    fn drop(&mut self) {
        // The first import is read-only on disk, which a plain removal can stop at.
        let _ = super::remove_tree(&self.folder);
    }
}

/// Copy the project at `source` into the empty folder `work` and make the
/// copy what `choice` asks for. The project itself is only read.
///
/// `writer_here` says the caller is the project's writer and has flushed its
/// edits to disk: its own lock would otherwise refuse the copy, and it must
/// not edit until this returns. Without it a project that anyone has open for
/// writing is refused, because edits still in that writer's memory would be
/// missing from the pack without a word.
pub fn stage(source: &Path, writer_here: bool, choice: &Choice, work: &Path) -> Result<Staged, String> {
    if !source.join(super::MANIFEST).is_file() {
        return Err(Error::NotAProject(source.to_path_buf()).to_string());
    }
    let project_folder = folder_name(source)?;
    let lock = match super::import_lock(source) {
        Ok(lock) => Some(lock),
        Err(Error::ReadOnly(ReadOnlyReason::OtherWriter { .. })) if writer_here => None,
        Err(Error::ReadOnly(ReadOnlyReason::OtherWriter { .. })) => {
            return Err(OPEN_ELSEWHERE.into());
        }
        Err(e) => return Err(e.to_string()),
    };
    let folder = work.join(&project_folder);
    fs::create_dir(&folder).map_err(|e| format!("{}: {e}", folder.display()))?;
    // From here the copy is removed whatever happens.
    let mut staged = Staged {
        folder,
        manifest: Manifest {
            format: FORMAT.into(),
            format_version: FORMAT_VERSION,
            written_by: WrittenBy::current().into(),
            created_at: fsio::now_utc(),
            project_name: String::new(),
            project_folder,
            left_out: LeftOut::default(),
            files: Vec::new(),
        },
        bytes: 0,
    };
    super::copy_tree(source, &staged.folder).map_err(|e| e.to_string())?;
    // No lock file at the start means no writer then: one must not have come since.
    if matches!(lock, Some(None)) && source.join(super::LOCK).try_exists().unwrap_or(true) {
        return Err(CHANGED.into());
    }
    drop(lock);
    staged.settle(choice, writer_here)?;
    staged.list()?;
    Ok(staged)
}

const CHANGED: &str = "The project changed while it was being copied. Nothing was saved. Try again.";
const OPEN_ELSEWHERE: &str =
    "This project is open in another window or another LlandowEditor. Save it as one file from there, or close it there first.";

impl From<WrittenBy> for PackWriter {
    fn from(by: WrittenBy) -> Self {
        Self { app: by.app, version: by.version }
    }
}

/// The folder a project is packed under: its own name, which ends `.ltproj`
/// for every project the editor made.
fn folder_name(source: &Path) -> Result<String, String> {
    let name = source.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let name = if check_folder_name(&name).is_ok() { name } else { format!("{name}.{}", super::EXTENSION) };
    check_folder_name(&name).map_err(|why| format!("The project's folder name cannot go into a pack: it {why}."))?;
    Ok(name)
}

impl Staged {
    /// Open the copy, take out what was not chosen, and check that it is a
    /// whole project: a pack that does not open is never written.
    fn settle(&mut self, choice: &Choice, writer_here: bool) -> Result<(), String> {
        let whole = choice.linked_files && choice.leave_out.is_empty();
        let opened = if whole { Project::open_read_only(&self.folder) } else { Project::open(&self.folder) };
        let mut p = opened.map_err(|e| format!("The copy of the project does not open, so nothing was saved: {e}"))?;
        // A project that is open can be caught half-way through an edit.
        if writer_here && p.report().dropped_torn_edit {
            return Err(CHANGED.into());
        }
        if !whole {
            if !p.is_writable() {
                return Err("The copy of the project could not be changed, so nothing was left out and nothing was saved.".into());
            }
            if !choice.linked_files {
                let linked = p.attachments().map_err(|e| format!("The linked files cannot be left out: {e}"))?;
                for a in &linked {
                    p.remove_attachment(&a.attachment_id).map_err(|e| format!("The linked files cannot be left out: {e}"))?;
                }
                self.manifest.left_out.attachments = linked.len() as u32;
            }
            for id in &choice.leave_out {
                let name = p.version(id).map(|v| v.name.clone()).ok_or_else(|| Error::UnknownVersion(id.clone()).to_string())?;
                p.delete_version(id).map_err(|e| format!("The version \"{name}\" cannot be left out: {e}"))?;
            }
            self.manifest.left_out.versions = choice.leave_out.len() as u32;
        }
        // Every version rebuilds to the bytes its record gives. This is what
        // the person who opens the pack relies on, and it catches a version
        // saved or deleted while the copy was being made.
        p.verify_versions().map_err(|e| format!("A saved version of the copy does not read back, so nothing was saved: {e}"))?;
        self.manifest.project_name = p.manifest().name.clone();
        p.close();
        Ok(())
    }

    /// List and hash every file of the copy, refusing what the reader of a
    /// pack would refuse.
    fn list(&mut self) -> Result<(), String> {
        let found = files_under(&self.folder, true)?;
        if found.len() >= MAX_ZIP_ENTRIES {
            return Err(format!("This project holds {} files. A pack holds at most {}.", found.len(), MAX_ZIP_ENTRIES - 1));
        }
        let mut seen = BTreeSet::new();
        // The manifest is listed too, under its own short name.
        let mut listed_bytes = ZIP_LISTED_BYTES + MANIFEST.len() as u64;
        for f in &found {
            check_path(&f.path).map_err(|why| format!("{} cannot go into a pack: its path {why}.", f.path))?;
            if !seen.insert(f.path.to_lowercase()) {
                return Err(format!(
                    "{} cannot go into a pack: another file has the same name in other upper and lower case, and Windows keeps only one.",
                    f.path
                ));
            }
            if f.len > MAX_ZIP_ENTRY_BYTES {
                return Err(format!("{} is larger than {} MiB, the most one file of a pack may be.", f.path, MAX_ZIP_ENTRY_BYTES >> 20));
            }
            self.bytes += f.len;
            listed_bytes += ZIP_LISTED_BYTES + (self.manifest.project_folder.len() + 1 + f.path.len()) as u64;
        }
        if listed_bytes > MAX_ZIP_DIRECTORY_BYTES {
            return Err("This project has too many files with long names to go into a pack.".into());
        }
        for f in &found {
            let sha256 = sha256_of(&f.at).map_err(|e| format!("{}: {e}", f.path))?;
            self.manifest.files.push(PackedFile { path: f.path.clone(), sha256 });
        }
        let manifest = self.manifest.to_bytes()?.len() as u64;
        if self.bytes + manifest > MAX_ZIP_TOTAL_BYTES {
            return Err(format!(
                "This project is larger than {} GiB, the most a pack holds. Leave out the linked files or some versions.",
                MAX_ZIP_TOTAL_BYTES >> 30
            ));
        }
        Ok(())
    }
}

/// A pack that passed [`check`].
#[derive(Debug)]
pub struct Checked {
    /// The project folder, inside the folder the pack was unpacked into.
    pub project: PathBuf,
    pub manifest: Manifest,
}

/// Judge a pack unpacked into `unpacked`: the manifest first, then that the
/// folder holds exactly the files it lists, each with its SHA-256. Nothing is
/// changed. The caller imports [`Checked::project`] only after this.
pub fn check(unpacked: &Path) -> Result<Checked, String> {
    let path = unpacked.join(MANIFEST);
    let bytes = match fsio::read_confined(unpacked, &path, MAX_SMALL_FILE_BYTES) {
        Ok(bytes) => bytes,
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
            return Err(format!("This is not a LlandowEditor project pack: it holds no {MANIFEST}."));
        }
        Err(e) => return Err(format!("The manifest of this pack ({MANIFEST}) cannot be read: {e}")),
    };
    let manifest = Manifest::parse(&bytes)?;
    // Beside the manifest there is the project folder and nothing else.
    for entry in fs::read_dir(unpacked).map_err(|e| e.to_string())?.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if name != MANIFEST && name != manifest.project_folder {
            return Err(format!("This pack holds something its manifest does not list ({name}). Nothing was imported."));
        }
    }
    let project = unpacked.join(&manifest.project_folder);
    if !fs::symlink_metadata(&project).is_ok_and(|m| m.is_dir()) {
        return Err(format!("This pack does not hold the project folder its manifest names ({}).", manifest.project_folder));
    }
    let found = files_under(&project, false)?;
    let listed: BTreeSet<&str> = manifest.files.iter().map(|f| f.path.as_str()).collect();
    if let Some(extra) = found.iter().find(|f| !listed.contains(f.path.as_str())) {
        return Err(format!("This pack holds a file its manifest does not list ({}). Nothing was imported.", extra.path));
    }
    for f in &manifest.files {
        let Ok(at) = found.binary_search_by(|x| x.path.as_str().cmp(&f.path)) else {
            return Err(format!("This pack lacks a file its manifest lists ({}). Nothing was imported.", f.path));
        };
        let sha256 = sha256_of(&found[at].at).map_err(|e| format!("{}: {e}", f.path))?;
        if sha256 != f.sha256 {
            return Err(format!(
                "A file of this pack is damaged or was changed: {} does not have the SHA-256 the manifest gives. Nothing was imported.",
                f.path
            ));
        }
    }
    Ok(Checked { project, manifest })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The example beside the specification is a manifest as this build writes
    /// one, and it describes the example project as that project is.
    #[test]
    fn the_published_example_is_the_manifest_of_the_example_project() {
        let spec = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../spec");
        let bytes = fs::read(spec.join("ltpack/examples/ltpack.json")).unwrap();
        let example = Manifest::parse(&bytes).unwrap();
        assert_eq!(example.to_bytes().unwrap(), bytes, "the example is laid out as the writer lays a manifest out");
        let work = std::env::temp_dir().join(format!("lt-pack-example-{}", uuid::Uuid::new_v4().simple()));
        fs::create_dir_all(&work).unwrap();
        let staged = stage(&spec.join("ltproj/examples/Example.ltproj"), false, &Choice::default(), &work).unwrap();
        let made = &staged.manifest;
        assert_eq!(
            (&made.files, &made.project_name, &made.project_folder, made.left_out),
            (&example.files, &example.project_name, &example.project_folder, example.left_out)
        );
        // What was staged is what a reader accepts, once the manifest lies beside it.
        fs::write(work.join(MANIFEST), made.to_bytes().unwrap()).unwrap();
        assert_eq!(&check(&work).unwrap().manifest, made);
        drop(staged);
        let _ = fs::remove_dir_all(&work);
    }
}
